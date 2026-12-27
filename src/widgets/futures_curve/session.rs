//! The Futures Curve's session ([`CurveSession`]): the statistics watches of
//! the exchanges with dated futures, what its view shows of them, and what
//! there is to say of those that did not come (the widget's data, described
//! in the parent module).

use std::{cell::RefCell, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    curve::{Asked, Contract, Curve},
    settings::CurveSettings,
};
use crate::{
    data::{
        Keyed, Markets, SessionScope, Shared,
        ferris::{
            Capabilities, Ferris, MarketStatsScope, Product, StatsFieldName, StatsSnapshot,
            stats_scopes, universe::FeedSnap,
        },
        markets::{Finder, Found},
        net::{QueryState, Watch},
    },
    exchanges,
    widgets::common::{
        request::Standing,
        table::{self, Table, TableSettings},
    },
};

/// The fields asked of the futures.
const FUTURES: [StatsFieldName; 3] = [
    StatsFieldName::MarkPrice,
    StatsFieldName::IndexPrice,
    StatsFieldName::Volume24h,
];
/// Those asked of the perpetuals: the ones the Funding Arb Finder asks for,
/// so the two share their requests.
const PERPETUALS: [StatsFieldName; 3] = [
    StatsFieldName::Funding,
    StatsFieldName::MarkPrice,
    StatsFieldName::Volume24h,
];

pub(super) const LOADING: &str = "Loading futures…";
const UNSERVED: &str = "No exchange reports dated futures.";
const ALL_OUT: &str = "Every exchange with dated futures is left out in the settings.";
const UNREAD: &str = "No statistics of dated futures came.";

/// The scopes of `capabilities` the widget reads: the dated futures' of
/// every exchange that serves their mark and index prices, and those
/// exchanges' perpetuals'.
pub(super) fn scopes_of(capabilities: &Capabilities) -> Vec<MarketStatsScope> {
    let mut scopes = stats_scopes(capabilities, &[Product::Future], &FUTURES);
    scopes.retain(|scope| {
        let serves = |field| scope.fields.contains(&field);
        serves(StatsFieldName::MarkPrice) && serves(StatsFieldName::IndexPrice)
    });
    let perpetuals = stats_scopes(capabilities, &[Product::Perp], &PERPETUALS);
    let beside: Vec<_> = perpetuals
        .into_iter()
        .filter(|perpetual| {
            perpetual.fields.contains(&StatsFieldName::Funding)
                && scopes
                    .iter()
                    .any(|scope| scope.exchange == perpetual.exchange)
        })
        .collect();
    scopes.extend(beside);
    scopes
}

/// The exchanges `scopes` read, each once.
fn venues_of(scopes: &[MarketStatsScope]) -> Vec<String> {
    let mut venues: Vec<String> = Vec::new();
    for scope in scopes {
        if !venues.contains(&scope.exchange) {
            venues.push(scope.exchange.clone());
        }
    }
    venues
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

/// What a feed last answered: the same one while a fetch merely starts.
#[derive(Clone)]
struct Answered(Rc<FeedSnap>);

impl PartialEq for Answered {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.0.snapshot, &other.0.snapshot) {
            (Some(one), Some(other)) => Rc::ptr_eq(one, other),
            (None, None) => true,
            _ => false,
        };
        same && Rc::ptr_eq(&self.0.scope, &other.0.scope) && self.0.error == other.0.error
    }
}

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>;

/// What did not come, a sentence an exchange and kind of market.
fn troubles(snaps: &[Answered]) -> Vec<String> {
    let trouble = |snap: &FeedSnap| {
        let error = snap.error.as_ref().filter(|_| !snap.absent())?;
        let exchange = exchanges::display_name(&snap.scope.exchange);
        let what = match snap.scope.partition.product {
            Product::Perp => "perpetual funding",
            _ => "futures",
        };
        let could = if snap.snapshot.is_some() {
            "refresh"
        } else {
            "load"
        };
        Some(format!(
            "Could not {could} {exchange}'s {what}: {}",
            error.message
        ))
    };
    let mut said: Vec<String> = Vec::new();
    for trouble in snaps.iter().filter_map(|snap| trouble(&snap.0)) {
        // An exchange's linear and inverse ones fail alike.
        if !said.contains(&trouble) {
            said.push(trouble);
        }
    }
    said
}

/// A Futures Curve's session state.
pub(crate) struct CurveSession {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    finder: Finder,
    /// The exchanges with dated futures; `None` until they are known.
    pub(super) venues: Signal<Option<Rc<Vec<String>>>>,
    /// The coin's contracts and lines, made while the widget shows.
    pub(super) curve: Signal<Shared<Curve>>,
    /// The table's rows, in the order the settings name.
    pub(super) table: Signal<Shared<Table<Curve>>>,
    pub(super) standing: Memo<Standing>,
    /// What the plot says while nothing is on it.
    pub(super) status: Memo<SharedString>,
    /// What is wrong, a line each; nothing while all is well.
    pub(super) trouble: Memo<Option<String>>,
    /// Whether the coin's picker is open, and what is typed in it.
    pub(super) picking: Signal<bool>,
    pub(super) typed: Signal<String>,
}

impl CurveSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<CurveSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let feeds = signal(Vec::<Feed>::new());
        let venues = signal(None::<Rc<Vec<String>>>);
        let excluded = computed(move || settings.with(|settings| settings.excluded().to_vec()));
        follow_venues(scope, ferris, found, excluded, feeds, venues);

        let snaps = computed(move || {
            feeds.with(|feeds| {
                let answered = feeds.iter().map(|feed| {
                    feed.state.with(|state| {
                        let (data, error) = (state.data.clone(), state.error.clone());
                        Answered(Rc::new(FeedSnap::new(feed.scope.clone(), data, error)))
                    })
                });
                answered.collect::<Vec<_>>()
            })
        });
        let asked = computed(move || {
            settings.with(|settings| Asked {
                asset: settings.asset().to_owned(),
                margin: settings.margin(),
            })
        });

        let curve = signal(Shared::new(Curve::default()));
        // What it was last made of, so the plot does not speak of a coin
        // whose contracts it has yet to look for.
        let made = signal(None::<Asked>);
        scope.while_visible(move || {
            effect(move || {
                let snaps: Vec<Rc<FeedSnap>> =
                    snaps.with(|snaps| snaps.iter().map(|snap| snap.0.clone()).collect());
                let exchanges = venues.get().unwrap_or_default();
                let next = asked.with(|asked| Curve::of(&snaps, &exchanges, asked, unix_ms()));
                batch(|| {
                    made.set(Some(asked.get()));
                    if curve.with_untracked(|curve| *curve.0 != next) {
                        curve.set(Shared::new(next));
                    }
                });
            });
        });
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let table = table::kept(
            scope,
            move || Some(curve.get().0),
            move |list| {
                let (column, descending) = sorting.get();
                table::order_of(list, column, descending, |_| true)
            },
        );

        let standing = computed(move || {
            let known = venues.with(Option::is_some);
            if !known {
                return found.with(|state| match &state.error {
                    Some(error) if state.data.is_none() => Standing::Failed(error.message.clone()),
                    _ => Standing::Loading,
                });
            }
            let futures = snaps.with(|snaps| {
                let futures = snaps.iter().map(|snap| &snap.0);
                let futures = futures.filter(|snap| {
                    snap.scope.partition.product == Product::Future && !snap.absent()
                });
                let stand = |snap: &Rc<FeedSnap>| (snap.snapshot.is_some(), snap.error.is_some());
                futures.map(stand).collect::<Vec<_>>()
            });
            if curve.with(|curve| !curve.0.contracts.is_empty()) {
                Standing::Ready
            } else if futures.iter().any(|(here, failed)| !here && !failed)
                || made.get() != Some(asked.get())
            {
                Standing::Loading
            } else if futures.iter().any(|(here, _)| *here) || futures.is_empty() {
                Standing::Ready
            } else {
                Standing::Missing
            }
        });
        let status = computed(move || {
            let said = match standing.get() {
                Standing::Loading => LOADING.to_owned(),
                Standing::Failed(error) => format!("Could not load the exchanges: {error}"),
                Standing::Missing => UNREAD.to_owned(),
                _ => {
                    let offered = venues.get().unwrap_or_default();
                    let out = excluded
                        .with(|excluded| offered.iter().all(|venue| excluded.contains(venue)));
                    let none = curve.with(|curve| curve.0.contracts.is_empty());
                    settings.with(|settings| match () {
                        () if offered.is_empty() => UNSERVED.to_owned(),
                        () if out => ALL_OUT.to_owned(),
                        () if none => format!("No dated futures of {}.", settings.asset()),
                        () => format!(
                            "No {} contract with {} days left has a mark and an index price.",
                            settings.asset(),
                            settings.min_days()
                        ),
                    })
                }
            };
            said.into()
        });
        let trouble = computed(move || {
            let said = snaps.with(|snaps| troubles(snaps));
            (!said.is_empty()).then(|| said.join("\n"))
        });

        Self {
            _discovery: discovery,
            finder: markets.finder(),
            venues,
            curve,
            table,
            standing,
            status,
            trouble,
            picking: signal(false),
            typed: signal(String::new()),
        }
    }

    /// The market `contract` is, as the app's directory lists it (tracked).
    pub(super) fn market(&self, contract: &Contract) -> Option<Found> {
        self.finder.listed(&contract.exchange, &contract.market_id)
    }
}

/// Keeps one statistics watch per scope of the exchanges the settings take
/// in, and `feeds` listing them: an exchange left out is not polled, and a
/// kept scope keeps its watch and its data. `venues` says which exchanges
/// have dated futures. Runs under the session, so the watches live as long
/// as it does.
fn follow_venues(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    excluded: Memo<Vec<String>>,
    feeds: Signal<Vec<Feed>>,
    venues: Signal<Option<Rc<Vec<String>>>>,
) {
    let watches = Watches::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Vec<String>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let left_out = excluded.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same exchanges change nothing.
        let next = Some((capabilities.clone(), left_out.clone()));
        let same = match (&*followed.borrow(), &next) {
            (Some((held, out)), Some((document, left_out))) => {
                Rc::ptr_eq(held, document) && out == left_out
            }
            _ => false,
        };
        if same {
            return;
        }
        *followed.borrow_mut() = next;
        untracked(|| {
            let scopes = scopes_of(&capabilities);
            let offered = venues_of(&scopes);
            if venues.with_untracked(|held| held.as_deref() != Some(&offered)) {
                venues.set(Some(Rc::new(offered)));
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
