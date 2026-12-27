//! How two series of returns move together, for every widget that says so:
//! Pearson's coefficient ([`correlation`]) and beta ([`beta`]) of returns
//! matched pair by pair, and how a figure of either reads ([`figure`]).
//!
//! With fewer than [`MIN_SAMPLES`] pairs there is no figure
//! ([`Comovement::TooFew`]) rather than one a handful of them made, and none
//! where a series that did not move leaves it undefined
//! ([`Comovement::Flat`]).
//!
//! Nothing here knows whose returns they are or how they were matched: the
//! caller hands in the pairs. They are returns, never prices, which move
//! together merely by both going somewhere.

/// The fewest pairs a figure is given for.
pub(crate) const MIN_SAMPLES: usize = 20;

/// A figure of how two series of returns move together, or why there is
/// none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Comovement {
    /// The figure, of `samples` pairs.
    Value { value: f64, samples: usize },
    /// Too few pairs to say.
    TooFew { samples: usize },
    /// A series the figure is a share of did not move over the pairs.
    Flat { samples: usize },
}

impl Comovement {
    /// The figure, when there is one.
    pub fn value(self) -> Option<f64> {
        match self {
            Self::Value { value, .. } => Some(value),
            Self::TooFew { .. } | Self::Flat { .. } => None,
        }
    }

    /// How many pairs there were.
    #[cfg(test)]
    pub fn samples(self) -> usize {
        match self {
            Self::Value { samples, .. } | Self::TooFew { samples } | Self::Flat { samples } => {
                samples
            }
        }
    }

    /// `together` as a share of `scale`, of `samples` pairs.
    fn of(together: f64, scale: f64, samples: usize) -> Self {
        if scale <= 0.0 || !scale.is_finite() {
            return Self::Flat { samples };
        }
        Self::Value {
            value: together / scale,
            samples,
        }
    }
}

/// How far each side of some pairs strays from its mean, squared, and both
/// together, summed over the pairs.
struct Sums {
    first: f64,
    second: f64,
    together: f64,
}

/// The sums of `pairs`; none of too few.
fn sums(pairs: &[(f64, f64)]) -> Option<Sums> {
    if pairs.len() < MIN_SAMPLES {
        return None;
    }
    let count = pairs.len() as f64;
    let mean_first = pairs.iter().map(|(first, _)| first).sum::<f64>() / count;
    let mean_second = pairs.iter().map(|(_, second)| second).sum::<f64>() / count;
    let mut sums = Sums {
        first: 0.0,
        second: 0.0,
        together: 0.0,
    };
    for (first, second) in pairs {
        let (first, second) = (first - mean_first, second - mean_second);
        sums.first += first * first;
        sums.second += second * second;
        sums.together += first * second;
    }
    Some(sums)
}

/// Pearson's coefficient of `pairs`, from -1 (each moves against the other)
/// to 1 (they move as one); the same whichever side is first.
pub(crate) fn correlation(pairs: &[(f64, f64)]) -> Comovement {
    let samples = pairs.len();
    let Some(sums) = sums(pairs) else {
        return Comovement::TooFew { samples };
    };
    let scale = (sums.first * sums.second).sqrt();
    match Comovement::of(sums.together, scale, samples) {
        Comovement::Value { value, samples } => Comovement::Value {
            value: value.clamp(-1.0, 1.0),
            samples,
        },
        none => none,
    }
}

/// The beta of `pairs`' first side to their second, the benchmark: how far
/// the first moved for each 1% of the second's, on average. 2 is twice as
/// far, 0 no matter what the benchmark did.
pub(crate) fn beta(pairs: &[(f64, f64)]) -> Comovement {
    let samples = pairs.len();
    match sums(pairs) {
        Some(sums) => Comovement::of(sums.together, sums.second, samples),
        None => Comovement::TooFew { samples },
    }
}

/// A coefficient or a beta as it is written: two decimals, and no sign on a
/// zero.
pub(crate) fn figure(value: f64) -> String {
    let text = format!("{value:.2}");
    if text == "-0.00" {
        "0.00".to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` returns of a benchmark that goes up and down.
    fn benchmark(count: usize) -> Vec<f64> {
        (0..count)
            .map(|at| 0.01 * (at as f64 * 1.7).sin())
            .collect()
    }

    fn paired(benchmark: &[f64], of: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
        benchmark.iter().map(|value| (of(*value), *value)).collect()
    }

    #[test]
    fn beta_is_how_far_the_first_moves_for_the_second() {
        let returns = benchmark(40);
        // Twice as far and a little more each time: the steady part is no
        // beta.
        let twice = paired(&returns, |value| 2.0 * value + 0.001);
        assert!((beta(&twice).value().unwrap() - 2.0).abs() < 1e-9);
        assert!((correlation(&twice).value().unwrap() - 1.0).abs() < 1e-9);
        let against = paired(&returns, |value| -0.5 * value);
        assert!((beta(&against).value().unwrap() + 0.5).abs() < 1e-9);
        // The other way round it is another figure.
        let turned: Vec<(f64, f64)> = twice.iter().map(|(a, b)| (*b, *a)).collect();
        assert!((beta(&turned).value().unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn what_did_not_move_has_a_beta_but_no_correlation() {
        let still = paired(&benchmark(30), |_| 0.0);
        assert_eq!(correlation(&still), Comovement::Flat { samples: 30 });
        assert_eq!(beta(&still).value().map(figure).as_deref(), Some("0.00"));
        // To a benchmark that did not move there is neither.
        let turned: Vec<(f64, f64)> = still.iter().map(|(a, b)| (*b, *a)).collect();
        assert_eq!(beta(&turned), Comovement::Flat { samples: 30 });
        assert_eq!(correlation(&turned), Comovement::Flat { samples: 30 });
    }

    #[test]
    fn too_few_pairs_give_neither() {
        let pairs = paired(&benchmark(MIN_SAMPLES), |value| value);
        assert!(beta(&pairs).value().is_some() && correlation(&pairs).value().is_some());
        let few = Comovement::TooFew {
            samples: MIN_SAMPLES - 1,
        };
        assert_eq!((beta(&pairs[1..]), correlation(&pairs[1..])), (few, few));
        assert_eq!(beta(&[]), Comovement::TooFew { samples: 0 });
    }
}
