//! The Market Heatmap's session ([`Heatmap`]): the statistics watches of
//! the exchange and product its settings choose, the hours its markets'
//! changes are measured from, and the board its view lays out (the widget's
//! data, described in the parent module).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    board::Board,
    change::{DayAgo, Wanted},
    settings::{Grouping, HeatmapSettings, PRODUCTS},
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Availability, Capabilities, Ferris, MarketSelection, MarketStatsScope, Operation,
            Product, Requirement, StatsFieldName, StatsSnapshot,
            sectors::Sectors,
            stats_scopes,
            universe::{FeedSnap, Universe},
        },
        markets::MarketsLease,
        net::{ApiError, QueryState, Watch},
    },
    widgets::common::{
        Keyed, Shared,
        request::{self, State},
    },
};

/// An exchange the settings can choose, and the products it has
/// statistics of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    /// The exchange id, lower case.
    pub exchange: String,
    pub products: Vec<Product>,
}

/// Where the widget stands with what it needs before any statistics.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// The exchange chosen has no statistics of the product chosen.
    Unserved,
    Ready,
}

/// One scope the session polls, and its query's state.
#[derive(Clone)]
struct Feed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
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

/// The exchange and the product shown: what is polled.
type Shown = (String, Product);

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// A Market Heatmap's session state: its data leases and what its view
/// shows.
pub(crate) struct Heatmap {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// Held so the catalogs a tile's market is found in stay asked for.
    _directory: MarketsLease,
    /// Every exchange the capabilities offer statistics of, in their
    /// order; `None` until they are known.
    pub(super) offered: Signal<Option<Rc<Vec<Offer>>>>,
    /// Where the widget stands before any statistics.
    pub(super) status: Memo<Status>,
    /// Whether the exchange chosen publishes the candles a change is
    /// measured from (true until the capabilities say it does not).
    pub(super) dated: Memo<bool>,
    /// The sectors of the exchange chosen, asked for only while the map is
    /// grouped by them.
    pub(super) sectors: Signal<State<Sectors>>,
    /// What the view lays out, updated while the widget is visible.
    pub(super) board: Signal<Shared<Board>>,
}

impl Heatmap {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<HeatmapSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let markets = markets.clone();
        let directory = markets.lease();
        let listing = directory.directory();
        let feeds = signal(Vec::<Feed>::new());
        let offered = signal(None::<Rc<Vec<Offer>>>);
        // The exchange and the product shown: what is polled.
        let shown = computed(move || {
            settings.with(|settings| (settings.exchange().to_owned(), settings.product()))
        });
        follow_scopes(scope, ferris.clone(), found, shown, feeds, offered);

        let status = computed(move || {
            let pending = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            if let Some(pending) = pending {
                return pending;
            }
            let (exchange, product) = shown.get();
            let served = offered.with(|offered| {
                offered.as_ref().is_none_or(|offered| {
                    offered.iter().any(|offer| {
                        offer.exchange == exchange && offer.products.contains(&product)
                    })
                })
            });
            if served {
                Status::Ready
            } else {
                Status::Unserved
            }
        });
        let dated = computed(move || {
            let (exchange, product) = shown.get();
            found.with(|state| {
                state.data.as_ref().is_none_or(|capabilities| {
                    Requirement::snapshot(Operation::FetchOhlcv).availability(
                        capabilities,
                        &exchange,
                        product,
                    ) != Availability::Unsupported
                })
            })
        });

        let sectors = {
            let of = computed(move || {
                settings.with(|settings| {
                    (settings.grouping() == Grouping::Sector)
                        .then(|| settings.exchange().to_owned())
                })
            });
            let ferris = ferris.clone();
            request::follow_some(scope, of, move |exchange: &String| {
                ferris.queries().watch(ferris.sectors_query(exchange))
            })
        };

        // The markets whose price a day ago is asked for: the board's.
        let wanted = signal(Shared::new(Vec::<Wanted>::new()));
        let day_ago = Rc::new(DayAgo::follow(scope, ferris, wanted));
        // The exchange's catalog, by the id its statistics share.
        let listed = computed(move || {
            let exchange = shown.with(|(exchange, _)| exchange.clone());
            listing.with(|directory| {
                let markets = directory
                    .0
                    .exchanges
                    .iter()
                    .filter(|listed| listed.exchange == exchange)
                    .flat_map(|listed| &listed.markets)
                    .filter_map(|market| {
                        let id = market.selection.market_id.clone()?;
                        Some((id, Rc::new(market.selection.clone())))
                    })
                    .collect::<HashMap<String, Rc<MarketSelection>>>();
                Shared::new(markets)
            })
        });

        let board = signal(Shared::new(Board::default()));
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
            let universe = signal(Shared::new(Universe::empty()));
            effect(move || {
                let snaps = inputs.with(|inputs| {
                    inputs
                        .iter()
                        .map(|input| {
                            FeedSnap::new(
                                input.scope.clone(),
                                input.snapshot.clone(),
                                input.error.clone(),
                            )
                        })
                        .collect()
                });
                universe.set(Shared::new(Universe::build(snaps, unix_ms())));
            });
            let sized = computed(move || settings.with(|s| (s.measure(), s.count())));
            let (day_ago, markets) = (day_ago.clone(), markets.clone());
            effect(move || {
                let universe = universe.get();
                let (measure, count) = sized.get();
                let was = if dated.get() {
                    day_ago.prices(unix_ms())
                } else {
                    HashMap::new()
                };
                let mut next = listed
                    .with(|listed| Board::project(&universe.0, measure, count, &listed.0, &was));
                if let Some(sectors) = request::data_of(sectors.get()) {
                    next.group(&sectors);
                }
                // Asked for again only when the markets shown change, not
                // each time their statistics do.
                let asks = next.wanted();
                if wanted.with_untracked(|wanted| *wanted.0 != asks) {
                    wanted.set(Shared::new(asks));
                }
                // One the catalog does not list cannot be linked, nor its
                // candles asked for: it may be newer than the catalog.
                if next.cells.iter().any(|cell| cell.market.is_none()) {
                    untracked(|| shown.with(|(exchange, _)| markets.seek(exchange)));
                }
                board.set(Shared::new(next));
            });
        });

        Self {
            _discovery: discovery,
            _directory: directory,
            offered,
            status,
            dated,
            sectors,
            board,
        }
    }
}

/// Every exchange with statistics of a product the map can show, in
/// `scopes`' order.
fn offers(scopes: &[MarketStatsScope]) -> Vec<Offer> {
    let mut offers: Vec<Offer> = Vec::new();
    for scope in scopes {
        let product = scope.partition.product;
        match offers
            .iter_mut()
            .find(|offer| offer.exchange == scope.exchange)
        {
            Some(offer) if !offer.products.contains(&product) => offer.products.push(product),
            Some(_) => {}
            None => offers.push(Offer {
                exchange: scope.exchange.clone(),
                products: vec![product],
            }),
        }
    }
    offers
}

/// Keeps one statistics watch per scope of the exchange and product
/// `shown`, and `feeds` listing them: the scopes the Market Screener polls
/// (every field, so the requests are the same ones and are shared with it),
/// fewer of them. A scope no longer shown is let go (the shared query
/// keeps its value for a while, so showing it again soon is instant), and
/// a kept scope keeps its watch and its data. `offered` lists every
/// exchange with statistics. Runs under the session, so the watches live
/// as long as it does.
fn follow_scopes(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    shown: Memo<Shown>,
    feeds: Signal<Vec<Feed>>,
    offered: Signal<Option<Rc<Vec<Offer>>>>,
) {
    let watches: Watches = Rc::default();
    // The capabilities and the choice last followed.
    let followed: RefCell<Option<(Rc<Capabilities>, Shown)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = shown.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same choice change nothing.
        let same_document = followed
            .borrow()
            .as_ref()
            .is_some_and(|(followed, _)| Rc::ptr_eq(followed, &capabilities));
        let same_choice = followed
            .borrow()
            .as_ref()
            .is_some_and(|(_, followed)| *followed == wanted);
        if same_document && same_choice {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        let (exchange, product) = wanted;
        untracked(|| {
            let scopes = stats_scopes(&capabilities, &PRODUCTS, &StatsFieldName::ALL);
            if !same_document {
                offered.set(Some(Rc::new(offers(&scopes))));
            }
            let polled = scopes
                .into_iter()
                .filter(|scope| scope.exchange == exchange && scope.partition.product == product);
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them).
            watches.follow(
                polled.map(|scope| (scope.key.clone(), Rc::new(scope))),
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
