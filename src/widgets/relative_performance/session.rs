//! The Relative Performance's session ([`RelativePerformanceSession`]): a
//! lease on each market's candles, the lines or the rotation worked out of
//! them ([`Chart`]), their labels, and the plot (the widget's data, described in
//! the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    performance::{self, Close},
    rotation::{self, Reach},
    settings::{Compared, Refused, RelativePerformanceSettings, Tagged},
};
use crate::{
    data::{
        Keyed, SessionScope, Shared,
        ferris::{
            Availability, Candle, CandleFeed, Capabilities, Ferris, MarketKey, MarketSelection,
            Operation, Requirement, Timeframe,
        },
        net::Watch,
    },
    exchanges, format,
    link::LinkColor,
    theme::{self, Role},
    widgets::common::{
        plot::{Mode, Plot, Scene, Viewport},
        width_of,
    },
};

/// The slots a plot with nothing to draw yet looks at.
const BLANK: f64 = 200.0;
/// A line's label at the plot's right edge: how tall it is, and its text's
/// size.
pub(super) const LABEL_HEIGHT: f32 = 14.0;
pub(super) const LABEL_SIZE: f32 = 10.0;
/// What a label takes besides its text: its padding and its gap from the
/// plot's edge.
pub(super) const LABEL_EDGE: f32 = 16.0;
/// The most of the plot's width left to the labels.
const LABEL_SHARE: f64 = 0.4;
/// How many times the bars a rotation needs are looked through for them:
/// exchanges leave out bars nothing traded in.
const SPARSE: f64 = 2.0;
/// How opaque the quieter half of the palette is.
const QUIET: f32 = 0.55;

/// The colors of the markets that have no link color: roles of the theme,
/// none of them a link color's, so a line in one of these is never taken
/// for a linked one.
pub(super) const PALETTE: [Role; 10] = [
    theme::ACCENT,
    theme::TEXT,
    theme::WARNING,
    theme::TEXT_MUTED,
    theme::POSITIVE,
    theme::NEGATIVE,
    theme::ACCENT.opacity(QUIET),
    theme::WARNING.opacity(QUIET),
    theme::POSITIVE.opacity(QUIET),
    theme::NEGATIVE.opacity(QUIET),
];

/// What a market's line and label are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tint {
    /// Its market's link color.
    Link(LinkColor),
    /// A color of [`PALETTE`], for a market with no link color.
    Palette(usize),
}

impl Tint {
    /// The role it is drawn with.
    pub fn role(self) -> Role {
        match self {
            Self::Link(color) => color.role(),
            Self::Palette(slot) => PALETTE[slot % PALETTE.len()],
        }
    }
}

/// What each of `lines` is drawn in, in their order: a market's link
/// color, or for a market with none the palette color it keeps
/// ([`performance::palette_slots`], by its exchange, symbol and type).
pub(super) fn tints(lines: &[Tagged]) -> Vec<Tint> {
    let seeds: Vec<u64> = lines
        .iter()
        .filter(|(_, tag)| tag.is_none())
        .map(|(market, _)| {
            performance::seed(&format!(
                "{}|{}|{}",
                market.exchange,
                market.request_symbol,
                market.kind.as_str()
            ))
        })
        .collect();
    let mut slots = performance::palette_slots(&seeds, PALETTE.len()).into_iter();
    lines
        .iter()
        .map(|(_, tag)| match tag {
            Some(color) => Tint::Link(*color),
            None => Tint::Palette(slots.next().unwrap_or(0)),
        })
        .collect()
}

/// `Bybit BTC/USDT`: a market's exchange and pair, as the strips name it.
pub(super) fn short_name(market: &MarketSelection) -> String {
    format!(
        "{} {}",
        exchanges::display_name(&market.exchange),
        market.symbol
    )
}

/// What each of `markets`' labels calls it, in their order: its base
/// (`BTC`) while no other market has it, else its base and its exchange
/// (`BTC Bybit`), else those and its tags (`BTC Bybit PERP USDT-M`).
pub(super) fn names(markets: &[Rc<MarketSelection>]) -> Vec<String> {
    let alone = |market: &MarketSelection, same: fn(&MarketSelection, &MarketSelection) -> bool| {
        markets
            .iter()
            .filter(|other| same(market, other.as_ref()))
            .count()
            == 1
    };
    markets
        .iter()
        .map(|market| {
            let venue = exchanges::display_name(&market.exchange);
            if alone(market, |a, b| a.base == b.base) {
                market.base.clone()
            } else if alone(market, |a, b| a.base == b.base && a.exchange == b.exchange) {
                format!("{} {venue}", market.base)
            } else {
                format!("{} {venue} {}", market.base, market.tags())
            }
        })
        .collect()
}

/// How a market's candles stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    /// Its history has not answered yet.
    Loading,
    /// It has a line.
    Ready,
    /// It has candles in the range, but the markets that have share no
    /// time to start from; in a rotation, the benchmark has too few to
    /// measure it by.
    Apart,
    /// It has fewer candles than a rotation takes ([`Reach::needed`]), or
    /// shares fewer with the benchmark.
    Short,
    /// Its exchange publishes no candle history for markets of its kind,
    /// as the capabilities say: none is asked for.
    Unsupported,
    /// Its history answered, or failed, with no bar in the range: its
    /// exchange has none at this interval.
    Unavailable,
}

/// A market the widget compares, with what its line and its candles' feed
/// are known by: each made once per change of the settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Watched {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
}

impl Watched {
    pub fn of(market: &MarketSelection) -> Self {
        Self {
            key: market.identity(),
            market: Rc::new(market.clone()),
        }
    }
}

/// What a market's feed holds of the range.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Loaded {
    /// Its closes in the range, oldest first; none of a feed whose history
    /// failed (the bar forming alone is no history to compare).
    pub closes: Vec<Close>,
    /// Whether its exchange publishes candle history for its kind.
    pub supported: bool,
    /// Its history has not answered yet.
    pub loading: bool,
}

/// One market's line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    /// What its label calls it ([`names`]).
    pub name: String,
    pub tint: Tint,
    pub standing: Standing,
    /// Its change at each of the chart's times, none where it has no
    /// close.
    pub values: Vec<Option<f64>>,
    /// Its change at its newest close.
    pub latest: Option<f64>,
    /// Where a rotation has it, oldest first, ending where it is now
    /// ([`rotation::tail`]); none of a chart of lines, or while it is not
    /// [`Standing::Ready`].
    pub tail: Vec<(f64, f64)>,
}

/// What a chart that is a rotation is measured by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Turned {
    /// Which of the chart's lines the benchmark is.
    pub benchmark: usize,
    pub reach: Reach,
}

/// The lines as last worked out.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chart {
    /// The candles the lines are made of.
    pub timeframe: Timeframe,
    /// The start the lines are measured from (Unix seconds); none while
    /// there is none.
    pub start: Option<i64>,
    /// A line per market, in the settings' order.
    pub lines: Vec<Line>,
    /// Set for a rotation, whose markets have a tail and no line.
    pub turned: Option<Turned>,
}

/// What the plot says while it has no line.
pub(super) const LOADING: &str = "Loading candles…";
pub(super) const APART: &str = "These markets have no candle at the same time in this range.";
pub(super) const NOTHING: &str = "No candles for these markets in this range.";
pub(super) const NO_BENCHMARK: &str = "The benchmark has too few candles for this range.";
pub(super) const TOO_FEW: &str = "These markets have too few candles for this range.";

impl Chart {
    /// No market, no line.
    fn blank() -> Self {
        Self {
            timeframe: Timeframe::H1,
            start: None,
            lines: Vec::new(),
            turned: None,
        }
    }

    /// The chart of `watched` at `timeframe`, each drawn in its `tints`'
    /// and standing as its `loaded` says, and the bars that frame its plot
    /// ([`performance::frame`]).
    pub fn of(
        watched: &[Watched],
        tints: &[Tint],
        loaded: &[Loaded],
        timeframe: Timeframe,
    ) -> (Self, Vec<Candle>) {
        let series: Vec<Vec<Close>> = (0..watched.len())
            .map(|at| {
                loaded
                    .get(at)
                    .map_or_else(Vec::new, |held| held.closes.clone())
            })
            .collect();
        let aligned = performance::normalised(&series);
        let bars = performance::frame(&aligned);
        let markets: Vec<Rc<MarketSelection>> = watched
            .iter()
            .map(|watched| watched.market.clone())
            .collect();
        let names = names(&markets);
        let lines = watched
            .iter()
            .zip(names)
            .zip(aligned.lines)
            .enumerate()
            .map(|(at, ((watched, name), values))| {
                let held = loaded.get(at);
                let has_closes = !series[at].is_empty();
                let standing = match held {
                    Some(held) if !held.supported => Standing::Unsupported,
                    _ if has_closes && aligned.start.is_some() => Standing::Ready,
                    _ if has_closes => Standing::Apart,
                    Some(held) if !held.loading => Standing::Unavailable,
                    _ => Standing::Loading,
                };
                Line {
                    key: watched.key.clone(),
                    market: watched.market.clone(),
                    name,
                    tint: tints.get(at).copied().unwrap_or(Tint::Palette(at)),
                    standing,
                    latest: performance::value_by(&values, values.len().saturating_sub(1)),
                    values,
                    tail: Vec::new(),
                }
            })
            .collect();
        let chart = Self {
            timeframe,
            start: aligned.start,
            lines,
            turned: None,
        };
        (chart, bars)
    }

    /// The rotation of `watched` in bars of `timeframe`, as `turned` says,
    /// each drawn in its `tints`' and standing as its `loaded` says, whose
    /// closes are to reach back [`Reach::needed`] bars. One with none since
    /// `since` (Unix seconds), where the range begins, has no place now.
    pub fn turned(
        watched: &[Watched],
        tints: &[Tint],
        loaded: &[Loaded],
        timeframe: Timeframe,
        turned: Turned,
        since: f64,
    ) -> Self {
        let Turned { benchmark, reach } = turned;
        let closes = |at: usize| loaded.get(at).map_or(&[][..], |held| &held.closes);
        // How a market stands by its own candles alone.
        let own = |at: usize| match loaded.get(at) {
            Some(held) if !held.supported => Standing::Unsupported,
            Some(held)
                if held
                    .closes
                    .last()
                    .is_some_and(|(at, _)| *at as f64 >= since) =>
            {
                if held.closes.len() >= reach.needed() {
                    Standing::Ready
                } else {
                    Standing::Short
                }
            }
            Some(held) if !held.loading => Standing::Unavailable,
            _ => Standing::Loading,
        };
        let measure = own(benchmark);
        let markets: Vec<Rc<MarketSelection>> = watched
            .iter()
            .map(|watched| watched.market.clone())
            .collect();
        let lines = watched
            .iter()
            .zip(names(&markets))
            .enumerate()
            .map(|(at, (watched, name))| {
                let (standing, tail) = match own(at) {
                    Standing::Ready if at == benchmark => (Standing::Ready, vec![(0.0, 0.0)]),
                    Standing::Ready if measure == Standing::Ready => {
                        match rotation::tail(closes(at), closes(benchmark), reach) {
                            Some(tail) => (Standing::Ready, tail),
                            None => (Standing::Short, Vec::new()),
                        }
                    }
                    Standing::Ready => (Standing::Apart, Vec::new()),
                    other => (other, Vec::new()),
                };
                Line {
                    key: watched.key.clone(),
                    market: watched.market.clone(),
                    name,
                    tint: tints.get(at).copied().unwrap_or(Tint::Palette(at)),
                    standing,
                    values: Vec::new(),
                    latest: None,
                    tail,
                }
            })
            .collect();
        Self {
            timeframe,
            start: None,
            lines,
            turned: Some(turned),
        }
    }

    fn any(&self, standing: Standing) -> bool {
        self.lines.iter().any(|line| line.standing == standing)
    }

    /// Whether it draws a market: in a rotation, one besides the benchmark.
    pub fn draws(&self) -> bool {
        let benchmark = self.turned.map(|turned| turned.benchmark);
        let mut lines = self.lines.iter().enumerate();
        lines.any(|(at, line)| line.standing == Standing::Ready && Some(at) != benchmark)
    }

    /// What the plot says about its data: nothing while a market shows.
    pub fn status(&self) -> &'static str {
        if self.draws() {
            ""
        } else if self.any(Standing::Loading) || self.lines.is_empty() {
            LOADING
        } else if let Some(turned) = self.turned {
            match self.lines[turned.benchmark].standing {
                Standing::Ready => TOO_FEW,
                _ => NO_BENCHMARK,
            }
        } else if self.any(Standing::Apart) {
            APART
        } else {
            NOTHING
        }
    }

    /// What the widget warns of over its plot: the markets whose exchange
    /// publishes no candles, those with none in the range at its interval,
    /// and those with too few for a rotation. `None` while every market
    /// shows or is loading.
    pub fn notice(&self) -> Option<String> {
        let named = |standing: Standing| -> Vec<String> {
            self.lines
                .iter()
                .filter(|line| line.standing == standing)
                .map(|line| short_name(&line.market))
                .collect()
        };
        let (unsupported, unavailable) =
            (named(Standing::Unsupported), named(Standing::Unavailable));
        let mut said = Vec::new();
        if !unsupported.is_empty() {
            said.push(format!(
                "No candle history is published for {}.",
                unsupported.join(", ")
            ));
        }
        if !unavailable.is_empty() {
            said.push(format!(
                "No {} candles for {} in this range.",
                self.timeframe,
                unavailable.join(", ")
            ));
        }
        let short = named(Standing::Short);
        if let Some(turned) = self.turned.filter(|_| !short.is_empty()) {
            said.push(format!(
                "Rotation over this range takes {} {} candles, more than there are for {}.",
                turned.reach.needed(),
                self.timeframe,
                short.join(", ")
            ));
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// What the widget says of the markets still loading, while others
    /// show already; nothing while none shows (the plot says it then).
    pub fn waiting(&self) -> Option<String> {
        let names: Vec<String> = self
            .lines
            .iter()
            .filter(|line| line.standing == Standing::Loading)
            .map(|line| short_name(&line.market))
            .collect();
        (!names.is_empty() && self.draws())
            .then(|| format!("Loading candles for {}…", names.join(", ")))
    }
}

/// A line's label at the plot's right edge.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Label {
    pub key: MarketKey,
    /// Its market's name and what it made so far: `BTC +1.25%`.
    pub text: String,
    pub tint: Tint,
    /// Where its middle is, in points down the plot.
    pub middle: f32,
}

/// What a line's label says: its market's name and its change.
pub(super) fn label_text(name: &str, change: f64) -> String {
    format!("{name} {}", format::signed_percent(change))
}

/// The room right of the newest bar `chart`'s labels take, in points: the
/// widest of them, each allowed a change of eight characters (`+123.45%`).
pub(super) fn label_room(chart: &Chart) -> f32 {
    let widest = chart
        .lines
        .iter()
        .map(|line| line.name.chars().count())
        .max()
        .unwrap_or(0);
    let text = width_of(&"0".repeat(widest + 9), f64::from(LABEL_SIZE));
    text as f32 + LABEL_EDGE
}

/// Where a plot `width` points wide looks to show all of `points` bars
/// with `room` points left of its right edge for the labels (at most
/// [`LABEL_SHARE`] of it).
pub(super) fn fit_view(points: usize, width: f32, room: f32) -> Viewport {
    let (width, room) = (f64::from(width.max(1.0)), f64::from(room));
    let share = 1.0 - (room / width).clamp(0.0, LABEL_SHARE);
    let visible = points.max(2) as f64 / share;
    Viewport {
        visible,
        // The first bar at the left edge, empty slots right of the newest.
        pan: points as f64 - visible,
        prices: None,
    }
}

/// The labels of `chart`'s lines on the plot showing `scene`, top to
/// bottom as the settings list them: each beside where its line is at the
/// plot's right edge (its newest value, or the one under that edge when
/// the plot looks at older bars), moved apart where two would overlap
/// ([`performance::spread`]). A market with no line has none.
pub(super) fn labels_of(chart: &Chart, scene: &Scene) -> Vec<Label> {
    let edge = scene.bar_near(scene.width);
    let shown: Vec<(&Line, f64, f64)> = chart
        .lines
        .iter()
        .filter_map(|line| {
            let latest = line.latest?;
            let beside = edge
                .and_then(|bar| performance::value_by(&line.values, bar))
                .unwrap_or(latest);
            Some((line, latest, scene.y_of(beside)))
        })
        .collect();
    let wanted: Vec<f64> = shown.iter().map(|(_, _, y)| *y).collect();
    let placed = performance::spread(
        &wanted,
        f64::from(LABEL_HEIGHT),
        0.0,
        f64::from(scene.height),
    );
    shown
        .iter()
        .zip(placed)
        .map(|((line, latest, _), middle)| Label {
            key: line.key.clone(),
            text: label_text(&line.name, *latest),
            tint: line.tint,
            middle: middle as f32,
        })
        .collect()
}

/// Whether `market`'s exchange publishes candle history for markets of its
/// kind. Only an explicit denial says no: capabilities that are not known
/// yet, or that say nothing of the operation, leave the candles asked for.
pub(super) fn serves(capabilities: Option<&Capabilities>, market: &MarketSelection) -> bool {
    capabilities.is_none_or(|capabilities| {
        Requirement::snapshot(Operation::FetchOhlcv).availability(
            capabilities,
            &market.exchange,
            market.kind.product(),
        ) != Availability::Unsupported
    })
}

/// The candle leases, one per market at the range's interval.
type Feeds = Keyed<(MarketKey, Timeframe), CandleFeed>;

/// What the plot was last fitted to: the series (the markets, the interval
/// and the range's seconds), how many bars it had, the plot's width, the
/// labels' room, and the plot's moves by then.
#[derive(PartialEq)]
struct Fitted {
    series: (Rc<Vec<Watched>>, Timeframe, u64),
    points: usize,
    width: f32,
    room: f32,
    moves: u64,
}

/// A Relative Performance's session state: its plot, the lines its view
/// paints over it and their labels (its feeds live in the effects `new`
/// starts).
pub(crate) struct RelativePerformanceSession {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// Its plot. Where it looks starts over, on the whole range, when the
    /// markets or the range change, and follows the range until the user
    /// moves it.
    pub(super) plot: Rc<Plot>,
    /// The lines, set with the plot's scene while the widget shows.
    pub(super) chart: Signal<Shared<Chart>>,
    /// The lines' labels, top to bottom.
    pub(super) labels: Signal<Vec<Label>>,
    /// What the plot says about its data.
    pub(super) status: Signal<&'static str>,
    /// What each market is drawn in, by the settings alone: what the
    /// settings panel shows before any candle came.
    pub(super) tints: Memo<Vec<(MarketKey, Tint)>>,
    /// Why the last change to the markets was not made, until the next
    /// one: the widget's own strip says it, whether its plot or its
    /// settings panel asked.
    pub(super) refusal: Signal<Option<Refused>>,
}

impl RelativePerformanceSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<RelativePerformanceSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let plot = Plot::new(Mode::Line, BLANK);
        let chart = signal(Shared::new(Chart::blank()));
        let labels = signal(Vec::<Label>::new());
        let status = signal(LOADING);
        let feeds: Rc<Feeds> = Rc::default();

        let lines = computed(move || settings.with(RelativePerformanceSettings::lines));
        // The markets alone: another color for one of them is no other
        // market.
        let watched = computed(move || {
            lines.with(|lines| {
                Rc::new(
                    lines
                        .iter()
                        .map(|(market, _)| Watched::of(market))
                        .collect::<Vec<_>>(),
                )
            })
        });
        let colors = computed(move || lines.with(|lines| tints(lines)));
        let timeframe = computed(move || settings.with(RelativePerformanceSettings::timeframe));
        let span = computed(move || settings.with(RelativePerformanceSettings::span_seconds));
        // The benchmark's place among the markets, in a rotation.
        let benchmark = computed(move || {
            settings.with(|settings| match settings.view() {
                Compared::Lines => None,
                Compared::Rotation => Some(settings.benchmark()),
            })
        });
        // Whether each market's exchange publishes candles, in `watched`'s
        // order: all of them while the capabilities are not known.
        let supported = computed(move || {
            let capabilities = found.with(|state| state.data.clone());
            watched.with(|watched| {
                watched
                    .iter()
                    .map(|watched| serves(capabilities.as_deref(), &watched.market))
                    .collect::<Vec<bool>>()
            })
        });
        // The capabilities answered, or could not be read. No candles are
        // leased before: a feed asked of an exchange that publishes none
        // would be let go a moment later.
        let settled =
            computed(move || found.with(|state| state.data.is_some() || state.error.is_some()));

        // A lease per market at the range's interval: one already held is
        // kept, and the rest are let go once the new ones are held. A feed
        // tells of each change from the socket's callback, where the plot
        // is only marked.
        {
            let (feeds, plot) = (feeds.clone(), plot.clone());
            effect(move || {
                let (next, served, timeframe) = (watched.get(), supported.get(), timeframe.get());
                let settled = settled.get();
                untracked(|| {
                    let leased = next
                        .iter()
                        .enumerate()
                        .filter(|(at, _)| settled && served.get(*at).copied().unwrap_or(true))
                        .map(|(_, watched)| ((watched.key.clone(), timeframe), watched));
                    feeds.follow(
                        leased,
                        |_, _| true,
                        |watched| {
                            let mark = plot.marker();
                            ferris.candles(&watched.market, timeframe, move || mark())
                        },
                    );
                });
                plot.mark();
            });
        }
        // Another range of the same interval, another color, view or
        // benchmark, is another chart of the same bars.
        {
            let plot = plot.clone();
            effect(move || {
                span.get();
                benchmark.get();
                colors.with(|_| ());
                plot.mark();
            });
        }

        {
            let plot = plot.clone();
            scope.while_visible(move || {
                let feeds = feeds.clone();
                let fitted: RefCell<Option<Fitted>> = RefCell::default();
                // The newest time the plot last drew.
                let newest = Cell::new(None::<i64>);
                let drawn = plot.clone();
                plot.drive(move || {
                    let plot = &drawn;
                    let (timeframe, span) = (timeframe.get_untracked(), span.get_untracked());
                    let step = timeframe.seconds();
                    let (start, until) = performance::window(unix_ms() / 1_000.0, span, step);
                    let turned = benchmark.get_untracked().map(|benchmark| Turned {
                        benchmark,
                        reach: Reach::of(span, step),
                    });
                    let from = match turned {
                        Some(turned) => until - turned.reach.needed() as f64 * step * SPARSE,
                        None => start,
                    };
                    let (watched, served) = (watched.get_untracked(), supported.get_untracked());
                    let loaded: Vec<Loaded> = feeds.with(|held| {
                        watched
                            .iter()
                            .enumerate()
                            .map(|(at, watched)| {
                                let supported = served.get(at).copied().unwrap_or(true);
                                let feed = held
                                    .iter()
                                    .find(|((key, bars), _)| {
                                        *key == watched.key && *bars == timeframe
                                    })
                                    .map(|(_, feed)| feed);
                                match feed {
                                    Some(feed) if feed.history_failed() => Loaded {
                                        closes: Vec::new(),
                                        supported,
                                        loading: false,
                                    },
                                    Some(feed) => Loaded {
                                        closes: feed.with_candles(|candles| {
                                            performance::closes(candles, from, until)
                                        }),
                                        supported,
                                        loading: feed.loading(),
                                    },
                                    // Not leased yet: the capabilities are
                                    // on their way.
                                    None => Loaded {
                                        closes: Vec::new(),
                                        supported,
                                        loading: supported,
                                    },
                                }
                            })
                            .collect()
                    });
                    let tints = colors.get_untracked();
                    if let Some(turned) = turned {
                        let next =
                            Chart::turned(&watched, &tints, &loaded, timeframe, turned, start);
                        let said = next.status();
                        batch(|| {
                            chart.try_set(Shared::new(next));
                            status.try_set(said);
                        });
                        return;
                    }
                    let (next, bars) = Chart::of(&watched, &tints, &loaded, timeframe);

                    // Another series starts over on the whole of it; the
                    // same one is followed, as it grows and as the plot is
                    // resized, until the user looks elsewhere.
                    let (width, _) = plot.size.get_untracked();
                    let room = label_room(&next);
                    let series = (watched.clone(), timeframe, span.to_bits());
                    let (restart, refit) = match &*fitted.borrow() {
                        None => (true, true),
                        Some(last) => {
                            let other = last.series != series;
                            let grown =
                                (last.points, last.width, last.room) != (bars.len(), width, room);
                            (other, other || (grown && last.moves == plot.moves()))
                        }
                    };
                    let last = bars.last().map(|bar| bar.time as i64);
                    let added = match (newest.replace(last), restart) {
                        (Some(before), false) => bars
                            .iter()
                            .rev()
                            .take_while(|bar| bar.time as i64 > before)
                            .count(),
                        _ => 0,
                    };
                    if refit {
                        *fitted.borrow_mut() = Some(Fitted {
                            series,
                            points: bars.len(),
                            width,
                            room,
                            moves: plot.moves(),
                        });
                        let fit = fit_view(bars.len(), width, room);
                        if plot.viewport.with_untracked(|view| *view != fit) {
                            plot.viewport.set(fit);
                        }
                    }
                    let (held, scene) = plot.frame(&bars, added as u64, Mode::Line);
                    let tags = labels_of(&next, &scene);
                    let said = next.status();
                    batch(|| {
                        plot.show(held, scene);
                        chart.try_set(Shared::new(next));
                        if labels.with_untracked(|shown| *shown != tags) {
                            labels.try_set(tags);
                        }
                        status.try_set(said);
                    });
                });
            });
        }

        let tints = computed(move || {
            watched.with(|watched| {
                colors.with(|colors| {
                    watched
                        .iter()
                        .map(|watched| watched.key.clone())
                        .zip(colors.iter().copied())
                        .collect::<Vec<_>>()
                })
            })
        });

        Self {
            _discovery: discovery,
            plot,
            chart,
            labels,
            status,
            tints,
            refusal: signal(None),
        }
    }
}
