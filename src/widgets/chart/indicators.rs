//! What the chart computes from its bars and draws over them
//! ([`Indicator`]): a simple moving average, an exponential one, a triple
//! exponential one, Bollinger Bands, Donchian Channels, a volume-weighted
//! average price, Supertrend, Keltner Channels, a Hull moving average, the
//! Ichimoku Cloud and a volume-weighted average price anchored to a
//! moment, each added from the menu that the badge beside the plot's
//! header opens.
//!
//! An indicator is a kind ([`Kind`]), the numbers it is computed with (its
//! kind's [`Input`]s: a length, a multiplier, a period), a color, whether
//! it shows and, for a kind that is anchored ([`Kind::anchored`]), the
//! time it is computed from, which is picked on the plot ([`pick`]). It is the chart's, not a market's: it is computed
//! from the bars of whatever the chart charts, candles or ticks (their
//! closes, for a channel or a trend their highs and lows too, and for a
//! volume-weighted average what traded in them). Indicators are
//! saved in the chart's settings (`indicators`) in the order they were
//! added, which is the order the legend lists them in and the layer draws
//! them in (later ones over earlier ones).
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
//!   [`ichimoku`], [`avwap`]): what it computes;
//! - [`layer`]: the canvas over the plot the fills and the lines are
//!   painted on;
//! - [`legend`]: a row an indicator under the plot's header (its name, its
//!   values at the bar under the pointer, what it says about them, and
//!   its controls: hiding it, its settings, removing it);
//! - [`panel`]: an indicator's settings (its inputs, its anchor and its
//!   color);
//! - [`menu`]: the badge beside the header, and the menu of kinds it
//!   opens;
//! - [`pick`]: picking the bar an anchored indicator starts at, on the
//!   plot.
//!
//! A new kind is its module with what it computes and its line in [`Kind`]
//! (its id, its names, its inputs, its lines, and what it has filled or
//! says, if anything). The menu, the legend, the
//! settings, the layer and the chart's settings take it from there.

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
mod series;
mod sma;
mod supertrend;
mod tema;
mod vwap;

use nsh_core::{element::ImageSrc, prelude::*};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

#[cfg(test)]
pub(crate) use self::layer::{Ink, paint};
pub(crate) use self::{
    layer::layer,
    legend::{legend, legend_height},
    menu::{BADGE_WIDTH, badge},
    pick::{Pick, Picker},
    series::{Computed, Fill, Line, Note},
};
use super::ChartSettings;
use crate::{data::ferris::Candle, link::LinkColor, widgets::TabContext};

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
}

impl Kind {
    pub const ALL: [Self; 11] = [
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
        }
    }

    /// What one is computed with, in the order its row names their values
    /// and its settings list them: none for a kind computed with its
    /// anchor alone.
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
    /// pick: a trend's line is in the bars' colors instead.
    pub fn colored(self) -> bool {
        !matches!(self, Self::Supertrend)
    }
}

/// One indicator on a chart: its kind, a value an input of its kind (in
/// their order), its color, whether it is hidden, and its anchor where its
/// kind has one. Its values are numbers its inputs take ([`Input::fit`]
/// makes no other) and its anchor is a number, so two indicators are equal
/// or they are not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Indicator {
    kind: Kind,
    inputs: Vec<f64>,
    color: LinkColor,
    hidden: bool,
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
            anchor: None,
        }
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

    /// Its lines over `bars` (oldest first); none while it is hidden.
    pub fn lines(&self, bars: &[Candle]) -> Vec<Line> {
        if self.hidden {
            return Vec::new();
        }
        let closes = || bars.iter().map(|bar| bar.close).collect::<Vec<f64>>();
        // One value an input, whole where the input is: `new`, `read` and
        // `with_input` make no other. The first is a length, but for the
        // kind that has a period (and the one that has none).
        let whole = |at: usize| self.inputs.get(at).map_or(1, |value| *value as usize);
        let first = self.inputs.first().copied().unwrap_or_default();
        let length = whole(0);
        match self.kind {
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
            Kind::Avwap => avwap::lines(bars, self.anchor),
        }
    }

    /// What it says about its lines over `bars` beside their values: why
    /// it has none, or where they start. Nothing for most, and while it
    /// is hidden.
    pub fn note(&self, bars: &[Candle]) -> Option<Note> {
        match self.kind {
            Kind::Avwap if !self.hidden => avwap::note(bars, self.anchor),
            _ => None,
        }
    }

    /// The indicator saved as `saved`; none for a kind Lattice does not
    /// know. An input that is missing or no number is what it starts as,
    /// one its input does not take the nearest it does, a color Lattice
    /// does not know the first, and an anchor (`from`) that is missing or
    /// no time none.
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
/// is, and its anchor (`from`, Unix seconds) once it has one.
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
        if let Some(anchor) = self.anchor {
            saved.serialize_entry("from", &anchor)?;
        }
        saved.end()
    }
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

/// The icon `markup` gives (an SVG's, tracked), `side` points across.
fn icon(markup: impl Fn() -> &'static str + 'static, side: f32) -> View {
    view()
        .size(px(side))
        .flex_none()
        .child(svg(move || ImageSrc::svg_markup(markup())).size_full())
}
