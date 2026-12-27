//! A second market over a chart's own: its closes as a line on the first
//! one's prices, both starting together at the plot's left edge.
//!
//! The line is at `P0 · S / S0`: `S` the second market's close, `S0` and `P0`
//! the two closes at the first bucket that shows and has both ([`Start`]). So
//! it says how each moved since, the price axis stays the first market's, and
//! drawings, indicators and levels stay on it. Where the plot starts changes
//! the line, so it is worked out with each scene, and the prices the plot
//! fits make room for it.
//!
//! The two are matched by when their bars open. A bar the second market lacks
//! has no point, and the line runs straight on.
//!
//! [`Compare`] holds the lease; a row over the indicators' ([`row`]) says the
//! second market's price and how far both moved since the plot's left edge, at
//! the bar under the pointer or at the newest, or why there is no line, and
//! has the × that takes the market away. The line's color is the first of the
//! indicators' that none of them has ([`color`]).

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use nsh_core::{canvas::LineJoin, prelude::*};

use super::{
    ChartSettings,
    indicators::{self, COLORS},
    session::ChartSession,
    settings::Interval,
};
use crate::{
    data::ferris::{Candle, CandleFeed, Ferris, MarketSelection, Unit},
    exchanges,
    format::{price_text, signed_percent},
    link::LinkColor,
    theme,
    widgets::{
        TabContext,
        common::{
            Pen, Shared,
            plot::{self, Scene, Timeline},
        },
    },
};

/// How wide the line is, in points.
const WIDTH: f32 = 1.5;
/// How far off the plot (in plot heights) it is drawn at most.
const FAR: f64 = 64.0;
/// A value there is none of.
const NONE: &str = "--";

/// Where the two lines start together: the first market's close there, and
/// the second's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Start {
    first: f64,
    second: f64,
}

impl Start {
    /// The start of a plot whose first bar is `from` and whose last is before
    /// `to`, its bars merged by `bucket`: the first bucket's where the second
    /// market has a close among `closes`, one for each of `bars`.
    fn of(bars: &[Candle], closes: &[f64], bucket: usize, from: usize, to: usize) -> Option<Self> {
        let buckets = from / bucket..to.min(bars.len()).div_ceil(bucket);
        buckets
            .map(|at| at * bucket..((at + 1) * bucket).min(bars.len()))
            .find_map(|held| {
                let first = bars.get(held.end.checked_sub(1)?)?.close;
                let second = close_in(closes, held)?;
                (first > 0.0 && second > 0.0).then_some(Self { first, second })
            })
    }

    /// The second market's `close` on the first one's prices.
    pub fn on_first(&self, close: f64) -> f64 {
        self.first * (close / self.second)
    }
}

/// The newest close of the bars `held`; none where none of them has one.
fn close_in(closes: &[f64], held: Range<usize>) -> Option<f64> {
    let held = closes.get(held)?.iter().rev();
    held.copied().find(|close| close.is_finite())
}

/// The closes of `second` at each of `bars`, both oldest first: no number
/// where no bar of its opened with that one.
pub(super) fn aligned(bars: &[Candle], second: &[Candle]) -> Vec<f64> {
    let mut rest = second.iter().peekable();
    bars.iter()
        .map(|bar| {
            while rest.next_if(|other| other.time < bar.time).is_some() {}
            let same = rest.next_if(|other| other.time == bar.time);
            same.map_or(f64::NAN, |other| other.close)
        })
        .collect()
}

/// The second market over the bars a scene shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Compared {
    /// Its close at each of the chart's bars, no number where it has none.
    closes: Rc<Vec<f64>>,
    /// None where the plot shows no bar both have.
    start: Option<Start>,
    /// Why there is no line, or none yet.
    pub says: Option<String>,
}

impl Compared {
    /// `closes` over the plot that shows the bars from `from` to before `to`
    /// of `bars`, merged by `bucket`.
    pub fn over(
        closes: Rc<Vec<f64>>,
        bars: &[Candle],
        bucket: usize,
        from: usize,
        to: usize,
    ) -> Self {
        Self {
            start: Start::of(bars, &closes, bucket, from, to),
            closes,
            says: None,
        }
    }

    /// The lowest and highest the line goes over the bars from `from` to
    /// before `to`.
    pub fn reach(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        let start = self.start?;
        let closes = self.closes.get(from..to.min(self.closes.len()))?.iter();
        closes
            .filter(|close| close.is_finite())
            .map(|close| start.on_first(*close))
            .map(|at| (at, at))
            .reduce(|(low, high), (at, _)| (low.min(at), high.max(at)))
    }

    /// Where the line goes on the plot showing `scene`: a point over the
    /// middle of each bucket it has a close in, in points from the plot's top
    /// left, oldest first.
    pub fn points(&self, scene: &Scene) -> Vec<(f64, f64)> {
        let Some(start) = self.start else {
            return Vec::new();
        };
        let height = f64::from(scene.height);
        let (top, bottom) = (-FAR * height, (FAR + 1.0) * height);
        let buckets = scene.first_bucket..scene.first_bucket + scene.buckets.len();
        buckets
            .filter_map(|at| {
                let (x, bar) = scene.bucket_end(at)?;
                let close = close_in(&self.closes, at * scene.bucket..bar + 1)?;
                Some((x, scene.y_of(start.on_first(close)).clamp(top, bottom)))
            })
            .collect()
    }

    /// What the row says with the pointer `x` points from the left edge of
    /// the plot showing `scene`, else of the newest bar: the second market's
    /// price, how far it moved since the start, and how far the first did.
    pub fn read(&self, scene: &Scene, x: Option<f32>) -> [Option<f64>; 3] {
        let newest = scene.last.and(scene.bars.checked_sub(1));
        let pointed = x.and_then(|x| scene.bar_near(x));
        let Some(bar) = pointed.or(newest) else {
            return [None; 3];
        };
        // The newest bar of the second market may be a moment behind.
        let from = match pointed {
            Some(bar) => bar / scene.bucket * scene.bucket,
            None => 0,
        };
        let second = close_in(&self.closes, from..bar + 1);
        let first = scene.bucket_holding(bar).map(|bucket| bucket.close);
        let moved = |price: Option<f64>, from: Option<f64>| Some(price? / from? - 1.0);
        let start = self.start;
        [
            second,
            moved(second, start.map(|start| start.second)),
            moved(first, start.map(|start| start.first)),
        ]
    }
}

/// The market compared to the chart's own, which it leases while the settings
/// name one.
pub(super) struct Compare {
    /// What the view shows of it; none while the settings name no market.
    pub shown: Signal<Option<Shared<Compared>>>,
    settings: Signal<ChartSettings>,
    feed: Rc<RefCell<Option<CandleFeed>>>,
    /// Either market's bars changed since their closes were matched.
    stale: Rc<Cell<bool>>,
    closes: RefCell<Rc<Vec<f64>>>,
}

impl Compare {
    /// The one of the chart with `settings`, whose plot `mark` marks: called
    /// when its candles change.
    pub fn new(ferris: Ferris, settings: Signal<ChartSettings>, mark: Rc<dyn Fn()>) -> Rc<Self> {
        let feed: Rc<RefCell<Option<CandleFeed>>> = Rc::default();
        let stale = Rc::new(Cell::new(true));
        let leased = computed(move || {
            settings.with(|settings| {
                let market = settings.compared()?;
                let refused = refusal(settings, &market).is_some();
                match settings.interval() {
                    Interval::Candles(timeframe) if !refused => Some((market, timeframe)),
                    _ => None,
                }
            })
        });
        // A market that needs no candles still has its row to say so.
        let named = computed(move || settings.with(ChartSettings::compared));
        {
            let (feed, stale) = (feed.clone(), stale.clone());
            effect(move || {
                named.with(|_| ());
                let leased = leased.get();
                let changed = {
                    let (stale, mark) = (stale.clone(), mark.clone());
                    move || {
                        stale.set(true);
                        mark();
                    }
                };
                untracked(|| {
                    let next = leased.map(|(market, timeframe)| {
                        ferris.candles(&market, timeframe, changed.clone())
                    });
                    let previous = feed.replace(next);
                    drop(previous);
                    changed();
                });
            });
        }
        Rc::new(Self {
            shown: signal(None),
            settings,
            feed,
            stale,
            closes: RefCell::default(),
        })
    }

    /// The chart's own bars changed.
    pub fn mark(&self) {
        self.stale.set(true);
    }

    /// The second market's closes at each of `bars`; none while none is
    /// leased.
    pub fn closes(&self, bars: &[Candle]) -> Option<Rc<Vec<f64>>> {
        let feed = self.feed.borrow();
        let feed = feed.as_ref()?;
        if self.stale.replace(false) {
            let closes = feed.with_candles(|second| aligned(bars, second));
            *self.closes.borrow_mut() = Rc::new(closes);
        }
        Some(self.closes.borrow().clone())
    }

    /// Shows `compared`, what a scene has of it, with why there is no line.
    pub fn show(&self, compared: Option<Compared>) {
        let says = self.settings.with_untracked(|settings| {
            let market = settings.compared()?;
            Some(refusal(settings, &market).map(str::to_owned).or_else(|| {
                let feed = self.feed.borrow();
                standing(feed.as_ref()?, settings.interval())
            }))
        });
        let next = says.map(|says| {
            let compared = compared.unwrap_or_default();
            Shared::new(Compared { says, ..compared })
        });
        if next.is_some() || self.shown.with_untracked(Option::is_some) {
            self.shown.try_set(next);
        }
    }

    /// Asks for its bars from `since` (Unix seconds) on; none for no more
    /// than it has.
    pub fn want_since(&self, since: Option<f64>) {
        if let Some(feed) = self.feed.borrow().as_ref() {
            feed.want_since(since);
        }
    }
}

/// Why `market` is not compared on the chart with `settings`, if it is not.
fn refusal(settings: &ChartSettings, market: &MarketSelection) -> Option<&'static str> {
    if market.identity() == settings.market().identity() {
        return Some("Both sides are the same market");
    }
    match settings.interval() {
        Interval::Candles(timeframe) if timeframe.unit() != Unit::Second => None,
        _ => Some("Not on tick or second charts"),
    }
}

/// Why `feed` has no bar to show at `interval`; nothing once it has some.
fn standing(feed: &CandleFeed, interval: Interval) -> Option<String> {
    let empty = feed.with_candles(<[Candle]>::is_empty);
    let none = feed.history_denied() || feed.history_failed() || feed.failed();
    empty.then(|| match none {
        true => format!("No candles at {}", interval.label()),
        false => "Loading\u{2026}".to_owned(),
    })
}

/// The time the plot whose left edge is `left` slots along `times` wants its
/// bars from, `room` slots before it.
pub(super) fn since(times: Timeline<'_>, left: f64, room: f64) -> Option<f64> {
    times.time_at((left - room).floor())
}

/// The color of the line on the chart with `settings`: the first of the
/// indicators' that none of them has.
pub(super) fn color(settings: &ChartSettings) -> LinkColor {
    let taken = settings.indicators();
    COLORS
        .into_iter()
        .find(|color| taken.iter().all(|indicator| indicator.color() != *color))
        .unwrap_or(COLORS[taken.len() % COLORS.len()])
}

/// How tall the row is on the chart with `settings`: nothing without one.
pub(super) fn row_height(settings: &ChartSettings) -> f32 {
    if settings.compared().is_some() {
        indicators::ROW
    } else {
        0.0
    }
}

/// The canvas of the line, over the plot's area.
pub(super) fn layer(session: &Rc<ChartSession>, saved: Memo<ChartSettings>) -> View {
    let (scene, shown) = (session.plot.scene, session.compare.shown);
    let there = computed(move || shown.with(Option::is_some));
    plot::area().child(dynamic(move || {
        there.get().then(|| {
            canvas(move || {
                let ink = nsh_core::element::color(saved.with(color).role().get());
                shown.with(|shown| {
                    let points = shown
                        .as_ref()
                        .map(|shown| scene.with(|scene| (shown.0.points(&scene.0), scene.clone())));
                    points.map_or_else(Painter::new, |(points, scene)| {
                        paint(&points, &scene.0, ink)
                    })
                })
            })
            .absolute()
            .size_full()
            .test_id("chart-compare")
        })
    }))
}

/// A line through `points` on the plot showing `scene`, in `ink`.
fn paint(points: &[(f64, f64)], scene: &Scene, ink: Hsla) -> Painter {
    let mut pen = Pen(Painter::new());
    let Some(((x, y), rest)) = points.split_first() else {
        return pen.0;
    };
    pen.save();
    pen.clip(0.0, 0.0, f64::from(scene.width), f64::from(scene.height));
    pen.with(|painter| {
        let start = painter
            .stroke_color(ink)
            .line_width(WIDTH)
            .line_join(LineJoin::Round)
            .begin_path()
            .move_to(*x as f32, *y as f32);
        rest.iter()
            .fold(start, |painter, (x, y)| {
                painter.line_to(*x as f32, *y as f32)
            })
            .stroke()
    });
    pen.restore();
    pen.0
}

/// The row over the indicators' that names the second market.
pub(super) fn row(session: &Rc<ChartSession>, tab: &TabContext<ChartSettings>) -> AnyElement {
    let (saved, tab) = (tab.settings, tab.clone());
    let market = computed(move || saved.with(ChartSettings::compared));
    let (scene, shown) = (session.plot.scene, session.compare.shown);
    let pointer = session.plot.pointer;
    let across = computed(move || pointer.get().map(|(x, _)| x));
    // Its price and its own move, the first market's move, and why there is
    // neither.
    let said = computed(move || {
        let x = across.get();
        shown.with(|shown| {
            let compared = &shown.as_ref()?.0;
            Some(match &compared.says {
                Some(says) => (None, says.clone()),
                None => {
                    let [price, second, first] = scene.with(|scene| compared.read(&scene.0, x));
                    let moved =
                        |by: Option<f64>| by.map_or_else(|| NONE.to_owned(), signed_percent);
                    let price = price.map_or_else(|| NONE.to_owned(), price_text);
                    (Some(format!("{price}  {}", moved(second))), moved(first))
                }
            })
        })
    });
    let first = computed(move || saved.with(|settings| settings.market().symbol));
    dynamic(move || {
        let market = market.get()?;
        let name = format!(
            "{} {}",
            market.symbol,
            exchanges::display_name(&market.exchange)
        );
        let tab = tab.clone();
        let remove = indicators::control(|| include_str!("../../../assets/icons/remove.svg"), {
            let name = name.clone();
            move || format!("Remove {name}")
        })
        .hover(|s| s.bg(theme::BORDER).text_color(theme::DANGER))
        .test_id("chart-compare-remove")
        .on_press(move || {
            tab.save(&saved.get_untracked().with_second_market(None));
        });
        let ink = move || saved.with(color).role().get();
        let value = move || said.with(|said| said.as_ref().and_then(|(value, _)| value.clone()));
        let note = move || {
            said.with(|said| match said {
                Some((Some(_), moved)) => format!("{} {moved}", first.get()),
                Some((None, says)) => says.clone(),
                None => String::new(),
            })
        };
        Some(
            indicators::row_view()
                .test_id("chart-compare-row")
                .child(
                    text(name)
                        .flex_none()
                        .number_of_lines(1)
                        .text_color(theme::TEXT_MUTED),
                )
                .child(
                    text(move || value().unwrap_or_default())
                        .flex_none()
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(ink)
                        .style_when(move || value().is_none(), |s| s.hidden()),
                )
                .child(
                    text(note)
                        .flex_none()
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(theme::TEXT_FAINT)
                        .style_when(move || note().is_empty(), |s| s.hidden()),
                )
                .child(remove),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::common::plot::{Mode, Viewport};

    fn bars(closes: impl Iterator<Item = (usize, f64)>) -> Vec<Candle> {
        closes
            .map(|(at, close)| Candle {
                time: at as f64 * 60.0,
                open: close,
                high: close + 1.0,
                low: close - 1.0,
                close,
                volume: None,
            })
            .collect()
    }

    /// The line of `second` over `first` as a plot looking through `view`
    /// makes it, and its scene.
    fn made(first: &[Candle], second: &[Candle], view: &Viewport) -> (Compared, Scene) {
        let closes = Rc::new(aligned(first, second));
        let bucket = Scene::build(first, view, Mode::Candles, 400.0, 100.0).bucket;
        let mut compared = None;
        let scene = Scene::build_with(
            first,
            None,
            view,
            Mode::Candles,
            400.0,
            100.0,
            |from, to, _| {
                let made = Compared::over(closes, first, bucket, from, to);
                let reach = made.reach(from, to);
                compared = Some(made);
                reach
            },
        );
        (compared.expect("the plot asked"), scene)
    }

    #[test]
    fn closes_are_matched_by_when_their_bars_open() {
        let first = bars([(1, 10.0), (2, 11.0), (4, 12.0), (5, 13.0)].into_iter());
        let second = bars([(0, 1.0), (2, 2.0), (3, 3.0), (5, 5.0), (6, 6.0)].into_iter());
        let closes = aligned(&first, &second);
        assert!(closes[0].is_nan() && closes[2].is_nan());
        assert_eq!((closes[1], closes[3]), (2.0, 5.0));
    }

    #[test]
    fn both_lines_start_together_at_the_left_edge_wherever_the_plot_is_panned() {
        let first = bars((0..2_000).map(|at| (at, 1_000.0 + (at % 97) as f64)));
        // A tenth of the bars are missing.
        let second = bars(
            (0..2_000)
                .filter(|at| at % 10 != 3)
                .map(|at| (at, 5.0 + (at % 53) as f64 / 20.0)),
        );
        // A slot a bar, and four bars a bucket.
        for visible in [100.0, 800.0] {
            for pan in [0.0, 1.0, 217.0, 640.0] {
                let view = Viewport::showing(visible).panned(pan, first.len());
                let (line, scene) = made(&first, &second, &view);
                let (shown, _) = scene.shown().expect("bars show");
                let points = line.points(&scene);
                // The first bucket both have a close in.
                let met = points.iter().find(|(x, y)| {
                    let bar = scene.bar_near(*x as f32).expect("a bar is there");
                    let close = scene.bucket_holding(bar).expect("it shows").close;
                    *x > -scene.pitch() / 2.0 && (scene.y_of(close) - y).abs() < 1e-6
                });
                let (x, _) = met.expect("the two meet");
                let second_bucket = scene.bucket_end(shown + 1).expect("another").0;
                assert!(*x <= second_bucket, "{visible} {pan}: at {x}");
                // The prices the plot fits hold all of the line on it.
                let on = points.iter().filter(|(x, _)| (0.0..=400.0).contains(x));
                assert!(on.clone().count() > 50);
                for (_, y) in on {
                    assert!((0.0..=100.0).contains(y), "{visible} {pan}: {y}");
                }
            }
        }
    }

    #[test]
    fn the_row_reads_both_moves_since_the_left_edge() {
        let first = bars((0..200).map(|at| (at, 100.0 + at as f64)));
        let second = bars((0..199).map(|at| (at, 10.0 + at as f64)));
        let (line, scene) = made(&first, &second, &Viewport::showing(100.0));
        // The newest: the second market's last bar is one behind.
        let [price, moved, own] = line.read(&scene, None);
        assert_eq!(price, Some(208.0));
        assert!((moved.unwrap() - (208.0 / 110.0 - 1.0)).abs() < 1e-9);
        assert!((own.unwrap() - (299.0 / 200.0 - 1.0)).abs() < 1e-9);
        // At the left edge neither has moved.
        assert_eq!(
            line.read(&scene, Some(0.0)),
            [Some(110.0), Some(0.0), Some(0.0)]
        );
        // A market with no bar in common has nothing to say, not nothing
        // moved.
        let (line, scene) = made(&first, &[], &Viewport::showing(100.0));
        assert_eq!(line.points(&scene), []);
        assert_eq!(line.read(&scene, None), [None, None, None]);
    }
}
