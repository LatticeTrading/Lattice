//! The numbers an indicator is computed with ([`Input`]): one constant
//! each, which [`super::Kind::inputs`] lists for its kinds.
//!
//! An input is saved under its id beside the indicator's own members, so
//! none may be called `type`, `color`, `hidden`, `placement`, `height` or
//! `from`.

use serde_json::Value;

use super::{cone, interest, margin, pivots, ratio, vwap};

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
    pub const LENGTH: Self = Self {
        id: "length",
        label: "Length",
        default: 20.0,
        least: 1.0,
        most: 500.0,
        step: 1.0,
        names: &[],
    };

    /// How many standard deviations a band is from its basis.
    pub const DEVIATIONS: Self = Self {
        id: "mult",
        label: "StdDev",
        default: 2.0,
        least: 0.5,
        most: 5.0,
        step: 0.5,
        names: &[],
    };

    /// How many bars a trend's average true range is taken over.
    pub const RANGE_LENGTH: Self = Self {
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
    pub const FACTOR: Self = Self {
        id: "factor",
        label: "Factor",
        default: 3.0,
        least: 0.5,
        most: 10.0,
        step: 0.5,
        names: &[],
    };

    /// How many changes between closes a strength index is taken over.
    pub const INDEX_LENGTH: Self = Self {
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
    pub const ANCHOR: Self = Self {
        id: "anchor",
        label: "Anchor",
        default: 0.0,
        least: 0.0,
        most: (vwap::PERIODS.len() - 1) as f64,
        step: 1.0,
        names: &vwap::PERIODS,
    };

    /// How many bars a Hull moving average is over.
    pub const HULL_LENGTH: Self = Self {
        default: 9.0,
        ..Self::LENGTH
    };

    /// How many average true ranges a channel's band is from its basis.
    pub const RANGES: Self = Self {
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
    pub const BAND_RANGE_LENGTH: Self = Self {
        id: "atr",
        ..Self::RANGE_LENGTH
    };

    /// How many bars the Ichimoku Cloud's conversion line, its base line
    /// and its leading span B are each midway of, and how many its spans
    /// are displaced by.
    pub const CONVERSION: Self = Self {
        id: "conversion",
        label: "Conversion",
        default: 9.0,
        ..Self::LENGTH
    };
    pub const BASE: Self = Self {
        id: "base",
        label: "Base",
        default: 26.0,
        ..Self::LENGTH
    };
    pub const SPAN: Self = Self {
        id: "span",
        label: "Span B",
        default: 52.0,
        ..Self::LENGTH
    };
    pub const DISPLACEMENT: Self = Self {
        id: "displacement",
        label: "Displacement",
        default: 26.0,
        most: 200.0,
        ..Self::LENGTH
    };

    /// How many bars the averages a convergence divergence compares are
    /// over, and how many of it its signal is.
    pub const FAST: Self = Self {
        id: "fast",
        label: "Fast",
        default: 12.0,
        ..Self::LENGTH
    };
    pub const SLOW: Self = Self {
        id: "slow",
        label: "Slow",
        default: 26.0,
        ..Self::LENGTH
    };
    pub const SIGNAL: Self = Self {
        id: "signal",
        label: "Signal",
        default: 9.0,
        ..Self::LENGTH
    };

    /// How many bars Wilder's indicators are over, as he had them.
    pub const WILDER_LENGTH: Self = Self {
        default: 14.0,
        ..Self::LENGTH
    };

    /// How many changes between closes a stochastic's index is over, and
    /// how many bars (or readings of the index) the stochastic is.
    pub const INDEX: Self = Self {
        id: "rsi",
        label: "RSI Length",
        ..Self::INDEX_LENGTH
    };
    pub const STOCHASTIC_LENGTH: Self = Self {
        id: "length",
        label: "Stoch Length",
        ..Self::INDEX_LENGTH
    };
    /// How many of its values a stochastic's %K is the mean of, how many
    /// that of an index' is, and how many of those the %D is.
    pub const SMOOTHING: Self = Self {
        id: "smooth",
        label: "%K Smoothing",
        default: 1.0,
        ..Self::LENGTH
    };
    pub const INDEX_SMOOTHING: Self = Self {
        default: 3.0,
        ..Self::SMOOTHING
    };
    pub const SLOW_SMOOTHING: Self = Self {
        id: "signal",
        label: "%D Smoothing",
        default: 3.0,
        ..Self::LENGTH
    };

    /// How many bars back a rate of change compares with.
    pub const CHANGE_LENGTH: Self = Self {
        default: 9.0,
        ..Self::LENGTH
    };

    /// How many changes between closes a volatility is the deviation of.
    pub const SAMPLE_LENGTH: Self = Self {
        least: 2.0,
        ..Self::LENGTH
    };

    /// The part of the way a parabolic stop goes on a trend's first bar,
    /// how much more with each new extreme, and the most.
    pub const START: Self = Self {
        id: "start",
        label: "Start",
        default: 0.02,
        least: 0.01,
        most: 0.2,
        step: 0.01,
        names: &[],
    };
    pub const STEP: Self = Self {
        id: "step",
        label: "Step",
        ..Self::START
    };
    pub const MOST: Self = Self {
        id: "most",
        label: "Most",
        default: 0.2,
        least: 0.05,
        most: 1.0,
        step: 0.05,
        names: &[],
    };

    /// The period pivots are taken from: one of [`vwap::PERIODS`], by its
    /// number.
    pub const PERIOD: Self = Self {
        id: "period",
        label: "Period",
        ..Self::ANCHOR
    };
    /// How far from their middle they are: one of [`pivots::METHODS`], by
    /// its number.
    pub const METHOD: Self = Self {
        id: "method",
        label: "Method",
        default: 0.0,
        least: 0.0,
        most: (pivots::METHODS.len() - 1) as f64,
        step: 1.0,
        names: &pivots::METHODS,
    };

    /// Whose positions a long/short ratio is of: one of [`ratio::OF`], by
    /// its number.
    pub const OF: Self = Self {
        id: "of",
        label: "Of",
        default: 0.0,
        least: 0.0,
        most: (ratio::OF.len() - 1) as f64,
        step: 1.0,
        names: &ratio::OF,
    };
    /// Which side margin positions are of: one of [`margin::SIDES`].
    pub const SIDE: Self = Self {
        id: "side",
        label: "Side",
        most: (margin::SIDES.len() - 1) as f64,
        names: &margin::SIDES,
        ..Self::OF
    };
    /// Where the options a range is implied by are from: one of
    /// [`cone::SOURCES`], by its number.
    pub const SOURCE: Self = Self {
        id: "source",
        label: "Options",
        most: (cone::SOURCES.len() - 1) as f64,
        names: &cone::SOURCES,
        ..Self::OF
    };
    /// How many price ranges open interest is shown at.
    pub const ROWS: Self = Self {
        id: "rows",
        label: "Rows",
        default: 60.0,
        least: 20.0,
        most: 120.0,
        ..Self::LENGTH
    };
    /// How many standard deviations that range goes to.
    pub const WIDTH: Self = Self {
        id: "deviations",
        least: 1.0,
        most: 2.0,
        step: 1.0,
        ..Self::DEVIATIONS
    };

    /// What open interest is counted in, and whether its level or its change
    /// is drawn: one of [`interest::UNITS`] and one of [`interest::SHOWS`].
    pub const UNIT: Self = Self {
        id: "unit",
        label: "Unit",
        most: (interest::UNITS.len() - 1) as f64,
        names: &interest::UNITS,
        ..Self::OF
    };
    pub const SHOW: Self = Self {
        id: "show",
        label: "Show",
        most: (interest::SHOWS.len() - 1) as f64,
        names: &interest::SHOWS,
        ..Self::OF
    };

    /// `value` as one it takes: the nearest of its steps within its range,
    /// and what it starts as for what is no number.
    pub fn fit(&self, value: f64) -> f64 {
        if !value.is_finite() {
            return self.default;
        }
        let steps = ((value.clamp(self.least, self.most) - self.least) / self.step).round();
        let fitted = (self.least + steps * self.step).min(self.most);
        // As it is written, not as a sum of small steps rounds.
        (fitted * 1e6).round() / 1e6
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
    pub fn saved(&self, value: f64) -> Option<String> {
        let name = self.names.get(value as usize)?;
        Some(name.to_ascii_lowercase())
    }

    /// The value saved as `saved`: a choice by its name, in either case,
    /// and otherwise a number; none for what is neither.
    pub fn read(&self, saved: &Value) -> Option<f64> {
        let named = saved.as_str().and_then(|name| {
            let known = self.names.iter();
            let mut known = known.map(|known| known.eq_ignore_ascii_case(name));
            Some(known.position(|same| same)? as f64)
        });
        named.or_else(|| saved.as_f64())
    }
}
