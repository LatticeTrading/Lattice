//! The Funding Arb Finder's session ([`Arb`]): the statistics watches of
//! the exchanges its settings take in, and the pairs its view shows (the
//! widget's data, described in the parent module).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    calc::{Cost, Leg, Opportunity, Pair, Quote, asset_of, opportunities},
    settings::FundingArbSettings,
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Capabilities, Ferris, MarketSelection, MarketStatsScope, Product, StatsFieldName,
            StatsSnapshot,
            market_stats::{FieldState, StatsField, StatsMarket},
            stats_scopes,
            universe::FeedSnap,
        },
        markets::{Directory, MarketsLease},
        net::{ApiError, QueryState, Watch},
    },
    widgets::common::{Keyed, Shared},
};

/// Funding is a perpetual's: the only product asked for.
pub(super) const PRODUCTS: [Product; 1] = [Product::Perp];
/// The fields asked for: what a pair is made by, and what its two venues'
/// prices are compared by.
pub(super) const FIELDS: [StatsFieldName; 2] = [StatsFieldName::Funding, StatsFieldName::MarkPrice];
/// The pairs the table shows, at most: the best ones.
pub(super) const MAX_ROWS: usize = 100;

/// Where the widget stands with what it needs before any statistics.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// No exchange serves funding statistics of its perpetuals.
    Unsupported,
    /// Fewer than two of the exchanges that do are taken in: no pair.
    TooFew,
    Ready,
}

/// The exchanges the capabilities list, by whether a pair's leg can be on
/// them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Venues {
    /// Those that serve the funding of all their perpetuals at once, in
    /// the capabilities' order.
    pub offered: Vec<String>,
    /// Those that do not: no leg is ever on them.
    pub unserved: Vec<String>,
}

impl Venues {
    /// How `capabilities`' exchanges stand, given their funding `scopes`.
    pub fn of(capabilities: &Capabilities, scopes: &[MarketStatsScope]) -> Self {
        let mut venues = Self::default();
        for scope in scopes {
            if !venues.offered.contains(&scope.exchange) {
                venues.offered.push(scope.exchange.clone());
            }
        }
        for listed in &capabilities.exchanges {
            let id = listed.exchange.trim().to_ascii_lowercase();
            if !venues.offered.contains(&id) && !venues.unserved.contains(&id) {
                venues.unserved.push(id);
            }
        }
        venues
    }

    /// How many of those offered `excluded` leaves in.
    pub fn enabled(&self, excluded: &[String]) -> usize {
        self.offered
            .iter()
            .filter(|id| !excluded.contains(id))
            .count()
    }
}

/// The funding scopes of `capabilities`: every perpetual scope that serves
/// funding for all its markets at once, asking for [`FIELDS`].
pub(super) fn funding_scopes(capabilities: &Capabilities) -> Vec<MarketStatsScope> {
    stats_scopes(capabilities, &PRODUCTS, &FIELDS)
        .into_iter()
        .filter(|scope| scope.fields.contains(&StatsFieldName::Funding))
        .collect()
}

/// What the view shows of the statistics.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    /// The best pairs, the best net first: [`MAX_ROWS`] at most.
    pub rows: Vec<Opportunity>,
    /// How many more pairs there are than the rows show.
    pub more: usize,
    /// The picked asset's pair, among the rows or not.
    pub selected: Option<Opportunity>,
    /// How many perpetuals have usable funding.
    pub legs: usize,
    /// Some scope has neither statistics nor an error yet.
    pub waiting: bool,
    /// One line per scope whose latest request failed.
    pub messages: Vec<String>,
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
/// so a fetch merely starting does not make the pairs again.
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

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// A Funding Arb Finder's session state: its data leases and what its view
/// shows (its watches live in the effects `new` starts).
pub(crate) struct Arb {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// Held so the catalogs a leg's market is found in stay asked for.
    _directory: MarketsLease,
    /// Every market on offer: where a leg's market is found.
    listing: Memo<Shared<Directory>>,
    /// The exchanges by whether a leg can be on them; `None` until the
    /// capabilities are known.
    pub(super) venues: Signal<Option<Rc<Venues>>>,
    /// Where the widget stands before any statistics.
    pub(super) status: Memo<Status>,
    /// The pairs, updated while the widget is visible.
    pub(super) board: Signal<Shared<Board>>,
}

impl Arb {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<FundingArbSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let markets = markets.clone();
        let directory = markets.lease();
        let listing = directory.directory();
        let feeds = signal(Vec::<Feed>::new());
        let venues = signal(None::<Rc<Venues>>);
        let excluded = computed(move || settings.with(|settings| settings.excluded().to_vec()));
        follow_venues(scope, ferris, found, excluded, feeds, venues);

        let status = computed(move || {
            let pending = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            if let Some(pending) = pending {
                return pending;
            }
            let enabled = venues.with(|venues| {
                venues.as_ref().map(|venues| {
                    let enabled = excluded.with(|excluded| venues.enabled(excluded));
                    (venues.offered.len(), enabled)
                })
            });
            match enabled {
                Some((0, _)) => Status::Unsupported,
                Some((_, enabled)) if enabled < 2 => Status::TooFew,
                _ => Status::Ready,
            }
        });

        let board = signal(Shared::new(Board::default()));
        scope.while_visible(move || {
            let markets = markets.clone();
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
            // What the pairs are made by, besides the statistics.
            let shaped = computed(move || {
                settings.with(|settings| {
                    (
                        settings.cost(),
                        settings.assets().to_vec(),
                        settings.selected().map(str::to_owned),
                    )
                })
            });
            effect(move || {
                let snaps: Vec<FeedSnap> = inputs.with(|inputs| {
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
                let next = shaped.with(|(cost, assets, selected)| {
                    board_of(&snaps, unix_ms(), *cost, assets, selected.as_deref())
                });
                // A leg read out that the catalogs do not list has no market
                // to link: it may be newer than its exchange's.
                untracked(|| {
                    for leg in next
                        .selected
                        .iter()
                        .flat_map(|pair| [&pair.long, &pair.short])
                    {
                        if listing.with(|listing| {
                            listing.0.market(&leg.exchange, &leg.market_id).is_none()
                        }) {
                            markets.seek(&leg.exchange);
                        }
                    }
                });
                // Only what changed: a refresh that brings the same rates
                // sets nothing.
                if board.with_untracked(|board| *board.0 != next) {
                    board.set(Shared::new(next));
                }
            });
        });

        Self {
            _discovery: discovery,
            _directory: directory,
            listing,
            venues,
            status,
            board,
        }
    }

    /// The market `leg` names, as the app's market directory lists it
    /// (tracked): what a leg is shown as, and what linking it would send.
    /// None until its exchange's catalog has arrived.
    pub(super) fn market(&self, leg: &Leg) -> Option<Rc<MarketSelection>> {
        self.listing.with(|directory| {
            directory
                .0
                .market(&leg.exchange, &leg.market_id)
                .map(|market| Rc::new(market.selection.clone()))
        })
    }
}

/// Keeps one statistics watch per funding scope of the exchanges the
/// settings take in, and `feeds` listing them: an exchange left out is not
/// polled, a scope no longer needed is let go (the shared query keeps its
/// value for a while, so taking it in again soon is instant), and a kept
/// scope keeps its watch and its data. `venues` says which exchanges serve
/// funding at all. Runs under the session, so the watches live as long as
/// it does.
fn follow_venues(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    excluded: Memo<Vec<String>>,
    feeds: Signal<Vec<Feed>>,
    venues: Signal<Option<Rc<Venues>>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Vec<String>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let left_out = excluded.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same exchanges change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, excluded)| {
                Rc::ptr_eq(document, &capabilities) && *excluded == left_out
            });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), left_out.clone()));
        untracked(|| {
            let scopes = funding_scopes(&capabilities);
            let listed = Venues::of(&capabilities, &scopes);
            if venues.with_untracked(|held| held.as_deref() != Some(&listed)) {
                venues.set(Some(Rc::new(listed)));
            }
            let polled = scopes
                .into_iter()
                .filter(|scope| !left_out.contains(&scope.exchange));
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

/// A decimal the API sent, as a number; none when it is not one.
fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// `market`'s quote as of `now`, from the feed `snap`: its funding a year
/// while that is available or stale and the API restates it (the Funding
/// Rates' rule for its 1Y column, and the same figure), with its mark price
/// when it has one.
fn quote_of<'a>(snap: &'a FeedSnap, market: &'a StatsMarket, now: f64) -> Option<Quote<'a>> {
    let field = market.fields.funding.as_ref()?;
    let state = snap.effective(market, StatsFieldName::Funding, now);
    if !matches!(state, FieldState::Available | FieldState::Stale) {
        return None;
    }
    let funding = field.value.as_ref()?;
    let annualized = funding.equivalents.as_ref()?.annualized_percent.as_ref()?;
    let apr = number(annualized.as_str())?;
    let mark = market
        .fields
        .mark_price
        .as_ref()
        .and_then(StatsField::usable)
        .and_then(|price| number(price.amount.as_str()))
        .filter(|price| *price > 0.0);
    Some(Quote {
        exchange: &snap.scope.exchange,
        market_id: &market.market_id,
        symbol: &market.symbol,
        base: &market.base,
        annualized,
        apr,
        mark,
        interval_ms: funding.payment_interval_ms,
        stale: state == FieldState::Stale,
    })
}

/// Every active perpetual of `snaps` with usable funding as of `now`, each
/// once (an exchange's last listing of a market wins), of `assets` alone
/// when it names any.
pub(super) fn quotes_of<'a>(snaps: &'a [FeedSnap], now: f64, assets: &[String]) -> Vec<Quote<'a>> {
    let mut quotes: Vec<Quote<'a>> = Vec::new();
    let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
    for snap in snaps {
        let Some(snapshot) = &snap.snapshot else {
            continue;
        };
        for market in &snapshot.markets {
            if !market.active || market.product != Product::Perp {
                continue;
            }
            if !assets.is_empty() && !assets.iter().any(|a| *a == asset_of(&market.base)) {
                continue;
            }
            let Some(quote) = quote_of(snap, market, now) else {
                continue;
            };
            let key = (snap.scope.exchange.as_str(), market.market_id.as_str());
            match seen.get(&key) {
                Some(&at) => quotes[at] = quote,
                None => {
                    seen.insert(key, quotes.len());
                    quotes.push(quote);
                }
            }
        }
    }
    quotes
}

/// What the view shows of `snaps` as of `now`: the pairs of `assets` (or
/// of every asset) net of `cost`, and the pair of the asset `selected`.
pub(super) fn board_of(
    snaps: &[FeedSnap],
    now: f64,
    cost: Cost,
    assets: &[String],
    selected: Option<&str>,
) -> Board {
    let quotes = quotes_of(snaps, now, assets);
    let pairs = opportunities(&quotes, cost);
    let selected = selected.and_then(|asset| pairs.iter().find(|pair| pair.asset == asset));
    let answering = || snaps.iter().filter(|snap| !snap.absent());
    Board {
        rows: pairs.iter().take(MAX_ROWS).map(Pair::keep).collect(),
        more: pairs.len().saturating_sub(MAX_ROWS),
        selected: selected.map(Pair::keep),
        legs: quotes.len(),
        waiting: answering().any(|snap| snap.snapshot.is_none() && snap.error.is_none()),
        messages: answering()
            .filter_map(|snap| {
                let error = snap.error.as_ref()?;
                Some(format!("{}: {}", snap.label, error.message))
            })
            .collect(),
    }
}
