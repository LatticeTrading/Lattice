use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    calc::{Cost, Opportunity, Pair, Quote, gap_bps, opportunities},
    session::{self, MAX_ROWS, Venues},
    settings::FundingArbSettings,
    view::{cost_text, gap_text, net_text, spread_text},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, MarketSelection, StatsFieldName, StatsSnapshot,
            market_stats::Decimal, universe::FeedSnap,
        },
        net::ApiError,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{Category, WidgetKind, WidgetSettings, common::ferris_bench, picker::Picker},
};

#[test]
fn the_registry_lists_the_finder_as_a_linkable_market_widget() {
    let kind = WidgetKind::from_id("funding-arb").expect("the finder is registered");
    assert_eq!(kind, WidgetKind::FundingArb);
    assert_eq!(kind.title(), "Funding Arb Finder");
    assert_eq!(kind.category(), Category::Market);
    assert!(WidgetKind::ALL.contains(&kind));
    // Linked to the default color until told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // A market sent to its color picks the row of its base asset, and
    // keeps the link.
    let sent = red
        .with_market(&MarketSelection::binance_btc_usdt())
        .expect("it takes a market");
    assert_eq!(sent.link(), Some(Some(LinkColor::Red)));
    assert_eq!(
        sent.to_value(),
        json!({ "selectedAsset": "BTC", "linkColor": "red" })
    );
    // Its settings are saved under its kind and read back.
    assert_eq!(WidgetSettings::read(kind, sent.to_value()), sent);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing, however they are written out.
    let defaults = FundingArbSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.fee_bps(), defaults.hold_days(), defaults.link()),
        (20, 30, Some(LinkColor::Blue))
    );
    assert!(defaults.excluded().is_empty() && defaults.assets().is_empty());
    assert_eq!(defaults.selected(), None);
    let written = json!({
        "feeBps": 20, "holdDays": 30, "excludedVenues": [], "assets": [],
        "selectedAsset": "", "linkColor": "blue",
    });
    assert_eq!(FundingArbSettings::from(written), defaults);

    // Every member, under its saved name, and back.
    let saved = json!({
        "feeBps": 8, "holdDays": 7, "excludedVenues": ["binance", "okx"],
        "assets": ["BTC", "ETH"], "selectedAsset": "ETH", "linkColor": "red",
    });
    let settings = FundingArbSettings::from(saved.clone());
    assert_eq!(
        settings.cost(),
        Cost {
            fee_bps: 8,
            hold_days: 7
        }
    );
    assert_eq!(settings.excluded(), ["binance", "okx"]);
    assert_eq!(settings.assets(), ["BTC", "ETH"]);
    assert_eq!(settings.assets_text(), "BTC, ETH");
    assert_eq!(settings.selected(), Some("ETH"));
    assert_eq!(settings.link(), Some(LinkColor::Red));
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Linked to no color is saved as the Chart saves it.
    assert_eq!(
        serde_json::to_value(defaults.clone().with_link(None)).unwrap(),
        json!({ "linkColor": "" })
    );
    assert_eq!(
        FundingArbSettings::from(json!({ "linkColor": "" })).link(),
        None
    );

    // A member of the wrong type is its default; a number outside its
    // range is the nearest in it; names are read whatever their case, each
    // once, and what is no name is dropped.
    let damaged = FundingArbSettings::from(json!({
        "feeBps": "low", "holdDays": null, "excludedVenues": "binance",
        "assets": 7, "selectedAsset": 3, "linkColor": "teal",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(FundingArbSettings::from(json!("arb")), defaults);
    let lenient = FundingArbSettings::from(json!({
        "feeBps": 5000.4, "holdDays": 0,
        "excludedVenues": [" OKX ", "binance", 4, "okx", ""],
        "assets": "eth, btc;ETH  sol", "selectedAsset": " eth ",
    }));
    assert_eq!((lenient.fee_bps(), lenient.hold_days()), (1_000, 1));
    assert_eq!(lenient.excluded(), ["binance", "okx"]);
    assert_eq!(lenient.assets(), ["ETH", "BTC", "SOL"]);
    assert_eq!(lenient.selected(), Some("ETH"));
    assert_eq!(
        serde_json::to_value(&lenient).unwrap(),
        json!({
            "feeBps": 1000, "holdDays": 1, "excludedVenues": ["binance", "okx"],
            "assets": ["ETH", "BTC", "SOL"], "selectedAsset": "ETH",
        })
    );

    // Changes: an exchange is left out and taken back in, the assets are
    // typed, a row is picked and let go, and a default is no longer saved.
    let changed = defaults
        .clone()
        .with_venue("Bybit", false)
        .with_venue("bybit", false)
        .with_assets_text(" btc ")
        .with_selected(Some("btc"))
        .with_fee_bps(0)
        .with_hold_days(400);
    assert_eq!(
        serde_json::to_value(&changed).unwrap(),
        json!({
            "feeBps": 0, "holdDays": 365, "excludedVenues": ["bybit"],
            "assets": ["BTC"], "selectedAsset": "BTC",
        })
    );
    let back = changed
        .with_venue("bybit", true)
        .with_assets_text("")
        .with_selected(None)
        .with_fee_bps(20)
        .with_hold_days(30);
    assert_eq!(back, defaults);
}

/// A quote of `base` on `exchange`, paying `annualized` percent a year.
fn quote(
    exchange: &'static str,
    base: &'static str,
    quote: &str,
    annualized: &str,
    mark: Option<f64>,
) -> Quote<'static> {
    // The statistics a quote is read from outlive it.
    let leak = |text: String| -> &'static str { text.leak() };
    Quote {
        exchange,
        market_id: leak(format!("{exchange}:perp:{base}{quote}")),
        symbol: leak(format!("{base}/{quote}")),
        base,
        annualized: Box::leak(Box::new(Decimal(annualized.to_owned()))),
        apr: annualized.parse().expect("a rate"),
        mark,
        interval_ms: Some(if exchange == "hyperliquid" {
            HOUR
        } else {
            8.0 * HOUR
        }),
        stale: false,
    }
}

/// The best pairs of `quotes`, as the table keeps them.
fn pairs(quotes: &[Quote<'_>], cost: Cost) -> Vec<Opportunity> {
    opportunities(quotes, cost).iter().map(Pair::keep).collect()
}

const FREE: Cost = Cost {
    fee_bps: 0,
    hold_days: 30,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn pairs_are_the_lowest_and_the_highest_funding_on_two_exchanges_net_of_the_fee() {
    // The fee is paid once per holding period: 20 bps over 30 days is
    // 0.2% × 365 / 30 a year.
    let cost = Cost {
        fee_bps: 20,
        hold_days: 30,
    };
    assert!(close(cost.annualized(), 0.2 * 365.0 / 30.0));
    assert!(close(
        Cost {
            fee_bps: 10,
            hold_days: 365
        }
        .annualized(),
        0.1
    ));
    assert!(close(FREE.annualized(), 0.0));
    // A holding period of no days is read as one, never a division by zero.
    assert!(close(
        Cost {
            fee_bps: 100,
            hold_days: 0
        }
        .annualized(),
        365.0
    ));

    let quotes = [
        // ETH: three exchanges; long where it is lowest, short where highest.
        quote("bybit", "ETH", "USDT", "10.95", Some(2_010.0)),
        quote("hyperliquid", "ETH", "USDC", "-21.9", Some(2_000.0)),
        quote("binance", "ETH", "USDT", "4", Some(2_004.0)),
        // BTC: two exchanges, 5 points apart.
        quote("bybit", "BTC", "USDT", "8", Some(64_000.0)),
        quote("hyperliquid", "btc ", "USDC", "13", None),
        // SOL: one exchange only, twice: no pair is made on one exchange.
        quote("bybit", "SOL", "USDT", "1", Some(150.0)),
        quote("bybit", "SOL", "USDC", "40", Some(150.0)),
        // A rate that is no number is left out, and so is its asset.
        Quote {
            apr: f64::NAN,
            ..quote("bybit", "DOGE", "USDT", "0", None)
        },
        quote("binance", "DOGE", "USDT", "3", None),
    ];
    let found = pairs(&quotes, cost);
    let assets: Vec<&str> = found.iter().map(|row| row.asset.as_str()).collect();
    assert_eq!(assets, ["ETH", "BTC"]);

    let eth = &found[0];
    assert_eq!(
        (eth.long.exchange.as_str(), eth.short.exchange.as_str()),
        ("hyperliquid", "bybit")
    );
    assert_eq!(eth.venues, 3);
    assert!(close(eth.spread, 32.85));
    assert!(close(eth.net, 32.85 - 0.2 * 365.0 / 30.0));
    // The short exchange's mark over the long exchange's.
    assert!(close(eth.gap_bps.unwrap(), 50.0));
    // An hourly exchange and an eight-hourly one compare on the year.
    assert_eq!(
        (eth.long.interval.as_str(), eth.short.interval.as_str()),
        ("1h", "8h")
    );

    let btc = &found[1];
    assert_eq!(
        (btc.long.exchange.as_str(), btc.short.exchange.as_str()),
        ("bybit", "hyperliquid")
    );
    assert!(close(btc.spread, 5.0));
    assert_eq!(btc.gap_bps, None);
    assert_ne!(eth.key(), btc.key());

    // A fee larger than the spread leaves a negative net, and the rows
    // stay ordered by it; ties go by name.
    let dear = pairs(
        &quotes,
        Cost {
            fee_bps: 1_000,
            hold_days: 30,
        },
    );
    assert!(dear.iter().all(|row| row.net < 0.0));
    assert_eq!(dear[0].asset, "ETH");
    let tied = pairs(
        &[
            quote("bybit", "ZEC", "USDT", "1", None),
            quote("binance", "ZEC", "USDT", "3", None),
            quote("bybit", "ADA", "USDT", "1", None),
            quote("binance", "ADA", "USDT", "3", None),
        ],
        FREE,
    );
    let assets: Vec<&str> = tied.iter().map(|row| row.asset.as_str()).collect();
    assert_eq!(assets, ["ADA", "ZEC"]);
    assert!(pairs(&[], FREE).is_empty());
}

#[test]
fn an_exchange_with_several_perpetuals_of_an_asset_offers_its_best_for_each_side() {
    // Bybit lists two BTC perpetuals: its lowest is the long against
    // another exchange's highest, never against its own.
    let quotes = [
        quote("bybit", "BTC", "USDT", "2", None),
        quote("bybit", "BTC", "USDC", "30", None),
        quote("binance", "BTC", "USDT", "10", None),
    ];
    let found = pairs(&quotes, FREE);
    assert_eq!(found.len(), 1);
    let row: &Opportunity = &found[0];
    assert_eq!(row.venues, 2);
    // Short Bybit's 30 against long Binance's 10 (20) beats long Bybit's
    // 2 against short Binance's 10 (8).
    assert_eq!(
        (row.long.exchange.as_str(), row.short.symbol.as_str()),
        ("binance", "BTC/USDC")
    );
    assert!(close(row.spread, 20.0));
    // Equal rates everywhere are a pair with no spread, not a negative one.
    let flat = pairs(
        &[
            quote("bybit", "BTC", "USDT", "5", None),
            quote("binance", "BTC", "USDT", "5", None),
        ],
        FREE,
    );
    assert!(close(flat[0].spread, 0.0) && flat[0].long.exchange != flat[0].short.exchange);

    // The gap needs both marks, and a long mark above zero.
    assert!(close(gap_bps(Some(100.0), Some(101.0)).unwrap(), 100.0));
    assert!(close(gap_bps(Some(100.0), Some(99.5)).unwrap(), -50.0));
    assert_eq!(gap_bps(None, Some(1.0)), None);
    assert_eq!(gap_bps(Some(0.0), Some(1.0)), None);
    assert_eq!(gap_bps(Some(1.0), Some(f64::NAN)), None);
}

#[test]
fn figures_are_written_as_the_table_shows_them() {
    assert_eq!(spread_text(32.85), "32.85%");
    assert_eq!(spread_text(1_234.5), "1,234.50%");
    assert_eq!(net_text(30.416_666), "+30.42%");
    assert_eq!(net_text(-2.433), "-2.43%");
    assert_eq!(net_text(0.0), "0.00%");
    assert_eq!(gap_text(Some(50.0)), "+50.0");
    assert_eq!(gap_text(Some(-3.26)), "-3.3");
    assert_eq!(gap_text(None), "—");
    assert_eq!(
        cost_text(&FundingArbSettings::default()),
        "Net of 20 bps over 30 days (2.43% a year)"
    );
    assert_eq!(
        cost_text(
            &FundingArbSettings::default()
                .with_hold_days(1)
                .with_fee_bps(0)
        ),
        "Net of 0 bps over 1 day (0.00% a year)"
    );
}

/// A market's row, in a catalog and in its statistics, which share its id.
fn market_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
    let perp = kind == "perp";
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{base}{quote}"),
        "exchangeMarketId": format!("{base}{quote}"),
        "category": if exchange == "bybit" && perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// What a stubbed exchange supports: catalogs, and statistics of its
/// perpetuals' funding and mark price.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let supported = json!({ "state": "supported" });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": { "funding": supported, "markPrice": supported } },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// An exchange that lists markets and serves no statistics.
fn stub_unserved(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": { "state": "unsupported" },
    })
}

/// A market's statistics: its funding with the yearly rate the API
/// restates (none when `annualized` is null), paid every `interval`
/// milliseconds, and its mark price, both received at `received`.
fn stub_stats(market: Value, annualized: Value, interval: f64, mark: &str, received: f64) -> Value {
    let mut market = market;
    let equivalents = if annualized.is_null() {
        Value::Null
    } else {
        json!({ "annualizedPercent": annualized })
    };
    market["fields"] = json!({
        "funding": {
            "state": "available",
            "value": {
                "rate": "0.0001",
                "equivalents": equivalents,
                "paymentIntervalMs": interval,
            },
            "receivedTimestamp": received,
        },
        "markPrice": {
            "state": "available",
            "value": { "amount": mark, "baseAsset": "X", "quoteAsset": "USD" },
            "receivedTimestamp": received,
        },
    });
    market
}

const HOUR: f64 = 3_600_000.0;

/// The stubbed statistics of `exchange`, received at `received`.
fn stub_snapshot(exchange: &str, received: f64) -> Value {
    let markets = match exchange {
        "bybit" => vec![
            stub_stats(
                market_row("bybit", "BTC", "USDT", "perp"),
                json!("8"),
                8.0 * HOUR,
                "64000",
                received,
            ),
            stub_stats(
                market_row("bybit", "ETH", "USDT", "perp"),
                json!("10.95"),
                8.0 * HOUR,
                "2010",
                received,
            ),
            // No yearly rate restated: never a leg.
            stub_stats(
                market_row("bybit", "SOL", "USDT", "perp"),
                Value::Null,
                8.0 * HOUR,
                "150",
                received,
            ),
        ],
        "hyperliquid" => vec![
            stub_stats(
                market_row("hyperliquid", "ETH", "USDC", "perp"),
                json!("-21.9"),
                HOUR,
                "2000",
                received,
            ),
            stub_stats(
                market_row("hyperliquid", "SOL", "USDC", "perp"),
                json!("3"),
                HOUR,
                "150",
                received,
            ),
        ],
        _ => Vec::new(),
    };
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

fn stub_capabilities() -> Value {
    json!({ "exchanges": [
        stub_exchange("bybit"),
        stub_exchange("hyperliquid"),
        stub_unserved("binance"),
    ] })
}

/// The feeds of the stubbed exchanges, each with its statistics received
/// at `received` and, for Bybit, `error` from its latest refresh.
fn snaps(received: f64, error: Option<ApiError>) -> Vec<FeedSnap> {
    let capabilities: Capabilities = serde_json::from_value(stub_capabilities()).unwrap();
    session::funding_scopes(&capabilities)
        .into_iter()
        .map(|scope| {
            let snapshot: StatsSnapshot =
                serde_json::from_value(stub_snapshot(&scope.exchange, received)).unwrap();
            let error = error.clone().filter(|_| scope.exchange == "bybit");
            FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), error)
        })
        .collect()
}

#[test]
fn exchanges_without_funding_statistics_are_named_and_never_polled() {
    let capabilities: Capabilities = serde_json::from_value(stub_capabilities()).unwrap();
    let scopes = session::funding_scopes(&capabilities);
    assert!(!scopes.is_empty());
    assert!(scopes.iter().all(|scope| scope.exchange != "binance"));
    assert!(scopes.iter().all(|scope| {
        scope.fields == [StatsFieldName::Funding, StatsFieldName::MarkPrice]
            && scope.partition.product == session::PRODUCTS[0]
    }));
    let venues = Venues::of(&capabilities, &scopes);
    assert_eq!(venues.offered, ["bybit", "hyperliquid"]);
    assert_eq!(venues.unserved, ["binance"]);
    assert_eq!(venues.enabled(&[]), 2);
    assert_eq!(venues.enabled(&["bybit".to_owned()]), 1);

    // An exchange that serves its perpetuals' mark price but not their
    // funding is no venue either.
    let mut priced = stub_exchange("bybit");
    priced["marketStats"]["fields"] = json!({ "perp": { "markPrice": { "state": "supported" } } });
    let capabilities: Capabilities =
        serde_json::from_value(json!({ "exchanges": [priced] })).unwrap();
    let scopes = session::funding_scopes(&capabilities);
    assert!(scopes.is_empty());
    let venues = Venues::of(&capabilities, &scopes);
    assert!(venues.offered.is_empty());
    assert_eq!(venues.unserved, ["bybit"]);
}

#[test]
fn the_board_pairs_what_the_statistics_restate_a_year() {
    let now = 1_800_000_000_000.0;
    let fresh = snaps(now - 5_000.0, None);
    // Each perpetual with a yearly rate, each once (Bybit's scopes all
    // list the same stubbed markets); SOL on Bybit restates none.
    let legs = session::quotes_of(&fresh, now, &[]);
    let mut listed: Vec<(&str, &str)> = legs.iter().map(|leg| (leg.exchange, leg.symbol)).collect();
    listed.sort();
    assert_eq!(
        listed,
        [
            ("bybit", "BTC/USDT"),
            ("bybit", "ETH/USDT"),
            ("hyperliquid", "ETH/USDC"),
            ("hyperliquid", "SOL/USDC"),
        ]
    );
    let eth = legs
        .iter()
        .find(|leg| leg.exchange == "hyperliquid" && leg.base == "ETH")
        .unwrap();
    assert_eq!(eth.annualized.as_str(), "-21.9");
    assert!(close(eth.apr, -21.9));
    assert_eq!(eth.mark, Some(2_000.0));
    assert_eq!((eth.interval_ms, eth.stale), (Some(HOUR), false));
    assert_eq!(eth.market_id, "hyperliquid:perp:ETHUSDC");

    // Only ETH is on two exchanges with a yearly rate on both.
    let cost = FundingArbSettings::default().cost();
    let board = session::board_of(&fresh, now, cost, &[], Some("ETH"));
    assert_eq!(board.rows.len(), 1);
    let row = &board.rows[0];
    assert_eq!(
        (
            row.asset.as_str(),
            row.long.exchange.as_str(),
            row.short.exchange.as_str()
        ),
        ("ETH", "hyperliquid", "bybit")
    );
    assert_eq!(spread_text(row.spread), "32.85%");
    assert_eq!(net_text(row.net), "+30.42%");
    assert_eq!(gap_text(row.gap_bps), "+50.0");
    assert_eq!(board.selected.as_ref(), Some(row));
    assert_eq!((board.legs, board.more, board.waiting), (4, 0, false));
    assert!(board.messages.is_empty());

    // The table shows the best pairs only, and says how many it leaves out;
    // the picked asset's pair is kept whether it is among them or not.
    let many: Vec<FeedSnap> = fresh
        .iter()
        .map(|snap| {
            let markets: Vec<Value> = (0..MAX_ROWS + 5)
                .map(|at| {
                    let base = format!("C{at}");
                    let quote = if snap.scope.exchange == "bybit" {
                        "USDT"
                    } else {
                        "USDC"
                    };
                    // The later the asset, the wider its spread.
                    let rate = if snap.scope.exchange == "bybit" {
                        at as f64
                    } else {
                        0.0
                    };
                    stub_stats(
                        market_row(&snap.scope.exchange, &base, quote, "perp"),
                        json!(rate.to_string()),
                        HOUR,
                        "1",
                        now - 5_000.0,
                    )
                })
                .collect();
            let snapshot: StatsSnapshot = serde_json::from_value(json!({
                "timestamp": now,
                "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
                "markets": markets,
            }))
            .unwrap();
            FeedSnap::new(snap.scope.clone(), Some(Rc::new(snapshot)), None)
        })
        .collect();
    let board = session::board_of(&many, now, cost, &[], Some("C0"));
    assert_eq!((board.rows.len(), board.more), (MAX_ROWS, 5));
    assert_eq!(board.rows[0].asset, format!("C{}", MAX_ROWS + 4));
    assert!(board.rows.iter().all(|row| row.asset != "C0"));
    assert_eq!(board.selected.map(|row| row.asset), Some("C0".to_owned()));

    // An asset the filter leaves out makes no row, and a picked asset with
    // no pair has none to show.
    let filtered = session::board_of(&fresh, now, cost, &["BTC".to_owned()], Some("BTC"));
    assert!(filtered.rows.is_empty() && filtered.selected.is_none());
    assert_eq!(filtered.legs, 1);

    // Past the exchange's freshness window a rate is stale and still
    // pairs; a failed refresh says so and marks its exchange's legs stale.
    let old = snaps(now - 120_000.0, None);
    let old = session::quotes_of(&old, now, &[]);
    assert!(old.iter().all(|leg| leg.stale));
    let error = ApiError::invalid_response("statistics unavailable");
    let failing = snaps(now - 5_000.0, Some(error));
    let board = session::board_of(&failing, now, cost, &[], None);
    assert_eq!(board.rows.len(), 1);
    assert!(board.rows[0].short.stale && !board.rows[0].long.stale);
    assert!(!board.messages.is_empty());
    assert!(
        board
            .messages
            .iter()
            .all(|message| message.starts_with("Bybit")
                && message.ends_with("statistics unavailable"))
    );

    // A scope that has not answered is waited for.
    let waiting: Vec<FeedSnap> = fresh
        .iter()
        .map(|snap| FeedSnap::new(snap.scope.clone(), None, None))
        .collect();
    let board = session::board_of(&waiting, now, cost, &[], None);
    assert!(board.waiting && board.rows.is_empty() && board.legs == 0);
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Funding Arb Finder with its default settings, and
/// its data services as the shell provides them.
#[component]
fn Harness() -> impl IntoElement {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::FundingArb);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    view()
        .size_full()
        .flex_col()
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// Answers the stubbed Ferris's `POST`s: catalogs, and statistics received
/// five seconds ago.
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let exchange = body["exchange"].as_str().unwrap_or_default();
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        match exchange {
            "bybit" => json!([
                market_row("bybit", "BTC", "USDT", "perp"),
                market_row("bybit", "ETH", "USDT", "perp"),
                market_row("bybit", "SOL", "USDT", "perp"),
            ]),
            "hyperliquid" => json!([
                market_row("hyperliquid", "ETH", "USDC", "perp"),
                market_row("hyperliquid", "SOL", "USDC", "perp"),
            ]),
            _ => json!([]),
        }
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        stub_snapshot(exchange, now - 5_000.0)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// The table's titles, in order.
const TITLES: [&str; 8] = [
    "Asset",
    "Long on",
    "Long APR",
    "Short on",
    "Short APR",
    "Spread APR",
    "Net APR",
    "Mark gap (bps)",
];

/// The part of ETH's row that is a button.
const PICK_ETH: &str = "label:Pick ETH: long on Hyperliquid, short on Bybit";

/// Whether a view answers `query` (a test id or a label).
fn matches(app: &Headless, query: &str) -> bool {
    app.screen().matches(query).unwrap()
}

/// Where a view with a test id is laid out: its left edge and its width.
fn span(app: &Headless, test_id: &str) -> (f32, f32) {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    (node.bounds.origin.x.0, node.bounds.size.width.0)
}

#[test]
fn the_table_shows_the_best_pair_of_each_asset_and_follows_its_settings() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&stub_capabilities()).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    // Wide enough for the pane to hold every column.
    config.viewport = Size::new(px(1920.0), px(900.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // ETH is on both exchanges: long Hyperliquid's hourly -21.9% a year,
    // short Bybit's eight-hourly 10.95%, net of the default fee.
    app.wait_for("id:funding-arb-row-ETH").unwrap();
    for shown in [
        "ETH",
        "Hyperliquid",
        "Bybit",
        "-21.9%",
        "10.95%",
        "1h",
        "8h",
        "32.85%",
        "+30.42%",
        "+50.0",
        "Net of 20 bps over 30 days (2.43% a year)",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    for title in TITLES {
        assert!(app.shows(title), "{title}");
    }
    // BTC is on one exchange, and Bybit's SOL restates no yearly rate.
    assert!(matches(&app, "id:funding-arb-row-ETH"));
    assert!(!matches(&app, "id:funding-arb-row-BTC") && !matches(&app, "id:funding-arb-row-SOL"));
    // The table is as wide as its pane, its titles side by side across it.
    let (pane_left, pane_width) = span(&app, "funding-arb");
    let (table_left, table_width) = span(&app, "funding-arb-table");
    assert!(
        (table_left - pane_left).abs() < 0.5 && (table_width - pane_width).abs() < 0.5,
        "{table_left} {table_width} in {pane_left} {pane_width}"
    );
    let mut edge = table_left;
    for title in TITLES {
        let (left, width) = span(&app, &format!("funding-arb-title-{title}"));
        assert!((left - edge).abs() < 0.5, "{title}");
        edge = left + width;
    }
    assert!((edge - (table_left + table_width)).abs() < 0.5);
    // Only the exchanges that serve funding are polled, for the two fields.
    let polled: Vec<Value> = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchMarketStats"))
        .filter_map(|request| match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
            _ => None,
        })
        .collect();
    assert!(!polled.is_empty());
    assert!(polled.iter().all(|body| {
        body["fields"] == json!(["funding", "markPrice"]) && body["exchange"] != "binance"
    }));

    // Pressing the row picks it: the strip names both legs' markets.
    assert!(!matches(&app, "id:funding-arb-picked"));
    app.press(PICK_ETH).unwrap();
    app.wait_for("id:funding-arb-picked").unwrap();
    app.wait_for("label:Long Hyperliquid ETH/USDC").unwrap();
    assert!(matches(&app, "label:Short Bybit ETH/USDT"));
    // Each leg's market is named as the directory lists it.
    assert!(app.shows("PERP USDC-M") && app.shows("PERP USDT-M"));
    assert!(app.shows("1h · mark 2000.00") && app.shows("8h · mark 2010.00"));
    app.press("id:funding-arb-clear").unwrap();
    app.wait_for_gone("id:funding-arb-picked", WAIT).unwrap();

    // The fee: 40 bps over 30 days takes twice as much off the spread.
    app.press("Widget settings").unwrap();
    app.wait_for("id:funding-arb-settings").unwrap();
    assert!(app.shows("No funding statistics: Binance."));
    app.clear("id:funding-arb-fee").unwrap();
    app.type_text("id:funding-arb-fee", "40\n").unwrap();
    app.wait_for("Net of 40 bps over 30 days (4.87% a year)")
        .unwrap();
    app.wait_for("+27.98%").unwrap();

    // With one exchange left out no pair can be made, and the widget says
    // so; taking it back in brings the row back.
    app.press("id:funding-arb-venue-hyperliquid").unwrap();
    app.wait_for("A funding spread needs two exchanges: take more in from the settings.")
        .unwrap();
    app.wait_for_gone("id:funding-arb-row-ETH", WAIT).unwrap();
    app.press("id:funding-arb-venue-hyperliquid").unwrap();
    app.wait_for("id:funding-arb-row-ETH").unwrap();
    assert!(app.shows("+27.98%"));
}

#[test]
fn a_picked_leg_newer_than_its_catalog_has_the_catalog_asked_again() {
    let capabilities = stub_capabilities();
    let listed = AtomicBool::new(false);
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
                let of_bybit = matches!(&request.body, HttpBody::Bytes(bytes)
                    if serde_json::from_slice::<Value>(bytes)
                        .is_ok_and(|body| body["exchange"] == "bybit"));
                // Its first catalog is from before it listed ETH.
                if of_bybit
                    && request.url.ends_with("/v1/fetchMarkets")
                    && !listed.swap(true, Ordering::Relaxed)
                {
                    let markets = json!([market_row("bybit", "BTC", "USDT", "perp")]);
                    return ferris_bench::answer(reply, 200, &markets);
                }
                stub_ferris(request, reply);
            })),
        ),
    ];
    let (mut app, _) = ferris_bench::start_manual(nsh_testing::windowed_root::<Harness>(), routes);
    app.wait_for("id:funding-arb-row-ETH").unwrap();
    app.press(PICK_ETH).unwrap();
    app.wait_for("id:funding-arb-picked").unwrap();
    app.run_for(Duration::from_secs(20)).unwrap();
    assert!(app.shows("PERP USDC-M") && !app.shows("PERP USDT-M"));
    app.run_for(Duration::from_secs(100)).unwrap();
    assert!(app.shows("PERP USDC-M") && app.shows("PERP USDT-M"));
}

/// Answers the stubbed Ferris's statistics with [`MAX_ROWS`] assets on both
/// exchanges, `C000` the widest apart, and the next less by one each.
fn stub_many(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    if !request.url.ends_with("/v1/fetchMarketStats") {
        return stub_ferris(request, reply);
    }
    let exchange = body["exchange"].as_str().unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let markets: Vec<Value> = (0..MAX_ROWS)
        .map(|at| {
            let (quote, rate) = match exchange {
                "bybit" => ("USDT", MAX_ROWS - at),
                _ => ("USDC", 0),
            };
            let market = market_row(exchange, &format!("C{at:03}"), quote, "perp");
            stub_stats(market, json!(rate.to_string()), HOUR, "1", now - 5_000.0)
        })
        .collect();
    let answer = json!({
        "timestamp": now,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    });
    ferris_bench::answer(reply, 200, &answer);
}

#[test]
fn a_long_table_on_a_desktop_makes_the_rows_near_the_ones_in_view_and_picks_the_one_pressed() {
    let capabilities = stub_capabilities();
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_many)),
        ),
    ];
    let (mut app, _) = ferris_bench::start(nsh_testing::windowed_root::<Harness>(), routes);
    app.engine().control().set_content_culling(true);
    app.wait_for("id:funding-arb-row-C000").unwrap();
    let rows = |app: &Headless| {
        let nodes = app.screen().layout_nodes().into_iter();
        let ids = nodes.filter_map(|node| node.test_id);
        ids.filter(|id| id.starts_with("funding-arb-row-")).count()
    };
    assert!((5..60).contains(&rows(&app)), "{}", rows(&app));
    assert!(!matches(&app, "id:funding-arb-row-C099"));
    let titles = TITLES.map(|title| span(&app, &format!("funding-arb-title-{title}")));

    // The last row is there once scrolled to, under columns that stayed.
    app.wheel("id:funding-arb-table", point(px(0.0), px(1.0e6)))
        .unwrap();
    app.wait_for("id:funding-arb-row-C099").unwrap();
    assert!((5..60).contains(&rows(&app)), "{}", rows(&app));
    assert!(!matches(&app, "id:funding-arb-row-C000"));
    assert_eq!(
        TITLES.map(|title| span(&app, &format!("funding-arb-title-{title}"))),
        titles
    );
    app.press("label:Pick C099: long on Hyperliquid, short on Bybit")
        .unwrap();
    app.wait_for("label:Short Bybit C099/USDT").unwrap();
}
