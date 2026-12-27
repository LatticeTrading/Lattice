//! The Yield Curve's curves, read out of the series' newest values
//! ([`Curves::of`]), and which series those are ([`ids`]).

use crate::{
    data::ferris::series::{LatestSeries, SeriesPoint},
    widgets::common::latest::{Since, find},
};

/// The maturities the Treasury publishes a yield of, as its series name
/// them, and the plot.
pub(super) const MATURITIES: [&str; 14] = [
    "1M", "6W", "2M", "3M", "4M", "6M", "1Y", "2Y", "3Y", "5Y", "7Y", "10Y", "20Y", "30Y",
];
/// Those it publishes a real one of.
const REAL: [&str; 5] = ["5Y", "7Y", "10Y", "20Y", "30Y"];

/// What the 10-year yield is over a shorter one.
pub(super) const TWO_TO_TEN: &str = "us.spread.2y-10y";
pub(super) const THREE_MONTHS_TO_TEN: &str = "us.spread.3m-10y";

/// The series of the yield of `maturity`.
pub(super) fn yield_of(maturity: &str) -> String {
    format!("us.yield.{}", maturity.to_lowercase())
}

fn real_of(maturity: &str) -> String {
    format!("us.real-yield.{}", maturity.to_lowercase())
}

/// Every series the widget reads.
pub(super) fn ids() -> Vec<String> {
    let nominal = MATURITIES.iter().map(|maturity| yield_of(maturity));
    let real = REAL.iter().map(|maturity| real_of(maturity));
    let spreads = [TWO_TO_TEN, THREE_MONTHS_TO_TEN].map(str::to_owned);
    nominal.chain(real).chain(spreads).collect()
}

/// One day's yields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Curve {
    /// The day; none for a curve there is none of.
    pub day: Option<SeriesPoint>,
    /// In percent, one a maturity of [`MATURITIES`]: none where none was
    /// published that day.
    pub yields: Vec<Option<f64>>,
}

impl Curve {
    /// The curve of the newest day among `points`, one a maturity.
    fn of(points: Vec<Option<SeriesPoint>>) -> Self {
        let known = points.iter().flatten().copied();
        let day = known.max_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
        let same = |point: &SeriesPoint| day.is_some_and(|day| day.time_ms == point.time_ms);
        Self {
            yields: points
                .into_iter()
                .map(|point| Some(point.filter(same)?.value))
                .collect(),
            day,
        }
    }
}

/// What the plot draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Curves {
    pub latest: Curve,
    /// The one it is compared with.
    pub before: Curve,
    /// The real ones, both none unless they are asked for.
    pub real: Option<(Curve, Curve)>,
}

impl Curves {
    /// The curves among `latest`, compared with those `since`, the `real`
    /// ones too if asked for.
    pub fn of(latest: &[LatestSeries], since: Since, real: bool) -> Self {
        let both = |id: fn(&str) -> String| {
            let series: Vec<Option<&LatestSeries>> = MATURITIES
                .iter()
                .map(|maturity| find(latest, &id(maturity)))
                .collect();
            let now = series.iter().map(|series| (*series)?.point).collect();
            let then = series.iter();
            let then = then.map(|series| (*series)?.before(since.days())).collect();
            (Curve::of(now), Curve::of(then))
        };
        let (now, before) = both(yield_of);
        Self {
            latest: now,
            before,
            real: real.then(|| both(real_of)),
        }
    }

    /// Whether there is a curve to draw.
    pub fn is_empty(&self) -> bool {
        self.latest.day.is_none()
    }
}
