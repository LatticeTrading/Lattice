//! Which coin a market is of, whatever unit and name its exchange lists it
//! under: `1000PEPE`, `kPEPE` and `PEPE` are one coin, and `xyz:TSLA` is
//! TSLA. A widget that lays coins out across exchanges groups its markets by
//! this name; Ferris's own totals name coins by the same rule.
//!
//! One thing runs under several names too: XBT is BTC ([`COIN_NAMES`]), and
//! what is no coin has its own ([`SECOND_NAMES`]: XAU is GOLD), told only of a
//! market that is not filed as crypto, as coins of those names exist.
//!
//! Nine tickers are a coin on one market and a stock on another
//! ([`DOUBLE`]). The coin's key is the ticker, the stock's `CVX.stock`, and
//! that of a market whose class is not known `CVX@bybit`. Ferris names the
//! coins of its replies so ([`Key`] reads one), and sets a market apart the same
//! way whose price is not its coin's (`PRL@kucoin`). No key is shown as it is.
//!
//! Other things can share a ticker, and no name tells them apart: whoever
//! groups by it holds the prices, for one [`Named::units`] of the coin, against
//! each other.

use super::{AssetClass, Filed, Venue};

/// Units a name starts with, the longest first.
const UNITS: [(&str, f64); 5] = [
    ("1000000", 1e6),
    ("100000", 1e5),
    ("10000", 1e4),
    ("1000", 1e3),
    ("1M", 1e6),
];

/// The second names exchanges list a coin under, and the coin.
const COIN_NAMES: [(&str, &str); 37] = [
    ("ALG", "ALGO"),
    ("ALLORA", "ALLO"),
    ("APTOSLAUNCHTOKEN", "ALT"),
    ("APRO", "AT"),
    ("ATO", "ATOM"),
    ("BABYL", "BABY"),
    ("BCHSV", "BSV"),
    ("XBT", "BTC"),
    ("BTR0", "BTR"),
    ("DODOX", "DODO"),
    ("ESPRESSO", "ESP"),
    ("FF0", "FF"),
    ("TON", "GRAM"),
    ("TONCOIN", "GRAM"),
    ("IOT", "IOTA"),
    ("KLAY", "KAIA"),
    ("LAGRANGE", "LA"),
    ("BITLIGHT", "LIGHT"),
    ("LIGHTER", "LIT"),
    ("LUNA2", "LUNA"),
    ("METEORA", "MET"),
    ("NEIROCTO", "NEIRO"),
    ("1NEIRO", "NEIRO"),
    ("OPN_OPINION", "OPN"),
    ("PLAYSOUT", "PLAY"),
    ("MATIC", "POL"),
    ("PUMPFUN", "PUMP"),
    ("RAYSOL", "RAY"),
    ("RAYDIUM", "RAY"),
    ("RE_ETH", "RE"),
    ("SENTIENT", "SENT"),
    ("SKRS", "SKR"),
    ("SKYAI1", "SKYAI"),
    ("OVERTAKE", "TAKE"),
    ("TUTORIAL", "TUT"),
    ("VANATOKEN", "VANA"),
    ("HUMIDIFI", "WET"),
];

/// The same of a metal, an index, a currency pair or a company, and the name it
/// is laid out by here. Each pair's mark prices were within 0.3% of each other
/// on 27 December 2026.
const SECOND_NAMES: [(&str, &str); 29] = [
    ("GOLD", "XAU"),
    ("SILVER", "XAG"),
    ("PALLADIUM", "XPD"),
    ("PLATINUM", "XPT"),
    ("XCU", "COPPER"),
    ("COPP", "COPPER"),
    ("XBR", "BZ"),
    ("BRENTOIL", "BZ"),
    ("WTI", "CL"),
    ("WTIOIL", "CL"),
    ("XNG", "NATGAS"),
    ("US500", "SP500"),
    ("SPX500M", "SP500"),
    ("TECH100M", "XYZ100"),
    ("US100", "XYZ100"),
    ("EURUSD", "EUR"),
    ("GBPUSD", "GBP"),
    ("USDJPY", "JPY"),
    ("ANTHROP", "ANT"),
    ("ANTH", "ANT"),
    ("ANTHROPIC", "ANT"),
    ("SKHX", "SKHYNIX"),
    ("SKHYNIXUSD", "SKHYNIX"),
    ("HYUNDAIUSD", "HYUNDAI"),
    ("NOKIA", "NOK"),
    ("BBX", "BB"),
    ("ACNX", "ACN"),
    ("GIGADEVICE", "GIGADEV"),
    ("VISA", "V"),
];

/// Markets of one of those names, by their exchange's own, that are priced at
/// another scale: they keep it.
const OTHER_SCALE: [&str; 2] = ["io:ANTH", "US500-PERP"];

/// The tickers that are a coin on one market and a stock on another, with the
/// stock's key.
const DOUBLE: [(&str, &str); 9] = [
    ("BB", "BB.stock"),
    ("C", "C.stock"),
    ("CAT", "CAT.stock"),
    ("CVX", "CVX.stock"),
    ("FORM", "FORM.stock"),
    ("ON", "ON.stock"),
    ("PURR", "PURR.stock"),
    ("QNT", "QNT.stock"),
    ("STX", "STX.stock"),
];

/// What a market is of.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    /// The coin's key (`PEPE`, `CVX.stock`): [`Key`] says how it reads.
    pub coin: String,
    /// How many of it one of the market's base asset is.
    pub units: f64,
}

/// The coin of `exchange`'s market of `base`, which the exchange itself calls
/// `native` and whose statistics file it so. A base has lost the small `k` of
/// `kPEPE` and joins a builder's exchange to its asset, so Hyperliquid's and
/// Extended's are read from the exchange's own name. Of a market without
/// statistics ([`Filed::Unsaid`]) it is the ticker alone.
pub fn coin_of(exchange: &str, native: Option<&str>, base: &str, filed: Filed) -> Named {
    let (name, units, apart) = placed(exchange, native, base, filed);
    let mut coin = name.to_ascii_uppercase();
    match apart {
        Apart::No => {}
        Apart::Stock => coin.push_str(".stock"),
        Apart::Unknown => {
            coin.push('@');
            coin.push_str(exchange);
        }
    }
    Named { coin, units }
}

/// What sets a market apart from the coin of its ticker.
#[derive(Clone, Copy, PartialEq)]
enum Apart {
    No,
    Stock,
    /// Its class is not known, so neither is which of the two it is.
    Unknown,
}

/// The ticker of what a market is of, how many of it one unit is, and what sets
/// it apart.
fn placed<'a>(
    exchange: &str,
    native: Option<&'a str>,
    base: &'a str,
    filed: Filed,
) -> (&'a str, f64, Apart) {
    let crypto = filed == Filed::As(AssetClass::Crypto);
    let name = if exchange == "bybit" && crypto {
        base
    } else {
        written(exchange, native, base)
    };
    // Only coins are counted: `10Y` is a yield.
    let counted = crypto || matches!(filed, Filed::Unknown | Filed::Unsaid);
    let (name, units) = if counted && first(&COIN_NAMES, name).is_none() {
        split(name)
    } else {
        (name, 1.0)
    };
    let same_scale = native.is_none_or(|native| !OTHER_SCALE.contains(&native));
    if !crypto
        && filed != Filed::Unsaid
        && same_scale
        && let Some(asset) = first(&SECOND_NAMES, name)
    {
        // The other name of a double ticker is the stock's alone: `BBX`.
        let apart = match first(&DOUBLE, asset) {
            Some(_) => Apart::Stock,
            None => Apart::No,
        };
        return (asset, units, apart);
    }
    let coin = first(&COIN_NAMES, name).unwrap_or(name);
    let double = first(&DOUBLE, name).is_some();
    match filed {
        Filed::As(AssetClass::Crypto) | Filed::Unsaid => (coin, units, Apart::No),
        Filed::Unknown if double => (name, units, Apart::Unknown),
        Filed::As(_) if double => (name, units, Apart::Stock),
        // A token of gold is a coin on one exchange and a metal on another.
        Filed::Unknown | Filed::As(AssetClass::Commodity) => (coin, units, Apart::No),
        Filed::As(_) => (name, units, Apart::No),
    }
}

/// What `table` has beside `name`, in any case.
fn first(table: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    let mut names = table.iter();
    names.find_map(|&(second, first)| second.eq_ignore_ascii_case(name).then_some(first))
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

/// A coin's key as people read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key<'a> {
    /// `CVX`.
    pub ticker: &'a str,
    /// What sets it apart from the coin of that ticker, small beside it:
    /// `stock`, or the one exchange it is of.
    pub apart: Option<&'a str>,
}

impl<'a> Key<'a> {
    /// What `key` says: `CVX`, `CVX.stock` or `CVX@bybit`.
    pub fn read(key: &'a str) -> Self {
        let marked = key.len().checked_sub(".stock".len());
        if let Some((ticker, mark)) = marked.and_then(|at| key.split_at_checked(at))
            && !ticker.is_empty()
            && mark.eq_ignore_ascii_case(".stock")
        {
            return Self {
                ticker,
                apart: Some("stock"),
            };
        }
        match key.split_once('@') {
            Some((ticker, exchange)) if !ticker.is_empty() => Self {
                ticker,
                apart: Some(Venue::listed(exchange).map_or(exchange, |venue| venue.name)),
            },
            _ => Self {
                ticker: key,
                apart: None,
            },
        }
    }

    /// It in a sentence: `CVX (stock)`.
    pub fn spoken(self) -> String {
        match self.apart {
            Some(apart) => format!("{} ({apart})", self.ticker),
            None => self.ticker.to_owned(),
        }
    }
}

/// Whether `name` (upper case) is what is laid out as `key`: they may know it by
/// a second name.
pub fn is_name_of(name: &str, key: &str) -> bool {
    name.eq_ignore_ascii_case(key)
        || first(&SECOND_NAMES, name) == Some(key)
        || first(&COIN_NAMES, name) == Some(key)
}

/// Whether somebody who typed `name` (upper case) means `key` too: a ticker is
/// the coin's and the stock's.
pub fn finds(name: &str, key: &str) -> bool {
    is_name_of(name, key) || is_name_of(name, Key::read(key).ticker)
}

/// What the markets that hold one unit of the same thing are named alike by,
/// for who sets their contracts against each other as they are: the key of
/// [`coin_of`], and the base as it is for a contract of thousands
/// (`1000PEPE`). A double ticker whose class is not known is named by the
/// ticker, as who sets prices against each other sees which it is.
pub fn unit_name<'a>(
    exchange: &str,
    native: Option<&'a str>,
    base: &'a str,
    filed: Filed,
) -> &'a str {
    match placed(exchange, native, base, filed) {
        (name, 1.0, Apart::Stock) => first(&DOUBLE, name).unwrap_or(name),
        (name, 1.0, _) => name,
        _ => base,
    }
}

/// The coin a name is of: `1000PEPE`, `1MBABYDOGE`, `kPEPE`, `SHIB1000`, `XBT`.
pub fn named(name: &str) -> Named {
    let name = name.trim();
    let (coin, units) = match first(&COIN_NAMES, name) {
        Some(coin) => (coin, 1.0),
        None => split(name),
    };
    Named {
        coin: first(&COIN_NAMES, coin)
            .unwrap_or(coin)
            .to_ascii_uppercase(),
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
            let found = coin_of(exchange, native, base, Filed::Unsaid);
            assert_eq!((found.coin.as_str(), found.units), (coin, units), "{base}");
        }
    }

    /// The key of a market filed so.
    fn key(exchange: &str, native: &str, base: &str, filed: Filed) -> String {
        coin_of(exchange, Some(native), base, filed).coin
    }

    const CRYPTO: Filed = Filed::As(AssetClass::Crypto);
    const STOCK: Filed = Filed::As(AssetClass::Stock);
    const COMMODITY: Filed = Filed::As(AssetClass::Commodity);

    #[test]
    fn what_is_no_coin_has_one_name_too() {
        assert_eq!(key("hyperliquid", "xyz:GOLD", "XYZ-GOLD", COMMODITY), "XAU");
        assert_eq!(key("binance", "XAUUSDT", "XAU", COMMODITY), "XAU");
        assert_eq!(key("aster", "GOLDUSDT", "GOLD", Filed::Unknown), "XAU");
        assert_eq!(key("aster", "VISAUSDT", "VISA", STOCK), "V");
        // A coin of that name is that coin, and a token of gold is not gold.
        assert_eq!(key("bybit", "GOLDUSDT", "GOLD", CRYPTO), "GOLD");
        assert_eq!(key("bybit", "GOLDUSDT", "GOLD", Filed::Unsaid), "GOLD");
        assert_eq!(key("bybit", "PAXGUSDT", "PAXG", COMMODITY), "PAXG");
        // Two are priced at another scale, and what is no coin is not counted.
        let pre_ipo = Filed::As(AssetClass::PreIpo);
        assert_eq!(key("hyperliquid", "io:ANTH", "IO-ANTH", pre_ipo), "ANTH");
        assert_eq!(key("hyperliquid", "xyz:ANTH", "XYZ-ANTH", pre_ipo), "ANT");
        let index = Filed::As(AssetClass::Index);
        assert_eq!(key("variational", "US500-PERP", "US500", index), "US500");
        assert_eq!(key("extended", "X-USD", "US1000", index), "US1000");
    }

    #[test]
    fn a_coin_has_one_name_whatever_its_class_says_unless_it_is_a_stock() {
        for filed in [CRYPTO, Filed::Unknown, Filed::Unsaid] {
            assert_eq!(key("lighterxyz", "9", "TON", filed), "GRAM");
            assert_eq!(key("bitfinex", "tXBT", "XBT", filed), "BTC");
        }
        assert_eq!(key("bybit", "METEORAUSDT", "METEORA", STOCK), "METEORA");
        let neiro = coin_of("bybit", None, "1000NEIROCTO", CRYPTO);
        assert_eq!((neiro.coin.as_str(), neiro.units), ("NEIRO", 1e3));
        let whole = coin_of("aster", None, "1NEIRO", CRYPTO);
        assert_eq!((whole.coin.as_str(), whole.units), ("NEIRO", 1.0));
    }

    #[test]
    fn no_name_leads_on_to_another_or_two_would_never_meet() {
        for table in [&COIN_NAMES[..], &SECOND_NAMES[..]] {
            for (at, (second, coin)) in table.iter().enumerate() {
                let known = |table, name| first(table, name).is_some();
                assert!(!known(&COIN_NAMES, coin), "{second}");
                assert!(!known(&SECOND_NAMES, coin), "{second}");
                assert!(table[..at].iter().all(|(other, _)| other != second));
            }
        }
    }

    #[test]
    fn a_ticker_of_a_coin_and_a_stock_says_which() {
        assert_eq!(key("bybit", "CVXUSDT", "CVX", CRYPTO), "CVX");
        assert_eq!(key("bybit", "CVXSTOCKUSDT", "CVXSTOCK", STOCK), "CVX.stock");
        assert_eq!(key("hyperliquid", "xyz:CVX", "XYZ-CVX", STOCK), "CVX.stock");
        assert_eq!(key("aster", "CVXUSDT", "CVX", Filed::Unknown), "CVX@aster");
        // A server that files nothing says nothing of the two.
        assert_eq!(key("aster", "CVXUSDT", "CVX", Filed::Unsaid), "CVX");
        assert_eq!(key("kucoin", "BBXUSDTM", "BBX", Filed::Unknown), "BB.stock");
        // The contracts set against each other are told apart too.
        let unit = |filed| unit_name("aster", None, "CVX", filed);
        assert_eq!(
            [unit(CRYPTO), unit(STOCK), unit(Filed::Unknown)],
            ["CVX", "CVX.stock", "CVX"]
        );
        assert_eq!(unit_name("kucoin", None, "BBX", STOCK), "BB.stock");
        let pepe = unit_name("hyperliquid", Some("kPEPE"), "KPEPE", CRYPTO);
        assert_eq!(pepe, "KPEPE");
    }

    #[test]
    fn a_key_reads_as_its_ticker_and_what_sets_it_apart() {
        for (key, ticker, apart, spoken) in [
            ("PEPE", "PEPE", None, "PEPE"),
            ("CVX.stock", "CVX", Some("stock"), "CVX (stock)"),
            ("CVX@bybit", "CVX", Some("Bybit"), "CVX (Bybit)"),
            ("PRL@kucoin", "PRL", Some("KuCoin"), "PRL (KuCoin)"),
            ("PRL@new", "PRL", Some("new"), "PRL (new)"),
            ("@107", "@107", None, "@107"),
            ("币安人生", "币安人生", None, "币安人生"),
        ] {
            let read = Key::read(key);
            assert_eq!((read.ticker, read.apart), (ticker, apart), "{key}");
            assert_eq!(read.spoken(), spoken);
        }
        // Its ticker finds it, and a second name does.
        for key in ["CVX", "CVX.stock", "CVX@bybit"] {
            assert!(finds("CVX", key) && !finds("CV", key), "{key}");
        }
        assert!(finds("GOLD", "XAU") && finds("GOLD", "GOLD") && !finds("XAU", "GOLD"));
        assert!(finds("BBX", "BB.stock") && finds("MATIC", "POL"));
        // One is picked, not every one of its ticker.
        assert!(!is_name_of("CVX", "CVX.stock") && is_name_of("CVX.STOCK", "CVX.stock"));
    }

    #[test]
    fn a_coin_is_the_same_whatever_it_is_counted_in() {
        assert!(same("1000PEPE", "kPEPE") && same("pepe", "100000PEPE"));
        assert!(same("TON", "GRAM") && same("XBT", "BTC"));
        assert!(!same("KAS", "AS") && !same("BTC", "xyz:BTC"));
        for name in ["k", "1000", "1INCH", "KAS", "xyz:TSLA"] {
            assert_eq!(named(name).coin, name.to_ascii_uppercase(), "{name}");
        }
    }
}
