//! What the chart computes from its bars and draws over them or in a pane
//! under them ([`Indicator`]): a simple moving average, an exponential
//! one, a triple exponential one, Bollinger Bands, Donchian Channels, a
//! volume-weighted average price, Supertrend, Keltner Channels, a Hull
//! moving average, the Ichimoku Cloud, a volume-weighted average price
//! anchored to a moment, Volume and the relative strength index, each
//! added from the menu that the badge beside the plot's header opens.
//!
//! An indicator is a kind ([`Kind`]), the numbers it is computed with (its
//! kind's [`Input`]s: a length, a multiplier, a period), a color, whether
//! it shows, where it is drawn ([`Placement`]) and, for a kind that is
//! anchored ([`Kind::anchored`]), the time it is computed from, which is
//! picked on the plot ([`pick`]). It is the chart's, not a market's: it is computed
//! from the bars of whatever the chart charts, candles or ticks (their
//! closes, for a channel or a trend their highs and lows too, and for a
//! volume-weighted average what traded in them). Indicators are
//! saved in the chart's settings (`indicators`) in the order they were
//! added, which is the order the legend lists them in and the layer draws
//! them in (later ones over earlier ones).
//!
//! Where one is drawn ([`Placement`]) starts as its kind's
//! ([`Kind::placement`]: over the bars, but for the relative strength
//! index) and is changed in its settings. Over the bars, one whose values
//! are prices is on the bars' scale, which makes room for it; another
//! (Volume, the index) stands along the bottom fifth of the plot's area on
//! a scale of its own. Below, each has a pane of its own under the plot
//! ([`crate::widgets::common::plot`]'s panes, top to bottom in the order
//! added) with its own scale: an index's bounds, else what fits what shows
//! of it. Each pane has its indicator's row of the legend in its top left
//! corner, and its divider is dragged to make it taller or shorter. What
//! is not its kind's placement, and a pane's height once dragged, are
//! saved with the indicator (`placement`, `height`).
//!
//! Its parts:
//!
//! - [`series`]: an indicator's lines over a series ([`Line`], which may
//!   be displaced in time) and every indicator's ([`Computed`]), which the
//!   chart's session computes when a bar or an indicator changes, the
//!   areas between lines a kind has filled ([`Fill`]) and what one says
//!   about its lines ([`Note`]);
//! - one module a kind ([`sma`], [`ema`], [`tema`], [`bands`],
//!   [`donchian`], [`vwap`], [`supertrend`], [`keltner`], [`hull`],
//!   [`ichimoku`], [`avwap`], [`volume`], [`rsi`]): what it computes;
//! - [`layer`]: the canvas over the plot and its panes the fills, the
//!   lines and the columns are painted on;
//! - [`legend`]: a row an indicator, under the plot's header or in its
//!   pane (its name, its values at the bar under the pointer, what it
//!   says about them, and its controls: hiding it, its settings, removing
//!   it);
//! - [`panel`]: an indicator's settings (its inputs, its anchor, its
//!   color and where it is drawn);
//! - [`menu`]: the badge beside the header, and the menu of kinds it
//!   opens;
//! - [`pick`]: picking the bar an anchored indicator starts at, on the
//!   plot.
//!
//! A new kind is its module with what it computes, its variant in [`Kind`]
//! and its place in [`Kind::ALL`] (which the menu lists and a saved id is
//! looked up in), and an arm in each of the per-kind functions. The
//! compiler asks for one in [`Kind::id`], [`Kind::label`], [`Kind::name`],
//! [`Kind::inputs`] and [`Indicator::over`] (its lines and what it says).
//! The rest answer for most kinds with a default arm or a `matches!`, so a
//! kind left out of them still compiles: [`Kind::fills`],
//! [`Kind::anchored`], [`Kind::colored`], [`Kind::placement`],
//! [`Kind::priced`], [`Kind::bounds`], [`Kind::guides`],
//! [`Kind::columns`] and [`Kind::text`]. Nothing checks [`Kind::ALL`]
//! either. The menu, the legend, the settings, the layer and the chart's
//! settings take it from there.

mod avwap;
mod bands;
mod donchian;
mod ema;
mod hull;
mod ichimoku;
mod keltner;
mod layer;
mod legend;
mod menu;
mod panel;
mod pick;
mod rsi;
mod series;
mod sma;
mod supertrend;
mod tema;
mod volume;
mod vwap;

use nsh_core::{element::ImageSrc, prelude::*};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

#[cfg(test)]
pub(crate) use self::layer::{Ink, Laid, levels, paint};
pub(crate) use self::{
    layer::layer,
    legend::{legend, legend_height, pane_legends},
    menu::{BADGE_WIDTH, badge},
    pick::{Pick, Picker},
    series::{Computed, Fill, Line, Note},
};
use super::ChartSettings;
use crate::{
    data::ferris::Candle,
    format::price_text,
    link::LinkColor,
    widgets::{
        TabContext,
        common::plot::{self, Pane, Prices, Scale, Scene},
    },
};

/// How much of the plot's area's height one on a scale of its own takes
/// over the bars, along the area's bottom: short enough to leave the bars
/// free.
const STRIP: f32 = 0.2;

/// Where an indicator is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Placement {
    /// Over the bars: on their prices where its values are prices, else
    /// along the bottom of the plot's area on a scale of its own.
    Over,
    /// In a pane of its own under the plot, on a scale of its own.
    Below,
}

impl Placement {
    pub const ALL: [Self; 2] = [Self::Over, Self::Below];

    /// What settings save it as.
    pub fn id(self) -> &'static str {
        match self {
            Self::Over => "overlay",
            Self::Below => "pane",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|placement| placement.id() == id)
    }

    /// What an indicator's settings call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Over => "Over bars",
            Self::Below => "Pane below",
        }
    }
}

/// The colors an indicator can be drawn in, in the order new ones take
/// them: the theme's five that stay told apart (the link colors'), the
/// ones candles are seldom drawn in first.
pub(crate) const COLORS: [LinkColor; 5] = [
    LinkColor::Yellow,
    LinkColor::Blue,
    LinkColor::Orange,
    LinkColor::Green,
    LinkColor::Red,
];

/// A number an indicator is computed with (its length, a multiplier): what
/// it is called, what it starts as, and the values it takes, every `step`
/// from `least` to `most`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Input {
    /// What settings save it as, and what its field's test id ends with.
    pub id: &'static str,
    pub label: &'static str,
    pub default: f64,
    pub least: f64,
    pub most: f64,
    pub step: f64,
    /// What its values are called, the least first, where they are choices
    /// and not amounts (a period): none for an amount.
    pub names: &'static [&'static str],
}

impl Input {
    /// How many bars a value is computed from.
    const LENGTH: Self = Self {
        id: "length",
        label: "Length",
        default: 20.0,
        least: 1.0,
        most: 500.0,
        step: 1.0,
        names: &[],
    };

    /// How many standard deviations a band is from its basis.
    const DEVIATIONS: Self = Self {
        id: "mult",
        label: "StdDev",
        default: 2.0,
        least: 0.5,
        most: 5.0,
        step: 0.5,
        names: &[],
    };

    /// How many bars a trend's average true range is taken over.
    const RANGE_LENGTH: Self = Self {
        id: "length",
        label: "ATR Length",
        default: 10.0,
        least: 1.0,
        most: 500.0,
        step: 1.0,
        names: &[],
    };

    /// How many average true ranges a trend's line is from its bars'
    /// middle.
    const FACTOR: Self = Self {
        id: "factor",
        label: "Factor",
        default: 3.0,
        least: 0.5,
        most: 10.0,
        step: 0.5,
        names: &[],
    };

    /// How many changes between closes a strength index is taken over.
    const INDEX_LENGTH: Self = Self {
        id: "length",
        label: "Length",
        default: 14.0,
        least: 2.0,
        most: 500.0,
        step: 1.0,
        names: &[],
    };

    /// The period a volume-weighted average starts over with: one of
    /// [`vwap::PERIODS`], by its number.
    const ANCHOR: Self = Self {
        id: "anchor",
        label: "Anchor",
        default: 0.0,
        least: 0.0,
        most: (vwap::PERIODS.len() - 1) as f64,
        step: 1.0,
        names: &vwap::PERIODS,
    };

    /// How many bars a Hull moving average is over.
    const HULL_LENGTH: Self = Self {
        default: 9.0,
        ..Self::LENGTH
    };

    /// How many average true ranges a channel's band is from its basis.
    const RANGES: Self = Self {
        id: "mult",
        label: "Multiplier",
        default: 2.0,
        least: 0.5,
        most: 10.0,
        step: 0.5,
        names: &[],
    };

    /// How many bars a channel's average true range is taken over, where
    /// its basis has a length of its own.
    const BAND_RANGE_LENGTH: Self = Self {
        id: "atr",
        ..Self::RANGE_LENGTH
    };

    /// How many bars the Ichimoku Cloud's conversion line, its base line
    /// and its leading span B are each midway of, and how many its spans
    /// are displaced by.
    const CONVERSION: Self = Self {
        id: "conversion",
        label: "Conversion",
        default: 9.0,
        ..Self::LENGTH
    };
    const BASE: Self = Self {
        id: "base",
        label: "Base",
        default: 26.0,
        ..Self::LENGTH
    };
    const SPAN: Self = Self {
        id: "span",
        label: "Span B",
        default: 52.0,
        ..Self::LENGTH
    };
    const DISPLACEMENT: Self = Self {
        id: "displacement",
        label: "Displacement",
        default: 26.0,
        most: 200.0,
        ..Self::LENGTH
    };

    /// `value` as one it takes: the nearest of its steps within its range,
    /// and what it starts as for what is no number.
    pub fn fit(&self, value: f64) -> f64 {
        if !value.is_finite() {
            return self.default;
        }
        let steps = ((value.clamp(self.least, self.most) - self.least) / self.step).round();
        (self.least + steps * self.step).min(self.most)
    }

    /// Whether its values are whole amounts: typed in a number field, where
    /// another's (and a choice's) are picked from a list.
    pub fn whole(&self) -> bool {
        self.names.is_empty() && self.least.fract() == 0.0 && self.step.fract() == 0.0
    }

    /// Every value it takes, the least first.
    pub fn values(&self) -> impl Iterator<Item = f64> {
        let (least, step) = (self.least, self.step);
        let steps = ((self.most - least) / step).floor() as usize;
        (0..=steps).map(move |at| least + at as f64 * step)
    }

    /// A value of it as it is written (`20`, `2.5`), a choice by its name
    /// (`Week`).
    pub fn text(&self, value: f64) -> String {
        if let Some(name) = self.names.get(value as usize) {
            return (*name).to_owned();
        }
        let written = format!("{value:.2}");
        let written = written.trim_end_matches('0').trim_end_matches('.');
        written.to_owned()
    }

    /// What settings save `value` as where it is a choice: its name in
    /// lower case (`week`); none for an amount.
    fn saved(&self, value: f64) -> Option<String> {
        let name = self.names.get(value as usize)?;
        Some(name.to_ascii_lowercase())
    }

    /// The value saved as `saved`: a choice by its name, in either case,
    /// and otherwise a number; none for what is neither.
    fn read(&self, saved: &Value) -> Option<f64> {
        let named = saved.as_str().and_then(|name| {
            let known = self.names.iter();
            let mut known = known.map(|known| known.eq_ignore_ascii_case(name));
            Some(known.position(|same| same)? as f64)
        });
        named.or_else(|| saved.as_f64())
    }
}

/// The kinds of indicator, in the order the menu lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// The closes' simple moving average.
    Sma,
    /// Their exponential moving average, in which the newest weigh the
    /// most.
    Ema,
    /// Their triple exponential moving average, which lags them less.
    Tema,
    /// Bollinger Bands: their simple moving average, and a band above and
    /// below it some standard deviations away.
    Bands,
    /// Donchian Channels: the highest high and the lowest low of the last
    /// bars, and the price midway between them.
    Donchian,
    /// The volume-weighted average price: what a unit traded cost on
    /// average since its period began.
    Vwap,
    /// Supertrend: a line some average true ranges from the bars, under
    /// them while they rise and over them while they fall.
    Supertrend,
    /// Keltner Channels: their exponential moving average, and a band
    /// above and below it some average true ranges away.
    Keltner,
    /// The Hull moving average: a weighted one that keeps up with them.
    Hull,
    /// The Ichimoku Cloud: the middles of the last bars' highs and lows
    /// over three lengths, two of them displaced ahead with the area
    /// between them filled, and the closes displaced back.
    Ichimoku,
    /// The anchored volume-weighted average price: what a unit traded
    /// cost on average since a moment the user picked.
    Avwap,
    /// What traded in each bar, a column a bar in the color of its rise or
    /// fall.
    Volume,
    /// The relative strength index: how much of the closes' recent
    /// movement was upward, from 0 to 100.
    Rsi,
}

impl Kind {
    pub const ALL: [Self; 13] = [
        Self::Sma,
        Self::Ema,
        Self::Tema,
        Self::Bands,
        Self::Donchian,
        Self::Vwap,
        Self::Supertrend,
        Self::Keltner,
        Self::Hull,
        Self::Ichimoku,
        Self::Avwap,
        Self::Volume,
        Self::Rsi,
    ];

    /// What settings save it as, and what its menu row's test id ends
    /// with.
    pub fn id(self) -> &'static str {
        match self {
            Self::Sma => "sma",
            Self::Ema => "ema",
            Self::Tema => "tema",
            Self::Bands => "bb",
            Self::Donchian => "donchian",
            Self::Vwap => "vwap",
            Self::Supertrend => "supertrend",
            Self::Keltner => "kc",
            Self::Hull => "hma",
            Self::Ichimoku => "ichimoku",
            Self::Avwap => "avwap",
            Self::Volume => "volume",
            Self::Rsi => "rsi",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// Its short name, which starts its row of the legend (`EMA 20`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Sma => "SMA",
            Self::Ema => "EMA",
            Self::Tema => "TEMA",
            Self::Bands => "BB",
            Self::Donchian => "DC",
            Self::Vwap => "VWAP",
            Self::Supertrend => "ST",
            Self::Keltner => "KC",
            Self::Hull => "HMA",
            Self::Ichimoku => "Ichimoku",
            Self::Avwap => "AVWAP",
            Self::Volume => "Vol",
            Self::Rsi => "RSI",
        }
    }

    /// Its whole name, which the menu lists it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sma => "Simple Moving Average",
            Self::Ema => "Exponential Moving Average",
            Self::Tema => "Triple Exponential Moving Average",
            Self::Bands => "Bollinger Bands",
            Self::Donchian => "Donchian Channels",
            Self::Vwap => "Volume Weighted Average Price",
            Self::Supertrend => "Supertrend",
            Self::Keltner => "Keltner Channels",
            Self::Hull => "Hull Moving Average",
            Self::Ichimoku => "Ichimoku Cloud",
            Self::Avwap => "Anchored VWAP",
            Self::Volume => "Volume",
            Self::Rsi => "Relative Strength Index",
        }
    }

    /// What one is computed with, in the order its row names their values
    /// and its settings list them; none for a kind that is computed with
    /// nothing, or with its anchor alone.
    pub fn inputs(self) -> &'static [Input] {
        match self {
            Self::Sma | Self::Ema | Self::Tema | Self::Donchian => &[Input::LENGTH],
            Self::Bands => &[Input::LENGTH, Input::DEVIATIONS],
            Self::Vwap => &[Input::ANCHOR],
            Self::Supertrend => &[Input::RANGE_LENGTH, Input::FACTOR],
            Self::Keltner => &[Input::LENGTH, Input::RANGES, Input::BAND_RANGE_LENGTH],
            Self::Hull => &[Input::HULL_LENGTH],
            Self::Ichimoku => &[
                Input::CONVERSION,
                Input::BASE,
                Input::SPAN,
                Input::DISPLACEMENT,
            ],
            Self::Avwap => &[],
            Self::Volume => &[],
            Self::Rsi => &[Input::INDEX_LENGTH],
        }
    }

    /// The areas between its lines that are filled, each by the numbers
    /// of its two lines: none for most.
    pub fn fills(self) -> &'static [Fill] {
        match self {
            Self::Ichimoku => &ichimoku::FILLS,
            _ => &[],
        }
    }

    /// Whether one is computed from a moment the user picks (its anchor),
    /// which is saved with it.
    pub fn anchored(self) -> bool {
        matches!(self, Self::Avwap)
    }

    /// Whether one is drawn in a color of its own, which its settings
    /// pick: a trend's line and what traded are in the bars' colors
    /// instead.
    pub fn colored(self) -> bool {
        !matches!(self, Self::Supertrend | Self::Volume)
    }

    /// Where one is drawn until its settings say otherwise.
    pub fn placement(self) -> Placement {
        match self {
            Self::Rsi => Placement::Below,
            _ => Placement::Over,
        }
    }

    /// Whether its values are prices, which over the bars are on the
    /// bars' scale; another's are on a scale of its own wherever it is.
    pub fn priced(self) -> bool {
        !matches!(self, Self::Volume | Self::Rsi)
    }

    /// The lowest and highest value one takes, where it has bounds that
    /// are its scale; none for one whose scale fits what shows of it.
    pub fn bounds(self) -> Option<(f64, f64)> {
        matches!(self, Self::Rsi).then_some(rsi::RANGE)
    }

    /// The values marked across its scale (levels it is read against).
    pub fn guides(self) -> &'static [f64] {
        match self {
            Self::Rsi => &rsi::GUIDES,
            _ => &[],
        }
    }

    /// The value of a bucket of the plot one draws as the bucket's column
    /// (none where the bucket has none), where it draws a column a bucket
    /// and no line.
    pub fn columns(self) -> Option<fn(&Candle) -> Option<f64>> {
        matches!(self, Self::Volume).then_some(volume::of)
    }

    /// How one of its values is written, in the legend and on a pane's
    /// axis.
    pub fn text(self) -> fn(f64) -> String {
        match self {
            Self::Volume => volume::text,
            Self::Rsi => rsi::text,
            _ => price_text,
        }
    }
}

/// One indicator on a chart: its kind, a value an input of its kind (in
/// their order), its color, whether it is hidden, where it is drawn, the
/// share of the plot's height its pane takes when it is drawn in one, and
/// its anchor where its kind has one. Its values are numbers its inputs
/// take ([`Input::fit`] makes no other, [`plot::share`] no other share)
/// and its anchor is a number, so two indicators are equal or they are
/// not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Indicator {
    kind: Kind,
    inputs: Vec<f64>,
    color: LinkColor,
    hidden: bool,
    placement: Placement,
    share: f32,
    /// The time (Unix seconds, as a bar's) it is computed from, where its
    /// kind is anchored ([`Kind::anchored`]) and one was picked.
    anchor: Option<f64>,
}

impl Eq for Indicator {}

impl Indicator {
    /// A `kind` as one starts: its inputs at what they start as, showing,
    /// in the first of [`COLORS`] none of `others` (the chart's other
    /// indicators) is drawn in, or once they are all taken the one after
    /// the last's. One that is not drawn in its color takes none from the
    /// others.
    pub fn new(kind: Kind, others: &[Self]) -> Self {
        let taken = |color: &LinkColor| {
            let mut drawn = others.iter().filter(|other| other.kind.colored());
            drawn.any(|other| other.color == *color)
        };
        let color = COLORS
            .into_iter()
            .find(|color| !taken(color))
            .unwrap_or(COLORS[others.len() % COLORS.len()]);
        Self {
            kind,
            inputs: kind.inputs().iter().map(|input| input.default).collect(),
            color,
            hidden: false,
            placement: kind.placement(),
            share: plot::DEFAULT_SHARE,
            anchor: None,
        }
    }

    /// Where it is drawn.
    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// The share of the plot's height its pane takes, when it has one.
    pub fn share(&self) -> f32 {
        self.share
    }

    pub fn with_placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// It with its pane taking `share` of the plot's height, as far as a
    /// pane goes.
    pub fn with_share(mut self, share: f32) -> Self {
        self.share = plot::share(share);
        self
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// A value an input of its kind, in their order.
    pub fn inputs(&self) -> &[f64] {
        &self.inputs
    }

    pub fn color(&self) -> LinkColor {
        self.color
    }

    /// Whether it is kept off the plot: it stays in the legend.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// The time it is computed from: none for a kind without an anchor,
    /// and until one is picked.
    pub fn anchor(&self) -> Option<f64> {
        self.anchor
    }

    /// It computed from `time` (Unix seconds); as it was for a kind
    /// without an anchor, and for what is no time.
    pub fn with_anchor(mut self, time: f64) -> Self {
        if self.kind.anchored() && time.is_finite() {
            self.anchor = Some(time);
        }
        self
    }

    /// What the legend calls it: its kind and its inputs (`EMA 20`,
    /// `BB 20 2`).
    pub fn title(&self) -> String {
        let inputs = self.kind.inputs().iter().zip(&self.inputs);
        inputs.fold(self.kind.label().to_owned(), |title, (input, value)| {
            format!("{title} {}", input.text(*value))
        })
    }

    /// It with the input `at` of its kind at `value`, as the input takes
    /// it.
    pub fn with_input(mut self, at: usize, value: f64) -> Self {
        if let (Some(input), Some(held)) = (self.kind.inputs().get(at), self.inputs.get_mut(at)) {
            *held = input.fit(value);
        }
        self
    }

    pub fn with_color(mut self, color: LinkColor) -> Self {
        self.color = color;
        self
    }

    pub fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Its lines over `bars` (oldest first), and what it says about them
    /// beside their values: why it shows nothing (`ticks` says the bars
    /// are a tick chart's points, of which some show nothing), or where
    /// its lines start. No line and nothing said while it is hidden; most
    /// say nothing.
    pub fn over(&self, bars: &[Candle], ticks: bool) -> (Vec<Line>, Option<Note>) {
        if self.hidden {
            return (Vec::new(), None);
        }
        let closes = || bars.iter().map(|bar| bar.close).collect::<Vec<f64>>();
        // One value an input, whole where the input is: `new`, `read` and
        // `with_input` make no other. The first is a length, but for the
        // kind that has a period; a kind with none computes with none.
        let whole = |at: usize| self.inputs.get(at).map_or(1, |value| *value as usize);
        let first = self.inputs.first().copied().unwrap_or_default();
        let length = whole(0);
        let lines = match self.kind {
            Kind::Sma => vec![sma::line(&closes(), length)],
            Kind::Ema => vec![ema::line(&closes(), length)],
            Kind::Tema => vec![tema::line(&closes(), length)],
            Kind::Bands => bands::lines(&closes(), length, self.inputs[1]),
            Kind::Donchian => donchian::lines(bars, length),
            Kind::Vwap => vec![vwap::line(bars, vwap::Period::of(first))],
            Kind::Supertrend => vec![supertrend::line(bars, length, self.inputs[1])],
            Kind::Keltner => keltner::lines(bars, length, whole(2), self.inputs[1]),
            Kind::Hull => vec![hull::line(&closes(), length)],
            Kind::Ichimoku => ichimoku::lines(bars, length, whole(1), whole(2), whole(3)),
            Kind::Avwap => return avwap::over(bars, self.anchor),
            // Read from the plot's buckets, not computed.
            Kind::Volume => return (Vec::new(), volume::note(bars, ticks)),
            Kind::Rsi => vec![rsi::line(&closes(), length)],
        };
        (lines, None)
    }

    /// Its lines over `bars` (oldest first), a series of bars.
    #[cfg(test)]
    pub fn lines(&self, bars: &[Candle]) -> Vec<Line> {
        self.over(bars, false).0
    }

    /// What it says about its lines over `bars` (oldest first), a series
    /// of bars.
    #[cfg(test)]
    pub fn note(&self, bars: &[Candle]) -> Option<Note> {
        self.over(bars, false).1
    }

    /// The indicator saved as `saved`; none for a kind Lattice does not
    /// know. An input that is missing or no number is what it starts as,
    /// one its input does not take the nearest it does, a color Lattice
    /// does not know the first, a placement that is missing (every
    /// indicator saved before there were panes) or unknown its kind's, and
    /// an anchor (`from`) that is missing or no time none.
    fn read(saved: &Value) -> Option<Self> {
        let kind = Kind::from_id(saved.get("type")?.as_str()?)?;
        let number = |input: &Input| saved.get(input.id).and_then(|value| input.read(value));
        let color = saved.get("color").and_then(Value::as_str);
        Some(Self {
            kind,
            inputs: kind
                .inputs()
                .iter()
                .map(|input| number(input).map_or(input.default, |value| input.fit(value)))
                .collect(),
            color: color.and_then(LinkColor::from_id).unwrap_or(COLORS[0]),
            hidden: saved.get("hidden").and_then(Value::as_bool) == Some(true),
            placement: saved
                .get("placement")
                .and_then(Value::as_str)
                .and_then(Placement::from_id)
                .unwrap_or_else(|| kind.placement()),
            share: saved
                .get("height")
                .and_then(Value::as_f64)
                .map_or(plot::DEFAULT_SHARE, |share| plot::share(share as f32)),
            anchor: (kind.anchored())
                .then(|| saved.get("from").and_then(Value::as_f64))
                .flatten()
                .filter(|time| time.is_finite()),
        })
    }

    /// The indicators saved as the list `saved`, leaving out what is none.
    pub fn read_all(saved: Option<&Value>) -> Vec<Self> {
        let saved = saved.and_then(Value::as_array);
        saved.map_or_else(Vec::new, |all| all.iter().filter_map(Self::read).collect())
    }
}

/// Saved as its kind (`type`), each input under its id (a whole one as a
/// whole number, a choice as its name), its color's id, `hidden` while it
/// is, its `placement` where that is not its kind's, its pane's `height`
/// (the share of the plot's it takes) once that was changed, and its
/// anchor (`from`, Unix seconds) once it has one.
impl Serialize for Indicator {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut saved = serializer.serialize_map(None)?;
        saved.serialize_entry("type", self.kind.id())?;
        for (input, value) in self.kind.inputs().iter().zip(&self.inputs) {
            if let Some(name) = input.saved(*value) {
                saved.serialize_entry(input.id, &name)?;
            } else if input.whole() {
                saved.serialize_entry(input.id, &(*value as u64))?;
            } else {
                saved.serialize_entry(input.id, value)?;
            }
        }
        saved.serialize_entry("color", self.color.id())?;
        if self.hidden {
            saved.serialize_entry("hidden", &true)?;
        }
        if self.placement != self.kind.placement() {
            saved.serialize_entry("placement", self.placement.id())?;
        }
        if self.share != plot::DEFAULT_SHARE {
            // To the thousandth it is kept to, not as an `f32` widens.
            let share = (f64::from(self.share) * 1_000.0).round() / 1_000.0;
            saved.serialize_entry("height", &share)?;
        }
        if let Some(anchor) = self.anchor {
            saved.serialize_entry("from", &anchor)?;
        }
        saved.end()
    }
}

/// The values `indicator` shows on a scale of its own on `scene`'s plot
/// (`lines` being its, and `note` what it says about them): its kind's
/// bounds, else what fits what shows of it, columns from nothing up, and
/// lines with what they reach displaced into the empty slots the plot
/// shows past the newest bar; none while nothing of it shows (it is
/// hidden, or says why it shows nothing).
fn range(
    indicator: &Indicator,
    lines: &[Line],
    scene: &Scene,
    note: Option<Note>,
) -> Option<Prices> {
    if indicator.hidden() || matches!(note, Some(Note::Says(_))) {
        return None;
    }
    let kind = indicator.kind();
    if let Some((low, high)) = kind.bounds() {
        return Some(Prices { low, high });
    }
    if let Some(of) = kind.columns() {
        let (first, last) = scene.shown()?;
        let shown = &scene.buckets[first - scene.first_bucket..=last - scene.first_bucket];
        let most = shown.iter().filter_map(of).reduce(f64::max)?;
        // The tallest a little under the top.
        let high = if most > 0.0 { most * 1.08 } else { 1.0 };
        return Some(Prices { low: 0.0, high });
    }
    let (from, to) = scene.bars_shown()?;
    let to = to.max(scene.right.ceil() as usize);
    let reaches = lines.iter().filter_map(|line| line.reach(from, to));
    let (low, high) =
        reaches.reduce(|(low, high), (lowest, highest)| (low.min(lowest), high.max(highest)))?;
    Some(Prices::fitting(low, high))
}

/// `indicator`'s scale of its own on `scene`'s plot, as a pane shows it.
fn scale(
    indicator: &Indicator,
    lines: &[Line],
    scene: &Scene,
    note: Option<Note>,
) -> Option<Scale> {
    Some(Scale {
        values: range(indicator, lines, scene, note)?,
        marks: indicator.kind().guides(),
        text: indicator.kind().text(),
    })
}

/// What each pane of the chart shows on `scene`'s plot, top to bottom: the
/// scale of each of `computed`'s indicators that is drawn below, in their
/// order. What the session gives the plot with each scene.
pub(crate) fn scales(computed: &Computed, scene: &Scene) -> Vec<Option<Scale>> {
    let below = computed
        .each()
        .filter(|(indicator, _, _)| indicator.placement() == Placement::Below);
    below
        .map(|(indicator, lines, note)| scale(indicator, lines, scene, note))
        .collect()
}

/// The share of the plot's height each pane of a chart with `indicators`
/// takes, top to bottom: one each of them that is drawn below.
pub(crate) fn shares(indicators: &[Indicator]) -> Vec<f32> {
    let below = indicators
        .iter()
        .filter(|indicator| indicator.placement() == Placement::Below);
    below.map(Indicator::share).collect()
}

/// Which of `indicators` are drawn at `placement`, by their numbers.
pub(crate) fn placed(indicators: &[Indicator], placement: Placement) -> Vec<usize> {
    let all = indicators.iter().enumerate();
    all.filter(|(_, indicator)| indicator.placement() == placement)
        .map(|(at, _)| at)
        .collect()
}

/// Where each of `computed`'s indicators is drawn on `scene`'s plot, in
/// their order, as the pane it is drawn on (in points down from the plot's
/// area's top): one drawn below its pane of the scene, one over the bars
/// the area itself on the bars' prices, or on a scale of its own the strip
/// along the area's bottom. None where it has nowhere yet, or nothing to
/// show.
fn grounds<'a>(
    computed: &'a Computed,
    scene: &'a Scene,
) -> impl Iterator<Item = (&'a Indicator, &'a [Line], Option<Pane>)> {
    let mut panes = scene.panes.iter();
    computed.each().map(move |(indicator, lines, note)| {
        let ground = match indicator.placement() {
            Placement::Below => panes.next().cloned(),
            Placement::Over if indicator.kind().priced() => Some(Pane {
                top: 0.0,
                height: scene.height,
                scale: Some(Scale {
                    values: scene.prices,
                    marks: &[],
                    text: price_text,
                }),
            }),
            Placement::Over => {
                let height = (scene.height * STRIP).round();
                Some(Pane {
                    top: scene.height - height,
                    height,
                    scale: scale(indicator, lines, scene, note),
                })
            }
        };
        (indicator, lines, ground)
    })
}

/// What an indicator's row says of its values.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Said {
    pub text: String,
    /// Whether the bar the values are of rose (a trend's side of the
    /// bars, a column's color); none for values in the indicator's color.
    pub rising: Option<bool>,
}

/// What the row of `indicator` (the settings' number `at`) says on
/// `scene`'s plot with the pointer `x` points from its left edge, or off
/// it: each of its lines' values at the bar under the pointer, else at the
/// newest; for one with columns the bucket's there. None while it is
/// hidden or not computed yet, for one with columns while it says why it
/// shows nothing, and off the plot while the newest bar is not the market's
/// now ([`Scene::without_newest`]).
pub(crate) fn said(
    computed: &Computed,
    at: usize,
    indicator: &Indicator,
    scene: &Scene,
    x: Option<f32>,
) -> Option<Said> {
    const NO_VALUE: &str = "--";
    let lines = computed.lines_of(at, indicator)?;
    if indicator.hidden() {
        return None;
    }
    let text = indicator.kind().text();
    // Bars that are not the market now have a value under the pointer alone.
    let newest = scene.last.and(computed.bars().checked_sub(1));
    if let Some(of) = indicator.kind().columns() {
        if computed.note_of(at, indicator).is_some() {
            return None;
        }
        let under = x.and_then(|x| scene.bucket_near(x));
        let bucket = match under {
            Some((_, bucket)) => bucket,
            None => *scene.bucket_holding(newest?)?,
        };
        return Some(Said {
            text: of(&bucket).map_or_else(|| NO_VALUE.to_owned(), text),
            rising: Some(bucket.close >= bucket.open),
        });
    }
    let bar = x.and_then(|x| scene.bar_near(x)).or(newest)?;
    let values = lines
        .iter()
        .map(|line| line.at(bar).map_or_else(|| NO_VALUE.to_owned(), text));
    Some(Said {
        text: values.collect::<Vec<_>>().join("  "),
        rising: lines.first().and_then(|line| line.rising_at(bar)),
    })
}

/// Saves the chart of `tab` with its indicator `at` as `change` makes it,
/// or without it when `change` makes none.
fn change(
    tab: &TabContext<ChartSettings>,
    at: usize,
    change: impl FnOnce(Indicator) -> Option<Indicator>,
) {
    let settings = tab.settings.get_untracked();
    let mut indicators = settings.indicators().to_vec();
    let Some(held) = indicators.get(at).cloned() else {
        return;
    };
    match change(held) {
        Some(next) => indicators[at] = next,
        None => {
            indicators.remove(at);
        }
    }
    tab.save(&settings.with_indicators(indicators));
}

/// Saves the chart of `tab` with its pane `pane` (by its number, top to
/// bottom) taking `share` of the plot's height: what dragging the pane's
/// divider does.
pub(crate) fn resize(tab: &TabContext<ChartSettings>, pane: usize, share: f32) {
    let below = tab
        .settings
        .with_untracked(|settings| placed(settings.indicators(), Placement::Below));
    if let Some(at) = below.get(pane) {
        change(tab, *at, |indicator| Some(indicator.with_share(share)));
    }
}

/// The icon `markup` gives (an SVG's, tracked), `side` points across.
fn icon(markup: impl Fn() -> &'static str + 'static, side: f32) -> View {
    view()
        .size(px(side))
        .flex_none()
        .child(svg(move || ImageSrc::svg_markup(markup())).size_full())
}
