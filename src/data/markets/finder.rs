//! Finding the market something shown names, for whoever sends it to a link
//! color or opens it: by the id its catalog gave it, which statistics and
//! liquidations carry too, or by what its exchange calls the instrument an
//! account holds, orders or traded.
//!
//! An exchange names an instrument its own way ([`names`]). A name that
//! fits several markets finds none of them: which one was meant is not
//! known.

use std::{collections::HashMap, ops::Deref, rc::Rc};

use super::{Directory, Listed, MarketId, Markets, MarketsLease};
use crate::data::ferris::{CatalogMarket, MarketSelection, MarketType};

/// A market found: one the directory lists, or one the finder had already.
pub enum Found {
    Listed(Rc<CatalogMarket>),
    Known(Rc<MarketSelection>),
}

impl Deref for Found {
    type Target = MarketSelection;

    fn deref(&self) -> &MarketSelection {
        match self {
            Self::Listed(market) => &market.selection,
            Self::Known(market) => market,
        }
    }
}

/// What an exchange may call `market` where it names an instrument:
///
/// - its own id or symbol of it (`BTC`, `io:AAPL`, `@107`, `PURR/USDC` on
///   Hyperliquid);
/// - a perpetual or a future: its coin (Lighter), after its builder's
///   exchange if it is of one, or its pair (`BTC-USDC`, TxFlow);
/// - a spot market: its pair (`ETH/USDC`, Lighter), and never its coin,
///   which is the perpetual's name.
fn names(market: &MarketSelection) -> impl Iterator<Item = String> {
    let (base, quote) = (&market.base, &market.quote);
    let pair = match market.kind {
        MarketType::Spot => [Some(format!("{base}/{quote}")), None],
        _ => [
            Some(match &market.dex {
                Some(dex) => format!("{dex}:{base}"),
                None => base.clone(),
            }),
            Some(format!("{base}-{quote}")),
        ],
    };
    [
        market.exchange_market_id.clone(),
        Some(market.exchange_symbol.clone()),
    ]
    .into_iter()
    .chain(pair)
    .flatten()
    .filter(|name| !name.is_empty())
}

/// Whether what `venue` calls `instrument` is `market`.
pub fn holds(market: &MarketSelection, venue: &str, instrument: &str) -> bool {
    market.exchange.eq_ignore_ascii_case(venue)
        && names(market).any(|name| name.eq_ignore_ascii_case(instrument))
}

/// Whether a position can be held in a market of `kind`.
fn holdable(kind: MarketType) -> bool {
    matches!(kind, MarketType::Perp | MarketType::Future)
}

/// Where each of an exchange's markets is in its list, by its catalog id
/// and by what the exchange calls it (lower case).
pub(super) struct Index {
    ids: HashMap<String, usize>,
    names: HashMap<String, Vec<usize>>,
}

impl Index {
    fn of(markets: &[Rc<CatalogMarket>]) -> Self {
        let mut ids = HashMap::new();
        let mut named = HashMap::<String, Vec<usize>>::new();
        for (at, market) in markets.iter().enumerate() {
            if let Some(id) = &market.selection.market_id {
                ids.entry(id.clone()).or_insert(at);
            }
            for name in names(&market.selection) {
                let places = named.entry(name.to_ascii_lowercase()).or_default();
                if places.last() != Some(&at) {
                    places.push(at);
                }
            }
        }
        Self { ids, names: named }
    }
}

impl Listed {
    fn index(&self) -> &Index {
        self.index.get_or_init(|| Index::of(&self.markets))
    }

    /// The one market of the kinds `takes` that the exchange calls
    /// `instrument`; `None` when several are, or none is.
    fn named(
        &self,
        instrument: &str,
        takes: impl Fn(MarketType) -> bool,
    ) -> Option<&Rc<CatalogMarket>> {
        let places = self.index().names.get(&instrument.to_ascii_lowercase())?;
        let mut fits = places
            .iter()
            .filter_map(|at| self.markets.get(*at))
            .filter(|market| takes(market.selection.kind));
        let found = fits.next()?;
        fits.next().is_none().then_some(found)
    }
}

impl Directory {
    fn listed(&self, exchange: &str) -> Option<&Listed> {
        self.exchanges
            .iter()
            .find(|listed| listed.exchange == exchange)
    }

    /// The market of `exchange` the catalog gave the id `market_id`, once its
    /// catalog has arrived.
    pub fn market(&self, exchange: &str, market_id: &str) -> Option<&Rc<CatalogMarket>> {
        let listed = self.listed(exchange)?;
        listed.markets.get(*listed.index().ids.get(market_id)?)
    }

    /// The market a position in what `venue` calls `instrument` is held in:
    /// a perpetual or a future.
    fn held(&self, venue: &str, instrument: &str) -> Option<&Rc<CatalogMarket>> {
        self.listed(venue)?.named(instrument, holdable)
    }

    /// The market an order for, or a trade of, what `venue` calls
    /// `instrument` is in, of whatever kind.
    fn traded(&self, venue: &str, instrument: &str) -> Option<&Rc<CatalogMarket>> {
        self.listed(venue)?.named(instrument, |_| true)
    }
}

/// A widget session's hold on the directory to find markets in it. What it
/// finds is tracked: none until the exchange's catalog has arrived.
#[derive(Clone)]
pub struct Finder(Rc<MarketsLease>);

impl Markets {
    /// A hold on the directory ([`Self::lease_later`]) to find markets in.
    pub fn finder(&self) -> Finder {
        Finder(Rc::new(self.lease_later()))
    }
}

impl Finder {
    fn find(&self, find: impl FnOnce(&Directory) -> Option<&Rc<CatalogMarket>>) -> Option<Found> {
        self.0
            .directory()
            .with(|directory| find(&directory.0).cloned().map(Found::Listed))
    }

    /// Whether `exchange`'s catalog is still on its way: what is not found
    /// there may be yet.
    pub fn awaits(&self, exchange: &str) -> bool {
        self.0.directory().with(|directory| {
            let directory = &directory.0;
            match directory.listed(exchange) {
                Some(listed) => listed.loading,
                None => directory.capabilities.is_none() && directory.error.is_none(),
            }
        })
    }

    /// What its exchange's catalog calls `market`
    /// ([`Directory::market_id`]).
    pub fn market_id(&self, market: &MarketSelection) -> MarketId {
        let directory = self.0.directory();
        directory.with(|directory| directory.0.market_id(market))
    }

    /// The market of `exchange` its catalog gave the id `market_id`.
    pub fn listed(&self, exchange: &str, market_id: &str) -> Option<Found> {
        self.find(|directory| directory.market(exchange, market_id))
    }

    /// The perpetual or future a position in what `venue` calls
    /// `instrument` is held in.
    pub fn held(&self, venue: &str, instrument: &str) -> Option<Found> {
        self.find(|directory| directory.held(venue, instrument))
    }

    /// The market an order for, or a trade of, what `venue` calls
    /// `instrument` is in.
    pub fn traded(&self, venue: &str, instrument: &str) -> Option<Found> {
        self.find(|directory| directory.traded(venue, instrument))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::OnceCell;

    use serde_json::{Value, json};

    use super::*;
    use crate::data::ferris::catalog;

    /// The directory's `exchange`, listing `rows`.
    fn listing(exchange: &str, rows: Value) -> Directory {
        let markets = catalog::parse(&rows, exchange)
            .expect("the rows are a catalog")
            .markets;
        Directory {
            exchanges: vec![Listed {
                exchange: exchange.to_owned(),
                markets,
                loading: false,
                error: None,
                index: OnceCell::new(),
            }],
            ..Directory::default()
        }
    }

    fn row(base: &str, quote: &str, kind: &str, native: &str, symbol: &str) -> Value {
        json!({
            "symbol": format!("{base}/{quote}"), "base": base, "quote": quote,
            "type": kind, "active": true, "marketId": format!("{kind}:{native}"),
            "exchangeMarketId": native,
            "settle": if kind == "perp" { json!(quote) } else { Value::Null },
            "info": { "exchangeSymbol": symbol },
        })
    }

    /// The catalog id of what was found.
    fn id(found: Option<&Rc<CatalogMarket>>) -> Option<&str> {
        found?.selection.market_id.as_deref()
    }

    #[test]
    fn an_instrument_is_the_market_its_exchange_names_so() {
        // As Hyperliquid's catalog lists them: a perpetual's id is its
        // coin, a spot pair's its number, a builder's perpetual's both.
        let mut built = row("IO-AAPL", "USDC", "perp", "io:AAPL", "200016");
        built["dex"] = json!("io");
        let hyperliquid = listing(
            "hyperliquid",
            json!([
                row("HYPE", "USDC", "spot", "@107", "@107"),
                row("HYPE", "USDC", "perp", "HYPE", "159"),
                row("PURR", "USDC", "spot", "@0", "PURR/USDC"),
                row("PURR", "USDC", "perp", "PURR", "152"),
                built,
            ]),
        );
        let traded = |name: &str| id(hyperliquid.traded("hyperliquid", name));
        assert_eq!(traded("HYPE"), Some("perp:HYPE"));
        assert_eq!(traded("hype"), Some("perp:HYPE"));
        assert_eq!(traded("@107"), Some("spot:@107"));
        assert_eq!(traded("PURR/USDC"), Some("spot:@0"));
        assert_eq!(traded("io:AAPL"), Some("perp:io:AAPL"));
        assert_eq!(traded("AAPL"), None);
        assert_eq!(id(hyperliquid.traded("lighterxyz", "HYPE")), None);
        // A position is in no spot market.
        let held = |name: &str| id(hyperliquid.held("hyperliquid", name));
        assert_eq!(held("HYPE"), Some("perp:HYPE"));
        assert_eq!(held("@107"), None);

        // Lighter numbers its markets, and TxFlow names a pair.
        let lighter = listing(
            "lighterxyz",
            json!([
                row("ETH", "USDC", "spot", "2048", "2048"),
                row("ETH", "USDC", "perp", "0", "0"),
            ]),
        );
        assert_eq!(id(lighter.traded("lighterxyz", "ETH")), Some("perp:0"));
        assert_eq!(
            id(lighter.traded("lighterxyz", "ETH/USDC")),
            Some("spot:2048")
        );
        let txflow = listing("txflow", json!([row("BTC", "USDC", "perp", "1", "1")]));
        assert_eq!(id(txflow.held("txflow", "BTC-USDC")), Some("perp:1"));
    }

    #[test]
    fn a_name_that_fits_two_markets_finds_neither() {
        let directory = listing(
            "bybit",
            json!([
                row("BTC", "USDT", "spot", "BTCUSDT", "BTCUSDT"),
                row("BTC", "USDT", "perp", "BTCUSDT", "BTCUSDT"),
                row("ETH", "USDT", "perp", "ETHUSDT", "ETHUSDT"),
                row("ETH", "USDC", "perp", "ETHPERP", "ETHPERP"),
            ]),
        );
        // Spot or perpetual: an order says neither, a position is in the
        // perpetual.
        assert_eq!(id(directory.traded("bybit", "BTCUSDT")), None);
        assert_eq!(id(directory.held("bybit", "BTCUSDT")), Some("perp:BTCUSDT"));
        // Two perpetuals of one coin.
        assert_eq!(id(directory.held("bybit", "ETH")), None);
        assert_eq!(id(directory.held("bybit", "ETHPERP")), Some("perp:ETHPERP"));
        // An id is one market's, whatever its name.
        assert_eq!(
            id(directory.market("bybit", "spot:BTCUSDT")),
            Some("spot:BTCUSDT")
        );
        assert_eq!(id(directory.market("bybit", "spot:ETHUSDT")), None);
    }
}
