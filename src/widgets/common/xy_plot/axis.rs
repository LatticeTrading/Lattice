//! The axes of a plot over something other than time ([`Axis`]): what kind
//! of steps one has ([`Scale`]), where it ends ([`Ends`]), and the places it
//! names.
//!
//! An axis places a value in its scale's own units (a logarithm, a square
//! root, a place's number), which are even along the plot: from there on
//! every kind is drawn, zoomed and read alike.

/// How the values of an axis are spaced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Scale {
    /// Evenly.
    Linear,
    /// By their logarithm: values above zero alone have a place.
    Log,
    /// By their square root, as days to an expiry are: values from zero on
    /// have a place, and the ones named are days a trader counts in.
    Sqrt,
    /// Places by their name, spaced evenly: a value is its place's number in
    /// this list, from 0.
    Names(Vec<String>),
}

/// Where an axis ends. One of [`Scale::Names`] shows every place, whatever
/// this says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ends {
    /// As far as what is drawn goes, with some room.
    Fit,
    /// That, and as far either side of zero: a [`Scale::Linear`] one's.
    Balanced,
    /// At these two values, whatever is drawn. A dot beyond them sits on the
    /// plot's edge.
    Fixed(f64, f64),
}

/// One axis of a plot.
#[derive(Clone, Debug)]
pub(crate) struct Axis {
    /// What it measures, in a word (`Strike`), which the plot writes at its
    /// end; empty for nothing.
    pub name: &'static str,
    pub scale: Scale,
    pub ends: Ends,
    /// How a value on it is written; a named place is its name.
    pub written: fn(f64) -> String,
}

/// From and to, in a scale's units.
pub(super) type Span = (f64, f64);

/// The room left past what is drawn at each end, of the length it takes.
const ROOM: f64 = 0.06;
/// The days a [`Scale::Sqrt`] axis names.
const DAYS: [f64; 14] = [
    1.0, 2.0, 3.0, 7.0, 14.0, 30.0, 60.0, 90.0, 180.0, 365.0, 730.0, 1_095.0, 1_825.0, 3_650.0,
];
/// The fewest places a logarithm's or the days' round values name; an axis
/// with fewer of them on it names even steps instead.
const FEW: usize = 3;

/// The span of two values in any order; none when they are the same place.
fn ordered(one: f64, other: f64) -> Option<Span> {
    (one != other).then(|| (one.min(other), one.max(other)))
}

/// `one` and `other`, and all between.
pub(super) fn joined(one: Span, other: Span) -> Span {
    (one.0.min(other.0), one.1.max(other.1))
}

/// The lowest and the highest of `units`; none of none.
pub(super) fn extent(units: impl Iterator<Item = f64>) -> Option<Span> {
    units.fold(None, |span, unit| {
        Some(span.map_or((unit, unit), |span| joined(span, (unit, unit))))
    })
}

impl Axis {
    /// Where `value` is in the scale's units; none for one that has no place
    /// on it.
    pub(super) fn on(&self, value: f64) -> Option<f64> {
        let unit = match self.scale {
            Scale::Linear | Scale::Names(_) => value,
            Scale::Log if value > 0.0 => value.ln(),
            Scale::Sqrt if value >= 0.0 => value.sqrt(),
            Scale::Log | Scale::Sqrt => return None,
        };
        unit.is_finite().then_some(unit)
    }

    /// The value at `unit`.
    pub(super) fn at(&self, unit: f64) -> f64 {
        match self.scale {
            Scale::Linear | Scale::Names(_) => unit,
            Scale::Log => unit.exp(),
            Scale::Sqrt => unit.max(0.0).powi(2),
        }
    }

    /// Where the axis ends with something drawn at `values`, from zero for
    /// bars (`zero`); none when nothing on it has a place.
    pub(super) fn span(&self, values: impl Iterator<Item = f64>, zero: bool) -> Option<Span> {
        if let Scale::Names(names) = &self.scale {
            return (!names.is_empty()).then_some((-0.5, names.len() as f64 - 0.5));
        }
        if let Ends::Fixed(from, to) = self.ends {
            return ordered(self.on(from)?, self.on(to)?);
        }
        let mut units = extent(values.filter_map(|value| self.on(value)))?;
        if zero && let Some(zero) = self.on(0.0) {
            units = joined(units, (zero, zero));
        }
        if self.ends == Ends::Balanced {
            let reach = units.0.abs().max(units.1.abs());
            units = (-reach, reach);
        }
        let length = units.1 - units.0;
        // One value alone has its own size about it.
        let room = if length > 0.0 {
            length * ROOM
        } else {
            units.0.abs().max(0.01) * ROOM
        };
        // Bars stand on the plot's edge, and there is nothing under a root.
        let (stands, hangs) = (zero && units.0 == 0.0, zero && units.1 == 0.0);
        let low = units.0 - if stands { 0.0 } else { room };
        let high = units.1 + if hangs { 0.0 } else { room };
        Some((
            if self.scale == Scale::Sqrt {
                low.max(0.0)
            } else {
                low
            },
            high,
        ))
    }

    /// The places named from one end of `span` to the other, about `most` of
    /// them at most, each with what is written there: round values, evenly
    /// apart as values where the scale has no round ones of its own.
    pub(super) fn ticks(&self, span: Span, most: usize) -> Vec<(f64, String)> {
        let (from, to) = (self.at(span.0), self.at(span.1));
        let values = match &self.scale {
            Scale::Names(names) => {
                let shown = |at: &usize| (span.0..=span.1).contains(&(*at as f64));
                let named = names.iter().enumerate().filter(|(at, _)| shown(at));
                return named.map(|(at, name)| (at as f64, name.clone())).collect();
            }
            Scale::Linear => even(from, to, most),
            Scale::Log => few_or_even(decades(from, to), from, to, most),
            Scale::Sqrt => few_or_even(DAYS.to_vec(), from, to, most),
        };
        values
            .into_iter()
            .filter_map(|value| Some((self.on(value)?, (self.written)(value))))
            .collect()
    }
}

/// `values` from `from` to `to` where there are a few, else even steps.
fn few_or_even(values: Vec<f64>, from: f64, to: f64, most: usize) -> Vec<f64> {
    let shown: Vec<f64> = values
        .into_iter()
        .filter(|value| (from..=to).contains(value))
        .collect();
    if shown.len() < FEW {
        even(from, to, most)
    } else {
        shown
    }
}

/// 1, 2 and 5 of every power of ten from `from` to `to`.
fn decades(from: f64, to: f64) -> Vec<f64> {
    if !(from > 0.0 && to.is_finite()) {
        return Vec::new();
    }
    let powers = from.log10().floor() as i32..=to.log10().ceil() as i32;
    powers
        .flat_map(|power| [1.0, 2.0, 5.0].map(|round| round * 10_f64.powi(power)))
        .collect()
}

/// The multiples of a round step (1, 2 or 5 of a power of ten) from `from`
/// to `to`, at most `most` steps apart.
fn even(from: f64, to: f64, most: usize) -> Vec<f64> {
    let least = (to - from) / most.max(1) as f64;
    if !(least.is_finite() && least > 0.0) {
        return Vec::new();
    }
    let power = 10_f64.powf(least.log10().floor());
    let rounds = [1.0, 2.0, 5.0, 10.0].into_iter();
    let step = rounds
        .map(|round| round * power)
        // A hair less, for what the powers round off.
        .find(|step| *step >= least * (1.0 - 1e-9))
        .unwrap_or(10.0 * power);
    let first = (from / step - 1e-9).ceil() as i64;
    let last = (to / step + 1e-9).floor() as i64;
    (first..=last).map(|at| at as f64 * step).collect()
}
