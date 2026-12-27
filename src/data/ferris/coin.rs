//! Which coin a market is of, whatever unit and name its exchange lists it
//! under: `1000PEPE`, `kPEPE` and `PEPE` are one coin, and `xyz:TSLA` is
//! TSLA. A widget that lays coins out across exchanges groups its markets by
//! this name; Ferris's own totals name coins by the same rule.
//!
//! Two things can share a ticker (CVX is a coin and a stock), and no name
//! tells them apart: whoever groups by it holds the prices, for one
//! [`Named::units`] of the coin, against each other.

/// Units a name starts with, the longest first.
const UNITS: [(&str, f64); 5] = [
    ("1000000", 1e6),
    ("100000", 1e5),
    ("10000", 1e4),
    ("1000", 1e3),
    ("1M", 1e6),
];

/// What a market is of.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    /// The coin, upper case (`PEPE`).
    pub coin: String,
    /// How many of it one of the market's base asset is.
    pub units: f64,
}

/// The coin of `exchange`'s market of `base`, which the exchange itself calls
/// `native`. A base has lost the small `k` of `kPEPE` and joins a builder's
/// exchange to its asset, so Hyperliquid's and Extended's are read from the
/// exchange's own name.
pub fn coin_of(exchange: &str, native: Option<&str>, base: &str) -> Named {
    let native = native.filter(|native| !native.is_empty() && !native.starts_with('@'));
    let written = match (exchange, native) {
        ("hyperliquid", Some(native)) => native.split_once(':').map_or(native, |(_, name)| name),
        // `TSLA_24_5` is Tesla, traded round the clock on weekdays.
        ("extended", native) => {
            let name = native
                .and_then(|native| native.strip_suffix("-USD"))
                .filter(|name| small_k(name).is_some())
                .unwrap_or(base);
            name.strip_suffix("_24_5").unwrap_or(name)
        }
        // A stock whose ticker a coin already had: `CVXSTOCK`.
        ("bybit", _) => base
            .strip_suffix("STOCK")
            .filter(|ticker| !ticker.is_empty())
            .unwrap_or(base),
        _ => base,
    };
    named(written)
}

/// The coin a name is of: `1000PEPE`, `1MBABYDOGE`, `kPEPE`, `SHIB1000`.
pub fn named(name: &str) -> Named {
    let name = name.trim();
    let (coin, units) = split(name);
    Named {
        coin: coin.to_ascii_uppercase(),
        units,
    }
}

/// Whether `one` and `other` name the same coin, however each counts it.
pub fn same(one: &str, other: &str) -> bool {
    named(one).coin == named(other).coin
}

fn split(name: &str) -> (&str, f64) {
    if let Some(rest) = small_k(name) {
        return (rest, 1e3);
    }
    // One letter is no ticker with units: `1000X` is a coin of its own.
    let ticker =
        |rest: &&str| rest.len() > 1 && rest.starts_with(|c: char| c.is_ascii_alphabetic());
    for (unit, count) in UNITS {
        if let Some(rest) = name.strip_prefix(unit).filter(ticker) {
            return (rest, count);
        }
    }
    let suffixed = name
        .strip_suffix("1000")
        .filter(ticker)
        .filter(|rest| !rest.ends_with(|c: char| c.is_ascii_digit()));
    suffixed.map_or((name, 1.0), |rest| (rest, 1e3))
}

/// `kPEPE` to `PEPE`: a small k before a capital is a thousand.
fn small_k(name: &str) -> Option<&str> {
    name.strip_prefix('k')
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_coin_has_one_name_on_every_exchange() {
        for (exchange, native, base, coin, units) in [
            ("bybit", Some("1000PEPEUSDT"), "1000PEPE", "PEPE", 1e3),
            ("hyperliquid", Some("kPEPE"), "KPEPE", "PEPE", 1e3),
            ("kucoin", Some("PEPEUSDTM"), "PEPE", "PEPE", 1.0),
            ("kucoin", None, "1MBABYDOGE", "BABYDOGE", 1e6),
            ("bybit", None, "10000SATS", "SATS", 1e4),
            ("bybit", None, "SHIB1000", "SHIB", 1e3),
            ("extended", Some("kFLOKI-USD"), "KFLOKI", "FLOKI", 1e3),
            ("extended", Some("TSLA_24_5-USD"), "TSLA_24_5", "TSLA", 1.0),
            ("hyperliquid", Some("xyz:TSLA"), "XYZ-TSLA", "TSLA", 1.0),
            ("bybit", None, "CVXSTOCK", "CVX", 1.0),
            // Names that only look counted.
            ("hyperliquid", Some("KAITO"), "KAITO", "KAITO", 1.0),
            ("bybit", None, "1000X", "1000X", 1.0),
            ("bybit", None, "1INCH", "1INCH", 1.0),
            ("hyperliquid", Some("@107"), "HYPE", "HYPE", 1.0),
        ] {
            let found = coin_of(exchange, native, base);
            assert_eq!((found.coin.as_str(), found.units), (coin, units), "{base}");
        }
    }

    #[test]
    fn a_coin_is_the_same_whatever_it_is_counted_in() {
        assert!(same("1000PEPE", "kPEPE") && same("pepe", "100000PEPE"));
        assert!(!same("KAS", "AS") && !same("BTC", "xyz:BTC"));
        for name in ["k", "1000", "1INCH", "KAS", "xyz:TSLA"] {
            assert_eq!(named(name).coin, name.to_ascii_uppercase(), "{name}");
        }
    }
}
