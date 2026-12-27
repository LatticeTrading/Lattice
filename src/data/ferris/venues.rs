//! Every exchange Lattice knows, one record each ([`Venue`]), by Ferris's
//! exchange id (`bybit`): its name, place and logo, and the rules its
//! catalogs, topics and statistics follow. Code that differs by exchange
//! reads a record's flags instead of matching names; an exchange Lattice
//! does not know gets [`Venue::of`]'s defaults.
//!
//! [`VENUES`] is in the old app's order (`SUPPORTED_EXCHANGES`), which is
//! where lists of exchanges put them. Logos are the old app's artwork
//! (`exchangeLogoAssets.ts`), one SVG per exchange in `assets/exchanges/`,
//! inlined at compile time.
//!
//! A symbol rule that is truly one venue's quirk stays a function (in
//! [`super::market`]), which the venue's record names.

use std::time::Duration;

use super::{
    MarketType, Product,
    market::{self, Derived, Requested},
};

/// One catalog request profile: its `category` (none for `{}`) and the
/// products its reply lists.
pub type CatalogProfile = (Option<&'static str>, &'static [Product]);

/// A statistics partition of the fallback table: `<exchange>:<id>`, its
/// label, product and statistics parameters.
pub type StatsProfile = (
    &'static str,
    &'static str,
    Product,
    &'static [(&'static str, &'static str)],
);

/// Where an exchange's statistics put a market's 24h volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementVolume {
    /// In the quote slot, in the quote asset.
    Never,
    /// In the quote slot, but in the settlement asset, for every market.
    Always,
    /// In the settlement asset for coin-margined markets (settled in their
    /// base).
    CoinMargined,
}

/// One exchange and its rules.
#[derive(Debug)]
pub struct Venue {
    /// Ferris's id, lower case.
    pub id: &'static str,
    /// Other ids Ferris has served it under: its data rules apply to them
    /// too (not its name, place or logo).
    pub aliases: &'static [&'static str],
    /// Its name for people.
    pub name: &'static str,
    /// Its logo's SVG markup. Marks drawn in `currentColor` follow the text
    /// color they are drawn in; the others keep their brand colors.
    pub logo: &'static str,
    /// Every id containing its own shares its logo (`binanceusdm`,
    /// `hyperliquid-testnet`).
    pub logo_family: bool,
    /// Short names its logo is also filed under (`hl`).
    pub logo_aliases: &'static [&'static str],
    /// Its slug on DefiLlama, whose value locked is the venue's
    /// ([`super::defillama`]): the parent protocol's where DefiLlama lists
    /// its products apart (`hyperliquid`, not `hyperliquid-bridge`), since
    /// a parent's total is not the sum of its children's. Checked against
    /// `/v1/defillama/protocol/{slug}` on 2026-11-21.
    pub defillama: Option<&'static str>,

    /// Its catalog's request profiles. Most list every product with `{}`;
    /// a few only list some unless asked for others by `category`.
    pub catalog_profiles: &'static [CatalogProfile],
    /// A catalog request's deadline.
    pub catalog_timeout: Duration,
    /// Catalog choices are told apart by catalog id, not by route
    /// (Hyperliquid: deployers can share a route).
    pub catalog_keys_by_id: bool,

    /// Others run exchanges of their own on it (`xyz:TSLA`), whose markets
    /// are not among its own: the census follows none of theirs.
    pub hosts_builders: bool,

    /// The products whose topics pick them by `type` (`{"type":"perp"}`);
    /// on such a venue the category never picks a product, and spot needs
    /// none. Elsewhere the category does (`{"category":"linear"}`).
    pub routes_by_type: &'static [MarketType],
    /// A REST snapshot is asked for by catalog id, not by symbol.
    pub rest_by_market_id: bool,
    /// Its candle history is asked for by catalog id (the display pair
    /// without one) and product `type`: its catalog categories describe
    /// the venue, they do not pick a product there.
    pub candles_by_type: bool,
    /// Its derivatives come in linear and inverse families: their category
    /// is their family, and their symbols are settled by it
    /// (`BASE/QUOTE:SETTLE`, dated futures `-YYMMDD`).
    pub linear_inverse: bool,
    /// A dated future streams only with its exact day in the symbol (a
    /// month-code contract has none, so it is not offered).
    pub futures_need_day: bool,
    /// Its symbols carry no settlement (`SOL/USD`): a plain-pair perpetual
    /// is not given one.
    pub unsettled_symbols: bool,
    /// Its own request symbol for a catalog market, before the general
    /// rules; `None` from it falls through to them.
    pub(super) derive_symbol: Option<fn(&Derived<'_>) -> Option<String>>,
    /// Its repair of a request symbol's aliases; `None` from it keeps the
    /// symbol as requested.
    pub(super) repair_symbol: Option<fn(&Requested<'_>) -> Option<String>>,

    /// Its statistics partitions until the backend sends `partitions`.
    pub stats_profiles: &'static [StatsProfile],
    /// The statistics params sent for a scope that has none.
    pub stats_default_params: &'static [(&'static str, &'static str)],
    /// A typed statistics scope (`{"type":..}`) is large whatever it asks
    /// for.
    pub stats_typed_scopes_large: bool,
    /// A large statistics request's deadline.
    pub stats_large_timeout: Duration,
    /// Where its statistics put 24h volume.
    pub settlement_volume: SettlementVolume,

    /// The candles one reply of its history holds at most, as far as is
    /// known: a reply that shows it holds fewer is believed.
    pub candles_per_reply: u32,

    /// The depths its book topics come in, ascending: a book streams the
    /// smallest of them that holds the depth asked for (the largest, past
    /// them all). Empty: a book streams at the depth asked for.
    pub book_levels: &'static [u32],
    /// The most levels a side its live book comes in, when there is one:
    /// Ferris refuses a topic that asks for more.
    pub book_level_cap: Option<u32>,
    /// Its book also comes grouped to four, three or two significant figures
    /// ([`Figures`](super::Figures)), as many groups a side as levels.
    pub book_figures: bool,
    /// The most levels a side its REST book comes in, when fewer than its
    /// live one: Ferris refuses a request that asks for more.
    pub rest_book_level_cap: Option<u32>,
    /// How it closes the positions it liquidates, where that differs from
    /// selling each whole at the market.
    pub liquidates: Option<&'static str>,
    /// Its REST book takes its depth as `limit` only: `levels` among its
    /// params is refused.
    pub book_depth_by_limit: bool,
}

impl Venue {
    /// The rules of `exchange` (any case, or one of its aliases); one
    /// Lattice does not know gets the defaults.
    pub fn of(exchange: &str) -> &'static Self {
        let id = exchange.trim();
        VENUES
            .iter()
            .find(|venue| {
                venue.id.eq_ignore_ascii_case(id)
                    || venue
                        .aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(id))
            })
            .unwrap_or(&DEFAULT)
    }

    /// The venue whose id is exactly `id`, when Lattice knows it.
    pub fn listed(id: &str) -> Option<&'static Self> {
        VENUES.iter().find(|venue| venue.id == id)
    }
}

const fn secs(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

/// An exchange Lattice does not know, and every record's starting point.
const DEFAULT: Venue = Venue {
    id: "",
    aliases: &[],
    name: "",
    logo: "",
    logo_family: false,
    logo_aliases: &[],
    defillama: None,
    catalog_profiles: &[(None, &[Product::Spot, Product::Perp, Product::Future])],
    catalog_timeout: secs(20),
    catalog_keys_by_id: false,
    hosts_builders: false,
    routes_by_type: &[],
    rest_by_market_id: false,
    candles_by_type: false,
    linear_inverse: false,
    futures_need_day: false,
    unsettled_symbols: false,
    derive_symbol: None,
    repair_symbol: None,
    stats_profiles: &[],
    stats_default_params: &[],
    stats_typed_scopes_large: false,
    stats_large_timeout: secs(20),
    settlement_volume: SettlementVolume::Never,
    // What Bybit and Binance give; one that gives less shows it.
    candles_per_reply: 1_000,
    book_levels: &[],
    book_level_cap: None,
    book_figures: false,
    rest_book_level_cap: None,
    liquidates: None,
    book_depth_by_limit: false,
};

macro_rules! logo {
    ($id:literal) => {
        include_str!(concat!("../../../assets/exchanges/", $id, ".svg"))
    };
}

const TYPE_PERP: &[(&str, &str)] = &[("type", "perp")];
const TYPE_FUTURE: &[(&str, &str)] = &[("type", "future")];
const TYPE_SPOT: &[(&str, &str)] = &[("type", "spot")];
const TYPE_OPTION: &[(&str, &str)] = &[("type", "option")];
const INVERSE_PERP: &[(&str, &str)] = &[("category", "inverse"), ("type", "perp")];
const INVERSE_FUTURE: &[(&str, &str)] = &[("category", "inverse"), ("type", "future")];

/// Statistics profiles (ported from the old app's `marketPartitions.ts`):
/// complete profiles, not selectors to merge into another profile.
const LINEAR_INVERSE: &[StatsProfile] = &[
    ("linear-perp", "Linear perpetuals", Product::Perp, TYPE_PERP),
    (
        "linear-future",
        "Linear futures",
        Product::Future,
        TYPE_FUTURE,
    ),
    (
        "inverse-perp",
        "Inverse perpetuals",
        Product::Perp,
        INVERSE_PERP,
    ),
    (
        "inverse-future",
        "Inverse futures",
        Product::Future,
        INVERSE_FUTURE,
    ),
    ("spot", "Spot", Product::Spot, TYPE_SPOT),
    ("option", "Options", Product::Option, TYPE_OPTION),
];
const PERP_SPOT: &[StatsProfile] = &[
    ("perp", "Perpetuals", Product::Perp, TYPE_PERP),
    ("spot", "Spot", Product::Spot, TYPE_SPOT),
];
const PERP: &[StatsProfile] = &[("perp", "Perpetuals", Product::Perp, TYPE_PERP)];
/// Phoenix and TxFlow take no parameters: they reject `type`, and both
/// catalogs are perpetuals only.
const UNTYPED_PERP: &[StatsProfile] = &[("perp", "Perpetuals", Product::Perp, &[])];

/// Every exchange Lattice knows, in the old app's order.
pub static VENUES: &[Venue] = &[
    Venue {
        id: "bybit",
        name: "Bybit",
        defillama: Some("bybit"),
        logo: logo!("bybit"),
        linear_inverse: true,
        futures_need_day: true,
        stats_profiles: LINEAR_INVERSE,
        // Bybit without parameters means its linear category, as the old
        // app sent.
        stats_default_params: &[("category", "linear")],
        book_levels: &[1, 50, 200, 1000],
        ..DEFAULT
    },
    Venue {
        id: "binance",
        name: "Binance",
        defillama: Some("binance-cex"),
        logo: logo!("binance"),
        logo_family: true,
        // `{}` is USDT-M perpetuals and futures (checked live 2026-11-13).
        catalog_profiles: &[
            (None, &[Product::Perp, Product::Future]),
            (Some("inverse"), &[Product::Perp, Product::Future]),
            (Some("spot"), &[Product::Spot]),
        ],
        linear_inverse: true,
        futures_need_day: true,
        stats_profiles: LINEAR_INVERSE,
        ..DEFAULT
    },
    Venue {
        id: "hyperliquid",
        name: "Hyperliquid",
        defillama: Some("hyperliquid"),
        logo: logo!("hyperliquid"),
        logo_family: true,
        logo_aliases: &["hl"],
        // Its catalog took 10-18s live (2026-11-13); the old app allowed
        // 20s for every catalog.
        catalog_timeout: secs(30),
        catalog_keys_by_id: true,
        hosts_builders: true,
        derive_symbol: Some(market::hyperliquid_symbol),
        stats_profiles: &[
            ("linear-perp", "Linear perpetuals", Product::Perp, TYPE_PERP),
            ("spot", "Spot", Product::Spot, TYPE_SPOT),
        ],
        stats_typed_scopes_large: true,
        stats_large_timeout: secs(30),
        book_level_cap: Some(20),
        book_figures: true,
        liquidates: Some(
            "Hyperliquid sends 20% of a position over $100,000 first, and hands what the book \
             can't take to its liquidator vault. It liquidates by mark price, not the last trade.",
        ),
        candles_per_reply: 5_000,
        ..DEFAULT
    },
    Venue {
        id: "lighterxyz",
        aliases: &["lighter"],
        name: "Lighter",
        defillama: Some("lighter"),
        logo: logo!("lighterxyz"),
        logo_family: true,
        stats_profiles: PERP_SPOT,
        rest_book_level_cap: Some(100),
        ..DEFAULT
    },
    Venue {
        id: "aster",
        name: "Aster",
        defillama: Some("aster"),
        logo: logo!("aster"),
        // `{}` is perpetuals.
        catalog_profiles: &[(None, &[Product::Perp]), (Some("spot"), &[Product::Spot])],
        candles_by_type: true,
        stats_profiles: PERP_SPOT,
        book_level_cap: Some(1_000),
        ..DEFAULT
    },
    Venue {
        id: "extended",
        name: "Extended",
        defillama: Some("extended"),
        logo: logo!("extended"),
        // BTC/USD and ETH/USD are listed as spot and as perpetuals, so a
        // topic or request without the product is refused as ambiguous
        // (checked live 2026-12-10).
        routes_by_type: &[MarketType::Perp],
        // Its candle history is asked for by catalog id, as the old app
        // sent it; the routed symbol was a 400 there on 2026-11-14.
        candles_by_type: true,
        derive_symbol: Some(market::extended_symbol),
        repair_symbol: Some(market::extended_wire_symbol),
        stats_profiles: PERP,
        settlement_volume: SettlementVolume::Always,
        ..DEFAULT
    },
    Venue {
        id: "apex",
        name: "Apex",
        defillama: Some("apex-protocol"),
        logo: logo!("apex"),
        repair_symbol: Some(market::apex_symbol),
        stats_profiles: PERP,
        book_level_cap: Some(200),
        candles_per_reply: 200,
        ..DEFAULT
    },
    Venue {
        id: "kucoin",
        name: "KuCoin",
        defillama: Some("kucoin"),
        logo: logo!("kucoin"),
        logo_aliases: &["kucoinfutures"],
        routes_by_type: &[MarketType::Spot, MarketType::Perp, MarketType::Future],
        rest_by_market_id: true,
        futures_need_day: true,
        repair_symbol: Some(market::kucoin_symbol),
        stats_profiles: &[
            ("linear-perp", "Linear perpetuals", Product::Perp, TYPE_PERP),
            ("future", "Futures", Product::Future, TYPE_FUTURE),
            ("spot", "Spot", Product::Spot, TYPE_SPOT),
        ],
        settlement_volume: SettlementVolume::CoinMargined,
        book_level_cap: Some(100),
        candles_per_reply: 200,
        ..DEFAULT
    },
    Venue {
        id: "bitfinex",
        name: "Bitfinex",
        defillama: Some("bitfinex"),
        logo: logo!("bitfinex"),
        routes_by_type: &[MarketType::Spot, MarketType::Perp],
        rest_by_market_id: true,
        repair_symbol: Some(market::bitfinex_symbol),
        stats_profiles: PERP_SPOT,
        book_level_cap: Some(100),
        ..DEFAULT
    },
    Venue {
        id: "nado",
        name: "Nado",
        defillama: Some("nado"),
        logo: logo!("nado"),
        stats_profiles: PERP_SPOT,
        book_level_cap: Some(100),
        candles_per_reply: 500,
        ..DEFAULT
    },
    Venue {
        id: "variational",
        name: "Variational",
        defillama: Some("variational"),
        logo: logo!("variational"),
        stats_profiles: PERP,
        ..DEFAULT
    },
    Venue {
        id: "phoenix",
        name: "Phoenix",
        defillama: Some("phoenix"),
        logo: logo!("phoenix"),
        unsettled_symbols: true,
        stats_profiles: UNTYPED_PERP,
        ..DEFAULT
    },
    Venue {
        id: "txflow",
        name: "TxFlow",
        defillama: Some("txflow"),
        logo: logo!("txflow"),
        // Perpetuals only; every request param but `amountUnit` is
        // refused, `type` and `levels` included (checked live 2026-11-15).
        stats_profiles: UNTYPED_PERP,
        book_level_cap: Some(200),
        rest_book_level_cap: Some(20),
        book_depth_by_limit: true,
        ..DEFAULT
    },
];
