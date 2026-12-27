use std::{
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    time::unix_ms,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    calc::{
        Cost, Fee, Fees, Net, Opportunity, Paid, Pairs, Quote, RankBy, Ranked, Slip, Terms, Total,
        Window, gap_bps, opportunities, rank,
    },
    record::{DAYS, Record, daily, first_day},
    session::{self, Board, Costs, Listing, MAX_ROWS, MEASURED, OwnShare, Venues},
    settings::{FeeSource, FundingArbSettings, LegSize, MinVolume},
    slippage::{Books, Wanted},
    view::{
        cost_hint, cost_text, gap_text, net_text, paid_text, record_text, spread_text, terms_text,
    },
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, HistoryPoint, MarketSelection, StatsFieldName,
            StatsSnapshot, funding_history::FundingSummary, impact, market_stats::Decimal,
            universe::FeedSnap,
        },
        net::{ApiError, QueryState},
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{ferris_bench, trade_bench},
        picker::Picker,
    },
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
        (
            defaults.own_fee_bps(),
            defaults.hold_days(),
            defaults.link()
        ),
        (None, 30, Some(LinkColor::Blue))
    );
    assert_eq!(
        defaults.terms(),
        Terms {
            own_fee_bps: None,
            size_usd: 10_000,
            hold_days: 30,
            min_volume_usd: Some(1_000_000),
            max_gap_bps: 500,
            rank_by: RankBy::Net,
            pairs: Pairs::Perp,
        }
    );
    assert!(defaults.excluded().is_empty() && defaults.assets().is_empty());
    assert_eq!(defaults.selected(), None);
    let written = json!({
        "holdDays": 30, "sizeUsd": "10000", "minVolume": "1000000", "maxGap": 500,
        "pairs": "perp", "rankBy": "net", "showPaid7d": true, "showPaid30d": true,
        "excludedVenues": [], "assets": [],
        "selectedAsset": "", "linkColor": "blue",
    });
    assert_eq!(FundingArbSettings::from(written), defaults);

    // Every member, under its saved name, and back.
    let saved = json!({
        "feeBps": 8, "sizeUsd": "50000", "holdDays": 7, "minVolume": "off", "maxGap": 120,
        "pairs": "both", "rankBy": "paid30d", "showPaid7d": false, "columnOrder": [
            "net", "asset", "longOn", "longApr", "shortOn", "shortApr", "spread", "cost",
            "paid7d", "paid30d", "gap",
        ],
        "excludedVenues": ["binance", "okx"],
        "assets": ["BTC", "ETH"], "selectedAsset": "ETH", "linkColor": "red",
    });
    let settings = FundingArbSettings::from(saved.clone());
    assert_eq!(
        settings.terms(),
        Terms {
            own_fee_bps: Some(8),
            size_usd: 50_000,
            hold_days: 7,
            min_volume_usd: None,
            max_gap_bps: 120,
            rank_by: RankBy::Paid(Window::Month),
            pairs: Pairs::Both,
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
        "sizeUsd": 1, "minVolume": "lots", "maxGap": "wide",
        "pairs": 2, "rankBy": "luck", "showPaid7d": "no", "columnOrder": ["gone"],
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(FundingArbSettings::from(json!("arb")), defaults);
    let lenient = FundingArbSettings::from(json!({
        "feeBps": 5000.4, "holdDays": 0, "maxGap": 0,
        "excludedVenues": [" OKX ", "binance", 4, "okx", ""],
        "assets": "eth, btc;ETH  sol", "selectedAsset": " eth ",
    }));
    assert_eq!(
        (
            lenient.own_fee_bps(),
            lenient.hold_days(),
            lenient.max_gap_bps()
        ),
        (Some(1_000), 1, 10)
    );
    assert_eq!(lenient.excluded(), ["binance", "okx"]);
    assert_eq!(lenient.assets(), ["ETH", "BTC", "SOL"]);
    assert_eq!(lenient.selected(), Some("ETH"));
    assert_eq!(
        serde_json::to_value(&lenient).unwrap(),
        json!({
            "feeBps": 1000, "holdDays": 1, "maxGap": 10, "excludedVenues": ["binance", "okx"],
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
        .with_own_fee_bps(0)
        .with_size(LegSize::K1)
        .with_min_volume(MinVolume::M10)
        .with_max_gap_bps(20_000)
        .with_hold_days(400);
    assert_eq!(
        serde_json::to_value(&changed).unwrap(),
        json!({
            "feeBps": 0, "sizeUsd": "1000", "holdDays": 365, "minVolume": "10000000",
            "maxGap": 10000, "excludedVenues": ["bybit"],
            "assets": ["BTC"], "selectedAsset": "BTC",
        })
    );
    let back = changed
        .with_venue("bybit", true)
        .with_assets_text("")
        .with_selected(None)
        .with_fee_source(FeeSource::Exchange)
        .with_size(LegSize::K10)
        .with_min_volume(MinVolume::M1)
        .with_max_gap_bps(500)
        .with_hold_days(30);
    assert_eq!(back, defaults);
}

#[test]
fn a_fee_saved_before_stays_the_users_own_total() {
    // A tab saved before exchanges' fees were known: what it says is kept to
    // the letter, and what it did not say is the exchanges' rates now.
    let saved = json!({ "feeBps": 8, "holdDays": 7, "assets": ["BTC"], "linkColor": "red" });
    let settings = FundingArbSettings::from(saved.clone());
    assert_eq!(settings.fee_source(), FeeSource::Own);
    assert_eq!(settings.terms().own_fee_bps, Some(8));
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Its own total stays when it is picked again, and one just picked starts
    // at twenty and is saved, though it was the default once.
    assert_eq!(settings.clone().with_fee_source(FeeSource::Own), settings);
    let picked = FundingArbSettings::default().with_fee_source(FeeSource::Own);
    assert_eq!(
        serde_json::to_value(&picked).unwrap(),
        json!({ "feeBps": 20 })
    );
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
        annualized: Some(Box::leak(Box::new(Decimal(annualized.to_owned())))),
        apr: annualized.parse().expect("a rate"),
        mark,
        interval_ms: Some(if exchange == "hyperliquid" {
            HOUR
        } else {
            8.0 * HOUR
        }),
        stale: false,
        in_dollars: true,
        volume: Some(5_000_000.0),
        fee: taker(5.0),
        paid: [None; 2],
    }
}

fn taker(bps: f64) -> Fee {
    Fee::Taker { bps, own: false }
}

fn slips(bps: f64) -> Slip {
    Slip::Bps { bps, stale: false }
}

/// The best pairs of `quotes`, as the table keeps them, when the books cost
/// nothing.
fn pairs(quotes: &[Quote<'_>], terms: Terms) -> Vec<Opportunity> {
    let found = opportunities(quotes, &terms);
    let ranked = rank(found.pairs, &terms, |_| [slips(0.0), slips(0.0)]);
    ranked.iter().map(Ranked::keep).collect()
}

/// A total of one's own of `fee` basis points over `days`, the rest as it is
/// by default.
fn own(fee: u16, days: u16) -> Terms {
    Terms {
        own_fee_bps: Some(fee),
        hold_days: days,
        ..FundingArbSettings::default().terms()
    }
}

/// What is left after all costs.
fn net(row: &Opportunity) -> f64 {
    match row.net {
        Net::Of(net) => net,
        other => panic!("{} has no net: {other:?}", row.asset),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn pairs_are_the_lowest_and_the_highest_funding_on_two_exchanges_net_of_the_fee() {
    // The fee is paid once per holding period: 20 bps over 30 days is
    // 0.2% × 365 / 30 a year.
    let terms = own(20, 30);
    assert!(close(terms.a_year(20.0), 0.2 * 365.0 / 30.0));
    assert!(close(own(10, 365).a_year(10.0), 0.1));
    // A holding period of no days is read as one, never a division by zero.
    assert!(close(own(100, 0).a_year(100.0), 365.0));

    let quotes = [
        // ETH: three exchanges; long where it is lowest, short where highest.
        quote("bybit", "ETH", "USDT", "10.95", Some(2_010.0)),
        quote("hyperliquid", "ETH", "USDC", "-21.9", Some(2_000.0)),
        quote("binance", "ETH", "USDT", "4", Some(2_004.0)),
        // BTC: two exchanges, 5 points apart.
        quote("bybit", "BTC", "USDT", "8", Some(64_000.0)),
        quote("hyperliquid", "btc ", "USDC", "13", Some(64_000.0)),
        // SOL: one exchange only, twice: no pair is made on one exchange.
        quote("bybit", "SOL", "USDT", "1", Some(150.0)),
        quote("bybit", "SOL", "USDC", "40", Some(150.0)),
        // A rate that is no number is left out, and so is its asset.
        Quote {
            apr: f64::NAN,
            ..quote("bybit", "DOGE", "USDT", "0", Some(0.1))
        },
        quote("binance", "DOGE", "USDT", "3", Some(0.1)),
    ];
    let found = pairs(&quotes, terms);
    let assets: Vec<&str> = found.iter().map(|row| row.asset.as_str()).collect();
    assert_eq!(assets, ["ETH", "BTC"]);

    let eth = &found[0];
    assert_eq!(
        (eth.long.exchange.as_str(), eth.short.exchange.as_str()),
        ("hyperliquid", "bybit")
    );
    assert_eq!(eth.venues, 3);
    assert!(close(eth.spread, 32.85));
    assert!(close(net(eth), 32.85 - 0.2 * 365.0 / 30.0));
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
    assert_eq!(btc.gap_bps, Some(0.0));
    assert_ne!(eth.key(), btc.key());

    // A fee larger than the spread leaves a negative net, and the rows
    // stay ordered by it; ties go by name.
    let dear = pairs(&quotes, own(1_000, 30));
    assert!(dear.iter().all(|row| net(row) < 0.0));
    assert_eq!(dear[0].asset, "ETH");
    let tied = pairs(
        &[
            quote("bybit", "ZEC", "USDT", "1", Some(1.0)),
            quote("binance", "ZEC", "USDT", "3", Some(1.0)),
            quote("bybit", "ADA", "USDT", "1", Some(1.0)),
            quote("binance", "ADA", "USDT", "3", Some(1.0)),
        ],
        own(0, 30),
    );
    let assets: Vec<&str> = tied.iter().map(|row| row.asset.as_str()).collect();
    assert_eq!(assets, ["ADA", "ZEC"]);
    assert!(pairs(&[], own(0, 30)).is_empty());
}

#[test]
fn an_exchange_with_several_perpetuals_of_an_asset_offers_its_best_for_each_side() {
    // Bybit lists two BTC perpetuals: its lowest is the long against
    // another exchange's highest, never against its own.
    let quotes = [
        quote("bybit", "BTC", "USDT", "2", Some(64_000.0)),
        quote("bybit", "BTC", "USDC", "30", Some(64_000.0)),
        quote("binance", "BTC", "USDT", "10", Some(64_000.0)),
    ];
    let found = pairs(&quotes, own(0, 30));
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
            quote("bybit", "BTC", "USDT", "5", Some(64_000.0)),
            quote("binance", "BTC", "USDT", "5", Some(64_000.0)),
        ],
        own(0, 30),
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
    assert_eq!(net_text(Net::Of(30.416_666)), "+30.42%");
    assert_eq!(net_text(Net::Of(-2.433)), "-2.43%");
    assert_eq!(net_text(Net::Of(0.0)), "0.00%");
    assert_eq!(net_text(Net::AtMost(30.416_666)), "≤ +30.42%");
    assert_eq!(net_text(Net::Loading), "…");
    assert_eq!(net_text(Net::Unknown), "—");
    assert_eq!(gap_text(Some(50.0)), "+50.0");
    assert_eq!(gap_text(Some(-3.26)), "-3.3");
    assert_eq!(gap_text(None), "—");
    assert_eq!(
        terms_text(&FundingArbSettings::default()),
        "Net of the exchanges' taker fees and slippage at $10k a leg, over 30 days"
    );
    assert_eq!(
        terms_text(
            &FundingArbSettings::default()
                .with_hold_days(1)
                .with_size(LegSize::K100)
                .with_own_fee_bps(0)
        ),
        "Net of 0 bps of fees and slippage at $100k a leg, over 1 day"
    );
}

#[test]
fn a_leg_that_trades_too_little_or_not_for_dollars_is_none() {
    let by_default = FundingArbSettings::default().terms();
    let with = |volume: Option<f64>, in_dollars: bool| {
        [
            quote("bybit", "ETH", "USDT", "5", Some(2_000.0)),
            quote("binance", "ETH", "USDT", "8", Some(2_000.0)),
            // The widest of them all.
            Quote {
                volume,
                in_dollars,
                ..quote("hyperliquid", "ETH", "USDC", "90", Some(2_000.0))
            },
        ]
    };
    let short = |quotes: &[Quote<'_>], terms: Terms| pairs(quotes, terms)[0].short.exchange.clone();
    // The least is enough; under it, and with nobody saying, it is out.
    assert_eq!(
        short(&with(Some(1_000_000.0), true), by_default),
        "hyperliquid"
    );
    for thin in [Some(999_999.0), Some(0.0), None] {
        assert_eq!(short(&with(thin, true), by_default), "binance", "{thin:?}");
    }
    // Off takes any volume, but no leg that is not in dollars.
    let off = Terms {
        min_volume_usd: None,
        ..by_default
    };
    assert_eq!(short(&with(None, true), off), "hyperliquid");
    assert_eq!(short(&with(Some(9e9), false), off), "binance");

    // An asset with two venues and nothing left is counted, and one on a
    // single venue is not.
    let nothing = [
        quote("bybit", "XYZ", "USDT", "5", Some(1.0)),
        Quote {
            volume: Some(80_000.0),
            ..quote("binance", "XYZ", "USDT", "700", Some(1.0))
        },
        quote("bybit", "ONE", "USDT", "5", Some(1.0)),
    ];
    let found = opportunities(&nothing, &by_default);
    assert!(found.pairs.is_empty());
    assert_eq!(found.left_out, ["XYZ"]);
}

#[test]
fn two_coins_of_one_name_make_no_pair() {
    let by_default = FundingArbSettings::default().terms();
    let of = |mark: Option<f64>| {
        [
            quote("bybit", "AI", "USDT", "5", Some(100.0)),
            quote("binance", "AI", "USDT", "900", mark),
            quote("hyperliquid", "AI", "USDC", "20", Some(100.0)),
        ]
    };
    // Marked five times apart, or not at all, it is not known to be one coin.
    for apart in [Some(500.0), Some(105.1), Some(94.9), None] {
        let found = pairs(&of(apart), by_default);
        assert_eq!(found[0].short.exchange, "hyperliquid", "{apart:?}");
    }
    let found = pairs(&of(Some(105.0)), by_default);
    assert_eq!(found[0].short.exchange, "binance");
    let strict = Terms {
        max_gap_bps: 50,
        ..by_default
    };
    let found = opportunities(&of(Some(105.0))[..2], &strict);
    assert!(found.pairs.is_empty());
    assert_eq!(found.left_out, ["AI"]);
}

#[test]
fn gold_is_paired_under_both_its_names_and_a_coin_of_that_name_is_not() {
    let now = 1_800_000_000_000.0;
    let of = |class: Value| {
        let named = |snap: FeedSnap| {
            let builder = snap.scope.exchange == "hyperliquid";
            let (exchange, base, native, quote, apr) = if builder {
                ("hyperliquid", "XYZ-GOLD", "xyz:GOLD", "USDC", "2")
            } else {
                ("bybit", "XAU", "XAUUSDT", "USDT", "30")
            };
            let mut row = market_row(exchange, base, quote, "perp");
            row["exchangeMarketId"] = json!(native);
            row["assetClass"] = class.clone();
            let market = stub_stats(row, json!(apr), HOUR, "3643.7", now - 5_000.0);
            let snapshot: StatsSnapshot = serde_json::from_value(json!({
                "timestamp": now,
                "coverage": { "returnedMarkets": 1, "enumerationComplete": true },
                "markets": [market],
            }))
            .unwrap();
            FeedSnap::new(snap.scope.clone(), Some(Rc::new(snapshot)), None)
        };
        snaps(now, None).into_iter().map(named).collect::<Vec<_>>()
    };
    let gold = of(json!("commodity"));
    let board = board_of(&gold, now, &FundingArbSettings::default());
    assert_eq!(board.rows.len(), 1);
    assert_eq!(board.rows[0].asset, "XAU");
    assert_eq!(board.rows[0].long.exchange, "hyperliquid");
    // It is found and picked by either name.
    for name in ["GOLD", "XAU"] {
        let settings = FundingArbSettings::default()
            .with_assets_text(name)
            .with_selected(Some(name));
        let board = board_of(&gold, now, &settings);
        assert_eq!((board.rows.len(), board.selected.is_some()), (1, true));
    }
    let coins = of(json!("crypto"));
    let board = board_of(&coins, now, &FundingArbSettings::default());
    assert!(board.rows.is_empty());
}

#[test]
fn a_coins_pair_is_the_best_after_fees_not_the_widest() {
    let terms = FundingArbSettings::default().terms();
    let quotes = |dear: Fee| {
        [
            Quote {
                fee: taker(4.5),
                ..quote("hyperliquid", "ETH", "USDC", "2", Some(2_000.0))
            },
            Quote {
                fee: taker(0.0),
                ..quote("lighter", "ETH", "USDC", "10", Some(2_000.0))
            },
            Quote {
                fee: dear,
                ..quote("bybit", "ETH", "USDT", "11", Some(2_000.0))
            },
        ]
    };
    // Bybit pays a point more a year and costs 22 bps more: 2.68 points.
    let found = pairs(&quotes(taker(11.0)), terms);
    assert_eq!(found[0].short.exchange, "lighter");
    assert!(close(net(&found[0]), 8.0 - 0.09 * 365.0 / 30.0));
    // At the same fee the wider wins; so it does with a total of one's own.
    let found = pairs(&quotes(taker(0.0)), terms);
    assert_eq!(found[0].short.exchange, "bybit");
    assert_eq!(
        pairs(&quotes(taker(11.0)), own(20, 30))[0].short.exchange,
        "bybit"
    );
    // A fee nobody says is not a fee of nothing: the pair whose cost is known
    // is taken over it.
    let found = pairs(&quotes(Fee::Unknown), terms);
    assert_eq!(found[0].short.exchange, "lighter");
}

/// The rows of `named` assets, each on the same two venues with the spread,
/// the fee of the short leg and the slippage given.
fn table_of(named: &[(&'static str, &str, Fee, [Slip; 2])]) -> Vec<Opportunity> {
    let quotes: Vec<Quote<'static>> = named
        .iter()
        .flat_map(|(asset, apr, fee, _)| {
            [
                quote("hyperliquid", asset, "USDC", "0", Some(1.0)),
                Quote {
                    fee: *fee,
                    ..quote("bybit", asset, "USDT", apr, Some(1.0))
                },
            ]
        })
        .collect();
    let terms = FundingArbSettings::default().terms();
    let found = opportunities(&quotes, &terms);
    let ranked = rank(found.pairs, &terms, |pair| {
        let row = named.iter().find(|(asset, ..)| *asset == pair.asset);
        row.unwrap().3.clone()
    });
    ranked.iter().map(Ranked::keep).collect()
}

#[test]
fn what_is_not_known_of_a_cost_never_ranks_as_cheap() {
    let thin = [Slip::TooThin, slips(0.1)];
    let no_book = [slips(0.1), Slip::NoBook("no book".into())];
    let unread = [Slip::Unread, Slip::Unread];
    let rows = table_of(&[
        ("THIN", "900", taker(5.0), thin),
        ("BOOK", "800", taker(5.0), no_book.clone()),
        ("FEE", "700", Fee::Unknown, [slips(0.0), slips(0.0)]),
        ("SOON", "650", Fee::Loading, [Slip::Loading, Slip::Loading]),
        (
            "DEAR",
            "850",
            taker(5.0),
            [Slip::TooDear(201.0), slips(0.1)],
        ),
        ("UNREAD", "600", taker(5.0), unread.clone()),
        ("KNOWN", "30", taker(5.0), [slips(1.0), slips(2.0)]),
        ("LOSS", "1", taker(5.0), [slips(100.0), slips(2.0)]),
        ("HALF", "20", taker(5.0), [slips(3.0), Slip::Loading]),
    ]);
    let read: Vec<(&str, String, String)> = rows
        .iter()
        .map(|row| (row.asset.as_str(), cost_text(&row.cost), net_text(row.net)))
        .collect();
    let text = |cost: &str, net: &str| (cost.to_owned(), net.to_owned());
    let shown = [
        ("KNOWN", text("23.0", "+27.20%")),
        ("HALF", text("20.0 …", "≤ +17.57%")),
        ("LOSS", text("122.0", "-13.84%")),
        ("UNREAD", text("20.0+", "≤ +597.57%")),
        ("SOON", text("…", "…")),
        ("THIN", text("too thin", "—")),
        ("DEAR", text("too thin", "—")),
        ("BOOK", text("—", "—")),
        ("FEE", text("—", "—")),
    ];
    assert_eq!(read, shown.map(|(asset, (cost, net))| (asset, cost, net)));

    // The fee of either leg is enough to know nothing, and a size that does
    // not fit is said whatever the fees.
    let of = |fees, long, short| Cost { fees, long, short }.total();
    assert_eq!(of(Fees::Unknown, slips(1.0), slips(1.0)), Total::Unknown);
    assert_eq!(of(Fees::Unknown, Slip::TooThin, slips(1.0)), Total::TooThin);
    assert_eq!(
        of(Fees::Own(8.0), slips(1.0), slips(1.5)),
        Total::Whole(10.5)
    );
    let [_, short] = no_book;
    assert_eq!(of(Fees::Own(8.0), Slip::Loading, short), Total::Unknown);
}

/// `rows`' assets, in order.
fn assets(rows: &[Opportunity]) -> Vec<&str> {
    rows.iter().map(|row| row.asset.as_str()).collect()
}

#[test]
fn a_pair_paid_what_its_short_settled_less_its_long() {
    let of = |short: Paid, long: Paid| {
        let quotes = [
            Quote {
                paid: long,
                ..quote("hyperliquid", "ETH", "USDC", "-20", Some(2_000.0))
            },
            Quote {
                paid: short,
                ..quote("bybit", "ETH", "USDT", "5", Some(2_000.0))
            },
        ];
        pairs(&quotes, own(20, 30)).remove(0)
    };
    // The short paid 231.8 bps and the long was paid 338.6: 106.8 are left.
    let pair = of([Some(-2.318), None], [Some(-3.386), Some(1.0)]);
    let paid = pair.paid[Window::Week as usize].unwrap();
    assert!(close(paid * 100.0, 106.8), "{paid}");
    assert_eq!(paid_text(Some(paid)), "+1.07%");
    // A leg nobody knows of leaves the pair unknown, not the other leg's.
    assert_eq!(pair.paid[Window::Month as usize], None);
    assert_eq!(paid_text(None), "—");

    // The cell says how it came to be, and which leg is missing.
    let now = 1_800_000_000_000.0;
    let summary = |exchange: &str, id: &str, week: Value| {
        let reply = json!({
            "stale": false, "by": if exchange == "bybit" { "recorder" } else { "venue" },
            "complete": true,
            "columns": ["marketId", "firstTime", "lastTime", "paid7dPercent", "paid30dPercent"],
            "rows": [[id, now - 10.0 * 86_400_000.0, now, week, null]],
        });
        let state = QueryState {
            data: Some(Rc::new(FundingSummary::read(&reply).unwrap())),
            ..QueryState::default()
        };
        (exchange.to_owned(), state)
    };
    let past = [
        summary("bybit", &pair.short.market_id, json!(-2.318)),
        summary("hyperliquid", &pair.long.market_id, json!(-3.386)),
    ];
    let week = session::paid_hint(&pair, Window::Week, &past, now);
    let lines: Vec<&str> = week.lines().collect();
    assert!(lines[0].contains("paid +1.068% of one leg"), "{week}");
    assert!(lines[1].starts_with("Short on Bybit: -2.318%. Bybit publishes no past rates"));
    assert_eq!(lines[2], "Long on Hyperliquid: -3.386%.");
    let month = session::paid_hint(&pair, Window::Month, &past, now);
    assert!(month.starts_with("What the pair paid over 30 days is not known."));
    assert!(month.contains("this needs 30 days of them"), "{month}");
}

#[test]
fn pairs_ranked_by_what_they_paid_leave_the_unknown_last() {
    let table = |rank_by: RankBy| {
        let quotes: Vec<Quote<'static>> = [
            ("WIDE", "90", Some(0.1), taker(5.0)),
            ("PAID", "20", Some(2.0), taker(5.0)),
            ("LOST", "50", Some(-1.0), taker(5.0)),
            ("THIN", "60", Some(9.0), taker(5.0)),
            ("FEE", "55", Some(5.0), Fee::Unknown),
            ("NEW", "99", None, taker(5.0)),
        ]
        .into_iter()
        .flat_map(|(asset, apr, paid, fee)| {
            [
                Quote {
                    paid: [Some(0.0), Some(0.0)],
                    ..quote("hyperliquid", asset, "USDC", "0", Some(1.0))
                },
                Quote {
                    paid: [paid, paid.map(|paid| -paid)],
                    fee,
                    ..quote("bybit", asset, "USDT", apr, Some(1.0))
                },
            ]
        })
        .collect();
        let terms = Terms {
            rank_by,
            ..FundingArbSettings::default().terms()
        };
        let found = opportunities(&quotes, &terms);
        let ranked = rank(found.pairs, &terms, |pair| match &*pair.asset {
            "THIN" => [Slip::TooThin, slips(0.0)],
            _ => [slips(0.0), slips(0.0)],
        });
        ranked.iter().map(Ranked::keep).collect::<Vec<_>>()
    };
    // One that cannot be traded, or whose cost nobody knows, comes after
    // those that can, whatever it paid.
    assert_eq!(
        assets(&table(RankBy::Paid(Window::Week))),
        ["PAID", "WIDE", "LOST", "THIN", "FEE", "NEW"]
    );
    assert_eq!(
        assets(&table(RankBy::Paid(Window::Month))),
        ["LOST", "WIDE", "PAID", "FEE", "THIN", "NEW"]
    );
    assert_eq!(
        assets(&table(RankBy::Net)),
        ["NEW", "WIDE", "LOST", "PAID", "THIN", "FEE"]
    );
}

/// `base` on `exchange`'s spot market, at `price` with a taker fee of `fee`.
fn spot(exchange: &'static str, base: &'static str, price: f64, fee: Fee) -> Quote<'static> {
    let on = quote(exchange, base, "USDC", "0", Some(price));
    Quote {
        market_id: format!("{exchange}:spot:{base}").leak(),
        annualized: None,
        interval_ms: None,
        fee,
        paid: [Some(0.0); 2],
        ..on
    }
}

/// The best of `pairs` that `quotes` make, by default otherwise.
fn of_kind(quotes: &[Quote<'_>], kind: Pairs) -> Vec<Opportunity> {
    let terms = Terms {
        pairs: kind,
        ..FundingArbSettings::default().terms()
    };
    pairs(quotes, terms)
}

/// Where the legs of `row` are, the long one first.
fn legs(row: &Opportunity) -> [(&str, bool); 2] {
    [&row.long, &row.short].map(|leg| (leg.exchange.as_str(), leg.is_spot()))
}

#[test]
fn spot_is_bought_against_the_perpetual_that_pays_the_most() {
    let perp = |exchange, apr: &str, paid: Paid| Quote {
        paid,
        ..quote(exchange, "HYPE", "USDC", apr, Some(69.24))
    };
    let quotes = [
        spot("bybit", "HYPE", 69.24, taker(10.0)),
        spot("hyperliquid", "HYPE", 69.25, taker(7.0)),
        perp("bybit", "8", [Some(0.1), None]),
        perp("hyperliquid", "10.95", [Some(0.2), Some(-0.4)]),
        perp("binance", "3", [None, None]),
    ];
    let found = of_kind(&quotes, Pairs::Spot);
    let [row] = found.as_slice() else {
        panic!("one row an asset");
    };
    assert_eq!(legs(row), [("hyperliquid", true), ("hyperliquid", false)]);
    assert_eq!(row.venues, 3);
    // Spot pays nothing, so the spread is the perpetual's rate, and what the
    // pair paid is what the short alone did.
    assert!(close(row.spread, 10.95));
    assert_eq!(
        (&row.long.annualized, row.long.interval.as_str()),
        (&None, "")
    );
    assert_eq!(row.paid, [Some(0.2), Some(-0.4)]);
    // Each leg pays its own market's fee: 7 and 5 both ways.
    assert_eq!(cost_text(&row.cost), "24.0");
    let hint = cost_hint(row, "$10k");
    assert!(
        hint.starts_with("Fees 24.0: Hyperliquid spot 14.0 + Hyperliquid 10.0"),
        "{hint}"
    );

    // Two perpetuals by default, whatever spot there is; and of both, the one
    // that leaves more.
    assert_eq!(
        legs(&of_kind(&quotes, Pairs::Perp)[0]),
        [("binance", false), ("hyperliquid", false)]
    );
    let both = of_kind(&quotes, Pairs::Both);
    assert_eq!((both.len(), legs(&both[0])), (1, legs(row)));
    let mut wide = quotes;
    wide[4] = perp("binance", "-20", [None, None]);
    assert_eq!(
        legs(&of_kind(&wide, Pairs::Both)[0]),
        [("binance", false), ("hyperliquid", false)]
    );
}

#[test]
fn a_spot_leg_is_the_cheapest_with_its_fee_or_the_shorts_own() {
    let long = |own: f64, own_fee: Fee, other: f64, other_fee: Fee| {
        let quotes = [
            spot("bybit", "HYPE", other, other_fee),
            spot("hyperliquid", "HYPE", own, own_fee),
            quote("hyperliquid", "HYPE", "USDC", "11", Some(100.0)),
        ];
        let found = of_kind(&quotes, Pairs::Spot);
        found[0].long.exchange.clone()
    };
    // Within five basis points one account holds both legs; past them the
    // cheaper is worth another.
    assert_eq!(long(100.04, taker(5.0), 100.0, taker(5.0)), "hyperliquid");
    assert_eq!(long(100.06, taker(5.0), 100.0, taker(5.0)), "bybit");
    // The fee counts with the price.
    assert_eq!(long(100.04, taker(7.0), 100.0, taker(5.0)), "bybit");
    assert_eq!(long(100.06, taker(3.0), 100.0, taker(5.0)), "hyperliquid");
    // An unknown one is not free.
    assert_eq!(long(99.0, Fee::Unknown, 100.0, taker(5.0)), "bybit");
    assert_eq!(
        long(100.0, Fee::Unknown, 101.0, Fee::Unknown),
        "hyperliquid"
    );
    // Another coin of the name, a market nobody trades, or one priced in
    // something else is not bought, however cheap.
    assert_eq!(long(100.0, taker(5.0), 50.0, taker(5.0)), "hyperliquid");
    let with = |cheap: Quote<'static>| {
        let quotes = [
            cheap,
            spot("hyperliquid", "HYPE", 100.0, taker(5.0)),
            quote("hyperliquid", "HYPE", "USDC", "11", Some(100.0)),
        ];
        of_kind(&quotes, Pairs::Spot)[0].long.exchange.clone()
    };
    let cheap = spot("bybit", "HYPE", 98.0, taker(5.0));
    assert_eq!(with(cheap), "bybit");
    for out in [
        Quote {
            volume: Some(999_999.0),
            ..cheap
        },
        Quote {
            volume: None,
            ..cheap
        },
        Quote {
            in_dollars: false,
            ..cheap
        },
        Quote {
            mark: None,
            ..cheap
        },
    ] {
        assert_eq!(with(out), "hyperliquid");
    }

    // Of perpetuals that pay the same, the one beside its spot; and one that
    // pays the most but has no spot it could be of gives way to the next.
    let quotes = [
        quote("bybit", "HYPE", "USDT", "10.95", Some(100.0)),
        quote("hyperliquid", "HYPE", "USDC", "10.95", Some(100.0)),
        quote("binance", "HYPE", "USDT", "300", Some(5.0)),
        spot("hyperliquid", "HYPE", 100.0, taker(7.0)),
    ];
    assert_eq!(
        legs(&of_kind(&quotes, Pairs::Spot)[0]),
        [("hyperliquid", true), ("hyperliquid", false)]
    );
}

#[test]
fn spot_is_never_the_short_side() {
    // Every rate from below nothing to above it, each beside a spot market.
    let quotes: Vec<Quote<'static>> = [("A", "-30"), ("B", "0"), ("C", "-0.1"), ("D", "0.1")]
        .into_iter()
        .flat_map(|(asset, apr)| {
            [
                spot("bybit", asset, 1.0, taker(1.0)),
                spot("hyperliquid", asset, 1.0, taker(1.0)),
                quote("hyperliquid", asset, "USDC", apr, Some(1.0)),
                quote("bybit", asset, "USDT", apr, Some(1.0)),
            ]
        })
        .collect();
    let rows = of_kind(&quotes, Pairs::Spot);
    // Shorts that pay are not offered: the reverse needs borrowed coins.
    assert_eq!(assets(&rows), ["D"]);
    let terms = Terms {
        pairs: Pairs::Spot,
        ..FundingArbSettings::default().terms()
    };
    assert!(opportunities(&quotes, &terms).left_out.is_empty());
    for kind in [Pairs::Perp, Pairs::Spot, Pairs::Both] {
        let rows = of_kind(&quotes, kind);
        assert!(rows.iter().all(|row| !row.short.is_spot()), "{kind:?}");
        assert!(kind != Pairs::Spot || rows.iter().all(|row| row.long.is_spot()));
    }
}

/// Settlements every `hours` from `from` to `until` (Unix seconds, `until`
/// not included), each of `rate` percent.
fn settled(from: f64, until: f64, hours: f64, rate: f64) -> Vec<HistoryPoint> {
    let count = ((until - from) / (hours * 3_600.0)).ceil() as usize;
    (0..count)
        .map(|at| HistoryPoint {
            // A little late, as exchanges are.
            time: from + at as f64 * hours * 3_600.0 + 0.017,
            values: [rate, hours * 3_600_000.0, f64::NAN, f64::NAN],
        })
        .collect()
}

#[test]
fn a_day_counts_once_all_its_settlements_are_there() {
    const DAY: f64 = 86_400.0;
    let first = first_day(1_800_000_000.0);
    assert_eq!(first % DAY, 0.0);
    let end = first + DAYS as f64 * DAY;
    assert!((0.0..DAY).contains(&(1_800_000_000.0 - end)));
    let known = |days: &[Option<f64>]| -> Vec<usize> {
        (0..DAYS).filter(|at| days[*at].is_some()).collect()
    };
    let every: Vec<usize> = (0..DAYS).collect();

    // Hourly and eight-hourly, each with a settlement before the first day.
    let hourly = settled(first - DAY, end, 1.0, 0.001);
    let days = daily(&hourly, first);
    assert_eq!(known(&days), every);
    assert!(days.iter().all(|day| close(day.unwrap(), 0.024)));
    let days = daily(&settled(first, end, 8.0, 0.01), first);
    assert_eq!(known(&days), every);
    assert!(days.iter().all(|day| close(day.unwrap(), 0.03)));

    // Listed in the middle of the third day: that one is not whole.
    let days = daily(&settled(first + 2.5 * DAY, end, 1.0, 0.001), first);
    assert_eq!(known(&days), every[3..]);
    // It ends in the middle of the last but one.
    let days = daily(&settled(first, end - 1.5 * DAY, 1.0, 0.001), first);
    assert_eq!(known(&days), every[..DAYS - 2]);

    // Five hours nobody kept, over a midnight: neither day is whole.
    let mut holed = hourly.clone();
    let gone = first + 10.0 * DAY - 2.0 * 3_600.0;
    holed.retain(|point| point.time < gone || point.time > gone + 5.0 * 3_600.0);
    let days = known(&daily(&holed, first));
    assert_eq!(days, [&every[..9], &every[11..]].concat());
    // One rate that is no number.
    let mut odd = hourly.clone();
    odd[24 + 5].values[0] = f64::NAN;
    assert_eq!(known(&daily(&odd, first)), every[1..]);

    // An exchange that changed how often it settles left nothing out.
    let mut changed = settled(first, first + 4.0 * DAY, 8.0, 0.01);
    changed.extend(settled(first + 4.0 * DAY, end, 1.0, 0.001));
    assert_eq!(known(&daily(&changed, first)), every);
    assert!(known(&daily(&[], first)).is_empty());
}

#[test]
fn the_picked_pair_says_its_days_and_when_it_breaks_even() {
    let first = first_day(1_800_000_000.0);
    // The short is paid 0.1 a day, but for three days it pays 0.2.
    let long: Vec<Option<f64>> = vec![Some(0.0); DAYS];
    let mut short: Vec<Option<f64>> = vec![Some(0.1); DAYS];
    short[4] = Some(-0.2);
    short[5] = Some(-0.2);
    short[6] = Some(-0.25);
    let record = Record::of(&long, &short, first);
    let worst_day = first + 6.0 * 86_400.0;
    assert_eq!(
        record,
        Record::Days {
            known: DAYS,
            positive: 27,
            worst: (worst_day, -0.25),
        }
    );
    let rows = |week: Option<f64>, slip: Slip| {
        let mut row = table_of(&[("ETH", "50", taker(5.0), [slips(0.0), slip])]).remove(0);
        row.paid[Window::Week as usize] = week;
        row
    };
    // 24 bps at 0.7% in seven days, 10 bps a day.
    assert_eq!(
        record_text(&record, &rows(Some(0.7), slips(4.0))),
        "Paid on 27 of 30 days · worst day -0.25% on 2026-12-22 · breaks even in 2.4 days at \
         its 7-day average"
    );
    let ends = |week, slip, end: &str| {
        let text = record_text(&record, &rows(week, slip));
        assert!(text.ends_with(end), "{text}");
    };
    ends(
        Some(0.7),
        Slip::Unread,
        "breaks even in over 2.0 days at its 7-day average, before slippage",
    );
    ends(
        Some(-0.7),
        slips(4.0),
        "never breaks even at its 7-day average",
    );
    ends(
        Some(0.0),
        slips(4.0),
        "never breaks even at its 7-day average",
    );
    ends(None, slips(4.0), "what it paid over 7 days is not known");
    ends(
        Some(0.7),
        Slip::TooThin,
        "no break-even: too thin at this size",
    );

    // Days a leg does not know are none of the pair's.
    let mut half = long.clone();
    half[..20].fill(None);
    let record = Record::of(&half, &short, first);
    let text = record_text(&record, &rows(Some(0.7), slips(4.0)));
    assert!(
        text.starts_with("Paid on 10 of the 10 known of 30 days"),
        "{text}"
    );
    assert!(matches!(
        Record::of(&[None; DAYS], &short, first),
        Record::Missing(_)
    ));
}

#[test]
fn a_cost_is_the_sum_of_what_its_tooltip_says() {
    // Figures that round the wrong way: 1.04 four times is 4.16, and 0.45 a
    // side is a builder's market.
    for (fee, long, short) in [
        (0.45, 1.04, 1.04),
        (5.5, 0.16, 2.25),
        (3.333, 0.05, 0.04),
        (0.0, 0.0, 0.0),
        (11.0, 123.456, 77.77),
    ] {
        let rows = table_of(&[("ETH", "50", taker(fee), [slips(long), slips(short)])]);
        let [row] = rows.as_slice() else {
            panic!("one row");
        };
        let hint = cost_hint(row, "$10k");
        let lines: Vec<&str> = hint.lines().collect();
        let numbers = |line: &str| -> Vec<f64> {
            line.split([' ', ':'])
                .filter(|word| word.contains('.'))
                .map(|word| word.parse().expect("a figure"))
                .collect()
        };
        let (fees, slippage) = (numbers(lines[0]), numbers(lines[1]));
        assert!(close(fees[0], fees[1] + fees[2]), "{hint}");
        assert!(close(slippage[0], slippage[1] + slippage[2]), "{hint}");
        let shown: f64 = cost_text(&row.cost).parse().unwrap();
        assert!(close(shown, fees[0] + slippage[0]), "{shown}: {hint}");
        // What is shown is what the net is of, but for its last place.
        let whole = 10.0 + 2.0 * fee + long + short;
        assert!((shown - whole).abs() <= 0.2 + 1e-9, "{shown} of {whole}");
    }

    let of = |fee, slips| {
        let rows = table_of(&[("ETH", "50", fee, slips)]);
        cost_hint(&rows[0], "$10k")
    };
    assert_eq!(
        of(
            Fee::Taker {
                bps: 3.6,
                own: true
            },
            [slips(0.4), slips(1.0)]
        ),
        "Fees 17.2: Hyperliquid 10.0 + Bybit 7.2 at your rate\n\
         Slippage 1.4 at $10k a leg: Hyperliquid 0.4 + Bybit 1.0\n\
         18.6 bps to open and close both legs"
    );
    assert!(of(Fee::Unknown, [slips(0.4), slips(1.0)]).starts_with("Fees: not known on Bybit\n"));
    let thin = of(taker(5.0), [slips(0.4), Slip::TooThin]);
    assert!(thin.contains("$10k does not fit Bybit's book"), "{thin}");
    let dear = of(taker(5.0), [slips(0.4), Slip::TooDear(1_814.08)]);
    assert!(
        dear.ends_with(
            "Slippage: too thin on Bybit: $10k costs 1,814 bps to open and close\n\
             There is no net at this size"
        ),
        "{dear}"
    );
    let old = Slip::Bps {
        bps: 1.0,
        stale: true,
    };
    assert!(of(taker(5.0), [slips(0.4), old]).ends_with("its book is an older one"));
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
        "fees": { "takerBps": if exchange == "bybit" { 5.5 } else { 4.5 }, "makerBps": 2.0 },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// What a stubbed exchange supports: catalogs, and statistics of its
/// perpetuals' funding, mark price and volume.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let supported = json!({ "state": "supported" });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": {
                "funding": supported, "markPrice": supported, "volume24h": supported,
            } },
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
        "volume24h": {
            "state": "available",
            "value": { "quoteVolume": 25_000_000.0 },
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
        scope.fields
            == [
                StatsFieldName::Funding,
                StatsFieldName::MarkPrice,
                StatsFieldName::Volume24h,
            ]
            && scope.partition.product == session::PRODUCTS[0]
    }));
    let venues = Venues::of(&capabilities, &scopes);
    assert_eq!(venues.offered, ["bybit", "hyperliquid"]);
    assert_eq!(venues.unserved, ["binance"]);
    assert_eq!(venues.enabled(&[]), 2);
    assert_eq!(venues.enabled(&["bybit".to_owned()]), 1);
    assert!(venues.without_volume.is_empty());

    // One that says nothing of what its perpetuals trade is named: a least
    // volume leaves it out.
    let mut quiet = stub_exchange("hyperliquid");
    let supported = json!({ "state": "supported" });
    quiet["marketStats"]["fields"] =
        json!({ "perp": { "funding": supported, "markPrice": supported } });
    let capabilities: Capabilities =
        serde_json::from_value(json!({ "exchanges": [stub_exchange("bybit"), quiet] })).unwrap();
    let scopes = session::funding_scopes(&capabilities);
    let venues = Venues::of(&capabilities, &scopes);
    assert_eq!(venues.offered, ["bybit", "hyperliquid"]);
    assert_eq!(venues.without_volume, ["hyperliquid"]);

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

/// The board of `snaps` under `settings`, every market listed as `listing`
/// has it, over the books read so far.
fn board_over(
    snaps: &[FeedSnap],
    now: f64,
    settings: &FundingArbSettings,
    listing: &dyn Fn(&str, &str) -> Listing,
    books: &Books,
) -> (Board, Vec<Wanted>) {
    let costs = Costs {
        listing,
        own_share: OwnShare::default(),
        mid: &|_| None,
        paid: &unpaid,
        books,
    };
    let (terms, assets) = (settings.terms(), settings.assets());
    session::board_of(snaps, now, &terms, assets, settings.selected(), &costs)
}

/// No market is known to have paid anything.
fn unpaid(_: &str, _: &str) -> Paid {
    [None; 2]
}

/// The rates the stubbed catalogs have.
fn listed(exchange: &str, _: &str) -> Listing {
    Listing::Taker(Some(if exchange == "bybit" { 5.5 } else { 4.5 }))
}

/// [`board_over`] the stubbed catalogs, no book read yet.
fn board_of(snaps: &[FeedSnap], now: f64, settings: &FundingArbSettings) -> Board {
    board_over(snaps, now, settings, &listed, &Books::default()).0
}

/// The perpetuals of `snaps` a pair can be made of.
fn quotes_of(snaps: &[FeedSnap], now: f64) -> Vec<Quote<'_>> {
    let costs = Costs {
        listing: &listed,
        own_share: OwnShare::default(),
        mid: &|_| None,
        paid: &unpaid,
        books: &Books::default(),
    };
    session::quotes_of(snaps, now, &[], &costs)
}

#[test]
fn the_board_pairs_what_the_statistics_restate_a_year() {
    let now = 1_800_000_000_000.0;
    let fresh = snaps(now - 5_000.0, None);
    // Each perpetual with a yearly rate, each once (Bybit's scopes all
    // list the same stubbed markets); SOL on Bybit restates none.
    let legs = quotes_of(&fresh, now);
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
    assert_eq!(eth.annualized.unwrap().as_str(), "-21.9");
    assert!(close(eth.apr, -21.9));
    assert_eq!(eth.mark, Some(2_000.0));
    assert_eq!((eth.interval_ms, eth.stale), (Some(HOUR), false));
    assert_eq!(eth.market_id, "hyperliquid:perp:ETHUSDC");

    // Only ETH is on two exchanges with a yearly rate on both.
    let defaults = FundingArbSettings::default();
    let picked = |asset: &str| FundingArbSettings::default().with_selected(Some(asset));
    let board = board_of(&fresh, now, &picked("ETH"));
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
    // The fees are known, the slippage is on its way.
    assert_eq!(cost_text(&row.cost), "20.0 …");
    assert_eq!(net_text(row.net), "≤ +30.42%");
    assert_eq!(gap_text(row.gap_bps), "+50.0");
    assert_eq!(board.selected.as_ref(), Some(row));
    assert_eq!((board.legs, board.more, board.waiting), (4, 0, false));
    assert!(board.messages.is_empty());

    // The table shows the best pairs only, and says how many it leaves out;
    // the picked asset's pair is kept whether it is among them or not.
    let many = wide(now, |_| {
        json!({
            "state": "available", "receivedTimestamp": now, "value": { "quoteVolume": 9e6 },
        })
    });
    let board = board_of(&many, now, &picked("C0"));
    assert_eq!((board.rows.len(), board.more), (MAX_ROWS, 5));
    assert_eq!(board.rows[0].asset, format!("C{}", MAX_ROWS + 4));
    assert!(board.rows.iter().all(|row| row.asset != "C0"));
    assert_eq!(board.selected.map(|row| row.asset), Some("C0".to_owned()));

    // An asset the filter leaves out makes no row, and a picked asset with
    // no pair has none to show.
    let filtered = board_of(&fresh, now, &picked("BTC").with_assets_text("BTC"));
    assert!(filtered.rows.is_empty() && filtered.selected.is_none());
    assert_eq!(filtered.legs, 1);

    // Past the exchange's freshness window a rate is stale and still
    // pairs; a failed refresh says so and marks its exchange's legs stale.
    let old = snaps(now - 120_000.0, None);
    let old = quotes_of(&old, now);
    assert!(old.iter().all(|leg| leg.stale));
    let error = ApiError::invalid_response("statistics unavailable");
    let failing = snaps(now - 5_000.0, Some(error));
    let board = board_of(&failing, now, &defaults);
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
    let board = board_of(&waiting, now, &defaults);
    assert!(board.waiting && board.rows.is_empty() && board.legs == 0);
}

/// [`MAX_ROWS`] and five more assets on both stubbed exchanges, `C0` with no
/// spread and each next one a point wider. What each trades on Bybit is
/// `volume` of its place.
fn wide(now: f64, volume: impl Fn(usize) -> Value) -> Vec<FeedSnap> {
    snaps(now - 5_000.0, None)
        .into_iter()
        .map(|snap| {
            let of_bybit = snap.scope.exchange == "bybit";
            let markets: Vec<Value> = (0..MAX_ROWS + 5)
                .map(|at| {
                    let (quote, rate) = if of_bybit { ("USDT", at) } else { ("USDC", 0) };
                    let mut market = stub_stats(
                        market_row(&snap.scope.exchange, &format!("C{at}"), quote, "perp"),
                        json!(rate.to_string()),
                        HOUR,
                        "1",
                        now - 5_000.0,
                    );
                    if of_bybit {
                        market["fields"]["volume24h"] = volume(at);
                    }
                    market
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
        .collect()
}

#[test]
fn no_row_has_a_leg_under_a_million_a_day_by_default() {
    let now = 1_800_000_000_000.0;
    // Every fourth says nothing, an amount that is none, just too little or
    // enough.
    let snaps = wide(now, |at| {
        let of = |value: Value| {
            json!({
                "state": "available", "receivedTimestamp": now - 5_000.0,
                "value": { "quoteVolume": value },
            })
        };
        match at % 4 {
            0 => Value::Null,
            1 => of(Value::Null),
            2 => of(json!(999_999.99)),
            _ => of(json!(1_000_000 + at)),
        }
    });
    let board = board_of(&snaps, now, &FundingArbSettings::default());
    assert_eq!((board.rows.len(), board.left_out), (26, 79));
    let place = |row: &Opportunity| row.asset[1..].parse::<usize>().unwrap();
    assert!(board.rows.iter().all(|row| place(row) % 4 == 3));

    // The picked asset says that it is one of those, and with no least
    // volume all are there.
    let picked = FundingArbSettings::default().with_selected(Some("C2"));
    let board = board_of(&snaps, now, &picked);
    assert!(board.selected.is_none() && board.selected_left_out);
    let board = board_of(&snaps, now, &picked.with_min_volume(MinVolume::Off));
    assert_eq!((board.rows.len(), board.more, board.left_out), (100, 5, 0));
    assert!(board.selected.is_some() && !board.selected_left_out);
}

/// What the stubbed Ferris says of `markets`' books, received at `at`: a
/// basis point each way at every size, and nothing past 25,000 dollars.
fn books_of(books: &mut Books, markets: &[Wanted], at: f64) {
    let reply = stub_impact(markets.iter().map(|market| market.exchange.as_str()), at);
    let targets: Vec<_> = markets
        .iter()
        .map(|market| crate::data::ferris::RestTarget {
            exchange: market.exchange.clone(),
            symbol: market.market_id.clone(),
            params: serde_json::Map::new(),
        })
        .collect();
    books.take_in(
        markets,
        &impact::read(&reply, &targets).expect("the stub's reply"),
        at,
        at,
    );
}

fn stub_impact<'a>(exchanges: impl Iterator<Item = &'a str>, at: f64) -> Value {
    let markets: Vec<Value> = exchanges
        .map(|exchange| {
            let bps = json!([1.0, 1.0, 1.0, 1.0, null, null]);
            json!({
                "exchange": exchange, "mid": 1.0, "buyBps": bps, "sellBps": bps,
                "fetchedAt": at, "stale": false,
            })
        })
        .collect();
    json!({ "sizesUsd": [1000, 5000, 10000, 25000, 50000, 100000], "markets": markets })
}

#[test]
fn the_books_of_the_best_pairs_are_read_and_the_rest_show_their_fees() {
    let now = 1_800_000_000_000.0;
    let traded = json!({
        "state": "available", "receivedTimestamp": now, "value": { "quoteVolume": 9e6 },
    });
    let snaps = wide(now, |_| traded.clone());
    let settings = FundingArbSettings::default();
    let mut books = Books::default();
    let (board, wanted) = board_over(&snaps, now, &settings, &listed, &books);
    // Both legs of the best, and no more markets than one request takes.
    assert_eq!(wanted.len(), 2 * MEASURED);
    assert_eq!(wanted.len(), impact::MOST);
    let marks = |board: &Board| {
        let costs: Vec<String> = board.rows.iter().map(|row| cost_text(&row.cost)).collect();
        (costs[MEASURED - 1].clone(), costs[MEASURED].clone())
    };
    assert_eq!(marks(&board), ("20.0 …".to_owned(), "20.0+".to_owned()));
    assert_eq!(books.due(&wanted, now), wanted);

    // Read, they are measured, and the same markets are wanted: a figure
    // changes no request.
    books_of(&mut books, &wanted, now);
    let (board, again) = board_over(&snaps, now, &settings, &listed, &books);
    assert_eq!(again, wanted);
    assert_eq!(marks(&board), ("24.0".to_owned(), "20.0+".to_owned()));
    assert!(matches!(board.rows[0].net, Net::Of(_)));
    assert!(matches!(board.rows[MEASURED].net, Net::AtMost(_)));

    // Due again after two minutes, and let go after five.
    let minutes = |count: f64| now + count * 60_000.0;
    assert!(books.due(&wanted, minutes(1.9)).is_empty());
    assert_eq!(books.due(&wanted, minutes(2.1)), wanted);
    let slip = |now| books.slip("bybit", &wanted[0].market_id, 10_000, true, now);
    assert_eq!(slip(minutes(4.9)), slips(2.0));
    assert_eq!(slip(minutes(5.1)), Slip::Loading);

    // A size that does not fit any book: no net, whatever the spread.
    let large = settings.clone().with_size(LegSize::K50);
    let (board, _) = board_over(&snaps, now, &large, &listed, &books);
    // All of them are shown, at the end, though more pairs were found than the
    // table has rows.
    let thin = board
        .rows
        .iter()
        .filter(|row| row.cost.total() == Total::TooThin);
    assert_eq!((thin.count(), board.rows.len()), (MEASURED, MAX_ROWS));
    let last = board.rows.last().unwrap();
    assert_eq!(cost_text(&board.rows[0].cost), "20.0+");
    assert_eq!(
        (cost_text(&last.cost).as_str(), last.net),
        ("too thin", Net::Unknown)
    );
}

#[test]
fn a_book_is_as_old_as_ferris_read_it_however_new_the_reply() {
    let now = 1_800_000_000_000.0;
    let minutes = |count: f64| now + count * 60_000.0;
    let market = Wanted {
        exchange: "bybit".to_owned(),
        market_id: "ETH".to_owned(),
    };
    let target = crate::data::ferris::RestTarget {
        exchange: market.exchange.clone(),
        symbol: "ETH/USDT".to_owned(),
        params: serde_json::Map::new(),
    };
    // Bybit is down: every two minutes Ferris answers with the same book.
    let mut reply = stub_impact(["bybit"].into_iter(), now);
    reply["markets"][0]["stale"] = json!(true);
    let mut books = Books::default();
    let mut answered = |reply: &Value, at: f64| {
        let impacts = impact::read(reply, std::slice::from_ref(&target)).unwrap();
        books.take_in(std::slice::from_ref(&market), &impacts, at, at);
        assert!(books.due(std::slice::from_ref(&market), at).is_empty());
        books.slip("bybit", "ETH", 10_000, true, at)
    };
    let old = Slip::Bps {
        bps: 2.0,
        stale: true,
    };
    assert_eq!(answered(&reply, minutes(2.0)), old);
    assert_eq!(answered(&reply, minutes(4.0)), old);
    for late in [6.0, 8.0, 180.0] {
        let slip = answered(&reply, minutes(late));
        assert!(
            matches!(&slip, Slip::NoBook(why) if why.contains("too old")),
            "{slip:?}"
        );
    }
    // Nor does one go by that does not say when it was read.
    reply["markets"][0]["fetchedAt"] = Value::Null;
    assert!(matches!(answered(&reply, minutes(2.0)), Slip::NoBook(_)));
    // Without a book the reason stays the server's.
    reply["markets"][0]["buyBps"] = Value::Null;
    reply["markets"][0]["error"] = json!("Order book unavailable");
    assert_eq!(
        answered(&reply, minutes(2.0)),
        Slip::NoBook("Order book unavailable".into())
    );
    assert_eq!(
        answered(
            &stub_impact(["bybit"].into_iter(), minutes(9.0)),
            minutes(9.0)
        ),
        slips(2.0)
    );
}

#[test]
fn a_leg_that_loses_over_two_hundred_bps_to_its_book_is_too_thin() {
    let now = 1_800_000_000_000.0;
    let market = [Wanted {
        exchange: "kucoin".to_owned(),
        market_id: "HANA".to_owned(),
    }];
    let target = [crate::data::ferris::RestTarget {
        exchange: "kucoin".to_owned(),
        symbol: "HANA/USDT".to_owned(),
        params: serde_json::Map::new(),
    }];
    let slip = |buy: f64, sell: f64| {
        let mut reply = stub_impact(["kucoin"].into_iter(), now);
        reply["markets"][0]["buyBps"][2] = json!(buy);
        reply["markets"][0]["sellBps"][2] = json!(sell);
        let mut books = Books::default();
        books.take_in(&market, &impact::read(&reply, &target).unwrap(), now, now);
        books.slip("kucoin", "HANA", 10_000, true, now)
    };
    assert_eq!(slip(150.0, 50.0), slips(200.0));
    assert_eq!(slip(150.0, 51.0), Slip::TooDear(201.0));
}

#[test]
fn an_asset_whose_best_pair_is_too_thin_takes_its_next_ones() {
    let now = 1_800_000_000_000.0;
    // `ETH` pays the most on Bybit in USDT, then in USDC, USD and FDUSD.
    let rates = |exchange: &str| match exchange {
        "bybit" => vec![
            ("USDT", "50"),
            ("USDC", "40"),
            ("USD", "30"),
            ("FDUSD", "20"),
        ],
        _ => vec![("USDC", "0")],
    };
    let snaps: Vec<FeedSnap> = snaps(now - 5_000.0, None)
        .into_iter()
        .map(|snap| {
            let markets: Vec<Value> = rates(&snap.scope.exchange)
                .into_iter()
                .map(|(quote, rate)| {
                    let row = market_row(&snap.scope.exchange, "ETH", quote, "perp");
                    stub_stats(row, json!(rate), HOUR, "2000", now - 5_000.0)
                })
                .collect();
            let snapshot = serde_json::from_value(json!({
                "timestamp": now,
                "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
                "markets": markets,
            }));
            FeedSnap::new(snap.scope.clone(), Some(Rc::new(snapshot.unwrap())), None)
        })
        .collect();
    let settings = FundingArbSettings::default().with_selected(Some("ETH"));
    let board = |books: &Books| board_over(&snaps, now, &settings, &listed, books);
    let bybit = |quote: &str| format!("bybit:perp:ETH{quote}");
    // The first `thin` of Bybit's markets have a book nobody would trade in.
    let books = |thin: &[&str]| {
        let mut books = Books::default();
        for quote in ["USDT", "USDC", "USD", "FDUSD"] {
            let market = [Wanted {
                exchange: "bybit".to_owned(),
                market_id: bybit(quote),
            }];
            let target = [crate::data::ferris::RestTarget {
                exchange: "bybit".to_owned(),
                symbol: quote.to_owned(),
                params: serde_json::Map::new(),
            }];
            let mut reply = stub_impact(["bybit"].into_iter(), now);
            if thin.contains(&quote) {
                reply["markets"][0]["buyBps"][2] = json!(900.0);
            }
            books.take_in(&market, &impact::read(&reply, &target).unwrap(), now, now);
        }
        books
    };
    let asked = |wanted: &[Wanted]| -> Vec<String> {
        let ids = wanted.iter().map(|wanted| wanted.market_id.clone());
        ids.filter(|id| id.starts_with("bybit")).collect()
    };

    let (found, wanted) = board(&books(&[]));
    assert_eq!(found.rows[0].short.market_id, bybit("USDT"));
    assert!(found.rows[0].passed.is_empty());
    assert_eq!(asked(&wanted), [bybit("USDT")]);

    // The next one is measured in its place, and the thin book stays wanted.
    let (found, wanted) = board(&books(&["USDT"]));
    let row = &found.rows[0];
    assert_eq!(
        (row.short.market_id.clone(), row.spread),
        (bybit("USDC"), 40.0)
    );
    assert_eq!(found.selected.as_ref(), Some(row));
    assert_eq!(asked(&wanted), [bybit("USDC"), bybit("USDT")]);
    let hint = cost_hint(row, "$10k");
    assert!(
        hint.ends_with("Bybit ETH/USDT is too thin at $10k, so this is the next best pair"),
        "{hint}"
    );

    // Two more are tried and no third, and then the last is what is shown.
    let (found, wanted) = board(&books(&["USDT", "USDC"]));
    assert_eq!(found.rows[0].short.market_id, bybit("USD"));
    assert_eq!(asked(&wanted).len(), 3);
    let (found, wanted) = board(&books(&["USDT", "USDC", "USD"]));
    let row = &found.rows[0];
    assert_eq!(row.short.market_id, bybit("USD"));
    assert_eq!((row.cost.total(), row.net), (Total::TooThin, Net::Unknown));
    assert_eq!((asked(&wanted).len(), found.rows.len()), (3, 1));
    let hint = cost_hint(row, "$10k");
    assert!(
        hint.ends_with(
            "Nor do the better pairs work: Bybit ETH/USDT and Bybit ETH/USDC are too thin at $10k"
        ),
        "{hint}"
    );

    // An exchange the pair is not on goes by its name.
    let mut row = row.clone();
    row.cost.short = slips(1.0);
    row.passed.truncate(1);
    row.passed[0].exchange = "kucoin".to_owned();
    let hint = cost_hint(&row, "$10k");
    assert!(
        hint.ends_with("KuCoin is too thin at $10k, so this is the next best pair"),
        "{hint}"
    );
}

#[test]
fn pairs_taken_in_place_of_thin_ones_have_no_more_books_read() {
    let now = 1_800_000_000_000.0;
    // Thirty assets, each three times on both exchanges.
    let snaps: Vec<FeedSnap> = snaps(now - 5_000.0, None)
        .into_iter()
        .map(|snap| {
            let exchange = &snap.scope.exchange;
            let rate = |at: usize| if exchange == "bybit" { at + 10 } else { 0 };
            let markets: Vec<Value> = (0..90)
                .map(|at| {
                    let quote = ["USDT", "USDC", "USD"][at % 3];
                    let row = market_row(exchange, &format!("C{}", at / 3), quote, "perp");
                    let rate = json!(rate(at).to_string());
                    stub_stats(row, rate, HOUR, "1", now - 5_000.0)
                })
                .collect();
            let snapshot = serde_json::from_value(json!({
                "timestamp": now,
                "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
                "markets": markets,
            }));
            FeedSnap::new(snap.scope.clone(), Some(Rc::new(snapshot.unwrap())), None)
        })
        .collect();
    // Nothing fits in any book.
    let settings = FundingArbSettings::default().with_size(LegSize::K50);
    let mut books = Books::default();
    for _ in 0..4 {
        let (_, wanted) = board_over(&snaps, now, &settings, &listed, &books);
        assert!(wanted.len() <= 2 * MEASURED, "{}", wanted.len());
        let mut once = wanted.clone();
        once.dedup();
        assert_eq!(once, wanted);
        books_of(&mut books, &wanted, now);
    }
    let (board, wanted) = board_over(&snaps, now, &settings, &listed, &books);
    assert_eq!((board.rows.len(), wanted.len()), (30, 2 * MEASURED));
    assert!(board.rows.iter().any(|row| !row.passed.is_empty()));
}

/// `exchange`'s reply about one market whose book it did not wait for.
fn late_reply(exchange: &str) -> Value {
    json!({
        "sizesUsd": [1000, 5000, 10000, 25000, 50000, 100000],
        "markets": [{
            "exchange": exchange, "mid": null, "buyBps": null, "sellBps": null,
            "fetchedAt": null, "stale": false, "error": "Order book did not arrive in time",
        }],
    })
}

#[test]
fn a_book_that_came_late_is_asked_for_again_soon_and_is_no_missing_one() {
    let now = 1_800_000_000_000.0;
    let after = |seconds: f64| now + seconds * 1_000.0;
    let market = [Wanted {
        exchange: "lighterxyz".to_owned(),
        market_id: "ETH".to_owned(),
    }];
    let target = [crate::data::ferris::RestTarget {
        exchange: "lighterxyz".to_owned(),
        symbol: "ETH/USDC".to_owned(),
        params: serde_json::Map::new(),
    }];
    let late = impact::read(&late_reply("lighterxyz"), &target).unwrap();
    let mut books = Books::default();
    let slip = |books: &Books, now| books.slip("lighterxyz", "ETH", 10_000, true, now);
    books.take_in(&market, &late, now, now);
    assert_eq!(slip(&books, now), Slip::Loading);
    assert_eq!(
        books.slip("lighterxyz", "ETH", 10_000, false, now),
        Slip::Unread
    );
    assert!(books.due(&market, after(9.0)).is_empty());
    assert_eq!(books.due(&market, after(10.0)), market);

    // It comes, and is good for as long as any.
    let mut came = books.clone();
    let reply = stub_impact(["lighterxyz"].into_iter(), after(10.0));
    let read = impact::read(&reply, &target).unwrap();
    came.take_in(&market, &read, after(10.0), after(10.0));
    assert_eq!(slip(&came, after(11.0)), slips(2.0));
    assert!(came.due(&market, after(129.0)).is_empty());
    // One late later on leaves it be, and is asked for again soon.
    came.take_in(&market, &late, after(131.0), after(131.0));
    assert_eq!(slip(&came, after(131.0)), slips(2.0));
    assert_eq!(came.due(&market, after(141.0)), market);

    // One that never comes is said to be missing after a while, and is no
    // longer asked for so often.
    for at in [10.0, 60.0, 119.0] {
        books.take_in(&market, &late, after(at), after(at));
        assert_eq!(slip(&books, after(at)), Slip::Loading);
    }
    books.take_in(&market, &late, after(130.0), after(130.0));
    assert!(matches!(slip(&books, after(130.0)), Slip::NoBook(why) if why.contains("in time")));
    assert!(books.due(&market, after(200.0)).is_empty());
    assert_eq!(books.due(&market, after(250.0)), market);
}

#[test]
fn an_exchange_that_fails_keeps_no_other_from_being_asked() {
    let now = 1_800_000_000_000.0;
    let wanted = ["bybit", "lighterxyz"].map(|exchange| Wanted {
        exchange: exchange.to_owned(),
        market_id: "ETH".to_owned(),
    });
    let mut books = Books::default();
    books.fail("lighterxyz", &ApiError::network("offline"), now);
    assert_eq!(books.due(&wanted, now), wanted[..1]);
    assert_eq!(books.slip("bybit", "ETH", 10_000, true, now), Slip::Loading);
    assert_eq!(
        books.slip("lighterxyz", "ETH", 10_000, true, now),
        Slip::Unread
    );
    // A server without the route has it for nobody.
    books.fail("bybit", &ApiError::api(Some(404), "HTTP_ERROR", ""), now);
    assert!(books.due(&wanted, now + 60_000.0).is_empty());
}

#[test]
fn a_volume_said_in_coins_counts_at_the_markets_price() {
    let now = 1_800_000_000_000.0;
    let snap = snaps(now, None).remove(0);
    let of = |exchange: &str, settle: &str, volume: Value| {
        let mut market = stub_stats(
            market_row(exchange, "BTC", "USD", "perp"),
            json!("8"),
            HOUR,
            "50000",
            now,
        );
        market["settle"] = json!(settle);
        market["fields"]["volume24h"]["value"] = volume;
        let market = serde_json::from_value(market).unwrap();
        snap.dollar_volume(&market, now)
    };
    let said = |base: Value, quote: Value| json!({ "baseVolume": base, "quoteVolume": quote });
    // Bitfinex and Binance's COIN-M say coins alone.
    let coins = said(json!(574.0), Value::Null);
    assert_eq!(of("bitfinex", "USD", coins.clone()), Some(28_700_000.0));
    assert_eq!(of("binance", "BTC", coins.clone()), Some(28_700_000.0));
    // What is said in dollars is taken over what is not.
    let both = said(json!(574.0), json!(1_000.0));
    assert_eq!(of("bitfinex", "USD", both), Some(1_000.0));
    // KuCoin's coin-margined markets count contracts of a dollar, and say
    // what those came to in the coin.
    let contracts = said(json!(3_000_000.0), json!(60.0));
    assert_eq!(of("kucoin", "BTC", contracts), Some(3_000_000.0));
    assert_eq!(of("kucoin", "BTC", coins), None);
    assert_eq!(of("bitfinex", "USD", said(Value::Null, Value::Null)), None);
    assert_eq!(of("bitfinex", "USD", said(json!(-1.0), Value::Null)), None);
}

#[test]
fn a_server_from_before_costs_is_said_plainly_and_nothing_reads_as_free() {
    let now = 1_800_000_000_000.0;
    let fresh = snaps(now - 5_000.0, None);
    let settings = FundingArbSettings::default();
    let unsaid = |_: &str, _: &str| Listing::Unsaid;
    let none = Books::default();
    let (board, wanted) = board_over(&fresh, now, &settings, &unsaid, &none);
    let row = &board.rows[0];
    assert_eq!(
        (cost_text(&row.cost).as_str(), row.net),
        ("—", Net::Unknown)
    );
    assert!(wanted.is_empty());
    let [line] = board.messages.as_slice() else {
        panic!("{:?}", board.messages);
    };
    assert!(
        line.contains("does not say the exchanges' fees yet"),
        "{line}"
    );

    // With a total of one's own the fees are known; a server without the
    // route leaves them alone, and is not asked again for a while.
    let own = settings.clone().with_own_fee_bps(20);
    let mut books = Books::default();
    books.fail(
        "bybit",
        &ApiError::api(Some(404), "HTTP_ERROR", "HTTP 404"),
        now,
    );
    let (board, wanted) = board_over(&fresh, now, &own, &unsaid, &books);
    assert_eq!(cost_text(&board.rows[0].cost), "20.0+");
    assert_eq!(net_text(board.rows[0].net), "≤ +30.42%");
    assert_eq!(wanted.len(), 2);
    let [line] = board.messages.as_slice() else {
        panic!("{:?}", board.messages);
    };
    assert!(line.contains("cannot measure slippage yet"), "{line}");
    assert!(books.due(&wanted, now + 60_000.0).is_empty());
    assert_eq!(books.due(&wanted, now + 601_000.0), wanted);
    // Any other failure is asked again soon, and says what it was.
    books.fail("bybit", &ApiError::network("offline"), now);
    let (board, _) = board_over(&fresh, now, &own, &unsaid, &books);
    assert!(board.messages[0].contains("offline"));
    assert_eq!(books.due(&wanted, now + 31_000.0), wanted);

    // One exchange that does not say is no server that cannot; a catalog on
    // its way is not one that says nothing.
    let some = |exchange: &str, id: &str| match exchange {
        "bybit" => Listing::Unsaid,
        _ => listed(exchange, id),
    };
    let (board, _) = board_over(&fresh, now, &settings, &some, &none);
    assert!(board.messages.is_empty());
    assert_eq!(board.rows[0].net, Net::Unknown);
    let loading = |_: &str, _: &str| Listing::Loading;
    let (board, _) = board_over(&fresh, now, &settings, &loading, &none);
    assert!(board.messages.is_empty());
    assert_eq!(cost_text(&board.rows[0].cost), "…");
    // One not listed cannot have its book asked for, whoever says the fees.
    let missing = |_: &str, _: &str| Listing::Missing;
    let (board, wanted) = board_over(&fresh, now, &own, &missing, &none);
    assert!(wanted.is_empty());
    assert_eq!(board.rows[0].net, Net::Unknown);
}

#[test]
fn a_wallets_own_rate_scales_hyperliquids_fees_alone() {
    // 3.6 of 4.5 basis points, as the account's fees say it.
    let shares = |taker, spot_taker| {
        OwnShare::of(&crate::data::portfolio::Fees {
            taker: Some(taker),
            spot_taker,
            ..Default::default()
        })
    };
    // Spot starts at 7 and has a tier of its own.
    let own = shares(0.000_36, Some(0.000_56));
    assert!(close(own.perp.unwrap(), 0.8) && close(own.spot.unwrap(), 0.8));
    assert_eq!(shares(0.000_36, None).spot, None);
    for no_rate in [0.0, -0.000_1, f64::NAN] {
        assert_eq!(shares(no_rate, Some(no_rate)), OwnShare::default());
    }
    let now = 1_800_000_000_000.0;
    let fresh = snaps(now - 5_000.0, None);
    // A builder's market at a tenth of the rate keeps its tenth.
    let costs = Costs {
        listing: &|exchange, _| Listing::Taker(Some(if exchange == "bybit" { 5.5 } else { 0.45 })),
        own_share: OwnShare {
            perp: Some(0.8),
            spot: Some(0.5),
        },
        mid: &|_| None,
        paid: &unpaid,
        books: &Books::default(),
    };
    for quote in session::quotes_of(&fresh, now, &[], &costs) {
        let Fee::Taker { bps, own } = quote.fee else {
            panic!("{:?}", quote.fee);
        };
        let of_hyperliquid = quote.exchange == "hyperliquid";
        assert_eq!(own, of_hyperliquid);
        assert!(close(bps, if of_hyperliquid { 0.36 } else { 5.5 }));
    }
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
    } else if request.url.ends_with("/v1/fetchImpact") {
        let asked = body["markets"].as_array().cloned().unwrap_or_default();
        let exchanges = asked
            .iter()
            .filter_map(|market| market["exchange"].as_str());
        stub_impact(exchanges, unix_ms())
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// The table's titles, in order.
const TITLES: [&str; 11] = [
    "Asset",
    "Long on",
    "Long APR",
    "Short on",
    "Short APR",
    "Spread APR",
    "Cost (bps)",
    "Net APR",
    "Paid 7D",
    "Paid 30D",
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
    config.viewport = Size::new(px(2200.0), px(900.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // ETH is on both exchanges: long Hyperliquid's hourly -21.9% a year,
    // short Bybit's eight-hourly 10.95%, net of both exchanges' fees and of
    // two basis points of slippage a leg.
    app.wait_for("id:funding-arb-row-ETH").unwrap();
    app.wait_for("24.0").unwrap();
    for shown in [
        "ETH",
        "Hyperliquid",
        "Bybit",
        "-21.9%",
        "10.95%",
        "1h",
        "8h",
        "32.85%",
        "+29.93%",
        "+50.0",
        "Net of the exchanges' taker fees and slippage at $10k a leg, over 30 days",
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
    // Only the exchanges that serve funding are polled, for the three fields.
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
    // Each exchange is asked for its leg's book once, as a book is asked for.
    let mut measured: Vec<String> = network
        .requests()
        .iter()
        .filter(|request| request.url.ends_with("/v1/fetchImpact"))
        .map(|request| trade_bench::body_of(request).to_string())
        .collect();
    measured.sort();
    let of = |exchange: &str, symbol: &str, params: Value| {
        let market = json!({ "exchange": exchange, "symbol": symbol, "params": params });
        json!({ "markets": [market] }).to_string()
    };
    assert_eq!(
        measured,
        [
            of("bybit", "ETH/USDT:USDT", json!({ "category": "linear" })),
            of("hyperliquid", "ETH/USDC:USDC", json!({})),
        ]
    );
    assert!(polled.iter().all(|body| {
        body["fields"] == json!(["funding", "markPrice", "volume24h"])
            && body["exchange"] != "binance"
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

    // A size the books do not hold is no net. A total of one's own takes the
    // fees' place, and the slippage stays.
    app.press("Widget settings").unwrap();
    app.wait_for("id:funding-arb-settings").unwrap();
    assert!(app.shows("No funding statistics: Binance."));
    app.press("label:Size").unwrap();
    app.wait_for("$50k").unwrap();
    app.press("$50k").unwrap();
    app.wait_for("too thin").unwrap();
    app.press("label:Size").unwrap();
    app.wait_for("$25k").unwrap();
    app.press("$25k").unwrap();
    app.wait_for("+29.93%").unwrap();
    app.press("label:Fees").unwrap();
    app.wait_for("My total").unwrap();
    app.press("My total").unwrap();
    app.clear("id:funding-arb-fee").unwrap();
    app.type_text("id:funding-arb-fee", "40\n").unwrap();
    app.wait_for("Net of 40 bps of fees and slippage at $25k a leg, over 30 days")
        .unwrap();
    app.wait_for("44.0").unwrap();
    app.wait_for("+27.50%").unwrap();

    // Marked 50 basis points apart, they are too far for 40.
    app.clear("id:funding-arb-gap").unwrap();
    app.type_text("id:funding-arb-gap", "40\n").unwrap();
    app.wait_for_gone("id:funding-arb-row-ETH", WAIT).unwrap();
    app.wait_for(
        "Net of 40 bps of fees and slippage at $25k a leg, over 30 days · 1 pair left out",
    )
    .unwrap();
    app.clear("id:funding-arb-gap").unwrap();
    app.type_text("id:funding-arb-gap", "500\n").unwrap();
    app.wait_for("id:funding-arb-row-ETH").unwrap();

    // With one exchange left out no pair can be made, and the widget says
    // so; taking it back in brings the row back.
    app.press("id:funding-arb-venue-hyperliquid").unwrap();
    app.wait_for("A funding spread needs two exchanges: take more in from the settings.")
        .unwrap();
    app.wait_for_gone("id:funding-arb-row-ETH", WAIT).unwrap();
    app.press("id:funding-arb-venue-hyperliquid").unwrap();
    app.wait_for("id:funding-arb-row-ETH").unwrap();
    assert!(app.shows("+27.50%"));
}

/// The finder over the stand-in wallet and the stubbed Hyperliquid.
#[component]
fn Traded() -> impl IntoElement {
    trade_bench::workspace(WidgetKind::FundingArb, None)
}

#[test]
fn a_connected_wallet_pays_its_own_rate_on_hyperliquid() {
    let exchange = trade_bench::Exchange::new();
    let mut routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(|_, reply| {
                ferris_bench::answer(reply, 200, &stub_capabilities());
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ];
    let info = exchange.clone();
    routes.push((
        format!("POST {}/info", trade_bench::HYPERLIQUID),
        StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
            let asked = trade_bench::body_of(&request);
            if asked["type"] == "userFees" && asked["user"] == trade_bench::ACCOUNT {
                return ferris_bench::answer(reply, 200, &json!({ "userCrossRate": "0.00036" }));
            }
            trade_bench::stub_info(&info, &request, reply);
        })),
    ));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Traded>());
    config.viewport = Size::new(px(1920.0), px(900.0));
    config.storage = Some(MemoryStorage::new([(
        trade_bench::RENDEZVOUS.to_owned(),
        exchange.id.clone(),
    )]));
    config.network = Some(Arc::new(StubNetwork::new(routes)));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("24.0").unwrap();
    app.press("the wallet connects").unwrap();
    // Four fifths of 4.5 both ways: 1.8 less.
    app.wait_for("22.2").unwrap();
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

/// The finder's tab behind another.
#[component]
fn Tabbed() -> impl IntoElement {
    ferris_bench::tabbed(WidgetKind::FundingArb, WidgetKind::FundingRates)
}

#[test]
fn a_finder_hidden_while_books_are_read_asks_for_no_more() {
    let capabilities = stub_capabilities();
    // The books are never answered.
    let held = Mutex::new(Vec::new());
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchImpact"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, reply| {
                held.lock().unwrap().push(reply);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ];
    let (mut app, network) =
        ferris_bench::start_manual(nsh_testing::windowed_root::<Tabbed>(), routes);
    app.wait_for("id:pane-tab-1-1").unwrap();
    app.press("id:pane-tab-1-1").unwrap();
    app.wait_for("20.0 …").unwrap();
    app.run_for(Duration::from_secs(1)).unwrap();
    // One of each exchange.
    let asked = || ferris_bench::asked_times(&network, "/v1/fetchImpact");
    assert_eq!(asked(), 2);
    app.press("id:pane-tab-1-2").unwrap();
    app.run_for(Duration::from_secs(600)).unwrap();
    assert_eq!(asked(), 2);
    // Shown again, it asks at once.
    app.press("id:pane-tab-1-1").unwrap();
    app.run_for(Duration::from_secs(6)).unwrap();
    assert_eq!(asked(), 4);
}

/// The finder with ETH picked.
#[component]
fn Picked() -> impl IntoElement {
    ferris_bench::workspace_of(
        WidgetKind::FundingArb,
        Some(json!({ "selectedAsset": "ETH" })),
    )
}

#[test]
fn a_finder_shows_what_pairs_paid_and_the_picked_ones_days() {
    let mut capabilities = stub_capabilities();
    for exchange in capabilities["exchanges"].as_array_mut().unwrap() {
        exchange["history"] = json!({ "funding": { "state": "supported", "products": ["perp"] } });
    }
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("GET {FERRIS}/v1/funding-summary/*"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply| {
                let (id, week) = if request.url.ends_with("bybit") {
                    ("bybit:perp:ETHUSDT", -2.318)
                } else {
                    ("hyperliquid:perp:ETHUSDC", -3.386)
                };
                let reply_of = json!({
                    "stale": false, "by": "venue", "complete": true,
                    "columns": ["marketId", "paid7dPercent", "paid30dPercent"],
                    "rows": [[id, week, null]],
                });
                ferris_bench::answer(reply, 200, &reply_of);
            })),
        ),
        (
            format!("GET {FERRIS}/v1/market-history?*"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply| {
                let hourly = request.url.contains("exchange=hyperliquid");
                let until = request
                    .url
                    .split("until=")
                    .nth(1)
                    .and_then(|rest| rest.split('&').next()?.parse::<f64>().ok())
                    .unwrap_or_else(unix_ms);
                // The long is paid 0.024 a day, the short pays 0.015, in
                // pages of ten days.
                let (step, rate) = if hourly {
                    (HOUR, -0.001)
                } else {
                    (8.0 * HOUR, -0.005)
                };
                let from = ((until - 240.0 * HOUR) / step).ceil() * step;
                let mut points = Vec::new();
                let mut time = from;
                while time < until {
                    points.push(json!([time, rate, step, null]));
                    time += step;
                }
                let page = json!({
                    "stale": false, "partial": false, "availableFrom": null, "older": from,
                    "columns": ["time", "ratePercent", "intervalMs", "annualizedPercent"],
                    "points": points,
                });
                ferris_bench::answer(reply, 200, &page);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ];
    let (mut app, network) = ferris_bench::start(nsh_testing::windowed_root::<Picked>(), routes);
    app.wait_for("+1.07%").unwrap();
    // 24 bps at 1.068% in seven days.
    let day = |at: f64| {
        let day = first_day(unix_ms() / 1_000.0) + at * 86_400.0;
        crate::format::iso_time(Some(day * 1_000.0))[..10].to_owned()
    };
    let said = format!(
        "Paid on 30 of 30 days · worst day +0.01% on {} · breaks even in 1.6 days at its 7-day \
         average",
        day(0.0)
    );
    app.wait_for(&said).unwrap();
    // A summary per exchange that serves funding.
    let summaries = ferris_bench::asked(&network)
        .into_iter()
        .filter(|asked| asked.contains("/v1/funding-summary/"));
    assert_eq!(summaries.count(), 2);

    // A column is hidden in the settings, and moved by its title.
    app.press("Widget settings").unwrap();
    app.wait_for("id:funding-arb-settings").unwrap();
    app.press("label:Show Paid 30D").unwrap();
    app.wait_for_gone("id:funding-arb-title-Paid 30D", WAIT)
        .unwrap();
    app.press("Widget settings").unwrap();
    app.drag(
        "id:funding-arb-title-Paid 7D",
        point(px(-3000.0), px(0.0)),
        nsh_testing::DragOptions::default(),
    )
    .unwrap();
    app.wait(WAIT / 50).unwrap();
    let left = |app: &Headless, title: &str| span(app, &format!("funding-arb-title-{title}")).0;
    assert!(left(&app, "Paid 7D") < left(&app, "Asset"));
}

/// The finder of spot against perpetuals, HYPE picked.
#[component]
fn Held() -> impl IntoElement {
    ferris_bench::workspace_of(
        WidgetKind::FundingArb,
        Some(json!({ "pairs": "spot", "selectedAsset": "HYPE" })),
    )
}

#[test]
fn spot_on_hyperliquid_is_priced_by_its_own_mids() {
    let supported = json!({ "state": "supported" });
    let exchange = |id: &str, last: &str| {
        let mut exchange = stub_exchange(id);
        exchange["marketStats"]["fields"]["spot"] =
            json!({ "lastPrice": { "state": last }, "volume24h": supported });
        exchange
    };
    let capabilities = json!({ "exchanges": [
        exchange("hyperliquid", "unsupported"),
        exchange("bybit", "supported"),
    ] });
    let read: Capabilities = serde_json::from_value(capabilities.clone()).unwrap();
    let scopes = session::spot_scopes(&read);
    let of: Vec<&str> = scopes.iter().map(|scope| scope.exchange.as_str()).collect();
    assert_eq!(of, ["hyperliquid", "bybit"]);

    let spot_row = |exchange: &str, quote: &str, native: &str| {
        let mut row = market_row(exchange, "HYPE", quote, "spot");
        row["marketId"] = json!(format!("{exchange}:spot:{native}"));
        row["exchangeMarketId"] = json!(native);
        row["info"]["exchangeSymbol"] = json!(native);
        row["fees"] = json!({ "takerBps": 7.0, "makerBps": 4.0 });
        row
    };
    let answer = move |request: HttpRequest, reply: StubReply| {
        let body = trade_bench::body_of(&request);
        let exchange = body["exchange"].as_str().unwrap_or_default().to_owned();
        let (quote, native) = match exchange.as_str() {
            "bybit" => ("USDT", "HYPEUSDT"),
            _ => ("USDC", "@107"),
        };
        let now = unix_ms();
        if request.url.ends_with("/v1/fetchMarkets") {
            let rows = json!([
                market_row(&exchange, "HYPE", quote, "perp"),
                spot_row(&exchange, quote, native),
            ]);
            return ferris_bench::answer(reply, 200, &rows);
        }
        if !request.url.ends_with("/v1/fetchMarketStats") {
            return stub_ferris(request, reply);
        }
        let spot = body["fields"] == json!(["lastPrice", "volume24h"])
            || body["fields"] == json!(["volume24h"]);
        let market = if spot {
            let mut row = spot_row(&exchange, quote, native);
            let price = if exchange == "bybit" {
                json!({
                    "state": "available", "receivedTimestamp": now,
                    "value": { "amount": "70", "baseAsset": "HYPE", "quoteAsset": quote },
                })
            } else {
                json!({ "state": "unsupported", "value": null })
            };
            row["fields"] = json!({
                "lastPrice": price,
                "volume24h": {
                    "state": "available", "receivedTimestamp": now,
                    "value": { "quoteVolume": 14_000_000.0 },
                },
            });
            row
        } else {
            let row = market_row(&exchange, "HYPE", quote, "perp");
            stub_stats(row, json!("10.95"), HOUR, "69.25", now)
        };
        let answer = json!({
            "timestamp": now, "markets": [market],
            "coverage": { "returnedMarkets": 1, "enumerationComplete": true },
        });
        ferris_bench::answer(reply, 200, &answer);
    };
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            "POST https://api.hyperliquid.xyz/info".to_owned(),
            StubRoute::Handler(Arc::new(|_: HttpRequest, reply| {
                ferris_bench::answer(reply, 200, &json!({ "HYPE": "69.24", "@107": "69.241" }));
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(answer)),
        ),
    ];
    let (mut app, _) = ferris_bench::start(nsh_testing::windowed_root::<Held>(), routes);
    // Bybit's costs a percent more: Hyperliquid's own, against its perpetual.
    app.wait_for("id:funding-arb-row-HYPE").unwrap();
    app.wait_for("label:Pick HYPE: long on Hyperliquid spot, short on Hyperliquid")
        .unwrap();
    app.wait_for("SPOT").unwrap();
    // 14 and 9 of fees, two of slippage a leg.
    app.wait_for("27.0").unwrap();
    for shown in ["10.95%", "no funding · price 69.241", "1h · mark 69.250"] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(matches(&app, "label:Long Hyperliquid HYPE/USDC"));
    // The strip names the two markets as the directory lists them.
    assert!(app.shows("PERP USDC-M"));
}

/// The finder alone.
#[component]
fn Alone() -> impl IntoElement {
    ferris_bench::workspace_of(WidgetKind::FundingArb, None)
}

#[test]
fn a_slow_exchange_holds_up_no_other_and_its_late_book_comes() {
    let capabilities = stub_capabilities();
    let late = AtomicBool::new(true);
    let routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchImpact"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
                let body = trade_bench::body_of(&request);
                let slow = body["markets"][0]["exchange"] == "hyperliquid";
                if slow && late.swap(false, Ordering::Relaxed) {
                    return ferris_bench::answer(reply, 200, &late_reply("hyperliquid"));
                }
                stub_ferris(request, reply);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ];
    let (mut app, network) =
        ferris_bench::start_manual(nsh_testing::windowed_root::<Alone>(), routes);
    app.wait_for("20.0 …").unwrap();
    app.run_for(Duration::from_secs(4)).unwrap();
    let asked = || ferris_bench::asked_times(&network, "/v1/fetchImpact");
    assert_eq!(asked(), 2);
    assert!(app.shows("20.0 …"));
    app.run_for(Duration::from_secs(16)).unwrap();
    assert!(app.shows("24.0"));
    // The late one again, and not the one that came.
    assert_eq!(asked(), 3);
}
