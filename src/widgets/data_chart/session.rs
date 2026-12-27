//! The Data Chart's session ([`DataChartSession`]): what each of its lines is
//! now, a watch on the past of each series and a lease on the market's daily
//! candles, the chart made of them, its plot, and the picker's search (the
//! widget's data, described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    chart::{Chart, Input, Look, Trouble, averaged},
    picker::{self, LineChoice},
    settings::{ChartLine, DataChartSettings},
};
use crate::{
    data::{
        Keyed, Markets, SessionScope,
        ferris::{
            CandleFeed, Ferris, MarketSelection, Timeframe, added_after,
            series::{
                self, SeriesCatalog, SeriesFilter, SeriesHistory, SeriesPoint, SeriesStep,
                SeriesUnit,
            },
        },
        markets::MarketId,
        net::{QueryState, Watch},
    },
    exchanges,
    widgets::common::{
        Shared,
        plot::{Mode, Plot, Prices, Range, Refit},
        request::{self, Standing, Words},
        search_picker::Search,
        units,
    },
};

/// The slots a plot with nothing to draw yet looks at.
const BLANK: f64 = 100.0;
/// The most series asked for at once, and found by a search.
const LISTED: u32 = 1_000;
const FOUND: u32 = 100;
/// The parts of a value the strip names before it counts the rest.
const PARTS_NAMED: usize = 3;
const DAY_MS: f64 = 86_400_000.0;

pub(super) const LOADING: &str = "Loading…";
pub(super) const UNSERVED: &str = "Published series are not available from Lattice's server yet.";
const UNAVAILABLE: &str = "The data is unavailable.";
/// Who is said to know nothing of a series.
const SERVER: &str = "Lattice's server";

/// `Bybit BTC/USDT`.
pub(super) fn short_name(market: &MarketSelection) -> String {
    let exchange = exchanges::display_name(&market.exchange);
    format!("{exchange} {}", market.symbol)
}

/// `BTC price`.
pub(super) fn price_name(market: &MarketSelection) -> String {
    format!("{} price", market.base)
}

/// What a series is called until Ferris says: its id's words, of `coin` where
/// it follows the market's (`protocol.aave-v3.tvl` reads `Aave v3 tvl`).
pub(super) fn spelled(id: &str, coin: &str) -> String {
    let words = id.replace('*', coin);
    let subject = ["asset.", "protocol.", "exchange."];
    let words = subject
        .iter()
        .find_map(|group| words.strip_prefix(group))
        .unwrap_or(&words)
        .replace(['.', '-'], " ");
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What Ferris says of the coin the market is of, for the lines that follow
/// it.
#[derive(Clone, PartialEq)]
enum Coin {
    Awaited,
    /// Its name, and the series there are of it.
    Known(String, Shared<SeriesCatalog>),
    /// Ferris has no coin for the market.
    Unknown,
    Unserved,
    Failed(String),
}

/// What a line is now.
#[derive(Clone, PartialEq)]
enum What {
    Price,
    Series(String),
    Missing(Trouble),
}

/// A line of the settings and what it is now.
#[derive(Clone, PartialEq)]
struct Target {
    line: ChartLine,
    what: What,
    /// What it is called until its own reply says.
    name: String,
}

/// `lines` as they are for `market`, whose coin is `coin`.
fn targets(lines: &[ChartLine], market: &MarketSelection, coin: &Coin) -> Vec<Target> {
    let one = |line: &ChartLine| {
        if line.is_price() {
            return (What::Price, price_name(market));
        }
        if !line.follows() {
            return (What::Series(line.id.clone()), spelled(&line.id, ""));
        }
        let name = spelled(&line.id, &market.base);
        let missing = |trouble| What::Missing(trouble);
        let unknown = || Trouble::None(format!("Not known for {}", market.base));
        match coin {
            Coin::Awaited => (missing(Trouble::Loading), name),
            Coin::Known(asset, catalog) => {
                let rows = &catalog.0.series;
                let row = rows
                    .iter()
                    .find(|info| info.pattern.as_deref() == Some(&*line.id));
                match row {
                    Some(info) => (
                        What::Series(series::of_asset(&line.id, asset)),
                        info.name.clone(),
                    ),
                    None => (missing(unknown()), name),
                }
            }
            Coin::Unknown => (missing(unknown()), name),
            Coin::Unserved => (missing(Trouble::None("Not available".to_owned())), name),
            Coin::Failed(_) => (missing(Trouble::Failed), name),
        }
    };
    let made = lines.iter().map(|line| {
        let (what, name) = one(line);
        Target {
            line: line.clone(),
            what,
            name,
        }
    });
    made.collect()
}

/// A series' past as it is watched.
type Past = ReadSignal<QueryState<SeriesHistory>>;

/// `target`, whose series' past stands as `past`, as the chart takes it.
fn input_of(target: &Target, past: Option<Past>) -> Input {
    let missing = |trouble: Trouble| Input::missing(&target.line.id, target.name.clone(), trouble);
    let input = match &target.what {
        // The price's points are its candles', which the chart adds.
        What::Price => missing(Trouble::Loading),
        What::Missing(trouble) => missing(trouble.clone()),
        What::Series(_) => {
            let Some(past) = past else {
                return missing(Trouble::Loading);
            };
            past.with(|past| match (&past.data, &past.error) {
                (Some(history), _) => Input {
                    name: history.name.clone(),
                    unit: history.unit,
                    step: history.step,
                    coin: history.asset.clone(),
                    baseline: history.baseline,
                    points: Rc::new(averaged(&history.points, target.line.smooth())),
                    trouble: None,
                    ..missing(Trouble::Loading)
                },
                (None, None) => missing(Trouble::Loading),
                (None, Some(error)) if error.code == series::NOT_FOUND => {
                    missing(Trouble::None(format!("Not known to {SERVER}")))
                }
                (None, Some(error)) if series::is_unserved(error) => {
                    missing(Trouble::None("Not available".to_owned()))
                }
                (None, Some(_)) => missing(Trouble::Failed),
            })
        }
    };
    Input {
        axis: target.line.axis,
        smooth: target.line.smooth(),
        ..input
    }
}

/// The closes of `feed` as `target`, the price of `market`.
fn price_of(target: &Target, market: &MarketSelection, feed: Option<&CandleFeed>) -> Input {
    let points: Vec<SeriesPoint> = feed
        // The bar forming alone is no history.
        .filter(|feed| !feed.history_failed())
        .map(|feed| {
            feed.with_candles(|candles| {
                let closed = candles
                    .iter()
                    .filter(|bar| bar.close.is_finite() && bar.close > 0.0);
                closed
                    .map(|bar| SeriesPoint {
                        time_ms: bar.time * 1_000.0,
                        value: bar.close,
                    })
                    .collect()
            })
        })
        .unwrap_or_default();
    let trouble = match feed {
        _ if !points.is_empty() => None,
        Some(feed) if feed.history_failed() || feed.history_denied() || feed.failed() => {
            Some(Trouble::Failed)
        }
        Some(feed) if !feed.loading() => Some(Trouble::None("No daily candles".to_owned())),
        _ => Some(Trouble::Loading),
    };
    Input {
        id: target.line.id.clone(),
        name: target.name.clone(),
        unit: SeriesUnit::Price,
        step: SeriesStep::Day,
        coin: Some(market.base.to_lowercase()),
        baseline: None,
        axis: target.line.axis,
        smooth: target.line.smooth(),
        points: Rc::new(averaged(&points, target.line.smooth())),
        trouble,
    }
}

/// What the strip under the plot says of the first series charted.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Makeup {
    /// On one line: what its latest value is made of, and what else is known.
    pub line: String,
    /// All of it, a line each.
    pub detail: String,
}

/// Whose figures are charted: a cell of the strip each.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SourceCell {
    pub name: String,
    /// What it asks to be credited with.
    pub credit: String,
    /// What its cell says: the credit, or among several its name where that is
    /// all the credit says.
    pub shown: String,
    pub page: Option<String>,
}

/// A part's value of `whole`, both in `unit`: a share of an amount, else as it
/// is.
fn part_text(unit: SeriesUnit, value: f64, whole: Option<f64>) -> String {
    let amount = matches!(
        unit,
        SeriesUnit::Usd | SeriesUnit::Coins | SeriesUnit::Count | SeriesUnit::Hashrate
    );
    match whole {
        Some(whole) if amount && whole > 0.0 && (0.0..=whole).contains(&value) => {
            format!("{:.1}%", value / whole * 100.0)
        }
        _ => units::written(unit)(value),
    }
}

/// What `history` is made of, named when it is one of `several` lines.
pub(super) fn makeup(history: &SeriesHistory, several: bool) -> Makeup {
    let whole = history.points.last().map(|point| point.value);
    let write = units::written(history.unit);
    let mut said: Vec<String> = history
        .parts
        .iter()
        .take(PARTS_NAMED)
        .map(|part| {
            format!(
                "{} {}",
                part.name,
                part_text(history.unit, part.value, whole)
            )
        })
        .collect();
    if history.parts.len() > PARTS_NAMED {
        said.push(format!("+{} more", history.parts.len() - PARTS_NAMED));
    }
    let facts = history.facts.iter();
    let facts: Vec<String> = facts
        .map(|(label, value)| format!("{label}: {value}"))
        .collect();
    said.extend(facts.iter().cloned());
    if said.is_empty() {
        said.push(match &history.note {
            Some(note) => note.clone(),
            None => "No breakdown published".to_owned(),
        });
    }
    let line = said.join(" · ");

    let mut detail = vec![history.name.clone()];
    let parts = history.parts.iter();
    detail.extend(parts.map(|part| format!("{} {}", part.name, write(part.value))));
    detail.extend(facts);
    detail.extend(history.note.clone());
    if history.partial {
        detail.push("The last value may still change.".to_owned());
    }
    Makeup {
        line: if several {
            format!("{}: {line}", history.name)
        } else {
            line
        },
        detail: detail.join("\n"),
    }
}

/// The chart as its plot shows it.
pub(super) struct Shown {
    pub chart: Rc<Chart>,
    /// The scales of the lines on the left.
    pub left: Vec<Prices>,
}

/// What the plot was last fitted to: the line that leads, and the range.
type Fitted = (String, Range, SeriesStep);

/// The chart as it was last made, and what the plot is fitted to.
type Kept = (Rc<Chart>, Fitted);

/// A Data Chart's session state (its watches and its lease live in the
/// effects `new` starts).
pub(crate) struct DataChartSession {
    pub(super) plot: Rc<Plot>,
    /// Set with the plot's scene while the widget shows.
    pub(super) shown: Signal<Shared<Shown>>,
    /// What the plot says in its middle while it draws nothing.
    pub(super) status: Signal<String>,
    /// What is wrong; nothing while all is well.
    pub(super) trouble: Memo<Option<String>>,
    /// What the first series is made of; none without one.
    pub(super) makeup: Memo<Option<Makeup>>,
    /// Whose figures are charted.
    pub(super) sources: Memo<Vec<SourceCell>>,
    /// The lines charted, by what the settings call each and by the series it
    /// is.
    pub(super) charted: Memo<Vec<String>>,
    pub(super) search: Search<LineChoice>,
    /// Why the picker has no series to offer.
    pub(super) search_trouble: Signal<Option<&'static str>>,
}

impl DataChartSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<DataChartSettings>,
    ) -> Self {
        let finder = markets.finder();
        let market = computed(move || settings.with(DataChartSettings::market));
        let lines = computed(move || settings.with(DataChartSettings::lines));

        // The coin the market is of, asked while a line follows it.
        let market_id = {
            let finder = finder.clone();
            computed(move || {
                lines
                    .with(|lines| lines.iter().any(ChartLine::follows))
                    .then(|| market.with(|market| finder.market_id(market)))
            })
        };
        let asked = computed(move || match market_id.get() {
            Some(MarketId::Known(id)) => Some(id),
            _ => None,
        });
        let of_coin = {
            let ferris = ferris.clone();
            request::follow_some(scope, asked, move |id: &String| {
                ferris.queries().watch(coin_query(&ferris, id))
            })
        };
        let coin = computed(move || match market_id.get() {
            None | Some(MarketId::Awaited) => Coin::Awaited,
            Some(MarketId::Unlisted) => Coin::Unknown,
            Some(MarketId::Failed) => Coin::Failed("its exchange's markets did not load".into()),
            Some(MarketId::Known(_)) => of_coin.get().map_or(Coin::Awaited, |state| {
                state.with(|state| match (&state.data, &state.error) {
                    (Some(catalog), _) => match &catalog.asset {
                        Some(asset) => Coin::Known(asset.clone(), Shared(catalog.clone())),
                        None => Coin::Unknown,
                    },
                    (None, Some(error)) if series::is_unserved(error) => Coin::Unserved,
                    (None, Some(error)) => Coin::Failed(error.message.clone()),
                    (None, None) => Coin::Awaited,
                })
            }),
        });
        let targets = computed(move || {
            lines.with(|lines| market.with(|market| coin.with(|coin| targets(lines, market, coin))))
        });

        // A watch a series: one already held is kept, and the rest are let go
        // once the new ones are held.
        let ids = computed(move || {
            let ids = |targets: &Vec<Target>| {
                let ids = targets.iter().filter_map(|target| match &target.what {
                    What::Series(id) => Some(id.clone()),
                    _ => None,
                });
                ids.collect::<Vec<_>>()
            };
            targets.with(ids)
        });
        let pasts = signal(Vec::<(String, Past)>::new());
        {
            let (ferris, held) = (ferris.clone(), Keyed::<String, _>::default());
            effect(move || {
                let mut wanted = ids.get();
                // A coin's series may be charted by its own name too.
                wanted.sort();
                wanted.dedup();
                untracked(|| {
                    held.follow(
                        wanted.into_iter().map(|id| (id.clone(), id)),
                        |_, _| true,
                        |id| scope.run(|| ferris.queries().watch(ferris.series_query(id))),
                    );
                    pasts.set(held.with(|held| {
                        let held = held.iter();
                        held.map(|(id, watch): &(String, Watch<SeriesHistory>)| {
                            (id.clone(), watch.state())
                        })
                        .collect()
                    }));
                });
            });
        }
        let past_of = move |target: &Target| match &target.what {
            What::Series(id) => pasts.with(|pasts| {
                let past = pasts.iter().find(|(held, _)| held == id);
                past.map(|(_, past)| *past)
            }),
            _ => None,
        };
        let inputs = computed(move || {
            let input = |target: &Target| input_of(target, past_of(target));
            Shared::new(targets.with(|targets| targets.iter().map(input).collect::<Vec<_>>()))
        });

        let plot = Plot::new(Mode::Line, BLANK);
        // What the chart is made of changed since it was.
        let stale = Rc::new(Cell::new(true));
        let changed: Rc<dyn Fn()> = {
            let (stale, mark) = (stale.clone(), plot.marker());
            Rc::new(move || {
                stale.set(true);
                mark();
            })
        };
        // The market's daily candles, while its price is charted.
        let feed: Rc<RefCell<Option<CandleFeed>>> = Rc::default();
        let priced = computed(move || {
            let shown = lines.with(|lines| lines.iter().any(ChartLine::is_price));
            shown.then(|| market.get())
        });
        {
            let (feed, ferris, changed) = (feed.clone(), ferris.clone(), changed.clone());
            effect(move || {
                let priced = priced.get();
                untracked(|| {
                    let next = priced.map(|market| {
                        let changed = changed.clone();
                        ferris.candles(&market, Timeframe::D1, move || changed())
                    });
                    let previous = feed.replace(next);
                    drop(previous);
                    changed();
                });
            });
        }
        let look = computed(move || {
            settings.with(|settings| Look {
                range: settings.range(),
                scale: settings.scale(),
                style: settings.style(),
            })
        });
        effect(move || {
            inputs.with(|_| ());
            look.get();
            changed();
        });

        let blank = Chart::of(&[], look.get_untracked(), 0.0);
        let shown = signal(Shared::new(Shown {
            chart: Rc::new(blank),
            left: Vec::new(),
        }));
        let status = signal(LOADING.to_owned());
        // Why the price is not charted, which only its feed says.
        let unpriced = signal(None::<String>);
        {
            let plot = plot.clone();
            let kept: Rc<RefCell<Option<Kept>>> = Rc::default();
            let refit: Rc<Refit<Fitted>> = Rc::default();
            scope.while_visible(move || {
                let (feed, stale) = (feed.clone(), stale.clone());
                let (kept, refit, drawn) = (kept.clone(), refit.clone(), plot.clone());
                plot.drive(move || {
                    let plot = &drawn;
                    let made = stale.replace(false).then(|| {
                        let look = look.get_untracked();
                        let mut inputs = inputs.with_untracked(|inputs| inputs.0.to_vec());
                        let feed = feed.borrow();
                        let price = targets.with_untracked(|targets| {
                            let at = targets
                                .iter()
                                .position(|target| target.what == What::Price)?;
                            let market = market.get_untracked();
                            inputs[at] = price_of(&targets[at], &market, feed.as_ref());
                            Some(at)
                        });
                        let chart = Chart::of(&inputs, look, unix_ms());
                        if let (Some(at), Some(feed)) = (price, feed.as_ref()) {
                            feed.want_since(price_since(&chart, &inputs[at], at, look.range));
                        }
                        let failed =
                            price.filter(|at| inputs[*at].trouble == Some(Trouble::Failed));
                        let failed = failed.map(|_| {
                            let market = market.with_untracked(short_name);
                            format!("Could not load the daily candles of {market}.")
                        });
                        let leads = chart.lead.map(|lead| {
                            targets.with_untracked(|targets| match &targets[lead].what {
                                What::Series(id) => id.clone(),
                                _ => market.with_untracked(short_name),
                            })
                        });
                        let key = (leads.unwrap_or_default(), look.range, chart.step);
                        (Rc::new(chart), key, failed)
                    });
                    batch(|| {
                        let mut added = 0;
                        if let Some((chart, key, failed)) = made {
                            if let Some((before, last)) = &*kept.borrow()
                                && *last == key
                            {
                                added = added_after(&before.bars, &chart.bars);
                            }
                            refit.fit(plot, key.clone(), chart.bars.len());
                            status.try_set(said(&chart));
                            unpriced.try_set(failed);
                            kept.replace(Some((chart, key)));
                        }
                        let kept = kept.borrow();
                        let Some((chart, _)) = &*kept else {
                            return;
                        };
                        let bars = chart.drawn.as_deref();
                        let (held, scene) = plot.frame_with(
                            &chart.bars,
                            bars,
                            added,
                            chart.mode,
                            |from, to, fit| Some(chart.room(from..to, fit)),
                        );
                        let scene = scene
                            .with_figures(chart.figures)
                            .with_ink(chart.own.filter(|_| !chart.mode.is_signed()).map(ink));
                        let scene = match chart.baseline {
                            Some(baseline) => scene.with_baseline(baseline),
                            None => scene,
                        };
                        let left = chart.left_scales(&scene);
                        plot.show(held, scene);
                        shown.try_set(Shared::new(Shown {
                            chart: chart.clone(),
                            left,
                        }));
                    });
                });
            });
        }

        let trouble = computed(move || {
            let series = targets.with(|targets| {
                let watched = targets
                    .iter()
                    .filter_map(|target| Some((target.name.clone(), past_of(target)?)));
                warned(watched.collect())
            });
            let coin = coin.with(|coin| match coin {
                Coin::Failed(why) => Some(format!(
                    "Could not find the series of {}: {why}.",
                    market.with(short_name)
                )),
                Coin::Unserved => Some(UNSERVED.to_owned()),
                _ => None,
            });
            let coin = coin.filter(|said| !series.contains(said));
            let said: Vec<String> = unpriced
                .get()
                .into_iter()
                .chain(coin)
                .chain(series)
                .collect();
            (!said.is_empty()).then(|| said.join(" "))
        });
        let histories = computed(move || {
            let of = |target: &Target| past_of(target)?.with(|past| past.data.clone());
            Shared::new(targets.with(|targets| targets.iter().filter_map(of).collect::<Vec<_>>()))
        });
        let makeup = computed(move || {
            let several = lines.with(|lines| lines.len() > 1);
            histories.with(|held| held.0.first().map(|history| makeup(history, several)))
        });
        let sources = computed(move || {
            histories.with(|held| {
                let mut cells: Vec<SourceCell> = Vec::new();
                for history in held.0.iter() {
                    let source = &history.source;
                    let credit = source.credit.clone();
                    let credit = credit.unwrap_or_else(|| format!("Data: {}", source.name));
                    let known = cells.iter().any(|cell| cell.credit == credit);
                    if !known && !source.name.is_empty() {
                        cells.push(SourceCell {
                            name: source.name.clone(),
                            shown: credit.clone(),
                            credit,
                            page: source.page.clone(),
                        });
                    }
                }
                if cells.len() > 1 {
                    for cell in &mut cells {
                        if cell.credit.strip_prefix("Data: ") == Some(&cell.name) {
                            cell.shown.clone_from(&cell.name);
                        }
                    }
                }
                cells
            })
        });
        let charted = computed(move || {
            let mut charted = ids.get();
            lines.with(|lines| charted.extend(lines.iter().map(|line| line.id.clone())));
            charted
        });

        let search_trouble = signal(None);
        let search = {
            // The market, and the series of its coin once its id is known.
            let own = {
                let ferris = ferris.clone();
                move || {
                    let market = market.get();
                    let id = finder.market_id(&market);
                    let ferris = ferris.clone();
                    async move {
                        let own = match id {
                            MarketId::Known(id) => {
                                ferris.queries().get(coin_query(&ferris, &id)).await.ok()
                            }
                            _ => None,
                        };
                        (market, own)
                    }
                }
            };
            let find = Rc::new(move |wanted: String| {
                let (ferris, own) = (ferris.clone(), own());
                async move {
                    let filter = SeriesFilter {
                        limit: Some(if wanted.is_empty() { LISTED } else { FOUND }),
                        search: (!wanted.is_empty()).then(|| wanted.clone()),
                        market_id: None,
                    };
                    let query = ferris.series_catalog_query(&filter);
                    let (market, own) = own.await;
                    match ferris.queries().get(query).await {
                        Ok(found) => {
                            search_trouble.try_set(None);
                            Ok(picker::choices(&market, own.as_deref(), &found, &wanted))
                        }
                        Err(error) if series::is_unserved(&error) => {
                            search_trouble.try_set(Some(UNSERVED));
                            Ok(picker::price_choice(&market, &wanted).into_iter().collect())
                        }
                        Err(error) => Err(error),
                    }
                }
            });
            let offer = find.clone();
            Search::new(
                None,
                move || {
                    let offer = offer(String::new());
                    async move {
                        let offered = offer.await;
                        offered.map_err(|error| {
                            format!("Could not load the series: {}", error.message)
                        })
                    }
                },
                move |wanted| find(wanted),
            )
        };

        Self {
            plot,
            shown,
            status,
            trouble,
            makeup,
            sources,
            charted,
            search,
            search_trouble,
        }
    }
}

/// What line `at` is drawn in.
pub(super) fn ink(at: usize) -> crate::theme::Role {
    use crate::widgets::common::plot::PALETTE;
    PALETTE[at % PALETTE.len()]
}

/// The series of the coin the market with the catalog id `id` is of.
fn coin_query(ferris: &Ferris, id: &str) -> crate::data::net::QuerySpec<SeriesCatalog> {
    ferris.series_catalog_query(&SeriesFilter {
        market_id: Some(id.to_owned()),
        limit: Some(LISTED),
        search: None,
    })
}

/// How far back `price`, line `at` of `chart` over `range`, wants its candles
/// (Unix seconds): to where the chart begins, or as far as the range reaches
/// where it leads itself, and the days it is averaged over more.
fn price_since(chart: &Chart, price: &Input, at: usize, range: Range) -> Option<f64> {
    let leads = chart.lead == Some(at);
    let from = match (chart.bars.first(), range.days()) {
        (Some(bar), _) if !leads => bar.time * 1_000.0,
        // It leads, or will once it is there.
        (_, Some(days)) => price.points.last()?.time_ms - days * DAY_MS,
        (_, None) => return Some(0.0),
    };
    let smooth = price.smooth.days().unwrap_or_default() * DAY_MS;
    Some((from - smooth) / 1_000.0)
}

/// What the plot says of a `chart` that draws nothing.
fn said(chart: &Chart) -> String {
    if chart.own.is_some() {
        return String::new();
    }
    let troubles = || chart.lines.iter().filter_map(|line| line.trouble.as_ref());
    if chart.lines.is_empty() || troubles().any(|trouble| *trouble == Trouble::Loading) {
        return LOADING.to_owned();
    }
    let none = troubles().find_map(|trouble| match trouble {
        Trouble::None(why) => Some(format!("{why}.")),
        _ => None,
    });
    none.unwrap_or_else(|| UNAVAILABLE.to_owned())
}

/// What is wrong with the series `watched`, each with what it is called: that
/// the server has none, which source does not answer it, which did not come.
fn warned(watched: Vec<(String, Past)>) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    // By the source each is from.
    let mut sources: Vec<(String, Vec<(Standing, String)>)> = Vec::new();
    for (name, past) in watched {
        let standing = Standing::read_or_missing(
            Some(past),
            |history: &SeriesHistory| history.stale,
            |error| {
                let absent = error.code == series::NOT_FOUND || series::is_unserved(error);
                absent.then_some(Standing::Missing)
            },
        );
        past.with(|past| {
            let error = past.error.as_ref();
            if error.is_some_and(series::is_unserved) && !said.iter().any(|said| said == UNSERVED) {
                said.push(UNSERVED.to_owned());
            }
            let history = past.data.as_deref();
            let source = history.map_or(SERVER, |history| &history.source.name);
            let name = history.map_or(name, |history| history.name.clone());
            match sources.iter_mut().find(|(held, _)| held == source) {
                Some((_, parts)) => parts.push((standing, name)),
                None => sources.push((source.to_owned(), vec![(standing, name)])),
            }
        });
    }
    for (source, parts) in &sources {
        let parts: Vec<(&Standing, &str)> = parts
            .iter()
            .map(|(standing, name)| (standing, name.as_str()))
            .collect();
        said.extend(request::warnings(&Words::about(source), &parts));
    }
    said
}
