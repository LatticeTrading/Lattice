//! The Correlation Finder's session ([`CorrelationFinderSession`]): its
//! watch, how it stands and the table its view shows (the widget's data,
//! described in the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{Column, CorrelationFinderSettings};
use crate::{
    data::{
        Keyed, Markets, SessionScope, Shared,
        ferris::{
            Ferris, MarketSelection,
            correlations::{ASK_AGAIN, Correlated, Correlations},
        },
        markets::{Finder, MarketId},
        net::{ApiError, Watch},
    },
    exchanges, format,
    widgets::common::{
        correlation::figure,
        request::{self, Standing, State, Words},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// What the table says until a reply came, and of one with no other market.
pub(super) const LOADING: &str = "Loading correlations…";
pub(super) const EMPTY: &str = "No other market of this exchange to compare.";
/// What is said of a server that has no such figures.
pub(super) const UNAVAILABLE: &str = "Correlations are not available from Lattice's server.";
/// The words its request is warned of in.
const WORDS: Words = Words {
    kept: "showing them as they last came",
    ..Words::about("Lattice's server")
};

/// The table's rows: the markets, the most alike first.
impl Rows for Correlations {
    type Row = Correlated;

    fn rows(&self) -> &[Correlated] {
        &self.rows
    }
}

/// What `row`'s cell of `column` reads.
pub(super) fn cell_of(row: &Correlated, column: Column) -> (String, Tone) {
    let read = |value: Option<f64>, write: fn(f64) -> String| {
        value.map_or_else(none, |value| (write(value), Tone::Plain))
    };
    match column {
        Column::Market => (row.symbol.clone(), Tone::Plain),
        Column::Correlation => read(row.correlation, figure),
        Column::Beta => read(row.beta, figure),
        Column::Days => row
            .samples
            .map_or_else(none, |days| (format::grouped(days, 0), Tone::Muted)),
    }
}

/// What is asked for: a market of an exchange by its catalog id, and how
/// many days.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    exchange: String,
    market_id: String,
    days: u16,
}

/// What there is to ask of the market the settings name.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Ask(Asked),
    /// Its exchange's catalog, which has its id, is on its way.
    Awaited,
    /// The catalog did not come; it is asked for again.
    Failed,
    /// The catalog has no such market.
    Unlisted,
}

/// `Bybit BTC/USDT`.
fn name(market: &MarketSelection) -> String {
    let exchange = exchanges::display_name(&market.exchange);
    format!("{exchange} {}", market.symbol)
}

/// What a reply of `error` says that asking again will not change, of
/// `market`; `None` for a failure like any other.
pub(super) fn refused(error: &ApiError, market: &MarketSelection) -> Option<String> {
    let exchange = exchanges::display_name(&market.exchange);
    Some(match error.status? {
        501 => format!("{exchange} publishes no daily candles to compare its markets by."),
        // A server without the route, or with the part behind it off.
        404 => UNAVAILABLE.to_owned(),
        503 if error.code == "RECORDER_OFF" => UNAVAILABLE.to_owned(),
        400 | 422 => format!("Lattice's server has no daily candles of {}.", name(market)),
        _ => return None,
    })
}

/// A Correlation Finder's session state.
pub(crate) struct CorrelationFinderSession {
    /// Finds the market a row names.
    pub(super) finder: Finder,
    pub(super) standing: Memo<Standing>,
    /// What is wrong, in a sentence; nothing while all is well.
    pub(super) trouble: Memo<Option<String>>,
    /// The markets, in the order the settings name, made again while the
    /// widget shows.
    pub(super) table: Signal<Shared<Table<Correlations>>>,
}

impl CorrelationFinderSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<CorrelationFinderSettings>,
    ) -> Self {
        let finder = markets.finder();
        let market = computed(move || settings.with(CorrelationFinderSettings::market));
        let days = computed(move || settings.with(|settings| settings.days().count()));
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));

        let wanted = {
            let finder = finder.clone();
            computed(move || {
                market.with(|market| match finder.market_id(market) {
                    MarketId::Known(market_id) => Wanted::Ask(Asked {
                        exchange: market.exchange.clone(),
                        market_id,
                        days: days.get(),
                    }),
                    MarketId::Awaited => Wanted::Awaited,
                    MarketId::Failed => Wanted::Failed,
                    MarketId::Unlisted => Wanted::Unlisted,
                })
            })
        };

        // The one request that is wanted, watched while it is.
        let held: Rc<Keyed<Asked, Watch<Correlations>>> = Rc::default();
        let feed: Signal<State<Correlations>> = signal(None);
        {
            let held = held.clone();
            effect(move || {
                let asked = match wanted.get() {
                    Wanted::Ask(asked) => Some(asked),
                    Wanted::Awaited | Wanted::Failed | Wanted::Unlisted => None,
                };
                untracked(|| {
                    held.follow(
                        asked.map(|asked| (asked.clone(), asked)),
                        |_, _| true,
                        |asked| {
                            let query = ferris.correlations_query(
                                &asked.exchange,
                                &asked.market_id,
                                asked.days,
                            );
                            scope.run(|| ferris.queries().watch(query))
                        },
                    );
                    feed.set(held.with(|held| held.first().map(|(_, watch)| watch.state())));
                });
            });
        }
        // While Ferris is still loading closes it is asked again for the
        // rest, a while after each reply or failure.
        scope.while_visible(move || {
            let held = held.clone();
            effect(move || {
                let more = feed.get().is_some_and(|state| {
                    state.with(|state| {
                        let data = state.data.as_deref();
                        !state.fetching && data.is_some_and(|data| data.loading().is_some())
                    })
                });
                if more {
                    let held = held.clone();
                    spawn(async move {
                        timer(ASK_AGAIN).await;
                        held.with(|held| {
                            if let Some((_, watch)) = held.first() {
                                watch.refresh();
                            }
                        });
                    });
                }
            });
        });

        let standing = computed(move || match wanted.get() {
            Wanted::Ask(_) => Standing::read(feed.get(), |_| false),
            Wanted::Awaited => Standing::Loading,
            Wanted::Failed | Wanted::Unlisted => Standing::Missing,
        });
        let trouble = computed(move || {
            let exchange =
                || market.with(|market| exchanges::display_name(&market.exchange).to_owned());
            match wanted.get() {
                Wanted::Awaited => None,
                Wanted::Failed => Some(format!("Could not load {}'s markets.", exchange())),
                Wanted::Unlisted => Some(format!(
                    "{} is not among the markets Lattice's server lists.",
                    market.with(name)
                )),
                Wanted::Ask(_) => {
                    let refusal = feed.get().and_then(|state| {
                        state.with(|state| {
                            let error = state.error.as_ref()?;
                            market.with(|market| refused(error, market))
                        })
                    });
                    refusal.or_else(|| {
                        standing.with(|standing| standing.warning(&WORDS, "correlations"))
                    })
                }
            }
        });

        let shown = computed(move || request::data_of(feed.get()).map(Shared));
        let table = table::kept(
            scope,
            move || shown.get().map(|shown| shown.0),
            move |list| {
                let (column, descending) = sorting.get();
                table::order_of(list, column, descending, |_| true)
            },
        );

        Self {
            finder,
            standing,
            trouble,
            table,
        }
    }
}
