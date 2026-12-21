//! How the widgets that show a source's figures write one there is none
//! of ([`NONE`]) and color one that says a change, by which way it reads
//! ([`Sign`]). The account widgets write and color theirs to the cent
//! ([`super::accounts`]).

use nsh_core::prelude::*;

use crate::theme;

/// What a figure with nothing to show reads.
pub(crate) const NONE: &str = "—";

/// Which way a change reads: what colors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    Up,
    Down,
    Flat,
}

impl Sign {
    /// The sign of `value` as it is written to `places` decimals: one
    /// that rounds to nothing has none.
    pub fn of(value: f64, places: i32) -> Self {
        let shown = (value * 10f64.powi(places)).round();
        if shown > 0.0 {
            Self::Up
        } else if shown < 0.0 {
            Self::Down
        } else {
            Self::Flat
        }
    }

    /// The sign of `fraction` as [`crate::format::signed_percent`] writes
    /// it, to a hundredth of a percent.
    pub fn of_percent(fraction: f64) -> Self {
        Self::of(fraction * 100.0, 2)
    }

    /// Its color: green up, red down.
    pub fn color(self) -> AdaptiveColor {
        match self {
            Self::Up => theme::POSITIVE.get(),
            Self::Down => theme::NEGATIVE.get(),
            Self::Flat => theme::TEXT_MUTED.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format;

    #[test]
    fn a_change_is_signed_by_what_shows_of_it() {
        for (fraction, sign) in [
            (0.0125, Sign::Up),
            (-0.0027, Sign::Down),
            (0.00006, Sign::Up),
            // What rounds to nothing either way has no sign.
            (0.00004, Sign::Flat),
            (-0.00004, Sign::Flat),
            (0.0, Sign::Flat),
        ] {
            assert_eq!(Sign::of_percent(fraction), sign, "{fraction}");
            // The color says what the text does.
            let written = format::signed_percent(fraction);
            assert_eq!(written.starts_with('+'), sign == Sign::Up, "{written}");
            assert_eq!(written.starts_with('-'), sign == Sign::Down, "{written}");
        }
        assert_eq!(Sign::of(154.0, 0), Sign::Up);
        assert_eq!(Sign::of(-25.0, 0), Sign::Down);
        assert_eq!(Sign::of(0.4, 0), Sign::Flat);
        // What is no number is written `--`, which is no fall.
        assert_eq!(Sign::of_percent(f64::NAN), Sign::Flat);
    }
}
