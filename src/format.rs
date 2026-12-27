//! Numbers as Lattice shows them, and decimal text compared exactly.
//!
//! Market data arrives as decimal strings (`"0.00005"`) or JSON numbers.
//! These helpers work on the text, so a price is never rounded through a
//! float on its way to the screen or into a sort.

use std::cmp::Ordering;

/// Whether `size` reaches `step` once rounded to `places` decimals, as it
/// is written: `9.9996` reaches 10 at three.
pub(crate) fn reaches(size: f64, step: f64, places: i32) -> bool {
    let scale = 10f64.powi(places);
    (size * scale).round() >= step * scale
}

/// A price as the old app's GPU widgets wrote it (`formatPrice` of
/// `chart-gl/theme.ts`, which the chart and the order book shared): fewer
/// decimals the larger it rounds to (`9999.996` reads `10000.0`), `--` for
/// one that is no number.
pub fn price_text(price: f64) -> String {
    if !price.is_finite() {
        return "--".to_owned();
    }
    let places = price_places(price);
    format!("{price:.places$}")
}

/// One price over another: as [`price_text`] writes it, but one under 1 with
/// five figures however small it is (`0.031984`, `0.0000012345`), for what is
/// between two of them.
pub fn ratio_text(ratio: f64) -> String {
    let size = ratio.abs();
    if !ratio.is_finite() || size >= 1.0 || size == 0.0 {
        return price_text(ratio);
    }
    let places = (4.0 - size.log10().floor()).clamp(5.0, 16.0) as usize;
    format!("{ratio:.places$}")
}

/// The decimals [`price_text`] writes a price of `price`'s size with, for
/// what is written beside prices in their own decimals (a difference
/// between two).
pub fn price_places(price: f64) -> usize {
    match price.abs() {
        size if reaches(size, 10_000.0, 2) => 1,
        size if reaches(size, 1_000.0, 3) => 2,
        size if reaches(size, 1.0, 5) => 3,
        _ => 5,
    }
}

/// An amount as the old order book wrote it (`formatCompactCount`):
/// millions with two decimals (`1.25M`), thousands with one (`19.3k`),
/// anything smaller as the nearest whole number. One that rounds to a
/// thousand of its size is written in the next (`1.00M`, not `1000.0k`).
pub fn compact_count(value: f64) -> String {
    if reaches(value / 1_000.0, 1_000.0, 1) {
        format!("{:.2}M", value / 1_000_000.0)
    } else if reaches(value, 1_000.0, 0) {
        format!("{:.1}k", value / 1_000.0)
    } else {
        // Halves round up, as JavaScript's `Math.round`; never `-0`.
        let whole = (value + 0.5).floor();
        format!("{:.0}", if whole == 0.0 { 0.0 } else { whole })
    }
}

/// Unit letters of [`compact_amount`]: thousands up to quintillions.
const COMPACT_UNITS: [&str; 6] = ["k", "M", "B", "T", "P", "E"];

/// A plain decimal's sign, integer digits and fraction digits; `None` for
/// anything else (an exponent, spaces, no digits).
fn plain_decimal(text: &str) -> Option<(&str, &str, &str)> {
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'+' | b'-') => text.split_at(1),
        _ => ("", text),
    };
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    (!whole.is_empty() && digits(whole) && digits(fraction)).then_some((sign, whole, fraction))
}

/// Adds one to a string of decimal digits (`"199"` → `"200"`, `"99"` →
/// `"100"`).
fn increment(digits: &str) -> String {
    let mut out = digits.as_bytes().to_vec();
    for byte in out.iter_mut().rev() {
        if *byte == b'9' {
            *byte = b'0';
        } else {
            *byte += 1;
            return String::from_utf8(out).unwrap_or_default();
        }
    }
    let mut grown = String::with_capacity(out.len() + 1);
    grown.push('1');
    grown.push_str(std::str::from_utf8(&out).unwrap_or_default());
    grown
}

/// A decimal amount in a short form (the old app's `formatCompactAmount`):
/// three significant digits in the thousands, two from millions upward,
/// trailing zeros trimmed, half-up rounding (`"3456458.78"` → `"3.5M"`).
/// Amounts below 1000 and text that is not a plain decimal stay as given.
pub fn compact_amount(amount: &str) -> String {
    let Some((sign, whole, fraction)) = plain_decimal(amount) else {
        return amount.to_owned();
    };
    let integer_digits = whole.trim_start_matches('0').len();
    if integer_digits <= 3 {
        return amount.to_owned();
    }
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    let mut magnitude = integer_digits - 1;
    let mut unit = magnitude / 3;
    if unit > COMPACT_UNITS.len() {
        return amount.to_owned();
    }
    let significant = if unit == 1 { 3 } else { 2 };
    let mut mantissa = digits[..significant].to_owned();
    if digits
        .as_bytes()
        .get(significant)
        .is_some_and(|&d| d >= b'5')
    {
        mantissa = increment(&mantissa);
        if mantissa.len() > significant {
            mantissa = "1".to_owned();
            magnitude += 1;
            unit = magnitude / 3;
            if unit > COMPACT_UNITS.len() {
                return amount.to_owned();
            }
        }
    }
    let scaled = magnitude - unit * 3 + 1;
    let decimals = (if unit == 1 { 3_usize } else { 2 }).saturating_sub(scaled);
    let mut padded = mantissa;
    while padded.len() < scaled + decimals {
        padded.push('0');
    }
    let (integer, rest) = padded.split_at(scaled);
    let rest = rest.trim_end_matches('0');
    let unit = COMPACT_UNITS[unit - 1];
    if rest.is_empty() {
        format!("{sign}{integer}{unit}")
    } else {
        format!("{sign}{integer}.{rest}{unit}")
    }
}

/// A funding percentage for display (the old app's `formatFundingRate`):
/// at most five decimals, rounded half away from zero, no grouping, and
/// never `-0`.
pub fn funding_rate(value: &str) -> String {
    const PLACES: usize = 5;
    let Some((sign, whole, fraction)) = plain_decimal(value) else {
        return match value.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => funding_rate(&format!("{:.*}", PLACES + 1, number)),
            _ => value.to_owned(),
        };
    };
    let kept: String = fraction
        .chars()
        .chain(std::iter::repeat('0'))
        .take(PLACES)
        .collect();
    let mut digits = format!("{whole}{kept}");
    if fraction.as_bytes().get(PLACES).is_some_and(|&d| d >= b'5') {
        digits = increment(&digits);
    }
    let (integer, fraction) = digits.split_at(digits.len() - PLACES);
    let integer = integer.trim_start_matches('0');
    let integer = if integer.is_empty() { "0" } else { integer };
    let fraction = fraction.trim_end_matches('0');
    let sign = if sign == "-" && (integer != "0" || !fraction.is_empty()) {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{integer}")
    } else {
        format!("{sign}{integer}.{fraction}")
    }
}

/// A figure with `places` decimals and its thousands grouped
/// (`13,109.48`), `--` for one that is no number. One that rounds to zero
/// has no sign.
pub fn grouped(value: f64, places: usize) -> String {
    if !value.is_finite() {
        return "--".to_owned();
    }
    let digits = format!("{:.places$}", value.abs());
    let (whole, fraction) = digits.split_once('.').unwrap_or((&digits, ""));
    let mut out = String::with_capacity(digits.len() + whole.len() / 3 + 1);
    if value < 0.0 && digits.bytes().any(|digit| matches!(digit, b'1'..=b'9')) {
        out.push('-');
    }
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// An amount of US dollars to the cent: `$13,109.48`, `-$100.01`.
pub fn usd(value: f64) -> String {
    let figure = grouped(value, 2);
    if !value.is_finite() {
        return figure;
    }
    match figure.strip_prefix('-') {
        Some(magnitude) => format!("-${magnitude}"),
        None => format!("${figure}"),
    }
}

/// A time left as a countdown shows it: `07:59:05`, to the second above.
pub fn countdown(left_ms: f64) -> String {
    // `as` saturates, and makes zero of what is no number.
    let seconds = (left_ms / 1000.0).ceil().max(0.0) as u64;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The sizes [`compact_usd`] counts in, largest first, and their letters.
const USD_UNITS: [(f64, &str); 4] = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")];

/// An amount of US dollars in a short form, four figures of it, for totals
/// too large to read to the cent (a protocol's value locked): `$7.151B`,
/// `$72.84M`, `$728.4K`, `$950`; `--` for one that is no number. The size
/// and the places are those of what it rounds to: `$999.96K` reads
/// `$1.000M`, `$99.996K` reads `$100.0K`.
pub fn compact_usd(value: f64) -> String {
    if !value.is_finite() {
        return "--".to_owned();
    }
    let size = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    let smallest = USD_UNITS.len() - 1;
    // A size is reached by what the one below writes as a thousand once
    // rounded: one place of the size below, whole dollars below the
    // smallest.
    let reached = USD_UNITS.iter().enumerate().find(|&(at, &(unit, _))| {
        reaches(size / (unit / 1_000.0), 1_000.0, i32::from(at < smallest))
    });
    match reached {
        Some((_, &(unit, letter))) => {
            let scaled = size / unit;
            let places = match scaled {
                scaled if reaches(scaled, 100.0, 2) => 1,
                scaled if reaches(scaled, 10.0, 3) => 2,
                _ => 3,
            };
            format!("{sign}${scaled:.places$}{letter}")
        }
        None => match size.round_ties_even() {
            0.0 => "$0".to_owned(),
            whole => format!("{sign}${whole}"),
        },
    }
}

/// [`usd`] for what was gained or lost: a gain says so (`+$5.00`), and
/// nothing either way is `$0.00`.
pub fn signed_usd(value: f64) -> String {
    let amount = usd(value);
    if value > 0.0 && amount != "$0.00" {
        format!("+{amount}")
    } else {
        amount
    }
}

/// A fraction as a percentage with two decimals, a gain saying so:
/// `+1.25%`, `-0.27%`, `0.00%`.
pub fn signed_percent(fraction: f64) -> String {
    let figure = grouped(fraction * 100.0, 2);
    if !fraction.is_finite() {
        figure
    } else if fraction > 0.0 && figure != "0.00" {
        format!("+{figure}%")
    } else {
        format!("{figure}%")
    }
}

/// A difference between two shares as points of them, `fraction` of the
/// whole, signed and rounded as [`signed_percent`] is: `+1.25 pts`.
pub fn signed_points(fraction: f64) -> String {
    let percent = signed_percent(fraction);
    match percent.strip_suffix('%') {
        Some(figure) => format!("{figure} pts"),
        None => percent,
    }
}

/// How much of something is held: fewer decimals the more there is (two
/// from a thousand, four from one, six below), without trailing zeros, its
/// thousands grouped (`2,000`, `14.6255`, `0.0335`).
pub fn quantity(value: f64) -> String {
    let places = match value.abs() {
        size if size >= 1_000.0 => 2,
        size if size >= 1.0 => 4,
        _ => 6,
    };
    let figure = grouped(value, places);
    if figure.contains('.') {
        figure
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        figure
    }
}

/// A decimal's sign, its order of magnitude, and its digits from the first
/// that is not zero, for [`compare_decimals`]. Read in place: nothing is
/// built.
fn magnitude(text: &str) -> (i8, i64, impl Iterator<Item = u8> + '_) {
    let text = text.trim();
    let (mantissa, power) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let power: i64 = power.trim_start_matches('+').parse().unwrap_or(0);
    let unsigned = mantissa.trim_start_matches(['+', '-']);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = || {
        whole
            .bytes()
            .chain(fraction.bytes())
            .map(|digit| digit.to_ascii_lowercase())
    };
    let zeros = digits().take_while(|digit| *digit == b'0').count();
    let significant = whole.len() + fraction.len() - zeros;
    let sign = match (significant, mantissa.starts_with('-')) {
        (0, _) => 0,
        (_, true) => -1,
        (_, false) => 1,
    };
    let order = power
        .saturating_add(significant as i64)
        .saturating_sub(fraction.len() as i64);
    (sign, order, digits().skip(zeros))
}

/// Compares two decimal strings exactly, exponents included, without
/// rounding through a float (the old app's `compareScreenerDecimals`).
pub fn compare_decimals(left: &str, right: &str) -> Ordering {
    // Most that are equal are written the same.
    if left == right {
        return Ordering::Equal;
    }
    let (a_sign, a_order, mut a_digits) = magnitude(left);
    let (b_sign, b_order, mut b_digits) = magnitude(right);
    if a_sign != b_sign {
        return a_sign.cmp(&b_sign);
    }
    if a_sign == 0 {
        return Ordering::Equal;
    }
    let unsigned = a_order.cmp(&b_order).then_with(|| {
        // The shorter one goes on in zeros.
        loop {
            match (a_digits.next(), b_digits.next()) {
                (None, None) => return Ordering::Equal,
                (a, b) => match a.unwrap_or(b'0').cmp(&b.unwrap_or(b'0')) {
                    Ordering::Equal => {}
                    apart => return apart,
                },
            }
        }
    });
    if a_sign < 0 {
        unsigned.reverse()
    } else {
        unsigned
    }
}

/// The float nearest to a decimal string, to sort many of them by: two
/// that differ are in the order [`compare_decimals`] gives, and two that do
/// not may still be apart, which only it can tell. NaN, which compares with
/// nothing, for text whose float could mislead: no decimal, or one past
/// what a float holds.
pub fn nearest(text: &str) -> f64 {
    let text = text.trim();
    match text.parse::<f64>() {
        Ok(near) if near == 0.0 && text.contains(['e', 'E']) => f64::NAN,
        Ok(near) if near.is_finite() => near,
        _ => f64::NAN,
    }
}

/// Text in a reader's order: letters regardless of case first, then case.
/// Each character is folded to lower case as the two are read, so nothing
/// is built to compare them.
pub fn compare_text(left: &str, right: &str) -> Ordering {
    folded(left)
        .cmp(folded(right))
        .then_with(|| left.cmp(right))
}

fn folded(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}

/// What sorts texts as [`compare_text`] does, to sort many of them by: each
/// is folded once.
pub fn text_key(text: &str) -> (String, &str) {
    (folded(text).collect(), text)
}

/// The date of the day `days` after 1970-01-01: its year, month (1 to 12)
/// and day of the month (Howard Hinnant's days-to-civil algorithm).
pub fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The days from 1970-01-01 to `day` of `month` (1 to 12) of `year`: the
/// other way of [`civil_date`].
pub fn civil_days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, year_of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A Unix time in milliseconds as ISO 8601 UTC (`2026-11-12T08:30:00.000Z`,
/// what the old app's tooltips showed), or `unknown` without one or outside
/// years 0-9999.
pub fn iso_time(ms: Option<f64>) -> String {
    const DAY_MS: i64 = 86_400_000;
    let Some(ms) = ms.filter(|ms| ms.is_finite() && ms.abs() < 2.5e14) else {
        return "unknown".to_owned();
    };
    let ms = ms.floor() as i64;
    let (days, in_day) = (ms.div_euclid(DAY_MS), ms.rem_euclid(DAY_MS));
    let (year, month, day) = civil_date(days);
    if !(0..=9999).contains(&year) {
        return "unknown".to_owned();
    }
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        in_day / 3_600_000,
        in_day / 60_000 % 60,
        in_day / 1000 % 60,
        in_day % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`compare_decimals`] spelled out: each decimal's significant digits,
    /// written to one length.
    fn compared_in_full(left: &str, right: &str) -> Ordering {
        fn magnitude(text: &str) -> (i8, i64, String) {
            let lower = text.trim().to_ascii_lowercase();
            let (mantissa, power) = lower.split_once('e').unwrap_or((&lower, "0"));
            let power: i64 = power.trim_start_matches('+').parse().unwrap_or(0);
            let unsigned = mantissa.trim_start_matches(['+', '-']);
            let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
            let joined = format!("{whole}{fraction}");
            let raw = joined.trim_start_matches('0');
            let digits = raw.trim_end_matches('0');
            if digits.is_empty() {
                return (0, 0, String::new());
            }
            let order = power + raw.len() as i64 - fraction.len() as i64;
            let sign = if mantissa.starts_with('-') { -1 } else { 1 };
            (sign, order, digits.to_owned())
        }
        let ((a, a_order, a_digits), (b, b_order, b_digits)) = (magnitude(left), magnitude(right));
        let size = a_digits.len().max(b_digits.len());
        let unsigned = a_order
            .cmp(&b_order)
            .then_with(|| format!("{a_digits:0<size$}").cmp(&format!("{b_digits:0<size$}")));
        a.cmp(&b).then(match a {
            0 => Ordering::Equal,
            ..0 => unsigned.reverse(),
            _ => unsigned,
        })
    }

    #[test]
    fn decimals_compare_exactly_and_their_floats_never_contradict_it() {
        let decimals = [
            "0",
            "0.0",
            "-0",
            "0e5",
            "00.000",
            "1",
            "1.0",
            "+1",
            "01.00",
            "1e0",
            "10e-1",
            "0.1e1",
            "100",
            "1e2",
            "1E+2",
            "0.01",
            "0.01000",
            "1e-2",
            ".01",
            "-0.01",
            "-0.0100",
            "-1",
            "-2",
            // More digits than a float holds.
            "0.1",
            "0.10000000000000000001",
            "0.10000000000000000002",
            "9007199254740992",
            "9007199254740993",
            "9007199254740993.0",
            "-9007199254740993",
            "123456789.123456789123",
            "123456789.123456789124",
            // Past what a float reaches, either way.
            "1e400",
            "1e401",
            "-1e400",
            "1e-400",
            "1e-401",
            "-1e-400",
            "1e-99999999999999999999",
            "1e99999999999999999999",
            // No decimals.
            "",
            ".",
            "-",
            " 1 ",
            "nan",
            "NaN",
            "inf",
            "-inf",
            "infinity",
            "--5",
            "1.2.3",
            "abc",
            "ABC",
            "1e",
            "e5",
        ];
        for left in decimals {
            for right in decimals {
                let exact = compared_in_full(left, right);
                assert_eq!(compare_decimals(left, right), exact, "{left:?} {right:?}");
                match nearest(left).partial_cmp(&nearest(right)) {
                    None | Some(Ordering::Equal) => {}
                    Some(near) => assert_eq!(near, exact, "the floats of {left:?} {right:?}"),
                }
            }
        }
        // An ordinary figure is told by its float.
        assert_eq!(nearest(" -0.0125 "), -0.0125);
        assert_eq!(nearest("0.0"), 0.0);
    }

    #[test]
    fn texts_sort_by_their_keys_as_they_compare() {
        let texts = [
            "btc", "BTC", "Btc", "ETH/USDT", "eth/usdc", "", "ß", "SS", "ΑΣ", "ας", "ασ", "İ", "i",
            "0G", "_",
        ];
        for left in texts {
            for right in texts {
                assert_eq!(
                    text_key(left).cmp(&text_key(right)),
                    compare_text(left, right),
                    "{left:?} {right:?}"
                );
            }
        }
    }

    #[test]
    fn large_dollar_amounts_are_written_short_in_four_figures() {
        assert_eq!(compact_usd(7_151_116_329.0), "$7.151B");
        assert_eq!(compact_usd(108_117_746_518.9), "$108.1B");
        assert_eq!(compact_usd(72_840_000.0), "$72.84M");
        assert_eq!(compact_usd(1_234_000_000_000.0), "$1.234T");
        assert_eq!(compact_usd(512_340.0), "$512.3K");
        assert_eq!(compact_usd(1_000.0), "$1.000K");
        assert_eq!(compact_usd(950.4), "$950");
        assert_eq!(compact_usd(0.0), "$0");
        assert_eq!(compact_usd(-0.2), "$0");
        assert_eq!(compact_usd(-2_500_000.0), "-$2.500M");
        // What rounds up into the next size is written in it.
        assert_eq!(compact_usd(999_960.0), "$1.000M");
        assert_eq!(compact_usd(999.6), "$1.000K");
        assert_eq!(compact_usd(999_999_999_999.0), "$1.000T");
        assert_eq!(compact_usd(f64::NAN), "--");
        assert_eq!(compact_usd(f64::INFINITY), "--");
    }

    #[test]
    fn a_short_dollar_amount_takes_the_places_of_what_it_rounds_to() {
        for (value, written) in [
            // Each step of a size, just short of it and rounding up to it.
            (9_999.4, "$9.999K"),
            (9_999.6, "$10.00K"),
            (99_994.0, "$99.99K"),
            (99_996.0, "$100.0K"),
            (-99_996.0, "-$100.0K"),
            (9_999_600.0, "$10.00M"),
            (99_996_000.0, "$100.0M"),
            (99_996_000_000.0, "$100.0B"),
            (9.9996e12, "$10.00T"),
            // Past the largest size, a figure grows.
            (1.5e15, "$1500.0T"),
        ] {
            assert_eq!(compact_usd(value), written, "{value}");
        }
    }

    #[test]
    fn a_compact_count_takes_the_unit_of_what_it_rounds_to() {
        for (value, written) in [
            (999.4, "999"),
            (999.5, "1.0k"),
            (999_949.0, "999.9k"),
            (999_950.0, "1.00M"),
            // Past millions, and below nothing, it is written as before.
            (1_250_000_000.0, "1250.00M"),
            (-5_000.0, "-5000"),
        ] {
            assert_eq!(compact_count(value), written, "{value}");
        }
    }

    #[test]
    fn a_price_takes_the_places_of_what_it_rounds_to() {
        for (price, written) in [
            (0.999_994, "0.99999"),
            (0.999_996, "1.000"),
            (999.999_4, "999.999"),
            (999.999_6, "1000.00"),
            (9_999.994, "9999.99"),
            (9_999.996, "10000.0"),
            (-9_999.996, "-10000.0"),
        ] {
            assert_eq!(price_text(price), written, "{price}");
        }
        assert_eq!(price_places(9_999.996), 1);
    }

    #[test]
    fn figures_are_grouped_signed_and_rounded_as_they_show() {
        assert_eq!(grouped(13_109.482_328, 2), "13,109.48");
        assert_eq!(grouped(1_234_567.0, 0), "1,234,567");
        assert_eq!(grouped(999.995, 2), "1,000.00");
        assert_eq!(grouped(-1_000.5, 1), "-1,000.5");
        assert_eq!(grouped(12.0, 2), "12.00");
        // What rounds to zero has no sign; what is no number says so.
        assert_eq!(grouped(-0.004, 2), "0.00");
        assert_eq!(grouped(f64::NAN, 2), "--");
        assert_eq!(grouped(f64::INFINITY, 2), "--");

        assert_eq!(usd(13_109.482_328), "$13,109.48");
        assert_eq!(usd(-100.014), "-$100.01");
        assert_eq!(usd(0.0), "$0.00");
        assert_eq!(usd(f64::NAN), "--");

        assert_eq!(signed_usd(5.0), "+$5.00");
        assert_eq!(signed_usd(-5.0), "-$5.00");
        assert_eq!(signed_usd(0.0), "$0.00");
        assert_eq!(signed_usd(0.004), "$0.00");
        assert_eq!(signed_usd(-0.004), "$0.00");

        assert_eq!(signed_percent(0.0125), "+1.25%");
        assert_eq!(signed_percent(-0.002_678_9), "-0.27%");
        assert_eq!(signed_percent(0.0), "0.00%");
        assert_eq!(signed_percent(0.000_04), "0.00%");
        assert_eq!(signed_percent(f64::NAN), "--");
        assert_eq!(signed_points(0.0125), "+1.25 pts");
        assert_eq!(signed_points(-0.000_04), signed_points(0.0));
        assert_eq!(signed_points(f64::NAN), "--");
    }

    #[test]
    fn a_quantity_has_fewer_decimals_the_more_there_is() {
        assert_eq!(quantity(2_000.0), "2,000");
        assert_eq!(quantity(12_345.678), "12,345.68");
        assert_eq!(quantity(14.625_485), "14.6255");
        assert_eq!(quantity(20.0), "20");
        assert_eq!(quantity(0.0335), "0.0335");
        assert_eq!(quantity(0.000_012_3), "0.000012");
        assert_eq!(quantity(0.0), "0");
        assert_eq!(quantity(-0.1), "-0.1");
        assert_eq!(quantity(100.0), "100");
    }

    #[test]
    fn a_ratio_keeps_its_figures_however_small_it_is() {
        for (ratio, text) in [
            (0.031984, "0.031984"),
            (0.0000012345, "0.0000012345"),
            (0.5, "0.50000"),
            (31.265, "31.265"),
            (0.0, "0.00000"),
            (-0.031984, "-0.031984"),
            (f64::NAN, "--"),
        ] {
            assert_eq!(ratio_text(ratio), text);
        }
    }

    #[test]
    fn text_reads_regardless_of_case_and_then_by_it() {
        let mut names = [
            "lido",
            "Zeta",
            "éclair",
            "aave",
            "İstanbul",
            "Aave",
            "ab",
            "istanbul",
            "Éclair",
            "AAVE",
            "Aa",
        ];
        names.sort_by(|a, b| compare_text(a, b));
        assert_eq!(
            names,
            [
                // A text that begins another comes before it.
                "Aa",
                // The same letters: capitals first.
                "AAVE",
                "Aave",
                "aave",
                "ab",
                // A dotted capital I folds to an i and the dot over it.
                "istanbul",
                "İstanbul",
                "lido",
                "Zeta",
                // Letters past the alphabet come after it.
                "Éclair",
                "éclair",
            ]
        );
    }
}
