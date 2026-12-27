//! The Funding Heatmap's session ([`Heat`]): the statistics watches of the
//! exchanges its settings ask for, the settled rates they ask for, and the
//! board its view shows (the widget's data, described in the parent module).

use std::{cell::RefCell, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    board::{Board, Listing, Past, board_of},
    settings::{Columns, HeatSettings},
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Capabilities, Ferris, MarketStatsScope, StatsSnapshot,
            funding_history::{Bucket, FundingGrid},
            universe::{FeedSnap, Universe},
        },
        markets::{Finder, Found},
        net::{ApiError, QueryState, Watch},
    },
    widgets::{
        common::{
            Keyed, Shared,
            funding_paid::{follow_summaries, summaries_now},
            request::State,
        },
        funding_arb::session::funding_scopes,
    },
};

/// Where the widget stands with what it needs before any statistics.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// The exchange chosen has no funding statistics, or none has.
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
/// so a fetch merely starting does not make the board again.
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

/// What a grid is asked by.
type Asked = (String, Bucket, usize);

/// A Funding Heatmap's session state: what its view shows (its watches live
/// in the effects `new` starts).
pub(crate) struct Heat {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// Finds the market a cell names.
    finder: Finder,
    /// The exchanges with funding statistics, in the capabilities' order.
    pub(super) offered: Signal<Rc<Vec<String>>>,
    /// Where the widget stands before any statistics.
    pub(super) status: Memo<Status>,
    /// The map, updated while the widget is visible.
    pub(super) board: Signal<Shared<Board>>,
}

impl Heat {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<HeatSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let feeds = signal(Vec::<Feed>::new());
        let offered = signal(Rc::new(Vec::<String>::new()));
        // The one exchange polled, or none for all of them.
        let only = computed(move || {
            settings.with(|settings| {
                (settings.columns() == Columns::Time).then(|| settings.exchange().to_owned())
            })
        });
        follow_exchanges(scope, ferris.clone(), found, only, feeds, offered);

        let asked = computed(move || {
            let (bucket, count) = settings.with(|settings| settings.span().buckets());
            only.get().map(|exchange| (exchange, bucket, count))
        });
        let grid = follow_grid(scope, ferris.clone(), asked);
        let means = computed(move || {
            only.with(Option::is_none) && settings.with(|s| s.period().days().is_some())
        });
        let paying = computed(move || offered.with(|offered| (**offered).clone()));
        let summaries = follow_summaries(scope, ferris, means, paying);

        let status = computed(move || {
            let pending = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            pending.unwrap_or_else(|| {
                let served = offered.with(|offered| {
                    only.with(|only| match only {
                        Some(exchange) => offered.contains(exchange),
                        None => !offered.is_empty(),
                    })
                });
                if served {
                    Status::Ready
                } else {
                    Status::Unserved
                }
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
            effect(move || {
                let past = Past {
                    grid: grid.get().map(|state| state.get()),
                    summaries: summaries_now(summaries),
                };
                let next =
                    universe.with(|universe| settings.with(|s| board_of(&universe.0, &past, s)));
                // Only what changed: a refresh that brings the same rates
                // sets nothing.
                if board.with_untracked(|board| *board.0 != next) {
                    board.set(Shared::new(next));
                }
            });
        });

        Self {
            _discovery: discovery,
            finder: markets.finder(),
            offered,
            status,
            board,
        }
    }

    /// The market `listing` names, once its exchange's catalog has arrived
    /// (tracked).
    pub(super) fn market(&self, listing: &Listing) -> Option<Found> {
        self.finder.listed(&listing.exchange, &listing.market_id)
    }
}

/// Watches the grid `asked` names, while it names one: another is watched
/// before the last is let go. Runs under the session, so the watch lives as
/// long as it does.
fn follow_grid(
    session: SessionScope,
    ferris: Ferris,
    asked: Memo<Option<Asked>>,
) -> Signal<State<FundingGrid>> {
    let held = Keyed::<Asked, Watch<FundingGrid>>::default();
    let grid = signal(None);
    effect(move || {
        let asked = asked.get();
        untracked(|| {
            held.follow(
                asked.map(|asked| (asked.clone(), asked)),
                |_, _| true,
                |(exchange, bucket, count)| {
                    let query = ferris.funding_grid_query(exchange, *bucket, *count);
                    session.run(|| ferris.queries().watch(query))
                },
            );
            grid.set(held.with(|held| held.first().map(|(_, watch)| watch.state())));
        });
    });
    grid
}

/// Keeps one statistics watch per funding scope of the exchange `only`, or
/// of every exchange, and `feeds` listing them: a scope no longer needed is
/// let go (the shared query keeps its value for a while, so showing it again
/// soon is instant), and a kept scope keeps its watch and its data.
/// `offered` lists the exchanges that serve funding at all. Runs under the
/// session, so the watches live as long as it does.
fn follow_exchanges(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    only: Memo<Option<String>>,
    feeds: Signal<Vec<Feed>>,
    offered: Signal<Rc<Vec<String>>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Option<String>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let only = only.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same choice change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, kept)| Rc::ptr_eq(document, &capabilities) && *kept == only);
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), only.clone()));
        untracked(|| {
            let scopes = funding_scopes(&capabilities);
            let mut serving: Vec<String> =
                scopes.iter().map(|scope| scope.exchange.clone()).collect();
            // An exchange's scopes come one after the other.
            serving.dedup();
            if offered.with_untracked(|offered| **offered != serving) {
                offered.set(Rc::new(serving));
            }
            let polled = scopes
                .into_iter()
                .filter(|scope| only.as_ref().is_none_or(|only| scope.exchange == *only));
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
