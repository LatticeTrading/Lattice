//! What the chart computes from its bars and draws over them or in a pane
//! under them ([`Indicator`]): the kinds of [`Kind`], in four groups
//! ([`Group`]), each added from the menu that the badge beside the plot's
//! header opens.
//!
//! An indicator is a kind ([`Kind`]), the numbers it is computed with (its
//! kind's [`Input`]s: a length, a multiplier, a period), a color, whether
//! it shows, where it is drawn ([`Placement`]) and, for a kind that is
//! anchored ([`Kind::anchored`]), the time it is computed from, which is
//! picked on the plot ([`pick`]). It is the chart's, not a market's: it is computed
//! from the bars of whatever the chart charts, candles or ticks (their
//! closes, for a channel or a trend their highs and lows too, and for a
//! volume-weighted average what traded in them). The kinds of
//! [`Group::History`] are not: they show what the exchange says of the
//! market charted beside its price ([`Indicator::metric`]), which the
//! chart's session asks for ([`super::histories`]). Indicators are
//! saved in the chart's settings (`indicators`) in the order they were
//! added, or were moved to in their settings, which is the order the legend
//! lists them in and the layer draws them in (later ones over earlier ones).
//!
//! Where one is drawn ([`Placement`]) starts as its kind's
//! ([`Kind::placement`]: over the bars for those on prices and for Volume)
//! and is changed in its settings. Over the bars, one whose values
//! are prices is on the bars' scale, which makes room for it (but for
//! lines that may be far from the bars: [`Line::aside`]); another
//! (Volume, an oscillator) stands along the bottom fifth of the plot's area
//! on a scale of its own. Below, each has a pane of its own under the plot
//! ([`crate::widgets::common::plot`]'s panes, top to bottom in the order
//! added) with its own scale: an index's bounds, else what fits what shows
//! of it and the levels it is read against. Each pane has its indicator's row of the legend in its top left
//! corner, and its divider is dragged to make it taller or shorter. What
//! is not its kind's placement, and a pane's height once dragged, are
//! saved with the indicator (`placement`, `height`).
//!
//! Its parts:
//!
//! - [`series`]: what an indicator is computed over ([`Over`]: the bars,
//!   how long one lasts, and what does not come from them) and is there
//!   ([`Output`]): its lines ([`Line`], which may be displaced in time),
//!   its columns ([`Columns`]) and what it says about them ([`Note`]);
//!   every indicator's ([`Computed`]), which the chart's session computes
//!   when a bar or an indicator changes; and the areas between lines a kind
//!   has filled ([`Fill`]);
//! - [`input`]: the numbers one is computed with;
//! - one module a kind ([`sma`], [`macd`], [`pivots`] and so on): what it
//!   computes; [`window`], sums over runs of bars that several share; and
//!   [`history`], which puts a market's past on the bars;
//! - [`layer`]: the canvas over the plot and its panes the fills, the
//!   lines and the columns are painted on, [`cone`] what is ahead of the
//!   bars, and [`profile`] what is at each price;
//! - [`legend`]: a row an indicator, under the plot's header or in its
//!   pane (its name, its values at the bar under the pointer, what it
//!   says about them, and its controls: hiding it, its settings, removing
//!   it);
//! - [`panel`]: an indicator's settings (its inputs, its anchor, its
//!   color, where it is drawn and its place among the others);
//! - [`menu`]: the badge beside the header, and the menu of kinds it
//!   opens;
//! - [`pick`]: picking the bar an anchored indicator starts at, on the
//!   plot.
//!
//! A new kind is its module with what it computes, its variant in [`Kind`]
//! and its place in [`Kind::ALL`] (which the menu lists and a saved id is
//! looked up in), and an arm in each of the per-kind functions. The
//! compiler asks for one in [`Kind::id`], [`Kind::label`], [`Kind::name`],
//! [`Kind::group`], [`Kind::inputs`] and [`Indicator::over`] (what it is
//! over the bars).
//! The rest answer for most kinds with a default arm or a `matches!`, so a
//! kind left out of them still compiles: [`Kind::fills`],
//! [`Kind::anchored`], [`Kind::colored`], [`Kind::placement`],
//! [`Kind::priced`], [`Kind::bounds`], [`Kind::guides`], [`Kind::lines`],
//! [`Kind::single`], [`Kind::about`], [`Indicator::metric`] and
//! [`Indicator::text`]. Nothing checks [`Kind::ALL`] either. The menu, the legend, the settings, the layer and the chart's
//! settings take it from there.

mod adx;
mod atr;
mod avwap;
mod bands;
mod bbw;
mod cci;
mod cmf;
mod cone;
mod donchian;
mod ema;
mod funding;
mod history;
mod hull;
mod ichimoku;
mod input;
mod interest;
mod keltner;
mod layer;
mod legend;
mod liquidations;
mod macd;
mod margin;
mod menu;
mod mfi;
mod obv;
mod panel;
mod pick;
mod pivots;
mod premium;
mod profile;
mod psar;
mod ratio;
mod roc;
mod rsi;
mod rv;
mod series;
mod sma;
mod stoch;
mod stochrsi;
mod supertrend;
mod tema;
mod volume;
mod vwap;
mod vwma;
mod window;
mod wma;

use std::ops::Range;

use nsh_core::{element::ImageSrc, prelude::*};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

#[cfg(test)]
use self::layer::tags;
#[cfg(test)]
pub(crate) use self::layer::{Ink, Laid, levels, paint};
pub(crate) use self::{
    cone::{Cone, Expiry, Implied},
    input::Input,
    layer::layer,
    legend::{ROW, control, legend, legend_height, pane_legends, row_view},
    menu::{badge, badge_width},
    panel::Opened,
    pick::{Pick, Picker},
    profile::Interest,
    series::{Columns, Computed, Fill, Line, Note, Output, Outside, Over},
    vwap::{DAY, Period},
};
use super::ChartSettings;
use crate::{
    data::ferris::{Candle, Metric},
    format::price_text,
    link::LinkColor,
    widgets::{
        TabContext,
        common::plot::{self, FIT_ROOM, Pane, Prices, Scale, Scene},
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
    /// The moving average convergence divergence: how far a fast average of
    /// the closes is above a slow one, that one's average, and how far
    /// apart those are as columns.
    Macd,
    /// The average true range: how far a bar goes.
    Atr,
    /// The average directional index: how much of the bars' ranges goes one
    /// way, and how much goes up and down.
    Adx,
    /// The stochastic oscillator: where the close is within the last bars,
    /// from 0 to 100.
    Stoch,
    /// The same of the relative strength index within its last readings.
    StochRsi,
    /// The commodity channel index: how far the price is from its mean,
    /// against how far it usually is.
    Cci,
    /// The rate of change: the close against the one some bars before.
    Roc,
    /// The money flow index: how much of what was paid was in bars that
    /// rose, from 0 to 100.
    Mfi,
    /// The on-balance volume: what traded in bars that rose less what did
    /// in those that fell, added up.
    Obv,
    /// The Chaikin money flow: how much traded in bars that closed near
    /// their highs rather than their lows, from -1 to 1.
    Cmf,
    /// The realized volatility: the closes' changes' deviation, a year's.
    Rv,
    /// The Bollinger bandwidth: how far apart the bands are.
    Bbw,
    /// The closes' weighted moving average.
    Wma,
    /// Their moving average weighted by what traded.
    Vwma,
    /// Wilder's parabolic stop and reverse: a dot a bar that follows the
    /// bars and turns when they reach it.
    Psar,
    /// Pivot points: levels about the last day's, week's or month's middle.
    Pivots,
    /// The range options imply for the price up to their expiries, ahead of
    /// the bars.
    Move,
    /// The funding settled on the market, as a year of it would be.
    Funding,
    /// The contracts open on it, or how many came and went.
    Interest,
    /// How much of what is open on it came and went at each price, over the
    /// stretch on the plot.
    Profile,
    /// How far its mark price is over its index.
    Premium,
    /// How many of its accounts are long.
    Ratio,
    /// What is held on it on margin.
    Margin,
    /// What was closed on it by force.
    Liquidations,
}

/// The groups the menu lists the kinds in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    /// On the bars' prices.
    Overlays,
    /// How strongly the price moves, and which way.
    Oscillators,
    /// What traded, and how far the price moves.
    Activity,
    /// What the exchange says of the market beside its price.
    History,
}

impl Group {
    pub const ALL: [Self; 4] = [
        Self::Overlays,
        Self::Oscillators,
        Self::Activity,
        Self::History,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Overlays => "Overlays",
            Self::Oscillators => "Oscillators",
            Self::Activity => "Volume and volatility",
            Self::History => "Market history",
        }
    }
}

impl Kind {
    pub const ALL: [Self; 37] = [
        Self::Sma,
        Self::Ema,
        Self::Wma,
        Self::Tema,
        Self::Hull,
        Self::Vwma,
        Self::Vwap,
        Self::Avwap,
        Self::Bands,
        Self::Donchian,
        Self::Keltner,
        Self::Supertrend,
        Self::Psar,
        Self::Ichimoku,
        Self::Pivots,
        Self::Move,
        Self::Rsi,
        Self::Macd,
        Self::Stoch,
        Self::StochRsi,
        Self::Adx,
        Self::Cci,
        Self::Roc,
        Self::Volume,
        Self::Obv,
        Self::Mfi,
        Self::Cmf,
        Self::Atr,
        Self::Rv,
        Self::Bbw,
        Self::Funding,
        Self::Interest,
        Self::Profile,
        Self::Premium,
        Self::Ratio,
        Self::Margin,
        Self::Liquidations,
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
            Self::Macd => "macd",
            Self::Atr => "atr",
            Self::Adx => "adx",
            Self::Stoch => "stoch",
            Self::StochRsi => "stochrsi",
            Self::Cci => "cci",
            Self::Roc => "roc",
            Self::Mfi => "mfi",
            Self::Obv => "obv",
            Self::Cmf => "cmf",
            Self::Rv => "rv",
            Self::Bbw => "bbw",
            Self::Wma => "wma",
            Self::Vwma => "vwma",
            Self::Psar => "psar",
            Self::Pivots => "pivots",
            Self::Move => "move",
            Self::Funding => "funding",
            Self::Interest => "oi",
            Self::Profile => "oip",
            Self::Premium => "premium",
            Self::Ratio => "lsr",
            Self::Margin => "margin",
            Self::Liquidations => "liquidations",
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
            Self::Macd => "MACD",
            Self::Atr => "ATR",
            Self::Adx => "ADX",
            Self::Stoch => "Stoch",
            Self::StochRsi => "StochRSI",
            Self::Cci => "CCI",
            Self::Roc => "ROC",
            Self::Mfi => "MFI",
            Self::Obv => "OBV",
            Self::Cmf => "CMF",
            Self::Rv => "RV",
            Self::Bbw => "BBW",
            Self::Wma => "WMA",
            Self::Vwma => "VWMA",
            Self::Psar => "SAR",
            Self::Pivots => "Pivots",
            Self::Move => "Expected Move",
            Self::Funding => "Funding",
            Self::Interest => "OI",
            Self::Profile => "OIP",
            Self::Premium => "Premium",
            Self::Ratio => "L/S",
            Self::Margin => "Margin",
            Self::Liquidations => "Liquidations",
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
            Self::Macd => "Moving Average Convergence Divergence",
            Self::Atr => "Average True Range",
            Self::Adx => "Average Directional Index",
            Self::Stoch => "Stochastic Oscillator",
            Self::StochRsi => "Stochastic RSI",
            Self::Cci => "Commodity Channel Index",
            Self::Roc => "Rate of Change",
            Self::Mfi => "Money Flow Index",
            Self::Obv => "On-Balance Volume",
            Self::Cmf => "Chaikin Money Flow",
            Self::Rv => "Realized Volatility",
            Self::Bbw => "Bollinger Bandwidth",
            Self::Wma => "Weighted Moving Average",
            Self::Vwma => "Volume Weighted Moving Average",
            Self::Psar => "Parabolic SAR",
            Self::Pivots => "Pivot Points",
            Self::Move => "Expected Move (Options)",
            Self::Funding => "Funding Rate",
            Self::Interest => "Open Interest",
            Self::Profile => "Open Interest Profile",
            Self::Premium => "Premium",
            Self::Ratio => "Long/Short Ratio",
            Self::Margin => "Margin Positions",
            Self::Liquidations => "Liquidations",
        }
    }

    /// The group the menu lists it in.
    pub fn group(self) -> Group {
        match self {
            Self::Sma
            | Self::Ema
            | Self::Wma
            | Self::Tema
            | Self::Hull
            | Self::Vwma
            | Self::Vwap
            | Self::Avwap
            | Self::Bands
            | Self::Donchian
            | Self::Keltner
            | Self::Supertrend
            | Self::Psar
            | Self::Ichimoku
            | Self::Pivots
            | Self::Move => Group::Overlays,
            Self::Rsi
            | Self::Macd
            | Self::Stoch
            | Self::StochRsi
            | Self::Adx
            | Self::Cci
            | Self::Roc => Group::Oscillators,
            Self::Volume | Self::Obv | Self::Mfi | Self::Cmf | Self::Atr | Self::Rv | Self::Bbw => {
                Group::Activity
            }
            Self::Funding
            | Self::Interest
            | Self::Profile
            | Self::Premium
            | Self::Ratio
            | Self::Margin
            | Self::Liquidations => Group::History,
        }
    }

    /// What one is computed with, in the order its row names their values
    /// and its settings list them; none for a kind that is computed with
    /// nothing, or with its anchor alone.
    pub fn inputs(self) -> &'static [Input] {
        match self {
            Self::Sma
            | Self::Ema
            | Self::Tema
            | Self::Donchian
            | Self::Cci
            | Self::Cmf
            | Self::Wma
            | Self::Vwma => &[Input::LENGTH],
            Self::Bands | Self::Bbw => &[Input::LENGTH, Input::DEVIATIONS],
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
            Self::Avwap
            | Self::Volume
            | Self::Obv
            | Self::Funding
            | Self::Premium
            | Self::Liquidations => &[],
            Self::Rsi => &[Input::INDEX_LENGTH],
            Self::Macd => &[Input::FAST, Input::SLOW, Input::SIGNAL],
            Self::Atr | Self::Adx | Self::Mfi => &[Input::WILDER_LENGTH],
            Self::Stoch => &[
                Input::STOCHASTIC_LENGTH,
                Input::SMOOTHING,
                Input::SLOW_SMOOTHING,
            ],
            Self::StochRsi => &[
                Input::INDEX,
                Input::STOCHASTIC_LENGTH,
                Input::INDEX_SMOOTHING,
                Input::SLOW_SMOOTHING,
            ],
            Self::Roc => &[Input::CHANGE_LENGTH],
            Self::Rv => &[Input::SAMPLE_LENGTH],
            Self::Psar => &[Input::START, Input::STEP, Input::MOST],
            Self::Pivots => &[Input::PERIOD, Input::METHOD],
            Self::Move => &[Input::SOURCE, Input::WIDTH],
            Self::Interest => &[Input::UNIT, Input::SHOW],
            Self::Profile => &[Input::ROWS],
            Self::Ratio => &[Input::OF],
            Self::Margin => &[Input::SIDE],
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

    /// Whether a chart has one at most, which is always over the bars: it is
    /// of what is ahead of them, or of their prices.
    pub fn single(self) -> bool {
        matches!(self, Self::Move | Self::Profile)
    }

    /// What its settings say it is, where its name and its inputs do not.
    pub fn about(self) -> Option<&'static str> {
        match self {
            Self::Move => Some(cone::ABOUT),
            Self::Profile => Some(profile::ABOUT),
            _ => None,
        }
    }

    /// Whether one is drawn in a color of its own, which its settings
    /// pick: a trend's line, what traded, came or was closed by force are
    /// in the bars' colors instead.
    pub fn colored(self) -> bool {
        !matches!(
            self,
            Self::Supertrend | Self::Volume | Self::Liquidations | Self::Profile
        )
    }

    /// Where one is drawn until its settings say otherwise.
    pub fn placement(self) -> Placement {
        if self.priced() || self == Self::Volume {
            Placement::Over
        } else {
            Placement::Below
        }
    }

    /// Whether its values are prices, which over the bars are on the
    /// bars' scale; another's are on a scale of its own wherever it is.
    pub fn priced(self) -> bool {
        self.group() == Group::Overlays || self == Self::Profile
    }

    /// The lowest and highest value one takes, where it has bounds that
    /// are its scale; none for one whose scale fits what shows of it.
    pub fn bounds(self) -> Option<(f64, f64)> {
        match self {
            Self::Rsi => Some(rsi::RANGE),
            Self::Stoch | Self::StochRsi => Some(stoch::RANGE),
            Self::Mfi => Some(mfi::RANGE),
            _ => None,
        }
    }

    /// The levels one with bounds is read against: dashed across its pane,
    /// whose axis names them and nothing else.
    pub fn guides(self) -> &'static [f64] {
        match self {
            Self::Rsi => &rsi::GUIDES,
            Self::Stoch | Self::StochRsi => &stoch::GUIDES,
            Self::Mfi => &mfi::GUIDES,
            _ => &[],
        }
    }

    /// The levels one without bounds is read against: dashed across its
    /// pane, whose scale takes them in and whose axis names the values it
    /// shows.
    pub fn lines(self) -> &'static [f64] {
        match self {
            Self::Macd => &macd::LINES,
            Self::Adx => &adx::LINES,
            Self::Cci => &cci::LINES,
            Self::Roc => &roc::LINES,
            Self::Cmf => &cmf::LINES,
            Self::Funding => &funding::LINES,
            Self::Premium => &premium::LINES,
            Self::Ratio => &ratio::LINES,
            Self::Liquidations => &liquidations::LINES,
            _ => &[],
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
        if !self.kind.single() {
            self.placement = placement;
        }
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

    /// Which of the places options are from it reads, by its number among
    /// them, for a kind that reads any.
    pub fn options_source(&self) -> Option<usize> {
        (self.kind == Kind::Move).then(|| self.inputs[0] as usize)
    }

    /// How many price ranges it shows open interest at, for a kind that
    /// does.
    pub fn profile_rows(&self) -> Option<u32> {
        (self.kind == Kind::Profile).then(|| self.inputs[0] as u32)
    }

    /// What it shows the past of, for a kind that shows one: what the
    /// chart's session asks for.
    pub fn metric(&self) -> Option<Metric> {
        match self.kind {
            Kind::Funding => Some(Metric::Funding),
            Kind::Interest => Some(Metric::OpenInterest),
            Kind::Premium => Some(Metric::Premium),
            Kind::Ratio => Some(ratio::metric(self.inputs[0])),
            Kind::Margin => Some(Metric::MarginPositions),
            Kind::Liquidations => Some(Metric::Liquidations),
            _ => None,
        }
    }

    /// Whether it is open interest's change, not its level.
    fn is_change(&self) -> bool {
        self.kind == Kind::Interest && self.inputs[1] >= 1.0
    }

    /// The levels it is read against, as [`Kind::lines`] has them: a kind
    /// may show what has one or what has none.
    pub fn levels(&self) -> &'static [f64] {
        if self.is_change() {
            &interest::LINES
        } else {
            self.kind.lines()
        }
    }

    /// How one of its values is written, in the legend and on a pane's
    /// axis.
    pub fn text(&self) -> fn(f64) -> String {
        match self.kind {
            Kind::Interest if self.is_change() => interest::text,
            Kind::Interest | Kind::Margin => volume::text,
            Kind::Funding => percent,
            Kind::Premium => premium::text,
            Kind::Ratio => ratio::text,
            Kind::Liquidations => liquidations::text,
            Kind::Volume | Kind::Obv => volume::text,
            Kind::Rsi | Kind::Adx | Kind::Stoch | Kind::StochRsi | Kind::Cci | Kind::Mfi => {
                rsi::text
            }
            Kind::Macd | Kind::Atr => macd::text,
            Kind::Roc | Kind::Rv | Kind::Bbw => percent,
            Kind::Cmf => |value| fixed(value, 3),
            _ => price_text,
        }
    }

    /// What its row says of its values at `bar`, one of the bars `bars` of
    /// `bucket`: its lines' there and its columns' of the bucket, each as
    /// `text` writes it.
    fn values(
        &self,
        output: &Output,
        bar: usize,
        bars: Range<usize>,
        bucket: Option<&Candle>,
        text: fn(f64) -> String,
    ) -> Said {
        if let Some(profile) = &output.profile {
            let rises = profile.net.map_or(Hue::Muted, |net| Hue::Rises(net >= 0.0));
            let net = |net| profile::said(profile, net);
            return Said::default().and(None, profile.net, net, rises);
        }
        let text = |value: f64| match (self.kind, &output.moves) {
            (Kind::Ratio, _) => ratio::said(value),
            (Kind::Interest, Some(moves)) => {
                let moved = bars.clone().filter_map(|bar| moves.at(bar));
                interest::said(value, moved.reduce(|sum, more| sum + more))
            }
            _ => text(value),
        };
        let own = |steps| {
            if self.kind.colored() {
                Hue::Of(after(self.color, steps))
            } else {
                Hue::Muted
            }
        };
        let said = output.lines.iter().fold(Said::default(), |said, line| {
            // A trend's side of the bars, or its own color.
            let side = line.rising_at(bar).map(Hue::Rises);
            let hue = side.unwrap_or_else(|| own(line.color_after()));
            said.and(line.name(), line.at(bar), text, hue)
        });
        let columns = output.columns.iter();
        let columns = columns.flat_map(|columns| {
            let each = columns.each(bars.clone());
            each.map(move |(name, value)| (columns, name, value))
        });
        columns.fold(said, |said, (columns, name, value)| {
            let hue = match bucket.and_then(|bucket| columns.rises(value, bucket)) {
                Some(rises) => Hue::Rises(rises),
                None if columns.is_muted() => Hue::Muted,
                None => own(0),
            };
            said.and(name, value, text, hue)
        })
    }

    /// What the legend calls it: its kind and its inputs (`EMA 20`,
    /// `BB 20 2`).
    pub fn title(&self) -> String {
        if self.kind == Kind::Move {
            let source = Input::SOURCE.text(self.inputs[0]);
            return format!("{} \u{b7} {source}", self.kind.label());
        }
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

    /// What it is over `over`'s bars: its lines, its columns and what it
    /// says about them (why it shows nothing, or where they start; most say
    /// nothing). Nothing at all while it is hidden.
    pub fn over(&self, over: &Over) -> Output {
        if self.hidden {
            return Output::default();
        }
        let bars = over.bars;
        let closes = || bars.iter().map(|bar| bar.close).collect::<Vec<f64>>();
        // One value an input, whole where the input is: `new`, `read` and
        // `with_input` make no other. The first is mostly a length, or a
        // period; a kind with none computes with none.
        let whole = |at: usize| self.inputs.get(at).map_or(1, |value| *value as usize);
        let first = self.inputs.first().copied().unwrap_or_default();
        let length = whole(0);
        match self.kind {
            Kind::Sma => sma::line(&closes(), length).into(),
            Kind::Ema => ema::line(&closes(), length).into(),
            Kind::Tema => tema::line(&closes(), length).into(),
            Kind::Bands => bands::lines(&closes(), length, self.inputs[1]).into(),
            Kind::Donchian => donchian::lines(bars, length).into(),
            Kind::Vwap => vwap::line(bars, vwap::Period::of(first)).into(),
            Kind::Supertrend => supertrend::line(bars, length, self.inputs[1]).into(),
            Kind::Keltner => keltner::lines(bars, length, whole(2), self.inputs[1]).into(),
            Kind::Hull => hull::line(&closes(), length).into(),
            Kind::Ichimoku => ichimoku::lines(bars, length, whole(1), whole(2), whole(3)).into(),
            Kind::Avwap => avwap::over(bars, self.anchor),
            Kind::Volume => volume::over(over),
            Kind::Rsi => rsi::line(&closes(), length).into(),
            Kind::Macd => macd::over(&closes(), length, whole(1), whole(2)),
            Kind::Atr => atr::line(bars, length).into(),
            Kind::Adx => adx::lines(bars, length).into(),
            Kind::Stoch => stoch::lines(bars, length, whole(1), whole(2)).into(),
            Kind::StochRsi => {
                stochrsi::lines(&closes(), length, whole(1), whole(2), whole(3)).into()
            }
            Kind::Cci => cci::line(bars, length).into(),
            Kind::Roc => roc::line(&closes(), length).into(),
            Kind::Mfi => mfi::over(over, length),
            Kind::Obv => obv::over(over),
            Kind::Cmf => cmf::over(over, length),
            Kind::Rv => rv::over(over, length),
            Kind::Bbw => bbw::line(&closes(), length, self.inputs[1]).into(),
            Kind::Wma => wma::line(&closes(), length).into(),
            Kind::Vwma => vwma::over(over, length),
            Kind::Psar => psar::line(bars, first, self.inputs[1], self.inputs[2]).into(),
            Kind::Pivots => pivots::over(
                over,
                vwap::Period::of(first),
                pivots::Method::of(self.inputs[1]),
            ),
            Kind::Move => cone::over(over, whole(1)),
            Kind::Funding => funding::over(over),
            Kind::Profile => profile::over(over),
            Kind::Interest => interest::over(over, first, self.is_change()),
            Kind::Premium => premium::over(over),
            Kind::Ratio => ratio::over(over, first),
            Kind::Margin => margin::over(over, first),
            Kind::Liquidations => liquidations::over(over),
        }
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
                .filter(|_| !kind.single())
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

    /// The indicators saved as the list `saved`, leaving out what is none: the
    /// first [`MOST`] of them.
    pub fn read_all(saved: Option<&Value>) -> Vec<Self> {
        let saved = saved.and_then(Value::as_array);
        let read = saved.into_iter().flatten().filter_map(Self::read);
        read.take(MOST).collect()
    }
}

/// The most indicators a chart reads: each is worked out again with every bar,
/// and settings also come with layouts strangers share.
const MOST: usize = 50;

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

/// The number of each bar bucket `at` of `scene` holds.
fn bars_in(scene: &Scene, at: usize) -> Range<usize> {
    at * scene.bucket..((at + 1) * scene.bucket).min(scene.bars)
}

/// The lowest and the highest of `reaches`; none without one.
fn both(reaches: impl Iterator<Item = (f64, f64)>) -> Option<(f64, f64)> {
    reaches.reduce(|(low, high), (lowest, highest)| (low.min(lowest), high.max(highest)))
}

/// The values `indicator` shows on a scale of its own on `scene`'s plot
/// (`output` being what it is): its kind's bounds, else what fits what
/// shows of it, columns from nothing up or down, and lines with what they
/// reach displaced into the empty slots the plot shows past the newest bar,
/// in a pane with the levels it is read against; none while nothing of it
/// shows (it is hidden, or says why it shows nothing).
fn range(indicator: &Indicator, output: &Output, scene: &Scene) -> Option<Prices> {
    if indicator.hidden() || output.note.as_ref().is_some_and(Note::is_instead) {
        return None;
    }
    let kind = indicator.kind();
    if let Some((low, high)) = kind.bounds() {
        return Some(Prices { low, high });
    }
    let (from, to) = scene.bars_shown()?;
    let to = to.max(scene.right.ceil() as usize);
    let lines = both(output.lines.iter().filter_map(|line| line.reach(from, to)));
    let columns = output.columns.as_ref().and_then(|columns| {
        let (first, last) = scene.shown()?;
        let shown = (first..=last).flat_map(|at| columns.each(bars_in(scene, at)));
        both(shown.filter_map(|(_, value)| value.map(|value| (value, value))))
    });
    let (low, high) = both(lines.into_iter().chain(columns))?;
    if columns.is_some() {
        // They stand on nothing, which is the scale's edge where they are
        // all on one side of it; the furthest is a little within the other.
        let (low, high) = (low.min(0.0), high.max(0.0));
        let room = (high - low) * FIT_ROOM;
        return Some(match (low < 0.0, high > 0.0) {
            (false, false) => Prices {
                low: 0.0,
                high: 1.0,
            },
            (under, over) => Prices {
                low: if under { low - room } else { 0.0 },
                high: if over { high + room } else { 0.0 },
            },
        });
    }
    let levels = match indicator.placement() {
        Placement::Below => indicator.levels(),
        Placement::Over => &[],
    };
    let (low, high) = levels.iter().fold((low, high), |(low, high), level| {
        (low.min(*level), high.max(*level))
    });
    Some(Prices::fitting(low, high))
}

/// How `indicator`'s values are written on `scene`'s plot: those that are
/// prices as its own are.
fn written(indicator: &Indicator, scene: &Scene) -> fn(f64) -> String {
    match scene.figures {
        Some(figures) if indicator.kind().priced() => figures.text(),
        _ => indicator.text(),
    }
}

/// `indicator`'s scale of its own on `scene`'s plot, as a pane shows it.
fn scale(indicator: &Indicator, output: &Output, scene: &Scene) -> Option<Scale> {
    Some(Scale {
        values: range(indicator, output, scene)?,
        marks: indicator.kind().guides(),
        text: written(indicator, scene),
    })
}

/// What each pane of the chart shows on `scene`'s plot, top to bottom: the
/// scale of each of `computed`'s indicators that is drawn below, in their
/// order. What the session gives the plot with each scene.
pub(crate) fn scales(computed: &Computed, scene: &Scene) -> Vec<Option<Scale>> {
    let below = computed
        .each()
        .filter(|(indicator, _)| indicator.placement() == Placement::Below);
    below
        .map(|(indicator, output)| scale(indicator, output, scene))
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
) -> impl Iterator<Item = (&'a Indicator, &'a Output, Option<Pane>)> {
    let mut panes = scene.panes.iter();
    computed.each().map(move |(indicator, output)| {
        let ground = match indicator.placement() {
            Placement::Below => panes.next().cloned(),
            Placement::Over if indicator.kind().priced() => Some(Pane {
                top: 0.0,
                height: scene.height,
                scale: Some(Scale {
                    values: scene.prices,
                    marks: &[],
                    text: written(indicator, scene),
                }),
            }),
            Placement::Over => {
                let height = (scene.height * STRIP).round();
                Some(Pane {
                    top: scene.height - height,
                    height,
                    scale: scale(indicator, output, scene),
                })
            }
        };
        (indicator, output, ground)
    })
}

/// What an indicator's row says of its values: a text for each run of them
/// in one color, and that color.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Said(pub Vec<(String, Hue)>);

/// The color of a value in an indicator's row: its line's or its column's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hue {
    Of(LinkColor),
    /// The rising bars' color, or the falling ones'.
    Rises(bool),
    /// None: it has no color of its own, and is of no side.
    Muted,
}

/// What is between two values of a row.
const BETWEEN: &str = "  ";

impl Said {
    /// It with `value` after the others, as `text` writes it, a dash for
    /// none, behind its `name` where it has one.
    fn and(
        mut self,
        name: Option<&str>,
        value: Option<f64>,
        text: impl FnOnce(f64) -> String,
        hue: Hue,
    ) -> Self {
        let value = value.map_or_else(|| "--".to_owned(), text);
        let value = name.map_or_else(|| value.clone(), |name| format!("{name} {value}"));
        match self.0.last_mut() {
            Some((said, last)) if *last == hue => {
                said.push_str(BETWEEN);
                said.push_str(&value);
            }
            _ => self.0.push((value, hue)),
        }
        self
    }
}

/// What the row of `indicator` (the settings' number `at`) says on
/// `scene`'s plot with the pointer `x` points from its left edge, or off
/// it: each of its lines' values at the bar under the pointer, else at the
/// newest, and for one with columns the bucket's there. None while it is
/// hidden or not computed yet, or says why it shows nothing, and off the
/// plot while the newest bar is not the market's now
/// ([`Scene::without_newest`]).
pub(crate) fn said(
    computed: &Computed,
    at: usize,
    indicator: &Indicator,
    scene: &Scene,
    x: Option<f32>,
) -> Option<Said> {
    let output = computed.output_of(at, indicator)?;
    if indicator.hidden() || output.note.as_ref().is_some_and(Note::is_instead) {
        return None;
    }
    // Bars that are not the market now have a value under the pointer alone.
    let newest = scene.last.and(computed.bars().checked_sub(1));
    let bar = x.and_then(|x| scene.bar_near(x)).or(newest)?;
    let bars = bars_in(scene, bar / scene.bucket);
    let text = written(indicator, scene);
    Some(indicator.values(output, bar, bars, scene.bucket_holding(bar), text))
}

/// The color `steps` after `color` in the order new indicators take them
/// ([`COLORS`]), round to the first after the last.
fn after(color: LinkColor, steps: usize) -> LinkColor {
    let at = COLORS.iter().position(|known| *known == color);
    COLORS[(at.unwrap_or(0) + steps) % COLORS.len()]
}

/// `value` with `places` decimals, and no sign on what rounds to nothing.
fn fixed(value: f64, places: usize) -> String {
    let scale = 10f64.powi(places as i32);
    format!("{:.places$}", (value * scale).round() / scale + 0.0)
}

/// A share in hundredths as it is written.
fn percent(value: f64) -> String {
    format!("{}%", fixed(value, 2))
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

/// The one of `indicators` that `at` changes places with to go up (`up`) or
/// down the list: the nearest that is drawn where it is, so that it is seen
/// to move. None where it is the first or the last of those.
fn beside(indicators: &[Indicator], at: usize, up: bool) -> Option<usize> {
    let placed = placed(indicators, indicators.get(at)?.placement());
    let place = placed.iter().position(|held| *held == at)?;
    let next = if up { place.checked_sub(1)? } else { place + 1 };
    placed.get(next).copied()
}

/// Saves the chart of `tab` with its indicator `at` a place further up
/// (`up`) or down ([`beside`]), and gives its new number; none where it is
/// as far as it goes.
fn shift(tab: &TabContext<ChartSettings>, at: usize, up: bool) -> Option<usize> {
    let settings = tab.settings.get_untracked();
    let mut indicators = settings.indicators().to_vec();
    let to = beside(&indicators, at, up)?;
    indicators.swap(at, to);
    tab.save(&settings.with_indicators(indicators));
    Some(to)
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

#[cfg(test)]
pub(crate) mod tests;
