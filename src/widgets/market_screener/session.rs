//! The Market Screener's session ([`Screener`]): the statistics watches
//! its settings ask for, and the table its view shows (the widget's data,
//! described in the parent module).

use std::{cell::RefCell, collections::HashSet, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    ScreenerSettings,
    columns::{self, Answer, Beside, Column, Data, Sort, default_sort},
};
use crate::{
    data::{
        SessionScope,
        ferris::{
            AssetClass, Capabilities, Ferris, Filed, MarketSelection, MarketStatsScope, Product,
            StatsFieldName, StatsSnapshot,
            market_stats::StatsMarket,
            recorder::Recorded,
            stats_scopes,
            universe::{self, FeedSnap, Universe},
            us_close::UsClose,
        },
        markets::{Finder, Found},
        net::{ApiError, QueryState, Watch},
    },
    exchanges, format,
    widgets::common::{Keyed, Shared},
};

/// Every product the screener can show (`settings::PRODUCT_CHOICES`).
/// Spot and options have their own metrics and get screeners of their own.
pub(super) const PRODUCTS: [Product; 2] = [Product::Perp, Product::Future];

/// A market a watchlist shows: its exchange and the id the catalog issued
/// it, which its statistics row carries too, and its product.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct WatchKey {
    pub exchange: String,
    pub market_id: String,
    pub product: Product,
}

impl WatchKey {
    /// `market`'s key, when it is one the screener's statistics cover: a
    /// perpetual or future with a catalog id.
    pub fn of(market: &MarketSelection) -> Option<Self> {
        let product = market.kind.product();
        let market_id = market
            .market_id
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        (PRODUCTS.contains(&product) && !market_id.is_empty()).then(|| Self {
            exchange: market.exchange.trim().to_ascii_lowercase(),
            market_id: market_id.to_owned(),
            product,
        })
    }
}

/// A scope the settings can choose: a partition the capabilities offer.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ScopeChoice {
    /// The partition id, which the settings save.
    pub id: String,
    /// `Bybit · Linear perpetuals`.
    pub label: String,
    pub product: Product,
}

/// One scope the screener polls, and its query's state.
#[derive(Clone)]
pub(super) struct Feed {
    pub scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

impl Feed {
    /// The exchange does not have this partition after all (tracked).
    pub fn absent(&self) -> bool {
        self.state.with(|state| {
            state.data.is_none()
                && state
                    .error
                    .as_ref()
                    .is_some_and(|error| error.code == "BAD_SYMBOL")
        })
    }
}

/// A feed's latest result: equal while the data and error are the same,
/// so a fetch merely starting does not build a new universe.
struct Input {
    scope: Rc<MarketStatsScope>,
    snapshot: Option<Rc<StatsSnapshot>>,
    error: Option<ApiError>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope)
            && match (&self.snapshot, &other.snapshot) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.error == other.error
    }
}

impl Input {
    fn snap(&self) -> FeedSnap {
        FeedSnap::new(
            self.scope.clone(),
            self.snapshot.clone(),
            self.error.clone(),
        )
    }

    /// Whether `feed` was made of this result.
    fn is(&self, feed: &FeedSnap) -> bool {
        let snapshot = self.snapshot.as_ref().map(Rc::as_ptr);
        Rc::ptr_eq(&self.scope, &feed.scope)
            && snapshot == feed.snapshot.as_ref().map(Rc::as_ptr)
            && self.error == feed.error
    }
}

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// An exchange's prices at the last New York close, by its id.
type Closes = Vec<(String, ReadSignal<QueryState<UsClose>>)>;

/// What the table shows: the rows that match the search, in order.
pub(super) struct Table {
    pub data: Rc<Data>,
    /// Indices into the universe's rows.
    pub order: Vec<usize>,
    /// How many watched markets no row shows, search aside (a watchlist's;
    /// a screener's is 0).
    pub missing: usize,
    /// How many markets are hidden because nobody says their class, search
    /// aside: only while some classes are.
    pub unfiled: usize,
}

/// Which of the universe's markets a table shows.
#[derive(Clone, Copy)]
enum Of<'a> {
    /// A watchlist's.
    Watched(&'a [WatchKey]),
    /// Those of these classes; every one for `None`.
    Classes(Option<&'a [AssetClass]>),
}

impl Table {
    /// The rows `of` the statistics in `data`, sorted by `sort`.
    fn sorted(data: Rc<Data>, sort: Sort, of: Of<'_>) -> Self {
        let universe = &data.universe;
        let mut order: Vec<usize> = (0..universe.rows.len()).collect();
        let (mut missing, mut unfiled) = (0, 0);
        if let Of::Classes(Some(classes)) = of {
            order.retain(|&index| {
                let class = universe.market(&universe.rows[index]).asset_class.class();
                unfiled += usize::from(class.is_none());
                class.is_some_and(|class| classes.contains(&class))
            });
        }
        if let Of::Watched(watched) = of {
            let wanted: HashSet<(&str, &str)> = watched
                .iter()
                .map(|key| (key.exchange.as_str(), key.market_id.as_str()))
                .collect();
            // The watched markets some row shows (a market two of its
            // exchange's scopes list shows twice, and is one market found).
            let mut found = HashSet::new();
            order.retain(|&index| {
                let row = &universe.rows[index];
                let key = (
                    universe.feed(row).scope.exchange.as_str(),
                    universe.market(row).market_id.as_str(),
                );
                wanted.contains(&key) && {
                    found.insert(key);
                    true
                }
            });
            missing = wanted.len().saturating_sub(found.len());
        }
        columns::sort_rows(&data, &mut order, sort);
        Self {
            data,
            order,
            missing,
            unfiled,
        }
    }

    /// Its rows that match `search`, in its order; itself with nothing
    /// searched.
    fn matching(self: Rc<Self>, search: &str) -> Rc<Self> {
        let query = search.trim().to_lowercase();
        if query.is_empty() {
            return self;
        }
        // Written over by each row in turn: a key typed makes no text of its
        // own for every market.
        let mut text = String::new();
        let matches = |index: &usize| {
            searched(
                &mut text,
                self.data.universe.market(&self.data.universe.rows[*index]),
            );
            text.contains(&query)
        };
        let order = self.order.iter().copied().filter(matches).collect();
        Rc::new(Self {
            data: self.data.clone(),
            order,
            missing: self.missing,
            unfiled: self.unfiled,
        })
    }

    /// What to say of the markets hidden because nobody says their class.
    pub fn unfiled(&self) -> Option<String> {
        let (hidden, universe) = (self.unfiled, &self.data.universe);
        let unsaid = |row: &universe::Row| universe.market(row).asset_class == Filed::Unsaid;
        Some(match hidden {
            0 => return None,
            _ if universe.rows.iter().all(unsaid) => {
                "The server is too old to say what markets are of, so every one is hidden \
                 while any class is."
                    .to_owned()
            }
            1 => "1 market whose class is not known is hidden.".to_owned(),
            _ => format!(
                "{} markets whose class is not known are hidden.",
                format::grouped(hidden as f64, 0)
            ),
        })
    }

    /// The universe row shown at `position`, if there is one.
    pub fn row(&self, position: usize) -> Option<&universe::Row> {
        self.data.universe.rows.get(*self.order.get(position)?)
    }

    /// The market shown at `position`, as a watchlist keeps it.
    pub fn key(&self, position: usize) -> Option<WatchKey> {
        let row = self.row(position)?;
        let feed = self.data.universe.feed(row);
        Some(WatchKey {
            exchange: feed.scope.exchange.clone(),
            market_id: self.data.universe.market(row).market_id.clone(),
            product: feed.scope.partition.product,
        })
    }
}

/// Writes over `text` what a search finds `market` by, lower case.
fn searched(text: &mut String, market: &StatsMarket) {
    text.clear();
    let parts = [
        &market.symbol,
        &market.base,
        &market.exchange,
        market.category.as_deref().unwrap_or_default(),
        market.settle.as_deref().unwrap_or_default(),
    ];
    for (at, part) in parts.into_iter().enumerate() {
        if at > 0 {
            text.push(' ');
        }
        text.push_str(part);
    }
    if text.is_ascii() {
        text.make_ascii_lowercase();
    } else {
        *text = text.to_lowercase();
    }
}

/// A screener's session state: its data leases, its settings, search and
/// sort, and the table its view shows.
pub(crate) struct Screener {
    /// The capabilities: which scopes there are.
    discovery: Watch<Capabilities>,
    /// One shared statistics watch per scope, by query key.
    watches: Watches,
    /// The scopes polled, in order, and their queries' states.
    pub(super) feeds: Signal<Vec<Feed>>,
    /// Every scope the capabilities offer, of either product, whether
    /// polled or not; `None` until they are known.
    pub(super) offered: Signal<Option<Rc<Vec<ScopeChoice>>>>,
    /// The session's copy of the tab's settings, which the host keeps
    /// equal to the tab's.
    pub(super) settings: Signal<ScreenerSettings>,
    pub(super) search: Signal<String>,
    /// `None` until the user picks a column.
    pub(super) sort: Signal<Option<Sort>>,
    /// What the view shows, updated while the widget is visible, and kept as
    /// it was while it is not.
    pub(super) table: Memo<Shared<Table>>,
    /// A watchlist's markets, which alone it polls and shows; `None` for a
    /// screener, which shows every market of its scope and products.
    pub(super) watched: Option<Memo<Vec<WatchKey>>>,
    /// Finds the market a row is of, to send it to the link color.
    finder: Finder,
}

impl Screener {
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        finder: Finder,
        settings: Signal<ScreenerSettings>,
        watched: Option<Memo<Vec<WatchKey>>>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let watches: Watches = Rc::default();
        let feeds = signal(Vec::<Feed>::new());
        let offered = signal(None::<Rc<Vec<ScopeChoice>>>);
        let search = signal(String::new());
        let sort = signal(None::<Sort>);
        // What the feeds said when the widget last showed: a view made again
        // starts from it, and from the table made of it.
        let universe = signal(Shared::new(Universe::empty()));
        // What the columns of their own requests read, kept as the universe
        // is.
        let beside = signal(Beside::default());
        let products = computed(move || settings.with(ScreenerSettings::products));
        let classes =
            computed(move || settings.with(|settings| settings.classes().map(<[_]>::to_vec)));
        // Sorted before it is searched: another key typed reads the rows in
        // the order they are in.
        let sorted = computed(move || {
            let data = Rc::new(Data::new(universe.get().0, beside.get()));
            let sort = sort
                .get()
                .unwrap_or_else(|| products.with(|p| default_sort(p)));
            Shared::new(match watched {
                Some(watched) => {
                    watched.with(|watched| Table::sorted(data, sort, Of::Watched(watched)))
                }
                None => classes
                    .with(|classes| Table::sorted(data, sort, Of::Classes(classes.as_deref()))),
            })
        });
        let table = computed(move || {
            let sorted = sorted.get();
            Shared(search.with(|search| sorted.0.matching(search)))
        });

        let closes = signal(Closes::new());
        let recorded = signal(None::<ReadSignal<QueryState<Recorded>>>);
        follow_closes(
            scope,
            ferris.clone(),
            polled(settings, feeds, Column::SinceUsClose),
            closes,
        );
        follow_recorded(
            scope,
            ferris.clone(),
            polled(settings, feeds, Column::OiDepth),
            recorded,
        );
        follow_scopes(
            scope,
            ferris,
            discovery.state(),
            demand(settings, watched),
            watches.clone(),
            feeds,
            offered,
        );

        scope.while_visible(move || {
            let inputs = computed(move || {
                feeds.with(|feeds| {
                    feeds
                        .iter()
                        .map(|feed| {
                            feed.state.with(|state| Input {
                                scope: feed.scope.clone(),
                                snapshot: state.data.clone(),
                                error: state.error.clone(),
                            })
                        })
                        .collect::<Vec<_>>()
                })
            });
            let answers = computed(move || Beside {
                closes: closes.with(|closes| {
                    let closes = closes.iter();
                    closes
                        .map(|(exchange, state)| (exchange.clone(), Answer(state.get())))
                        .collect()
                }),
                recorded: recorded.get().map(|state| Answer(state.get())),
            });
            effect(move || {
                let next = answers.get();
                if beside.with_untracked(|held| *held != next) {
                    beside.set(next);
                }
            });
            // Bumped when a value goes stale with no new data.
            let tick = signal(0.0_f64);
            effect(move || {
                tick.get();
                let now = unix_ms();
                let next = inputs.with(|inputs| {
                    // Shown again with nothing new since: the same universe.
                    let current = universe.with_untracked(|universe| {
                        let universe = &universe.0;
                        universe.holds(now)
                            && universe.feeds.len() == inputs.len()
                            && inputs.iter().zip(&universe.feeds).all(|(a, b)| a.is(b))
                    });
                    (!current).then(|| {
                        let snaps = inputs.iter().map(Input::snap).collect();
                        Shared::new(Universe::build(snaps, now))
                    })
                });
                if let Some(next) = next {
                    universe.set(next);
                }
            });
            effect(move || {
                let Some(due) = universe.with(|universe| universe.0.next_change) else {
                    return;
                };
                // A little past the deadline, so the value is stale by then.
                let delay = (due - unix_ms()).max(0.0) + 50.0;
                spawn(async move {
                    timer(Duration::from_millis(delay as u64)).await;
                    tick.try_set(unix_ms());
                });
            });
        });

        Self {
            discovery,
            watches,
            feeds,
            offered,
            settings,
            search,
            sort,
            table,
            watched,
            finder,
        }
    }

    /// The market shown at `position` (tracked), once the directory lists
    /// it.
    pub(super) fn market(&self, position: usize) -> Option<Found> {
        self.table.with(|table| {
            let table = &table.0;
            let row = table.row(position)?;
            self.finder.listed(
                &table.data.universe.feed(row).scope.exchange,
                &table.data.universe.market(row).market_id,
            )
        })
    }

    /// The sort in effect: the user's, else the default for the products
    /// shown (tracked).
    pub(super) fn current_sort(&self) -> Sort {
        self.sort
            .get()
            .unwrap_or_else(|| self.settings.with(|s| default_sort(&s.products())))
    }

    /// The scopes the settings can choose for the products they show,
    /// leaving out any an exchange turned out not to have (tracked).
    pub(super) fn choices(&self) -> Vec<ScopeChoice> {
        let products = self.settings.with(ScreenerSettings::products);
        let absent: Vec<String> = self.feeds.with(|feeds| {
            feeds
                .iter()
                .filter(|feed| feed.absent())
                .map(|feed| feed.scope.partition.id.clone())
                .collect()
        });
        self.offered.with(|offered| {
            offered
                .iter()
                .flat_map(|offered| offered.iter())
                .filter(|choice| products.contains(&choice.product) && !absent.contains(&choice.id))
                .cloned()
                .collect()
        })
    }

    /// The saved scope is one the capabilities no longer offer (tracked).
    pub(super) fn scope_unknown(&self) -> bool {
        let scope = self.settings.with(|s| s.scope().map(str::to_owned));
        let Some(scope) = scope else {
            return false;
        };
        self.offered.with(|offered| {
            offered
                .as_ref()
                .is_some_and(|offered| !offered.iter().any(|choice| choice.id == scope))
        })
    }

    /// The capabilities' state: loading, failed, or known.
    pub(super) fn discovery(&self) -> ReadSignal<QueryState<Capabilities>> {
        self.discovery.state()
    }

    /// Asks for the capabilities again (after discovery failed).
    pub(super) fn retry_discovery(&self) {
        self.discovery.refresh();
        self.watches.with(|held| {
            for (_, (_, watch)) in held {
                if watch.state().with_untracked(|state| state.error.is_some()) {
                    watch.refresh();
                }
            }
        });
    }
}

/// What the settings ask to poll: the products shown, the one scope shown
/// (`None`: every exchange), and the exchanges polled (`None`: every one;
/// a watchlist's are those of its markets).
type Demand = (Vec<Product>, Option<String>, Option<Vec<String>>);

/// What `settings` ask to poll, or for a watchlist what its `watched`
/// markets do: every scope of their exchanges and products.
fn demand(
    settings: Signal<ScreenerSettings>,
    watched: Option<Memo<Vec<WatchKey>>>,
) -> Memo<Demand> {
    computed(move || match watched {
        Some(watched) => watched.with(|watched| {
            let products = PRODUCTS
                .into_iter()
                .filter(|product| watched.iter().any(|key| key.product == *product))
                .collect();
            let mut exchanges: Vec<String> =
                watched.iter().map(|key| key.exchange.clone()).collect();
            exchanges.sort();
            exchanges.dedup();
            (products, None, Some(exchanges))
        }),
        None => settings.with(|settings| {
            (
                settings.products(),
                settings.scope().map(str::to_owned),
                None,
            )
        }),
    })
}

/// The exchanges polled, each once, while `column` shows; none while it does
/// not, so nothing is asked for it.
fn polled(
    settings: Signal<ScreenerSettings>,
    feeds: Signal<Vec<Feed>>,
    column: Column,
) -> Memo<Vec<String>> {
    computed(move || {
        if !settings.with(|settings| settings.shows(column)) {
            return Vec::new();
        }
        let mut exchanges: Vec<String> = feeds.with(|feeds| {
            let of = |feed: &Feed| feed.scope.exchange.clone();
            feeds.iter().map(of).collect()
        });
        exchanges.sort();
        exchanges.dedup();
        exchanges
    })
}

/// Keeps `recorded` the one request of what Ferris recorded of `exchanges`,
/// none for none. Runs under the session, so it lives as long as it does.
fn follow_recorded(
    session: SessionScope,
    ferris: Ferris,
    exchanges: Memo<Vec<String>>,
    recorded: Signal<Option<ReadSignal<QueryState<Recorded>>>>,
) {
    let watch: RefCell<Option<Watch<Recorded>>> = RefCell::new(None);
    effect(move || {
        let exchanges = exchanges.get();
        untracked(|| {
            let asked = (!exchanges.is_empty())
                .then(|| session.run(|| ferris.queries().watch(ferris.recorder_query(&exchanges))));
            recorded.set(asked.as_ref().map(Watch::state));
            *watch.borrow_mut() = asked;
        });
    });
}

/// Keeps one request for each of `exchanges` of its prices at the last New
/// York close, and `closes` listing them. Runs under the session, so they
/// live as long as it does.
fn follow_closes(
    session: SessionScope,
    ferris: Ferris,
    exchanges: Memo<Vec<String>>,
    closes: Signal<Closes>,
) {
    let watches: Keyed<String, Watch<UsClose>> = Keyed::default();
    effect(move || {
        let exchanges = exchanges.get();
        untracked(|| {
            watches.follow(
                exchanges
                    .into_iter()
                    .map(|exchange| (exchange.clone(), exchange)),
                |_, _| true,
                |exchange| session.run(|| ferris.queries().watch(ferris.us_close_query(exchange))),
            );
            closes.set(watches.with(|held| {
                held.iter()
                    .map(|(exchange, watch)| (exchange.clone(), watch.state()))
                    .collect()
            }));
        });
    });
}

/// Keeps one statistics watch per scope the capabilities offer that the
/// settings show, and `feeds` listing them in order: a new scope is
/// watched, a scope no longer offered or shown is let go (the shared query
/// keeps its value for a while, so showing it again soon is instant), and
/// a kept scope keeps its watch and its data. `offered` lists every scope
/// on offer for the settings to choose from. Runs under the session, so the
/// watches live as long as it does.
fn follow_scopes(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    demand: Memo<Demand>,
    watches: Watches,
    feeds: Signal<Vec<Feed>>,
    offered: Signal<Option<Rc<Vec<ScopeChoice>>>>,
) {
    let followed: RefCell<Option<(Rc<Capabilities>, Demand)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = demand.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same demand change nothing.
        let same_document = followed
            .borrow()
            .as_ref()
            .is_some_and(|(followed, _)| Rc::ptr_eq(followed, &capabilities));
        let same_demand = followed
            .borrow()
            .as_ref()
            .is_some_and(|(_, followed)| *followed == wanted);
        if same_document && same_demand {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        let (products, chosen, exchanges) = wanted;
        untracked(|| {
            let scopes = stats_scopes(&capabilities, &PRODUCTS, &StatsFieldName::ALL);
            if !same_document {
                let choices = scopes
                    .iter()
                    .map(|scope| ScopeChoice {
                        id: scope.partition.id.clone(),
                        label: format!(
                            "{} · {}",
                            exchanges::display_name(&scope.exchange),
                            scope.partition.label
                        ),
                        product: scope.partition.product,
                    })
                    .collect();
                offered.set(Some(Rc::new(choices)));
            }
            let shown = scopes.into_iter().filter(|scope| {
                products.contains(&scope.partition.product)
                    && chosen.as_ref().is_none_or(|id| *id == scope.partition.id)
                    && exchanges
                        .as_ref()
                        .is_none_or(|exchanges| exchanges.contains(&scope.exchange))
            });
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them); scopes no longer offered or shown are
            // let go.
            watches.follow(
                shown.map(|scope| (scope.key.clone(), Rc::new(scope))),
                |(held, _), scope| {
                    let same = held.capability.poll_interval == scope.capability.poll_interval;
                    if same {
                        *held = scope.clone();
                    }
                    same
                },
                |scope| {
                    let watch =
                        session.run(|| ferris.queries().watch(ferris.market_stats_query(scope)));
                    (scope.clone(), watch)
                },
            );
            feeds.set(watches.with(|held| {
                held.iter()
                    .map(|(_, (scope, watch))| Feed {
                        scope: scope.clone(),
                        state: watch.state(),
                    })
                    .collect()
            }));
        });
    });
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::data::ferris::universe::testing::{RECEIVED, perp, scope, snapshot, traded};

    /// The table of `markets`, of Bybit's linear perpetuals, by symbol.
    fn table(markets: Vec<Value>, watched: Option<&[WatchKey]>) -> Rc<Table> {
        let feed = FeedSnap::new(scope("bybit:linear-perp"), Some(snapshot(markets)), None);
        let sort = Sort {
            column: Column::Symbol,
            descending: false,
        };
        let data = Data::new(
            Rc::new(Universe::build(vec![feed], RECEIVED)),
            Beside::default(),
        );
        let of = watched.map_or(Of::Classes(None), Of::Watched);
        Rc::new(Table::sorted(Rc::new(data), sort, of))
    }

    fn symbols(table: &Table) -> Vec<&str> {
        (0..table.order.len())
            .filter_map(|at| Some(table.data.universe.market(table.row(at)?).symbol.as_str()))
            .collect()
    }

    #[test]
    fn a_search_keeps_the_order_and_finds_a_market_by_all_that_names_it() {
        let mut dated = perp("bybit", "ÉTH", "USDT");
        dated["category"] = "Linear".into();
        let markets = vec![
            traded("bybit", "WBTC", "USDC", "1", 1.0),
            traded("bybit", "BTC", "USDT", "1", 1.0),
            dated,
            traded("bybit", "SOL", "USDT", "1", 1.0),
        ];
        let table = table(markets, None);
        let found = |search: &str| -> Vec<String> {
            let shown = table.clone().matching(search);
            symbols(&shown).into_iter().map(str::to_owned).collect()
        };
        assert_eq!(found("btc"), ["BTC/USDT", "WBTC/USDC"]);
        assert_eq!(found(" BTC/USDT "), ["BTC/USDT"]);
        // Its symbol, base, exchange, category and settlement asset, as they
        // follow each other.
        assert_eq!(found("usdt sol bybit"), ["SOL/USDT"]);
        assert_eq!(found("bybit linear usdt"), ["ÉTH/USDT"]);
        assert_eq!(found("usdc wbtc bybit  usdc"), ["WBTC/USDC"]);
        assert_eq!(found("éth"), ["ÉTH/USDT"]);
        assert!(found("nothing").is_empty());
        // Nothing searched is the table itself, not a copy.
        assert!(Rc::ptr_eq(&table, &table.clone().matching("  ")));
    }

    #[test]
    fn with_crypto_off_the_stocks_are_left_and_sort_by_their_move_since_new_york_closed() {
        let of = |base: &str, class: Value, mark: &str| {
            let mut market = traded("hyperliquid", base, "USDC", mark, 1.0);
            market["assetClass"] = class;
            market
        };
        let markets = vec![
            of("BTC", "crypto".into(), "100"),
            of("xyz:TSLA", "stock".into(), "202"),
            of("xyz:GOLD", "commodity".into(), "90"),
            of("xyz:NVDA", "stock".into(), "110"),
            of("xyz:NEW", "stock".into(), "5"),
            // Nobody says, and a class this version does not know.
            of("ODD", Value::Null, "1"),
            of("ETF", "fund".into(), "1"),
        ];
        let feed = FeedSnap::new(
            scope("hyperliquid:linear-perp"),
            Some(snapshot(markets)),
            None,
        );
        let close = UsClose::read(&serde_json::json!({
            "closedAt": RECEIVED, "columns": ["marketId", "price"],
            "prices": [
                ["BTC-USDC", 1.0], ["xyz:TSLA-USDC", 200.0], ["xyz:GOLD-USDC", 100.0],
                ["xyz:NVDA-USDC", 100.0],
            ],
        }));
        let answer = Answer(QueryState {
            data: close.ok().map(Rc::new),
            error: None,
            updated_at_ms: Some(RECEIVED),
            fetching: false,
            partial: false,
        });
        let data = Rc::new(Data::new(
            Rc::new(Universe::build(vec![feed], RECEIVED)),
            Beside {
                closes: vec![("hyperliquid".to_owned(), answer)],
                ..Beside::default()
            },
        ));
        let sort = Sort {
            column: Column::SinceUsClose,
            descending: true,
        };
        let but_crypto = ScreenerSettings::default().with_class_toggled(AssetClass::Crypto);
        let table = Table::sorted(data.clone(), sort, Of::Classes(but_crypto.classes()));
        let stocks = [
            "xyz:NVDA/USDC",
            "xyz:TSLA/USDC",
            "xyz:GOLD/USDC",
            "xyz:NEW/USDC",
        ];
        assert_eq!(symbols(&table), stocks);
        assert_eq!(
            table.unfiled().as_deref(),
            Some("2 markets whose class is not known are hidden.")
        );
        let cell = |at: usize| {
            let row = table.row(at).expect("a row");
            let cell = columns::number_cell(&data, row, Column::SinceUsClose);
            (
                cell.text,
                columns::tooltip(&data, row, Column::SinceUsClose),
            )
        };
        assert_eq!(cell(1).0, "+1.00");
        assert_eq!(cell(2).0, "-10.00");
        // Listed since: a dash that says why.
        let (text, why) = cell(3);
        assert_eq!(text, "-");
        assert!(
            why.contains("No price of this market was recorded"),
            "{why}"
        );
        // With every class on, those without one show too.
        let table = Table::sorted(data, sort, Of::Classes(None));
        assert_eq!((table.order.len(), table.unfiled()), (7, None));
    }

    #[test]
    fn a_watchlist_lists_its_markets_alone_and_counts_those_without_statistics() {
        let key = |id: &str| WatchKey {
            exchange: "bybit".to_owned(),
            market_id: id.to_owned(),
            product: Product::Perp,
        };
        let markets = ["SOL", "BTC", "ETH"]
            .map(|base| traded("bybit", base, "USDT", "1", 1.0))
            .to_vec();
        let watched = [key("SOL-USDT"), key("GONE-USDT"), key("BTC-USDT")];
        let table = table(markets, Some(&watched));
        assert_eq!(symbols(&table), ["BTC/USDT", "SOL/USDT"]);
        assert_eq!(table.missing, 1);
        // A search hides rows, and makes none missing.
        let shown = table.matching("sol");
        assert_eq!((symbols(&shown), shown.missing), (vec!["SOL/USDT"], 1));
    }
}
