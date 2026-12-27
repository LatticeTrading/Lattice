//! Which coin a market is of, whatever unit and name its exchange lists it
//! under: `1000PEPE`, `kPEPE` and `PEPE` are one coin, and `xyz:TSLA` is
//! TSLA. A widget that lays coins out across exchanges groups its markets by
//! this name; Ferris's own totals name coins by the same rule.
//!
//! What is no coin runs under several names too: XAU is GOLD, US500 is SP500
//! ([`second_name`]). Coins of those names exist, so it is told only of a
//! market that is not filed as crypto.
//!
//! Two things can share a ticker (CVX is a coin and a stock), and no name
//! tells them apart: whoever groups by it holds the prices, for one
//! [`Named::units`] of the coin, against each other.

use super::{AssetClass, Filed};

/// Units a name starts with, the longest first.
const UNITS: [(&str, f64); 5] = [
    ("1000000", 1e6),
    ("100000", 1e5),
    ("10000", 1e4),
    ("1000", 1e3),
    ("1M", 1e6),
];

/// The second names exchanges list a metal, an index, a currency pair or a
/// company under, and the one they are laid out by here. Each pair's mark
/// prices were within 0.3% of each other on 27 December 2026.
const SECOND_NAMES: [(&str, &str); 22] = [
    ("GOLD", "XAU"),
    ("SILVER", "XAG"),
    ("PALLADIUM", "XPD"),
    ("PLATINUM", "XPT"),
    ("XCU", "COPPER"),
    ("XBR", "BZ"),
    ("BRENTOIL", "BZ"),
    ("WTI", "CL"),
    ("XNG", "NATGAS"),
    ("US500", "SP500"),
    ("SPX500M", "SP500"),
    ("TECH100M", "XYZ100"),
    ("EURUSD", "EUR"),
    ("GBPUSD", "GBP"),
    ("USDJPY", "JPY"),
    ("ANTHROP", "ANT"),
    ("ANTH", "ANT"),
    ("SKHX", "SKHYNIX"),
    ("NOKIA", "NOK"),
    ("BBX", "BB"),
    ("ACNX", "ACN"),
    ("GIGADEVICE", "GIGADEV"),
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
    named(written(exchange, native, base))
}

/// The name [`coin_of`] reads: the market's without its builder, its hours or
/// what sets a stock apart.
fn written<'a>(exchange: &str, native: Option<&'a str>, base: &'a str) -> &'a str {
    match (exchange, native) {
        // Its spot markets are named by their pair or a number: only a
        // builder's and a counted one's name say more than the base.
        ("hyperliquid", Some(native)) => match native.split_once(':') {
            Some((_, name)) => name,
            None => small_k(native).map_or(base, |_| native),
        },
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
    }
}

impl Named {
    /// It by its first name, for a market `filed` so.
    pub fn filed(mut self, filed: Filed) -> Self {
        if let Some(first) = first_name(&self.coin, filed) {
            first.clone_into(&mut self.coin);
        }
        self
    }
}

/// What `name` (upper case) is the second name of, where it is one.
fn second_name(name: &str) -> Option<&'static str> {
    let mut names = SECOND_NAMES.iter();
    names.find_map(|&(second, first)| (second == name).then_some(first))
}

/// What a market of `name`, `filed` so, is laid out by where that is another
/// name. Of one filed as crypto, and of a server that files none, nothing says
/// that it is not a coin of that name.
fn first_name(name: &str, filed: Filed) -> Option<&'static str> {
    match filed {
        Filed::As(AssetClass::Crypto) | Filed::Unsaid => None,
        Filed::As(_) | Filed::Unknown => second_name(name),
    }
}

/// Whether what somebody named `name` (upper case) is what is laid out as
/// `coin`: they may know it by its second name.
pub fn calls(name: &str, coin: &str) -> bool {
    name == coin || second_name(name) == Some(coin)
}

/// What the markets that hold one unit of the same thing are named alike by,
/// for who sets their contracts against each other as they are: the name of
/// [`coin_of`], and the base as it is for a contract of thousands
/// (`1000PEPE`).
pub fn unit_name<'a>(
    exchange: &str,
    native: Option<&'a str>,
    base: &'a str,
    filed: Filed,
) -> &'a str {
    let (name, units) = split(written(exchange, native, base));
    if units == 1.0 {
        first_name(name, filed).unwrap_or(name)
    } else {
        base
    }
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
            ("hyperliquid", Some("PURR/USDC"), "PURR", "PURR", 1.0),
        ] {
            let found = coin_of(exchange, native, base);
            assert_eq!((found.coin.as_str(), found.units), (coin, units), "{base}");
        }
    }

    #[test]
    fn what_is_no_coin_has_one_name_too() {
        let commodity = Filed::As(AssetClass::Commodity);
        let of = |exchange: &str, native: &str, base: &str, filed: Filed| {
            let coin = coin_of(exchange, Some(native), base).filed(filed).coin;
            assert_eq!(unit_name(exchange, Some(native), base, filed), coin);
            coin
        };
        assert_eq!(of("hyperliquid", "xyz:GOLD", "XYZ-GOLD", commodity), "XAU");
        assert_eq!(of("binance", "XAUUSDT", "XAU", commodity), "XAU");
        assert_eq!(of("aster", "GOLDUSDT", "GOLD", Filed::Unknown), "XAU");
        // A coin of that name is that coin, and a token of gold is not gold.
        let crypto = Filed::As(AssetClass::Crypto);
        assert_eq!(of("bybit", "GOLDUSDT", "GOLD", crypto), "GOLD");
        assert_eq!(of("bybit", "GOLDUSDT", "GOLD", Filed::Unsaid), "GOLD");
        assert_eq!(of("bybit", "PAXGUSDT", "PAXG", Filed::Unknown), "PAXG");
        // No name leads on to another, or two would never meet.
        for (second, first) in SECOND_NAMES {
            assert_eq!(second_name(first), None, "{second}");
        }
        assert!(calls("GOLD", "XAU") && calls("GOLD", "GOLD") && !calls("XAU", "GOLD"));
        // A contract of thousands is not one of the coin.
        let pepe = unit_name("hyperliquid", Some("kPEPE"), "KPEPE", crypto);
        assert_eq!(pepe, "KPEPE");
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
