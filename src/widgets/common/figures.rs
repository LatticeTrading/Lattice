//! How the widgets that show a source's figures write one there is none
//! of ([`NONE`]) and color one that says a change, by which way it reads
//! ([`Sign`]), and a stretch of time ([`span`]). The account widgets write and color theirs to the cent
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

/// A stretch of time in its two largest units: `6d 8h`, `3h 12m`,
/// `10m 18s`, `42s`; a smaller unit of nothing is still written
/// (`3h 0m`), where a chart measurement's time leaves it out.
pub(crate) fn span(ms: f64) -> String {
    if !ms.is_finite() || ms < 0.0 {
        return NONE.to_owned();
    }
    let secs = (ms / 1000.0).round() as u64;
    let (days, hours, minutes, seconds) =
        (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, _) => format!("{minutes}m {seconds}s"),
        (0, _, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format;

    #[test]
    fn a_stretch_of_time_reads_in_its_two_largest_units() {
        assert_eq!(span(618_326.0), "10m 18s");
        assert_eq!(span(547_218_510.0), "6d 8h");
        assert_eq!(span(11_520_000.0), "3h 12m");
        assert_eq!(span(42_000.0), "42s");
        assert_eq!(span(-1.0), NONE);
    }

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
