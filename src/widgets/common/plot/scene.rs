//! What a plot draws for a series, a viewport and a plot size: the bars
//! that show, merged into buckets where they are narrower than the screen
//! can tell apart, and cut into the tiles the shader draws
//! ([`super::shader`]). The old `ChartDataEngine`'s snapshot.
//!
//! - Buckets: where a slot would be narrower than [`CANDLE_PITCH`] (a line's
//!   [`LINE_PITCH`]), every `bucket` bars are merged into one (first open,
//!   highest high, lowest low, last close). Buckets are counted from the
//!   series' first bar, not from the plot's edge as the old engine's were,
//!   so panning never changes which bars a bucket holds.
//! - Bars drawn another way than they are ([`Scene::build_on`]: the
//!   Chart's Heikin-Ashi): the widget gives a bar to draw for each bar of
//!   the series, made from the whole series, and those are merged into
//!   the same buckets afterwards. A drawn bar depends on the ones before
//!   it, so making them from buckets would change them with the zoom; made
//!   first, a bucket is the same bars and the same drawn bars wherever the
//!   plot looks. A drawn line may begin after the series and end before it:
//!   closes that are no number at its ends are not drawn.
//! - Tiles: a shader view takes 4096 bytes of uniforms, 250 candles, so the
//!   bars are cut into tiles ([`super::roll`], which says how a pan moves
//!   them), each given the buckets under it and one more on each side (a
//!   line's segments cross tile edges). Their prices are fractions of the
//!   plot's height, so the shader needs no price or index beyond 32-bit
//!   floats' precision.

use super::{
    panes::Pane,
    roll::{Look, Roll, Stretch},
    shader::{CANDLE_CAPACITY, LINE_CAPACITY},
    viewport::{Prices, Viewport},
};
use crate::{
    data::ferris::{Candle, series::SeriesUnit},
    format::{price_text, ratio_text, signed_percent},
    theme::Role,
    widgets::common::units,
};

/// A candle's narrowest slot, in points; narrower slots are merged.
const CANDLE_PITCH: f64 = 2.0;
/// The narrowest step between a line's points, in points.
const LINE_PITCH: f64 = 1.0;
/// How far off the plot (in plot heights) a price is drawn at most: what
/// keeps a far-off price from costing the shader its precision.
const FAR: f64 = 64.0;

/// How a series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Candles,
    /// A line through the closes (a tick chart, a spread).
    Line,
    /// A line through the closes in the rising candles' color above the
    /// scene's baseline ([`Scene::with_baseline`]) and the falling ones'
    /// below it, with the baseline faint across the plot.
    Signed,
    /// [`Self::Signed`], with the area between the line and the baseline
    /// filled in the same colors, fading toward the baseline.
    SignedArea,
    /// [`Self::Line`], with the area under it filled in its color down to
    /// the plot's bottom, fading toward it.
    Area,
    /// [`Self::Candles`], a rising one's body an outline.
    Hollow,
    /// A line from each bar's high to its low, with a tick to its left at
    /// its open and one to its right at its close.
    Bars,
}

impl Mode {
    /// Whether it colors the line by the side of the baseline it is on.
    pub fn is_signed(self) -> bool {
        matches!(self, Self::Signed | Self::SignedArea)
    }
}

/// What the values of a series are, where they are not what its widget's
/// look says ([`super::PlotLook::values`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Figures {
    #[default]
    Price,
    /// One price less another: it may be nothing, or less.
    Spread,
    /// One price over another, however small.
    Ratio,
    /// Percent.
    Percent,
    /// A published series'.
    Of(SeriesUnit),
    /// How far something moved, as a fraction of what it began at.
    Change,
}

impl Figures {
    /// How one is written.
    pub fn text(self) -> fn(f64) -> String {
        match self {
            Self::Price | Self::Spread => price_text,
            Self::Ratio => ratio_text,
            Self::Percent => |value| format!("{value:+.3}%"),
            Self::Of(unit) => units::written(unit),
            Self::Change => signed_percent,
        }
    }

    /// Whether a change of one says something as a share of it: one that may
    /// be nothing has none.
    pub fn have_shares(self) -> bool {
        matches!(self, Self::Price | Self::Ratio)
    }
}

/// One shader view's stretch of the bars.
#[derive(Debug, PartialEq)]
pub(crate) struct Tile {
    /// Its number on the roll.
    pub number: i64,
    /// Where it starts and how wide it is, in points on the layer a pan
    /// moves ([`Scene::shift`]).
    pub left: f32,
    pub width: f32,
    /// The bucket coordinate at its left edge, counted from its first
    /// value's bucket.
    pub first: f32,
    /// The buckets across it.
    pub per: f32,
    /// The buckets it has values for.
    pub count: usize,
    /// Their prices as fractions down the plot (0 its top): open, high,
    /// low and close of each for candles, the close of each for a line.
    pub values: Vec<f32>,
}

/// The newest bar's close, which the plot marks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Last {
    pub close: f64,
    /// It closed at or above its open.
    pub rising: bool,
}

/// Where a scene is drawn, and what its plot shows as it is made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Onto {
    /// The plot's width and height in points, and its height in device
    /// pixels.
    pub size: (f32, f32),
    pub pixels: f64,
    pub roll: Roll,
    /// The fitted range it shows, while a pan may leave it so.
    pub shown: Option<Prices>,
}

/// What decides where along a piece of the bars each of them is, wherever
/// the plot looks ([`Scene::laid`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Laid {
    scale: (f64, f64, f64),
    bucket: usize,
    bars: usize,
}

/// Everything the plot's view shows of its series.
#[derive(Debug)]
pub(crate) struct Scene {
    pub mode: Mode,
    /// The plot's size in points.
    pub width: f32,
    pub height: f32,
    /// The bars in the series.
    pub bars: usize,
    /// The slots at the plot's left and right edges.
    pub left: f64,
    pub right: f64,
    /// The bars merged into each bucket.
    pub bucket: usize,
    /// The range the plot shows: the user's, or the one that fits, or one
    /// it showed that is less than half a pixel from it
    /// ([`Self::is_held`]).
    pub prices: Prices,
    /// The range that fits the bars that show.
    pub fit: Prices,
    /// The buckets under the plot and one more on each side, and those
    /// under what of its stretches reaches past it; and the first one's
    /// number.
    pub buckets: Vec<Candle>,
    pub first_bucket: usize,
    /// The newest bucket, kept where the plot does not show it, for what
    /// reads the newest bucket with the newest bars panned out of view (a
    /// legend with the pointer off the plot).
    pub newest: Option<Candle>,
    /// The tiles draw other bars than the buckets' ([`Self::build_on`]).
    pub redrawn: bool,
    pub tiles: Vec<Tile>,
    /// What the tiles are cut from, and how far its rounding to a pixel
    /// takes the bars, in points.
    roll: Roll,
    rounding: f64,
    /// The panes under the plot, top to bottom: none until the plot gives
    /// the scene its own ([`Self::with_panes`]).
    pub panes: Vec<Pane>,
    pub last: Option<Last>,
    /// What its values are, where the widget's look does not say
    /// ([`Self::with_figures`]).
    pub figures: Option<Figures>,
    /// The price a signed line ([`Mode::is_signed`]) is colored about: 0
    /// until told otherwise.
    pub baseline: f64,
    /// What a plain line ([`Mode::Line`], [`Mode::Area`]) and its newest
    /// value are drawn in ([`Self::with_ink`]); none for a plot's usual
    /// color.
    pub ink: Option<Role>,
}

impl Scene {
    /// Nothing to draw yet.
    pub fn empty(mode: Mode) -> Self {
        Self::build(&[], &Viewport::showing(1.0), mode, 1.0, 1.0)
    }

    /// What a plot of `width` by `height` points shows of `bars` through
    /// `view` the first time it looks at them.
    pub fn build(bars: &[Candle], view: &Viewport, mode: Mode, width: f32, height: f32) -> Self {
        let onto = Self::first(bars.len(), view, width, height);
        Self::build_on(bars, None, view, mode, onto, |_, _, _| None)
    }

    /// [`Self::build_on`] for a plot that looks at `bars` for the first
    /// time.
    #[cfg(test)]
    pub fn build_with(
        bars: &[Candle],
        drawn: Option<&[Candle]>,
        view: &Viewport,
        mode: Mode,
        width: f32,
        height: f32,
        also: impl FnOnce(usize, usize, (f64, f64)) -> Option<(f64, f64)>,
    ) -> Self {
        let onto = Self::first(bars.len(), view, width, height);
        Self::build_on(bars, drawn, view, mode, onto, also)
    }

    /// A plot `width` by `height` points that looks at a series of `bars`
    /// for the first time.
    fn first(bars: usize, view: &Viewport, width: f32, height: f32) -> Onto {
        Onto {
            size: (width, height),
            pixels: f64::from(height),
            roll: Roll::new(&Self::look(bars, 0, view, width, 1.0)),
            shown: None,
        }
    }

    /// How a plot `width` points wide, of `pixels` device pixels a point,
    /// looks through `view` at a series of `bars`, of which `added` came in
    /// after the newest since it last did.
    pub(super) fn look(bars: usize, added: u64, view: &Viewport, width: f32, pixels: f32) -> Look {
        Look {
            left: view.window(bars).0,
            slots: view.visible,
            width: f64::from(width.max(1.0)),
            pixels: f64::from(pixels),
            bars,
            added,
        }
    }

    /// The bars merged into each bucket of a plot `width` points wide that
    /// draws `view` in `mode`.
    pub(super) fn bucket_of(view: &Viewport, mode: Mode, width: f32) -> usize {
        let pitch = match mode {
            Mode::Candles | Mode::Hollow | Mode::Bars => CANDLE_PITCH,
            Mode::Line | Mode::Signed | Mode::SignedArea | Mode::Area => LINE_PITCH,
        };
        // By the slots asked for: the difference of the edges is off by a
        // rounding that changes with the pan.
        ((pitch * view.visible / f64::from(width.max(1.0))).ceil() as usize).max(1)
    }

    /// What a plot shows of `bars` through `view`, drawn as `onto` says, for
    /// a widget that may draw more than the bars over them, or its bars
    /// another way than they are.
    ///
    /// - `drawn`, when given, is a bar for each of `bars` as it is drawn
    ///   (the Chart's Heikin-Ashi). The tiles and the fitted range are of
    ///   those, merged into the same buckets; the buckets the scene keeps
    ///   ([`Self::buckets`], which the crosshair reads) and the newest
    ///   close it marks stay `bars`' own.
    /// - `also` gets the slots under the plot (the first bar's number and
    ///   the one past the last slot's, which is past the newest bar where
    ///   the plot shows the empty slots after it) and the lowest and
    ///   highest price of the bars drawn there, and gives the lowest and
    ///   highest of what else is drawn on them (the Chart's indicators),
    ///   if anything, which the fitted range makes room for too.
    pub(super) fn build_on(
        bars: &[Candle],
        drawn: Option<&[Candle]>,
        view: &Viewport,
        mode: Mode,
        onto: Onto,
        also: impl FnOnce(usize, usize, (f64, f64)) -> Option<(f64, f64)>,
    ) -> Self {
        let Onto {
            size: (width, height),
            pixels,
            roll,
            shown,
        } = onto;
        let (left, right) = view.window(bars.len());
        let (width, height) = (width.max(1.0), height.max(1.0));
        let capacity = match mode {
            Mode::Candles | Mode::Hollow | Mode::Bars => CANDLE_CAPACITY,
            Mode::Line | Mode::Signed | Mode::SignedArea | Mode::Area => LINE_CAPACITY,
        };
        let bucket = Self::bucket_of(view, mode, width);
        let (from, to) = (left / bucket as f64, right / bucket as f64);
        let total = bars.len().div_ceil(bucket);
        // The buckets a stretch goes over, by its edges.
        let over = |stretch: &Stretch| {
            let (u0, u1) = roll.slots(stretch);
            (u0 / bucket as f64, u1 / bucket as f64)
        };
        let mut held = (from.floor() - 1.0, to.floor() + 2.0);
        for tile in roll.tiles() {
            let (u0, u1) = over(&tile);
            held = (held.0.min(u0.floor() - 1.0), held.1.max(u1.floor() + 2.0));
        }
        for piece in roll.pieces() {
            let (u0, u1) = over(&piece);
            held = (held.0.min(u0.floor()), held.1.max(u1.ceil()));
        }
        let first_bucket = index(held.0).min(total);
        let end = index(held.1).clamp(first_bucket, total);
        // A series' buckets from `first_bucket` to `end`, each merged.
        let bucketed = |series: &[Candle]| -> Vec<Candle> {
            let under = series.chunks(bucket).skip(first_bucket);
            under.take(end - first_bucket).map(merged).collect()
        };
        let buckets = bucketed(bars);
        let newest = (end < total).then(|| merged(&bars[(total - 1) * bucket..]));
        // What is drawn of them, where that is not the bars themselves.
        let redrawn = drawn.map(bucketed);
        let painted = redrawn.as_deref().unwrap_or(&buckets);

        let showing = painted
            .iter()
            .zip(first_bucket..)
            .filter(|(_, at)| (*at as f64) < to && (*at + 1) as f64 > from)
            .map(|(bar, _)| bar);
        let (low, high) = showing.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), bar| {
            (low.min(bar.low), high.max(bar.high))
        });
        let fit = if low <= high {
            let under = (
                index(from.floor()) * bucket,
                (index(to.ceil()) * bucket)
                    .min(bars.len())
                    .max(index(right.ceil())),
            );
            match also(under.0, under.1, (low, high)) {
                Some((lowest, highest)) if lowest <= highest => {
                    Prices::fitting(low.min(lowest), high.max(highest))
                }
                _ => Prices::fitting(low, high),
            }
        } else {
            Prices::fitting(0.0, 0.0)
        };
        let prices = view
            .prices
            .filter(|prices| prices.is_valid())
            .or(shown.filter(|shown| shown.is_near(fit, pixels)))
            .unwrap_or(fit);
        let down = |price: f64| prices.fraction(price).clamp(-FAR, FAR) as f32;

        let tiles = roll
            .tiles()
            .map(|tile| {
                let (u0, u1) = over(&tile);
                let (left, width) = roll.place(&tile);
                // Where the tile's buckets are in `painted`.
                let start = index(u0.floor() - 1.0)
                    .saturating_sub(first_bucket)
                    .min(painted.len());
                let stop = index(u1.floor() + 2.0)
                    .saturating_sub(first_bucket)
                    .clamp(start, painted.len());
                // No number is no point: a line drawn may begin after the
                // series, and end before it.
                let absent = |bar: &&Candle| bar.close.is_nan();
                let held = &painted[start..stop];
                let start = start + held.iter().take_while(absent).count();
                let stop = stop - held.iter().rev().take_while(absent).count();
                let shown = &painted[start..stop.max(start)];
                let shown = &shown[..shown.len().min(capacity)];
                let values = match mode {
                    Mode::Candles | Mode::Hollow | Mode::Bars => shown
                        .iter()
                        .flat_map(|bar| [bar.open, bar.high, bar.low, bar.close])
                        .map(down)
                        .collect(),
                    Mode::Line | Mode::Signed | Mode::SignedArea | Mode::Area => {
                        shown.iter().map(|bar| down(bar.close)).collect()
                    }
                };
                Tile {
                    number: tile.number,
                    left,
                    width,
                    first: (u0 - (first_bucket + start) as f64) as f32,
                    per: (u1 - u0) as f32,
                    count: shown.len(),
                    values,
                }
            })
            .filter(|tile| tile.count > 0)
            .collect();

        Self {
            mode,
            width,
            height,
            bars: bars.len(),
            left,
            right,
            bucket,
            prices,
            fit,
            redrawn: redrawn.is_some(),
            buckets,
            first_bucket,
            newest,
            tiles,
            roll,
            rounding: roll.rounding(left),
            panes: Vec::new(),
            last: bars.last().map(|bar| Last {
                close: bar.close,
                rising: bar.close >= bar.open,
            }),
            figures: None,
            baseline: 0.0,
            ink: None,
        }
        .with_baseline(0.0)
    }

    /// The scene with a signed line colored about `baseline` (the newest
    /// close's mark too); a scene of another mode as it was.
    #[must_use]
    pub fn with_baseline(mut self, baseline: f64) -> Self {
        if self.mode.is_signed() {
            self.baseline = baseline;
            if let Some(last) = &mut self.last {
                last.rising = last.close >= baseline;
            }
        }
        self
    }

    /// The scene without the newest price's tag and what is read of the
    /// newest bar: for bars whose newest says nothing of the market now.
    #[must_use]
    pub fn without_newest(mut self) -> Self {
        self.last = None;
        self.newest = None;
        self
    }

    /// The scene of values that are `figures`.
    #[must_use]
    pub fn with_figures(mut self, figures: Figures) -> Self {
        self.figures = Some(figures);
        self
    }

    /// The scene whose line is drawn in `ink`.
    #[must_use]
    pub fn with_ink(mut self, ink: Option<Role>) -> Self {
        self.ink = ink;
        self
    }

    /// The scene with `panes` under the plot, top to bottom.
    #[must_use]
    pub fn with_panes(mut self, panes: Vec<Pane>) -> Self {
        self.panes = panes;
        self
    }

    /// How many points of panes are under the plot.
    pub fn below(&self) -> f32 {
        self.panes.iter().map(|pane| pane.height).sum()
    }

    /// The pane `y` points down from the plot's top is in.
    pub fn pane_at(&self, y: f32) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.holds(y))
    }

    /// The bars under the plot, by number: the first, and the one past the
    /// last (what [`Self::build_on`] asks a widget about, but for the
    /// empty slots past the newest bar); none without a bar there.
    pub fn bars_shown(&self) -> Option<(usize, usize)> {
        let (first, last) = self.shown()?;
        Some((
            first * self.bucket,
            ((last + 1) * self.bucket).min(self.bars),
        ))
    }

    /// The bucket bar `bar` of the series is in, where the scene has it:
    /// one under the plot or beside it, or the newest.
    pub fn bucket_holding(&self, bar: usize) -> Option<&Candle> {
        let at = bar / self.bucket;
        let held = at
            .checked_sub(self.first_bucket)
            .and_then(|at| self.buckets.get(at));
        held.or_else(|| {
            self.newest
                .as_ref()
                .filter(|_| at + 1 == self.bars.div_ceil(self.bucket))
        })
    }

    /// How wide a bucket is across the plot, in points.
    pub fn pitch(&self) -> f64 {
        self.roll.points(self.bucket)
    }

    /// Where `slot` is across the plot, in points from its left edge.
    pub fn x_of(&self, slot: f64) -> f64 {
        (slot - self.left) / (self.right - self.left) * f64::from(self.width) - self.rounding
    }

    /// The slot `x` points from the plot's left edge.
    pub fn slot_at(&self, x: f64) -> f64 {
        let x = x + self.rounding;
        self.left + x / f64::from(self.width) * (self.right - self.left)
    }

    /// Whether it shows a range that is near the one that fits, and not it.
    pub fn is_held(&self, view: &Viewport) -> bool {
        view.prices.is_none() && self.prices != self.fit
    }

    /// The tile numbered `number`, while the scene has it.
    pub fn tile(&self, number: i64) -> Option<&Tile> {
        self.tiles.iter().find(|tile| tile.number == number)
    }

    /// Where the layers on the bars are ([`super::on_bars`]), in points from
    /// the plot's left edge: all that a pan changes of them.
    pub fn shift(&self) -> f32 {
        self.roll.shift()
    }

    /// The stretches of the bars under the plot a widget draws a canvas
    /// each for, so that a bar that changes draws only its own again.
    pub fn pieces(&self) -> Vec<Stretch> {
        self.roll.pieces().collect()
    }

    /// The plot's own stretch of the bars.
    #[cfg(test)]
    pub fn whole(&self) -> Stretch {
        self.roll.whole()
    }

    /// Where `piece` is on a layer on the bars and how wide it is, in
    /// points.
    pub fn place(&self, piece: &Stretch) -> (f32, f32) {
        self.roll.place(piece)
    }

    /// The buckets a line drawn on `piece` goes through: those whose
    /// middles are on it and the nearest on each side that no line's width
    /// reaches in from.
    pub fn buckets_on(&self, piece: &Stretch) -> std::ops::Range<usize> {
        /// How far from its middle a line may show, in points.
        const REACH: f64 = 1.5;
        let (from, to) = self.roll.slots(piece);
        let bucket = self.bucket as f64;
        // Half a bucket on from a bucket's edge to its middle.
        let out = REACH / self.pitch() + 0.5;
        index((from / bucket - out).floor())..index((to / bucket + out).ceil())
    }

    /// The middle of bucket `at`'s slots, in points from `piece`'s left
    /// edge, and the newest of its bars by its number in the series; past
    /// the newest bar, the last of its slots.
    pub fn end_on(&self, piece: &Stretch, at: usize) -> (f64, usize) {
        let x = (at as f64 + 0.5) * self.bucket as f64;
        let end = (at + 1) * self.bucket;
        let holds_a_bar = at * self.bucket < self.bars;
        let end = if holds_a_bar { end.min(self.bars) } else { end };
        (self.roll.x_on(piece, x), end - 1)
    }

    /// What decides where along a piece of the bars each of them is: the
    /// same however far the plot is panned. How far down the plot a value
    /// is is its scale's, which may follow the bars that show.
    pub fn laid(&self) -> Laid {
        Laid {
            scale: self.roll.scale(),
            bucket: self.bucket,
            bars: self.bars,
        }
    }

    /// Where `price` is down the plot, in points from its top.
    pub fn y_of(&self, price: f64) -> f64 {
        self.prices.fraction(price) * f64::from(self.height)
    }

    /// The price `y` points down the plot.
    pub fn price_at(&self, y: f64) -> f64 {
        self.prices.price_at(y / f64::from(self.height))
    }

    /// The plot's edges in bucket coordinates.
    fn span(&self) -> (f64, f64) {
        (
            self.left / self.bucket as f64,
            self.right / self.bucket as f64,
        )
    }

    /// The bucket numbers that show, first to last; none without a bar
    /// under the plot.
    pub fn shown(&self) -> Option<(usize, usize)> {
        let (from, to) = self.span();
        let first = index(from.floor()).max(self.first_bucket);
        let last =
            index(to.ceil() - 1.0).min((self.first_bucket + self.buckets.len()).checked_sub(1)?);
        (first <= last).then_some((first, last))
    }

    /// Bucket `at`'s middle, in points from the plot's left edge.
    fn middle(&self, at: usize) -> f32 {
        let (from, to) = self.span();
        ((at as f64 + 0.5 - from) / (to - from) * f64::from(self.width) - self.rounding) as f32
    }

    /// The number of the bucket under `x` points from the plot's left
    /// edge, else of the nearest one that shows (as the old crosshair
    /// snapped); none without a bar under the plot.
    fn nearest(&self, x: f32) -> Option<usize> {
        let (first, last) = self.shown()?;
        let (from, to) = self.span();
        let x = f64::from(x) + self.rounding;
        let under = from + x / f64::from(self.width) * (to - from);
        Some(index(under.floor()).clamp(first, last))
    }

    /// The bucket under `x` points from the plot's left edge, else the
    /// nearest one that shows: its middle's x and its bar.
    pub fn bucket_near(&self, x: f32) -> Option<(f32, Candle)> {
        let at = self.nearest(x)?;
        Some((self.middle(at), self.buckets[at - self.first_bucket]))
    }

    /// The newest bar of the bucket [`Self::bucket_near`] finds for `x`
    /// (the one whose close is the bucket's), by its number in the series:
    /// where a widget reads a series of its own beside the bars (an
    /// indicator's value).
    pub fn bar_near(&self, x: f32) -> Option<usize> {
        let at = self.nearest(x)?;
        Some(((at + 1) * self.bucket).min(self.bars) - 1)
    }

    /// The middle of bucket `at`'s slots, in points from the plot's left
    /// edge, and the newest of its bars by its number in the series; none
    /// for a bucket the scene has no bar of. The buckets it has are
    /// [`Self::first_bucket`] and the ones after it, as many as
    /// [`Self::buckets`].
    pub fn bucket_end(&self, at: usize) -> Option<(f64, usize)> {
        let held = self.first_bucket..self.first_bucket + self.buckets.len();
        held.contains(&at).then(|| {
            (
                self.x_of((at as f64 + 0.5) * self.bucket as f64),
                ((at + 1) * self.bucket).min(self.bars) - 1,
            )
        })
    }

    /// Up to `marks` bars spread evenly over the ones that show, for the
    /// time axis to name (the old axis' label slots): each one's middle x
    /// and open time, left to right, none twice.
    pub fn time_marks(&self, marks: usize) -> Vec<(f32, f64)> {
        let Some((first, last)) = self.shown() else {
            return Vec::new();
        };
        let mut picked: Vec<usize> = (0..marks)
            .map(|mark| {
                let along = mark as f64 / (marks.max(2) - 1) as f64;
                first + ((last - first) as f64 * along).round() as usize
            })
            .collect();
        picked.dedup();
        picked
            .into_iter()
            .map(|at| (self.middle(at), self.buckets[at - self.first_bucket].time))
            .collect()
    }
}

/// A bucket number from a coordinate: nothing is before the first.
fn index(coordinate: f64) -> usize {
    coordinate.max(0.0) as usize
}

/// The bars of one bucket as one: the first's time and open, the highest
/// high, the lowest low, the last's close, their volumes summed.
fn merged(bars: &[Candle]) -> Candle {
    let mut bucket = bars[0];
    for bar in &bars[1..] {
        bucket.high = bucket.high.max(bar.high);
        bucket.low = bucket.low.min(bar.low);
        // The line drawn may end within the bucket.
        if !bar.close.is_nan() {
            bucket.close = bar.close;
        }
        bucket.volume = match (bucket.volume, bar.volume) {
            (Some(sum), Some(more)) => Some(sum + more),
            (sum, more) => sum.or(more),
        };
    }
    bucket
}
