//! The Outcome Markets' session ([`OutcomesSession`]): the list's watch and
//! the table its view shows, the prices its distances are from, and the
//! outcome charted with its history and its plot (the widget's data,
//! described in the parent module).

use std::{cmp::Ordering, collections::HashMap, ops::Range, rc::Rc};

use nsh_core::prelude::*;

use super::settings::{Column, Group, OutcomeMarketsSettings};
use crate::{
    data::{
        DataServices, Keyed, SessionScope, Shared,
        ferris::{
            Candle, Credit,
            coin::named,
            outcomes::{Market, Outcome, OutcomeHistory, Outcomes, Settles},
            rankings::VENUE,
        },
        markets::{Finder, Found},
        prices::{PriceFeed, PriceKind},
    },
    format,
    widgets::common::{
        figures::{NONE, Sign},
        plot::{self, Mode, Series, SeriesPlot},
        request::{self, Standing, Words, unserved},
        table::{self, By, Column as _, Rows, Table, TableSettings, lacking_last},
    },
};

/// The words a request is warned of in.
pub(super) const WORDS: Words = Words {
    source: "Hyperliquid",
    last: "these are the last",
    kept: "showing them as they last came",
};
pub(super) const LOADING: &str = "Loading outcome markets…";
pub(super) const EMPTY: &str = "No markets match.";
/// What is said with a server from before it had the markets.
pub(super) const UNSERVED: &str = "Outcome markets are not available from Lattice's server.";
/// What the plot says while it has no point.
pub(super) const HISTORY_LOADING: &str = "Loading price history…";
pub(super) const HISTORY_GONE: &str = "No price history: it goes when a market settles.";
const HISTORY_FAILED: &str = "Price history unavailable.";
const HISTORY_EMPTY: &str = "Nobody has traded it yet.";

/// Whether `market` is among those the settings leave: of the `group`, and
/// about the coin `asset` where they name one.
fn takes(market: &Market, group: Group, asset: Option<&str>) -> bool {
    group.takes(market.topic)
        && asset.is_none_or(|asset| {
            let about = market.asset.as_deref();
            about.is_some_and(|about| named(about).coin == asset)
        })
}

/// A price as a level is written: `55,000`, `0.0125`.
pub(super) fn level_text(price: f64) -> String {
    format::quantity(price)
}

/// What a row shows of its market.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// The market with its one outcome.
    Whole,
    /// A question, whose outcomes are the rows after it.
    Question,
    /// That one of the question's outcomes.
    Outcome(usize),
}

/// A row of the table.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub market: Rc<Market>,
    pub part: Part,
    /// What the market's coin is priced at, and how far the level is from
    /// that, as a fraction of it.
    pub price: Option<f64>,
    pub distance: Option<f64>,
}

impl Row {
    /// The outcome its figures are of; a question has several.
    pub fn outcome(&self) -> Option<&Outcome> {
        match self.part {
            Part::Whole => self.market.outcomes.first(),
            Part::Question => None,
            Part::Outcome(at) => self.market.outcomes.get(at),
        }
    }

    /// The outcome a press on it charts: a question's most likely one.
    pub fn charts(&self) -> Option<&Outcome> {
        self.outcome().or_else(|| {
            let likely = |outcome: &&Outcome| outcome.probability.unwrap_or(-1.0);
            // The first of those alike.
            let outcomes = self.market.outcomes.iter().rev();
            outcomes.max_by(|a, b| likely(a).total_cmp(&likely(b)))
        })
    }

    /// What was traded: of a question, of its outcomes together.
    pub fn volume(&self) -> Option<f64> {
        if let Some(outcome) = self.outcome() {
            return outcome.volume_24h;
        }
        let volumes = self.market.outcomes.iter().filter_map(|o| o.volume_24h);
        volumes.fold(None, |sum, volume| Some(sum.unwrap_or(0.0) + volume))
    }

    /// What it is called.
    pub fn name(&self) -> String {
        match self.part {
            Part::Outcome(_) => self.outcome().map(|o| o.name.clone()).unwrap_or_default(),
            _ => market_name(&self.market),
        }
    }
}

/// What `market` is called: what it asks of a coin's price in short, else its
/// title.
fn market_name(market: &Market) -> String {
    match (&market.asset, market.level, market.settles) {
        (Some(asset), Some(level), Settles::Touch) => {
            format!("{asset} touches {}", level_text(level))
        }
        (Some(asset), Some(level), Settles::Above) => {
            format!("{asset} above {}", level_text(level))
        }
        _ => market.title.clone(),
    }
}

/// The markets the settings and the search leave, as rows.
pub(crate) struct List {
    rows: Vec<Row>,
    /// Each market's rows: a question's, then its outcomes'.
    blocks: Vec<Range<usize>>,
    /// How many markets there are of any kind.
    pub all: usize,
    pub credit: Credit,
}

impl Rows for List {
    type Row = Row;

    fn rows(&self) -> &[Row] {
        &self.rows
    }
}

impl List {
    /// The markets of `reply` that `group`, `asset` and the search `typed`
    /// leave, their distances from `prices`, by perpetual. A question is found by
    /// its title and by any of its outcomes, and shows whole.
    pub fn of(
        reply: &Outcomes,
        group: Group,
        asset: Option<&str>,
        typed: &str,
        prices: &HashMap<String, f64>,
    ) -> Self {
        let typed = typed.to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let found = |market: &Market| {
            let mut says = format!("{} {}", market.title, market_name(market));
            for outcome in &market.outcomes {
                says.push(' ');
                says.push_str(&outcome.name);
            }
            let says = says.to_lowercase();
            words.iter().all(|word| says.contains(word))
        };
        let (mut rows, mut blocks) = (Vec::new(), Vec::new());
        for market in &reply.markets {
            if !takes(market, group, asset) || !(words.is_empty() || found(market)) {
                continue;
            }
            let price = market.perp.as_ref().and_then(|perp| prices.get(perp));
            let price = price.copied().filter(|price| *price > 0.0);
            let distance = market.level.zip(price);
            let row = |part| Row {
                market: market.clone(),
                part,
                price,
                distance: distance.map(|(level, price)| level / price - 1.0),
            };
            let from = rows.len();
            match market.outcomes.len() {
                0 | 1 => rows.push(row(Part::Whole)),
                several => {
                    rows.push(row(Part::Question));
                    rows.extend((0..several).map(|at| row(Part::Outcome(at))));
                }
            }
            blocks.push(from..rows.len());
        }
        Self {
            rows,
            blocks,
            all: reply.markets.len(),
            credit: reply.credit.clone(),
        }
    }

    /// How many markets it lists.
    pub fn markets(&self) -> usize {
        self.blocks.len()
    }

    /// Its rows by `column`, as places: the markets in order, each with its
    /// outcomes under it. A question that has no such figure of its own goes
    /// by the outcome of it that comes first; its outcomes are in order too,
    /// but for a column they share or are named by, which leaves them as
    /// they came. What lacks the figure comes last either way.
    pub fn order(&self, column: Column, descending: bool) -> Vec<usize> {
        let directed = |ordering: Ordering| {
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        };
        let mut blocks: Vec<Vec<usize>> = self.blocks.iter().cloned().map(Range::collect).collect();
        match column.by() {
            None => {}
            Some(By::Figure(figure)) => {
                let by = |a: Option<f64>, b: Option<f64>| {
                    lacking_last(a, b, |a, b| directed(a.total_cmp(&b)))
                };
                let of = |place: usize| figure(&self.rows[place]);
                for block in &mut blocks {
                    block[1..].sort_by(|a, b| by(of(*a), of(*b)));
                }
                blocks.sort_by(|a, b| {
                    let key = |block: &[usize]| {
                        of(block[0]).or_else(|| block.get(1).and_then(|first| of(*first)))
                    };
                    by(key(a), key(b))
                });
            }
            Some(By::Text(text)) => {
                let of = |block: &Vec<usize>| text(&self.rows[block[0]]);
                blocks.sort_by(|a, b| {
                    lacking_last(of(a), of(b), |a, b| directed(format::compare_text(&a, &b)))
                });
            }
        }
        blocks.concat()
    }
}

/// The outcome the chart is of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Charted {
    pub id: String,
    /// What it is called, with its question.
    pub name: String,
    /// The two levels its price is between, for one that implies a price.
    bounds: Option<(f64, f64)>,
}

impl Charted {
    pub fn of(market: &Market, outcome: &Outcome) -> Self {
        let name = market_name(market);
        Self {
            id: outcome.id.clone(),
            name: if market.outcomes.len() > 1 {
                format!("{name}: {}", outcome.name)
            } else {
                name
            },
            bounds: market.bounds.filter(|_| market.settles == Settles::Range),
        }
    }

    /// Whether its price implies the coin's.
    pub fn implies(&self) -> bool {
        self.bounds.is_some()
    }

    /// What a price of `history` is plotted as: in percent of the dollar, or
    /// as the coin's price it implies.
    pub fn bars(&self, history: &OutcomeHistory) -> Vec<Candle> {
        let value = |price: f64| match self.bounds {
            Some((low, high)) => low + price * (high - low),
            None => price * 100.0,
        };
        plot::bars_of(
            history
                .points
                .iter()
                .map(|(at, price)| (*at, value(*price))),
        )
    }

    /// What the chart says of `bars`.
    pub fn readout(&self, bars: &[Candle]) -> Readout {
        let last = bars.last().map(|bar| bar.close);
        let moved = match bars {
            [first, .., last] => Some((first.close, last.close)),
            _ => None,
        };
        // As a fraction: of the whole, or of the price it began at.
        let moved = match self.bounds {
            Some(_) => plot::moved(bars),
            None => moved.map(|(first, last)| (last - first) / 100.0),
        };
        let value: fn(f64) -> String = match self.bounds {
            Some(_) => level_text,
            None => |percent| chance(percent / 100.0),
        };
        let change = match self.bounds {
            Some(_) => format::signed_percent,
            None => format::signed_points,
        };
        Readout {
            value: last.map_or_else(|| NONE.to_owned(), value),
            change: moved.map_or_else(|| NONE.to_owned(), change),
            sign: moved.map_or(Sign::Flat, Sign::of_percent),
        }
    }
}

/// A chance to a tenth of a percent, never rounded to none or to certainty:
/// `89.1%`, `<0.1%`, `>99.9%`.
pub(super) fn chance(fraction: f64) -> String {
    let percent = fraction * 100.0;
    if percent > 0.0 && percent < 0.05 {
        "<0.1%".to_owned()
    } else if (99.95..100.0).contains(&percent) {
        ">99.9%".to_owned()
    } else {
        format!("{percent:.1}%")
    }
}

/// What the chart says of the series plotted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Readout {
    pub value: String,
    /// How far it moved since the first hour plotted.
    pub change: String,
    pub sign: Sign,
}

/// An Outcome Markets' session state.
pub(crate) struct OutcomesSession {
    /// What is typed in the search, kept while the widget is in the
    /// workspace.
    pub(super) search: Signal<String>,
    pub(super) table: Signal<Shared<Table<List>>>,
    pub(super) standing: Memo<Standing>,
    /// The outcome pressed last, by its id.
    pub(super) picked: Signal<Option<String>>,
    pub(super) charted: Memo<Option<Charted>>,
    /// Whether the pane has room for the chart, which the view measures.
    pub(super) room: Signal<bool>,
    pub(super) history_standing: Memo<Standing>,
    pub(super) plotted: SeriesPlot<Readout>,
    finder: Finder,
}

impl OutcomesSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<OutcomeMarketsSettings>,
    ) -> Self {
        let ferris = services.ferris.clone();
        // One request, whatever the settings: they pick from its reply.
        let feed = scope.run(|| ferris.watch_outcomes().release_on_cleanup());
        let standing = computed(move || {
            Standing::read_or_missing(
                Some(feed),
                |outcomes: &Outcomes| outcomes.credit.stale,
                |error| unserved(error).then_some(Standing::Missing),
            )
        });
        let reply = computed(move || request::data_of(Some(feed)).map(Shared));

        let prices = signal(HashMap::<String, f64>::new());
        follow_prices(scope, services, reply, prices);

        let search = signal(String::new());
        let picks = computed(move || {
            settings.with(|settings| (settings.group(), settings.asset().map(str::to_owned)))
        });
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let table = table::kept(
            scope,
            move || {
                let reply = reply.get()?.0;
                let (group, asset) = picks.get();
                let list = search.with(|typed| {
                    prices.with(|prices| List::of(&reply, group, asset.as_deref(), typed, prices))
                });
                Some(Rc::new(list))
            },
            move |list| {
                let (column, descending) = sorting.get();
                list.order(column, descending)
            },
        );

        // The one pressed, while the settings leave its market; until one is,
        // or when it went, the first of the table.
        let picked = signal(None::<String>);
        effect(move || {
            let held = reply.with(|reply| {
                let reply = &reply.as_ref()?.0;
                let (market, _) = picked.with(|id| reply.outcome(id.as_ref()?))?;
                Some(picks.with(|(group, asset)| takes(market, *group, asset.as_deref())))
            });
            if held == Some(true) {
                return;
            }
            let first = table.with(|table| {
                let row = table.0.row(0)?.row;
                Some(row.charts()?.id.clone())
            });
            if first.is_some() && picked.with_untracked(|picked| *picked != first) {
                picked.set(first);
            }
        });
        let charted = computed(move || {
            let reply = reply.get()?.0;
            let (market, outcome) = picked.with(|id| reply.outcome(id.as_ref()?))?;
            Some(Charted::of(market, outcome))
        });

        let room = signal(true);
        let asked = computed(move || {
            let shown = settings.with(OutcomeMarketsSettings::history) && room.get();
            if !shown || !scope.is_visible() {
                return None;
            }
            charted.with(|charted| charted.as_ref().map(|charted| charted.id.clone()))
        });
        let history = request::follow_some(scope, asked, move |id: &String| {
            ferris.watch_outcome_history(id)
        });
        let history_standing = computed(move || {
            Standing::read_or_missing(
                history.get(),
                |history: &OutcomeHistory| history.credit.stale,
                |error| unserved(error).then_some(Standing::Missing),
            )
        });
        let points = computed(move || request::data_of(history.get()).map(Shared));
        let nothing = Readout {
            value: NONE.to_owned(),
            change: NONE.to_owned(),
            sign: Sign::Flat,
        };
        let plotted = SeriesPlot::new(scope, Mode::Line, nothing, HISTORY_LOADING, move || {
            let charted = charted.get()?;
            let bars = points.with(|points| {
                let points = points.as_ref();
                points.map_or_else(Vec::new, |points| charted.bars(&points.0))
            });
            let status = history_standing.with(|standing| match standing {
                Standing::Missing => HISTORY_GONE,
                standing => standing.said(
                    !bars.is_empty(),
                    [HISTORY_LOADING, HISTORY_FAILED, HISTORY_EMPTY],
                ),
            });
            Some(Series {
                readout: charted.readout(&bars),
                key: charted.id,
                mode: Mode::Line,
                baseline: None,
                room: None,
                status,
                bars: Rc::new(bars),
            })
        });

        Self {
            search,
            table,
            standing,
            picked,
            charted,
            room,
            history_standing,
            plotted,
            finder: services.markets.finder(),
        }
    }

    /// The market a press on `row` sends: its coin's perpetual on
    /// Hyperliquid, when there is one (tracked).
    pub(super) fn market(&self, row: &Row) -> Option<Found> {
        self.finder.held(VENUE, row.market.perp.as_deref()?)
    }
}

/// Follows the mark price of each perpetual a level of `reply` is of into
/// `prices`, while the widget shows.
fn follow_prices(
    scope: SessionScope,
    services: &DataServices,
    reply: Memo<Option<Shared<Outcomes>>>,
    prices: Signal<HashMap<String, f64>>,
) {
    let perps = computed(move || {
        reply.with(|reply| {
            let markets = reply.iter().flat_map(|reply| &reply.0.markets);
            let mut perps: Vec<String> = markets
                .filter(|market| market.level.is_some())
                .filter_map(|market| market.perp.clone())
                .collect();
            perps.sort_unstable();
            perps.dedup();
            perps
        })
    });
    let source = services.prices.clone();
    scope.while_visible(move || {
        let source = source.clone();
        // What was heard before the widget was hidden is no price now.
        prices.set(HashMap::new());
        let feeds = Keyed::<String, Option<PriceFeed>>::default();
        effect(move || {
            let perps = perps.get();
            untracked(|| {
                feeds.follow(
                    perps.into_iter().map(|perp| (perp.clone(), perp)),
                    |_, _| true,
                    |perp| {
                        let named = perp.clone();
                        source.follow(VENUE, perp, PriceKind::Mark, move |price| {
                            prices.update(|prices| match price {
                                Some(price) => {
                                    prices.insert(named.clone(), price);
                                }
                                None => {
                                    prices.remove(&named);
                                }
                            });
                        })
                    },
                );
            });
        });
    });
}
