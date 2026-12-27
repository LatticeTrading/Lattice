//! How the figures of the published series ([`crate::data::ferris::series`])
//! are written, by their unit: a value ([`written`]) and how far one moved
//! ([`moved`]).

use super::{
    bitcoin::{hashrate, short},
    figures::Sign,
};
use crate::{
    data::ferris::series::SeriesUnit,
    format::{compact_usd, grouped, price_text, signed_percent, signed_points},
};

/// How a value in `unit` is written: `$310.2B`, `58.41%`, `5.04%`, `0.19 bp`,
/// `855.0K`.
pub(crate) fn written(unit: SeriesUnit) -> fn(f64) -> String {
    match unit {
        SeriesUnit::Price => price_text,
        SeriesUnit::Usd => compact_usd,
        SeriesUnit::Percent => |value| format!("{}%", grouped(value * 100.0, 2)),
        SeriesUnit::Yield => |value| format!("{}%", grouped(value, 2)),
        SeriesUnit::BasisPoints => |value| format!("{} bp", grouped(value, 2)),
        SeriesUnit::Ratio => |value| grouped(value, 2),
        SeriesUnit::Index => |value| {
            let figure = grouped(value, 2);
            figure
                .strip_suffix(".00")
                .map(str::to_owned)
                .unwrap_or(figure)
        },
        SeriesUnit::Hashrate => hashrate,
        SeriesUnit::Coins | SeriesUnit::Count | SeriesUnit::Other => |value| {
            if value.fract() == 0.0 && value.abs() < 1_000.0 {
                grouped(value, 0)
            } else {
                short(value)
            }
        },
    }
}

/// How far a value in `unit` moved, and which way it reads: a share in
/// points, a rate in basis points, an amount as a share of what it was. One
/// that is `about` nothing (a net flow, which may be either side of it), or
/// was nothing, moved by an amount.
pub(crate) fn moved(unit: SeriesUnit, about: bool, from: f64, to: f64) -> (String, Sign) {
    let by = to - from;
    let points = |by: f64| {
        (
            signed(by, format!("{} bp", grouped(by, 1))),
            Sign::of(by, 1),
        )
    };
    match unit {
        SeriesUnit::Percent => (signed_points(by), Sign::of_percent(by)),
        SeriesUnit::Yield => points(by * 100.0),
        SeriesUnit::BasisPoints => points(by),
        _ if !about && from > 0.0 && to >= 0.0 => {
            let share = by / from;
            (signed_percent(share), Sign::of_percent(share))
        }
        _ => {
            let amount = signed(by, written(unit)(by));
            let sign = match amount.as_bytes().first() {
                Some(b'+') => Sign::Up,
                Some(b'-') => Sign::Down,
                _ => Sign::Flat,
            };
            (amount, sign)
        }
    }
}

/// `figure`, what `by` is written as, a gain saying so; one that rounds to
/// nothing is neither.
fn signed(by: f64, figure: String) -> String {
    let counts = figure.bytes().any(|digit| matches!(digit, b'1'..=b'9'));
    if by > 0.0 && counts {
        format!("+{figure}")
    } else {
        figure
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_unit_is_written_as_what_it_is() {
        for (unit, value, read) in [
            (SeriesUnit::Usd, 310_200_000_000.0, "$310.2B"),
            (SeriesUnit::Usd, -1_250_000.0, "-$1.250M"),
            // A share comes as a fraction, a yield as it is published.
            (SeriesUnit::Percent, 0.58412, "58.41%"),
            (SeriesUnit::Yield, 5.04, "5.04%"),
            (SeriesUnit::BasisPoints, -8.61, "-8.61 bp"),
            (SeriesUnit::Coins, 855_000.0, "855.0K"),
            (SeriesUnit::Count, 42.0, "42"),
            (SeriesUnit::Index, 23.0, "23"),
            (SeriesUnit::Index, 121.344, "121.34"),
            (SeriesUnit::Ratio, 15.7, "15.70"),
            (SeriesUnit::Hashrate, 9.218e20, "921.8 EH/s"),
        ] {
            assert_eq!(written(unit)(value), read, "{unit:?}");
        }
    }

    #[test]
    fn a_move_is_told_in_what_the_unit_moves_in() {
        let read = |unit, about, from, to| {
            let (text, sign) = moved(unit, about, from, to);
            (text, sign)
        };
        for (unit, about, from, to, text, sign) in [
            (SeriesUnit::Usd, false, 200.0, 250.0, "+25.00%", Sign::Up),
            (
                SeriesUnit::Percent,
                false,
                0.58,
                0.55,
                "-3.00 pts",
                Sign::Down,
            ),
            (SeriesUnit::Yield, false, 4.91, 5.04, "+13.0 bp", Sign::Up),
            (
                SeriesUnit::BasisPoints,
                true,
                1.0,
                -0.5,
                "-1.5 bp",
                Sign::Down,
            ),
            // A net flow is no share of the one it began at, nor is
            // anything of nothing.
            (
                SeriesUnit::Usd,
                true,
                100.0,
                2_000_100.0,
                "+$2.000M",
                Sign::Up,
            ),
            (SeriesUnit::Coins, false, 0.0, 12.0, "+12", Sign::Up),
            (SeriesUnit::Usd, false, 0.0, 0.0, "$0", Sign::Flat),
            (SeriesUnit::Usd, false, 5.0, 5.0, "0.00%", Sign::Flat),
        ] {
            assert_eq!(read(unit, about, from, to), (text.to_owned(), sign));
        }
    }
}
