use std::{
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    details::{Detail, NOT_AVAILABLE, UNAVAILABLE, UNWRITTEN, bound, facts, liquidation},
    figures::{
        Day, Discovery, Figure, Held, Live, Quote, Source, Standing, Stats, Tone, day_of, live_of,
        price_text, stats_of,
    },
    settings::MarketDataSettings,
    view::{Shape, price_size},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Candle, Capabilities, FerrisConfig, MarketSelection, MarketType, StatsFieldName,
            StatsSnapshot,
            contract::{Contract, tests::example},
            stats_scopes,
            universe::{DayStat, DayStats, FeedSnap},
        },
        net::ApiError,
        portfolio::Direction,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{WidgetKind, WidgetSettings, common::figures::NONE, picker::Picker},
};

/// A catalog's row for a market, and the id its statistics share.
fn catalog_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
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
        "category": if perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A market as the market picker hands it over.
fn market(exchange: &str, base: &str, quote: &str, kind: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, quote, kind), exchange)
        .expect("a catalog row with a symbol")
}

fn saved(settings: &MarketDataSettings) -> Value {
    serde_json::to_value(settings).unwrap()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: Bybit's BTC/USDT perpetual, linked to blue.
    let defaults = MarketDataSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.market(), MarketSelection::bybit_btc_usdt());
    assert!(!defaults.has_market());
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    // And so do the defaults picked again.
    let again = defaults
        .clone()
        .with_market(Some(MarketSelection::bybit_btc_usdt()))
        .with_link(Some(LinkColor::DEFAULT));
    assert_eq!(again, defaults);

    // What differs is saved under the Chart's names, and reads back.
    let ether = market("binance", "ETH", "USDT", "perp");
    let settings = defaults
        .clone()
        .with_market(Some(ether.clone()))
        .with_link(Some(LinkColor::Red));
    assert_eq!(
        saved(&settings),
        json!({ "market": ether, "linkColor": "red" })
    );
    let read = MarketDataSettings::from(saved(&settings));
    assert_eq!(read, settings);
    assert_eq!(read.market(), ether);
    assert!(read.has_market());
    // No color is the empty name.
    let unlinked = settings.clone().with_link(None);
    assert_eq!(saved(&unlinked)["linkColor"], "");
    assert_eq!(MarketDataSettings::from(saved(&unlinked)).link(), None);
    assert_eq!(
        MarketDataSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // Damaged members read as their defaults, each on its own.
    for damaged in [
        json!(null),
        json!("market"),
        json!([1, 2]),
        json!({ "market": "BTC", "linkColor": 7 }),
        json!({ "market": { "exchange": "bybit" }, "linkColor": "mauve" }),
        json!({ "market": { "symbol": "BTC/USDT", "type": "perp" } }),
    ] {
        assert_eq!(
            MarketDataSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
    let half = MarketDataSettings::from(json!({ "market": 3, "linkColor": "green" }));
    assert_eq!(half.market(), MarketSelection::bybit_btc_usdt());
    assert_eq!(half.link(), Some(LinkColor::Green));
    let other = MarketDataSettings::from(json!({ "market": ether, "linkColor": [] }));
    assert_eq!(other.market(), ether);
    assert_eq!(other.link(), Some(LinkColor::DEFAULT));
}

#[test]
fn linking_takes_a_market_and_keeps_the_link() {
    let ether = market("binance", "ETH", "USDT", "perp");
    // A market sent to its color is the market shown; the color stays.
    let red = MarketDataSettings::default().with_link(Some(LinkColor::Red));
    let sent = red.clone().with_linked_market(ether.clone());
    assert_eq!(sent.market(), ether);
    assert_eq!(sent.link(), Some(LinkColor::Red));
    // The default market sent goes back to saving none.
    assert_eq!(
        sent.with_linked_market(MarketSelection::bybit_btc_usdt()),
        red
    );

    // The registry knows it as linkable: to blue until told otherwise.
    let widget = WidgetSettings::new(WidgetKind::MarketData);
    assert_eq!(widget.link(), Some(Some(LinkColor::DEFAULT)));
    let unlinked = widget.with_link(None).expect("it can be linked");
    assert_eq!(unlinked.link(), Some(None));
    let shown = widget.with_market(&ether).expect("it takes a market");
    assert_eq!(shown.to_value(), json!({ "market": ether }));

    // The Everything Bar's pick reaches it in a workspace, by its color.
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::MarketData);
    assert_eq!(layout::link_counts(&workspace)[LinkColor::Blue.index()], 1);
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Red, &ether, None),
        0
    );
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &ether, None),
        1
    );
    let code = layout::export_code(&workspace).unwrap();
    let imported = layout::import_code(&code).unwrap();
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &ether, None),
        1
    );
    assert_eq!(layout::export_code(&imported).unwrap(), code);
}

const HOUR: f64 = 3_600.0;
/// A moment 20 minutes into an hour.
const NOW: f64 = 1_700_000_400.0 + 20.0 * 60.0;
/// A market whose statistics carry nothing of its last 24 hours: every
/// figure of them is its candles' to say.
const CANDLES: Option<&DayStats> = Some(&DayStats::MISSING);

/// The start of the hour `hours` before the one `NOW` is in.
fn hour(hours: f64) -> f64 {
    (NOW / HOUR).floor() * HOUR - hours * HOUR
}

fn bar(time: f64, open: f64, high: f64, low: f64, close: f64) -> Candle {
    Candle {
        time,
        open,
        high,
        low,
        close,
        volume: Some(1.0),
    }
}

/// Hourly bars from `from` hours ago to this hour: flat at 100, but for the
/// bar 30 hours ago (which reached 500 and 10), the one 24 hours ago (which
/// opened at 90 and reached 130), the one 5 hours ago (which fell to 80)
/// and the newest (which closes at 120).
fn bars(from: u32) -> Vec<Candle> {
    (0..=from)
        .rev()
        .map(|ago| match ago {
            30 => bar(hour(30.0), 100.0, 500.0, 10.0, 100.0),
            24 => bar(hour(24.0), 90.0, 130.0, 90.0, 100.0),
            5 => bar(hour(5.0), 100.0, 100.0, 80.0, 100.0),
            0 => bar(hour(0.0), 100.0, 125.0, 100.0, 120.0),
            ago => bar(hour(f64::from(ago)), 100.0, 100.0, 100.0, 100.0),
        })
        .collect()
}

#[test]
fn the_last_24_hours_are_read_from_hourly_candles() {
    // The window starts with the bar that holds the moment 24 hours ago:
    // what is before it is left out.
    let day = day_of(&bars(40), NOW).unwrap();
    assert_eq!(
        day,
        Day {
            open: 90.0,
            high: 130.0,
            low: 80.0,
            whole: true
        }
    );
    // Bars that stop short of 24 hours are all there is, and say so.
    let young = day_of(&bars(10), NOW).unwrap();
    assert_eq!((young.open, young.high, young.low), (100.0, 125.0, 80.0));
    assert!(!young.whole);
    // An hour nothing traded in has no bar: the price stood at the close
    // before it.
    let mut quiet = bars(40);
    quiet.retain(|bar| bar.time != hour(24.0));
    quiet.iter_mut().for_each(|bar| {
        if bar.time == hour(25.0) {
            bar.close = 95.0;
        }
    });
    let day = day_of(&quiet, NOW).unwrap();
    assert_eq!((day.open, day.high, day.low), (95.0, 125.0, 80.0));
    assert!(day.whole);
    // Nothing traded for a day: flat at the last close.
    let stale: Vec<Candle> = bars(40)
        .into_iter()
        .filter(|bar| bar.time <= hour(26.0))
        .collect();
    let day = day_of(&stale, NOW).unwrap();
    assert_eq!((day.open, day.high, day.low), (100.0, 100.0, 100.0));
    assert!(day.whole);
    // No bar, or one that is no price, is no day.
    assert_eq!(day_of(&[], NOW), None);
    assert_eq!(day_of(&[bar(hour(0.0), 0.0, 0.0, 0.0, 0.0)], NOW), None);
}

#[test]
fn the_price_block_says_the_change_and_where_the_price_sits() {
    let bybit = MarketSelection::bybit_btc_usdt();
    let held = |bars: &[Candle]| Held {
        day: day_of(bars, NOW),
        last: bars.last().map(|bar| bar.close),
        ..Held::default()
    };

    // The exchange's own stream first, then the newest candle, then the
    // statistics; what is no price is passed over.
    assert_eq!(
        live_of(Some(1.0), Some(2.0), Some(3.0)).map(|live| live.source),
        Some(Source::Stream)
    );
    assert_eq!(
        live_of(None, Some(2.0), Some(3.0)),
        Some(Live {
            price: 2.0,
            source: Source::Candles
        })
    );
    assert_eq!(
        live_of(Some(0.0), Some(f64::NAN), Some(3.0)).map(|live| live.source),
        Some(Source::Statistics)
    );
    assert_eq!(live_of(None, None, Some(-1.0)), None);

    // 120 from 90, between 80 and 130.
    let whole = held(&bars(40));
    let quote = Quote::of(
        &bybit,
        live_of(None, whole.last, None),
        &whole,
        CANDLES,
        None,
    );
    assert_eq!(quote.price, "120.000");
    assert_eq!(
        (quote.change.as_str(), quote.moved.as_str()),
        ("+33.33%", "+30.000")
    );
    assert_eq!(quote.tone, Tone::Up);
    assert_eq!(
        (quote.low.as_str(), quote.high.as_str()),
        ("80.000", "130.000")
    );
    assert_eq!(quote.position, Some(0.8));
    assert_eq!(quote.notice, None);
    assert!(
        quote.day_hint.starts_with("80% of the way"),
        "{}",
        quote.day_hint
    );

    // A price past the candles' range widens it: the marker stays on it.
    let above = Quote::of(
        &bybit,
        live_of(Some(150.0), whole.last, None),
        &whole,
        CANDLES,
        None,
    );
    assert_eq!(
        (above.high.as_str(), above.position),
        ("150.000", Some(1.0))
    );
    let below = Quote::of(
        &bybit,
        live_of(Some(60.0), whole.last, None),
        &whole,
        CANDLES,
        None,
    );
    assert_eq!((below.low.as_str(), below.position), ("60.000", Some(0.0)));
    assert_eq!(
        (below.change.as_str(), below.moved.as_str()),
        ("-33.33%", "-30.000")
    );
    assert_eq!(below.tone, Tone::Down);
    // A change that rounds to nothing has no sign and no color.
    let flat = Quote::of(
        &bybit,
        live_of(Some(90.001), None, None),
        &whole,
        CANDLES,
        None,
    );
    assert_eq!((flat.change.as_str(), flat.tone), ("0.00%", Tone::Plain));

    // Candles short of 24 hours are a young market's whole life once they
    // have loaded; while they load, or failed to, there is no change yet.
    let young = held(&bars(10));
    let listed = Quote::of(
        &bybit,
        live_of(None, young.last, None),
        &young,
        CANDLES,
        None,
    );
    assert_eq!(listed.change, "+20.00%");
    assert!(
        listed.day_hint.contains("less than 24"),
        "{}",
        listed.day_hint
    );
    let loading = Held {
        loading: true,
        ..young
    };
    let waiting = Quote::of(
        &bybit,
        live_of(None, loading.last, None),
        &loading,
        CANDLES,
        None,
    );
    assert_eq!(waiting.price, "120.000");
    assert_eq!(
        (
            waiting.change.as_str(),
            waiting.low.as_str(),
            waiting.position
        ),
        (NONE, NONE, None)
    );
    assert_eq!(waiting.moved, "");
    let failed = Held {
        history_failed: true,
        ..young
    };
    let said = Quote::of(
        &bybit,
        live_of(None, failed.last, None),
        &failed,
        CANDLES,
        None,
    );
    assert_eq!(said.change, NONE);
    assert!(said.notice.as_ref().is_some_and(|notice| notice.warns));

    // Nothing yet: dashes, and a plain word that it is loading.
    let nothing = Held {
        loading: true,
        ..Held::default()
    };
    let empty = Quote::of(&bybit, None, &nothing, CANDLES, None);
    assert_eq!((empty.price.as_str(), empty.change.as_str()), (NONE, NONE));
    assert!(empty.notice.as_ref().is_some_and(|notice| !notice.warns));
    // What is wrong with the statistics is said while nothing else is.
    let trouble = Quote::of(
        &bybit,
        live_of(None, whole.last, None),
        &whole,
        CANDLES,
        Some("No statistics."),
    );
    assert_eq!(
        trouble.notice.map(|notice| notice.text).as_deref(),
        Some("No statistics.")
    );
    // A market the exchange streams no candles of, priced by its statistics.
    let refused = Held {
        failed: true,
        ..Held::default()
    };
    let polled = Quote::of(
        &bybit,
        live_of(None, None, Some(7.0)),
        &refused,
        CANDLES,
        None,
    );
    assert_eq!(polled.price, "7.000");
    assert!(polled.notice.is_some_and(|notice| notice.warns));
}

/// When the stubbed statistics were received (Unix milliseconds).
const AT: f64 = 1_700_000_000_000.0;

/// What a stubbed exchange supports: catalogs, and statistics of every
/// field the widget reads, for its perpetuals and its spot markets.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let fields = json!({
        "funding": { "state": "supported" },
        "indexPrice": { "state": "supported" },
        "lastPrice": { "state": "supported" },
        "markPrice": { "state": "supported" },
        "openInterest": { "state": "supported" },
        "volume24h": { "state": "supported" },
    });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": fields, "spot": { "volume24h": { "state": "supported" } } },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// Bybit; Binance, whose open interest lasts longer than its prices do; and
/// KuCoin without open interest.
fn capabilities() -> Capabilities {
    let mut binance = stub_exchange("binance");
    binance["marketStats"]["fieldStaleAfterMs"] = json!({ "openInterest": 660_000 });
    let mut kucoin = stub_exchange("kucoin");
    kucoin["marketStats"]["fields"]["perp"]["openInterest"]["state"] = json!("unsupported");
    serde_json::from_value(json!({
        "exchanges": [stub_exchange("bybit"), binance, kucoin],
    }))
    .unwrap()
}

fn price_field(amount: &str, received: f64) -> Value {
    json!({
        "state": "available",
        "value": { "amount": amount, "baseAsset": "BTC", "quoteAsset": "USDT" },
        "receivedTimestamp": received,
    })
}

/// A perpetual's statistics, every field of them, received at `received`.
fn stub_stats(exchange: &str, base: &str, last: &str, received: f64) -> Value {
    let mut market = catalog_row(exchange, base, "USDT", "perp");
    market["fields"] = json!({
        "lastPrice": price_field(last, received),
        "markPrice": price_field("61230.1", received),
        "indexPrice": price_field("61228.4", received),
        "funding": {
            "state": "available",
            "value": {
                "rate": "0.0001",
                "equivalents": {
                    "oneHourPercent": "0.00125",
                    "eightHourPercent": "0.01",
                    "oneDayPercent": "0.03",
                    "annualizedPercent": "10.95",
                },
                "paymentIntervalMs": 28_800_000,
            },
            "receivedTimestamp": received,
        },
        "volume24h": {
            "state": "available",
            "value": { "baseVolume": 20345.2, "quoteVolume": 1_250_000_000.0 },
            "receivedTimestamp": received,
        },
        "openInterest": {
            "state": "available",
            "value": { "openInterestAmount": 52140.0, "openInterestValue": 3_214_000_000.0 },
            "receivedTimestamp": received,
        },
    });
    market
}

/// The stubbed statistics of `exchange`'s perpetuals, received at
/// `received`. Binance's have no open interest read yet.
fn stub_snapshot(exchange: &str, received: f64) -> Value {
    let mut markets = vec![
        stub_stats(exchange, "BTC", "61000", received),
        stub_stats(exchange, "ETH", "3000", received),
    ];
    if exchange == "binance" {
        for market in &mut markets {
            market["fields"]["openInterest"] = json!({
                "state": "unavailable", "value": null, "reason": "not-read-yet",
                "receivedTimestamp": null,
            });
        }
    }
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

/// The feeds of `market`'s exchange for its product, each holding what
/// `snapshot` makes of the stubbed statistics, and `error` from its latest
/// refresh.
fn snaps(
    market: &MarketSelection,
    snapshot: impl Fn(Value) -> Option<Value>,
    error: Option<ApiError>,
) -> Vec<FeedSnap> {
    stats_scopes(
        &capabilities(),
        &[market.kind.product()],
        &StatsFieldName::ALL,
    )
    .into_iter()
    .filter(|scope| scope.exchange == market.exchange)
    .map(|scope| {
        let snapshot = snapshot(stub_snapshot(&scope.exchange, AT))
            .map(|snapshot| Rc::new(serde_json::from_value::<StatsSnapshot>(snapshot).unwrap()));
        FeedSnap::new(Rc::new(scope), snapshot, error.clone())
    })
    .collect()
}

/// A figure's text, note and standing.
fn read(stats: &Stats, figure: Figure) -> (&str, &str, Standing) {
    let stat = stats.stat(figure).expect("a figure of its kind");
    (stat.text.as_str(), stat.note.as_str(), stat.standing)
}

fn hint(stats: &Stats, figure: Figure) -> &str {
    &stats.stat(figure).expect("a figure of its kind").hint
}

#[test]
fn statistics_read_as_the_exchange_reports_them() {
    // The default market has no catalog id: it is found by what it is.
    let bybit = MarketSelection::bybit_btc_usdt();
    let stats = stats_of(
        &bybit,
        &Discovery::Known,
        &snaps(&bybit, Some, None),
        AT + 5_000.0,
    );
    assert_eq!(
        read(&stats, Figure::Volume),
        ("1.250B", "USDT", Standing::Fresh)
    );
    assert_eq!(
        read(&stats, Figure::Funding),
        ("+0.01%", "per 8h", Standing::Fresh)
    );
    assert_eq!(stats.stat(Figure::Funding).unwrap().tone, Tone::Up);
    assert_eq!(
        read(&stats, Figure::OpenInterest),
        ("3.214B", "USDT", Standing::Fresh)
    );
    assert_eq!(
        read(&stats, Figure::Mark),
        ("61,230.1", "", Standing::Fresh)
    );
    assert_eq!(
        read(&stats, Figure::Index),
        ("61,228.4", "", Standing::Fresh)
    );
    assert_eq!(stats.last, Some(61_000.0));
    assert_eq!(stats.trouble, None);
    assert!(hint(&stats, Figure::Funding).contains("10.95% a year"));

    // One the catalog issued is found by its id, among its exchange's.
    let ether = market("bybit", "ETH", "USDT", "perp");
    let stats = stats_of(&ether, &Discovery::Known, &snaps(&ether, Some, None), AT);
    assert_eq!(stats.last, Some(3_000.0));

    // Only one denomination: that one, in its own unit, unconverted.
    let base_only = |mut snapshot: Value| {
        let fields = &mut snapshot["markets"][0]["fields"];
        fields["volume24h"]["value"] = json!({ "baseVolume": 20345.2 });
        fields["openInterest"]["value"] = json!({ "openInterestAmount": 52140.0 });
        fields["funding"]["value"]["equivalents"]["eightHourPercent"] = json!("-0.0125");
        Some(snapshot)
    };
    let stats = stats_of(
        &bybit,
        &Discovery::Known,
        &snaps(&bybit, base_only, None),
        AT,
    );
    assert_eq!(
        read(&stats, Figure::Volume),
        ("20.35K", "BTC", Standing::Fresh)
    );
    assert_eq!(
        read(&stats, Figure::OpenInterest),
        ("52.14K", "BTC", Standing::Fresh)
    );
    assert_eq!(read(&stats, Figure::Funding).0, "-0.0125%");
    assert_eq!(stats.stat(Figure::Funding).unwrap().tone, Tone::Down);

    // Past its exchange's freshness window a value is stale and still
    // shows; so it is after a refresh failed.
    let old = stats_of(
        &bybit,
        &Discovery::Known,
        &snaps(&bybit, Some, None),
        AT + 120_000.0,
    );
    assert_eq!(read(&old, Figure::Mark), ("61,230.1", "", Standing::Stale));
    assert!(hint(&old, Figure::Mark).contains("Not refreshed since 2023-11-14T22:13:20.000Z"));
    let offline = Some(ApiError::network("offline"));
    let kept = stats_of(&bybit, &Discovery::Known, &snaps(&bybit, Some, offline), AT);
    assert_eq!(read(&kept, Figure::Volume).2, Standing::Stale);
    assert_eq!(kept.trouble, None);

    // Binance's open interest is read market by market, some of it every
    // five minutes: that old, it is not stale beside a price that is.
    let binance = market("binance", "BTC", "USDT", "perp");
    let swept = |mut snapshot: Value| {
        snapshot["markets"][0]["fields"]["openInterest"] = json!({
            "state": "available",
            "value": { "openInterestAmount": 100_200.0, "openInterestValue": null },
            "receivedTimestamp": AT,
        });
        Some(snapshot)
    };
    let feeds = snaps(&binance, swept, None);
    let stats = stats_of(&binance, &Discovery::Known, &feeds, AT + 300_000.0);
    assert_eq!(
        read(&stats, Figure::OpenInterest),
        ("100.2K", "BTC", Standing::Fresh)
    );
    assert_eq!(read(&stats, Figure::Mark).2, Standing::Stale);

    // A spot market has its volume alone; a dated future no funding.
    assert_eq!(Figure::of(MarketType::Spot), [Figure::Volume]);
    assert!(!Figure::of(MarketType::Future).contains(&Figure::Funding));
    let spot = market("bybit", "BTC", "USDT", "spot");
    let stats = stats_of(&spot, &Discovery::Known, &snaps(&spot, |_| None, None), AT);
    assert_eq!(stats.figures.len(), 1);
}

#[test]
fn a_statistic_there_is_none_of_is_absent_never_zero() {
    let absent = |stats: &Stats, figure: Figure| {
        assert_eq!(
            read(stats, figure),
            (NONE, "", Standing::Absent),
            "{figure:?}"
        );
        assert_eq!(stats.stat(figure).unwrap().tone, Tone::Plain);
        hint(stats, figure).to_owned()
    };

    // An exchange without open interest is not asked for it.
    let kucoin = market("kucoin", "BTC", "USDT", "perp");
    let feeds = snaps(&kucoin, Some, None);
    assert!(!feeds.is_empty());
    assert!(
        feeds
            .iter()
            .all(|feed| !feed.scope.fields.contains(&StatsFieldName::OpenInterest))
    );
    let stats = stats_of(&kucoin, &Discovery::Known, &feeds, AT);
    assert_eq!(
        absent(&stats, Figure::OpenInterest),
        "KuCoin does not publish open interest."
    );

    // Binance's, before Ferris has read this market's: absent beside what
    // is there, and on its way.
    let binance = market("binance", "BTC", "USDT", "perp");
    let feeds = snaps(&binance, Some, None);
    let stats = stats_of(&binance, &Discovery::Known, &feeds, AT);
    assert_eq!(
        absent(&stats, Figure::OpenInterest),
        "No open interest from Binance: not read yet; it comes in the first minutes, the \
         largest markets first"
    );
    assert_eq!(
        read(&stats, Figure::Volume),
        ("1.250B", "USDT", Standing::Fresh)
    );
    assert_eq!(read(&stats, Figure::Mark).0, "61,230.1");

    // What the API marks unavailable, sends without a value or leaves out
    // is absent, with why.
    let bybit = MarketSelection::bybit_btc_usdt();
    let holes = |mut snapshot: Value| {
        let fields = &mut snapshot["markets"][0]["fields"];
        fields["openInterest"] = json!({
            "state": "unavailable", "value": null, "reason": "upstream timeout",
        });
        fields["funding"] = json!({ "state": "notApplicable", "value": null });
        fields["markPrice"]["value"] = Value::Null;
        fields["volume24h"]["value"] = json!({});
        fields.as_object_mut().unwrap().remove("indexPrice");
        Some(snapshot)
    };
    let stats = stats_of(&bybit, &Discovery::Known, &snaps(&bybit, holes, None), AT);
    assert_eq!(
        absent(&stats, Figure::OpenInterest),
        "No open interest from Bybit: upstream timeout"
    );
    assert_eq!(
        absent(&stats, Figure::Funding),
        "This market has no funding."
    );
    assert!(absent(&stats, Figure::Mark).contains("name no mark price"));
    assert!(absent(&stats, Figure::Volume).contains("name no 24h volume"));
    assert!(absent(&stats, Figure::Index).contains("have no index price"));

    // A zero the exchange reports is a figure, not an absence.
    let zeros = |mut snapshot: Value| {
        let fields = &mut snapshot["markets"][0]["fields"];
        fields["volume24h"]["value"] = json!({ "quoteVolume": 0.0 });
        fields["openInterest"]["value"] = json!({ "openInterestValue": 0.0 });
        fields["funding"]["value"]["equivalents"]["eightHourPercent"] = json!("0.0000001");
        Some(snapshot)
    };
    let stats = stats_of(&bybit, &Discovery::Known, &snaps(&bybit, zeros, None), AT);
    assert_eq!(read(&stats, Figure::Volume), ("0", "USDT", Standing::Fresh));
    assert_eq!(
        read(&stats, Figure::OpenInterest),
        ("0", "USDT", Standing::Fresh)
    );
    assert_eq!(
        read(&stats, Figure::Funding),
        ("0%", "per 8h", Standing::Fresh)
    );
    assert_eq!(stats.stat(Figure::Funding).unwrap().tone, Tone::Plain);

    // Before the statistics arrive, and when they cannot: every figure of
    // the market's kind is absent, and only a failure is something wrong.
    let every = |stats: &Stats| {
        assert_eq!(stats.figures.len(), 5);
        assert_eq!(stats.last, None);
        Figure::of(MarketType::Perp)
            .iter()
            .map(|figure| absent(stats, *figure))
            .next()
            .unwrap()
    };
    let loading = stats_of(&bybit, &Discovery::Loading, &[], AT);
    assert_eq!(every(&loading), "Loading Bybit's statistics…");
    assert_eq!(loading.trouble, None);
    let asked = stats_of(
        &bybit,
        &Discovery::Known,
        &snaps(&bybit, |_| None, None),
        AT,
    );
    assert_eq!(every(&asked), "Loading Bybit's statistics…");
    let unknown = stats_of(&bybit, &Discovery::Failed("offline".into()), &[], AT);
    assert_eq!(
        every(&unknown),
        "Market statistics could not be loaded: offline"
    );
    assert_eq!(unknown.trouble.as_deref(), Some(every(&unknown).as_str()));
    let refused = Some(ApiError::network("offline"));
    let failed = stats_of(
        &bybit,
        &Discovery::Known,
        &snaps(&bybit, |_| None, refused),
        AT,
    );
    assert!(every(&failed).starts_with("Bybit's statistics could not be loaded:"));
    assert!(failed.trouble.is_some());
    // An exchange with no statistics for the product, and statistics that
    // do not list the market.
    let none = stats_of(&bybit, &Discovery::Known, &[], AT);
    assert_eq!(
        every(&none),
        "Bybit publishes no statistics for its perp markets."
    );
    assert_eq!(none.trouble, None);
    let solana = market("bybit", "SOL", "USDT", "perp");
    let unlisted = stats_of(&solana, &Discovery::Known, &snaps(&solana, Some, None), AT);
    assert_eq!(
        every(&unlisted),
        "Bybit's statistics do not list this market."
    );
}

#[test]
fn the_tile_takes_the_shape_its_pane_affords() {
    // The shortest pane's body: one row, the market and its price.
    assert!(Shape::of(318.0, 54.0, 0.0, 5).compact);
    // The narrowest pane: two statistics across, the change beside the
    // price in what the three rows of them leave.
    let narrow = Shape::of(318.0, 300.0, 260.0, 5);
    assert_eq!(
        narrow,
        Shape {
            compact: false,
            columns: 2,
            headline: 88.0,
            stacked: false
        }
    );
    // A large one: every statistic in a row, the price block the rest.
    let large = Shape::of(1000.0, 600.0, 560.0, 5);
    assert_eq!(
        (large.columns, large.headline, large.stacked),
        (5, 478.0, true)
    );
    // No more across than their rows need: five that fit four across are
    // three and two, and four that fit three are two and two.
    assert_eq!(Shape::of(626.0, 438.0, 398.0, 5).columns, 3);
    assert_eq!(Shape::of(500.0, 438.0, 398.0, 4).columns, 2);
    // A spot market's one statistic is one cell however wide the pane.
    assert_eq!(Shape::of(1000.0, 600.0, 560.0, 1).columns, 1);
    // A room too short for the blocks keeps the price block's least, and
    // the rest scrolls; a body not measured yet is laid out in full.
    assert_eq!(Shape::of(318.0, 140.0, 100.0, 5).headline, 56.0);
    let unmeasured = Shape::of(0.0, 0.0, 0.0, 5);
    assert_eq!((unmeasured.compact, unmeasured.columns), (false, 1));

    // The price is as large as its block affords both ways, in bounds.
    assert_eq!(price_size(318.0, 56.0, Some(8), 8), 36.0);
    assert_eq!(price_size(318.0, 88.0, Some(8), 8), 44.0);
    assert_eq!(price_size(1000.0, 478.0, None, 8), 64.0);
    assert_eq!(price_size(318.0, 300.0, None, 13), 36.0);
    assert_eq!(price_size(200.0, 40.0, Some(12), 12), 18.0);
    // A longer change beside it leaves the price less room.
    assert!(price_size(318.0, 88.0, Some(12), 8) < price_size(318.0, 88.0, Some(6), 8));
    // Whatever the size, the price and the change fit side by side.
    for (change, chars) in [(6, 8), (9, 9), (12, 12)] {
        let size = price_size(318.0, 88.0, Some(change), chars);
        let taken = chars as f32 * 0.6 * size + 12.0 + change as f32 * 0.6 * 12.0;
        assert!(taken <= 318.0 - 24.0, "{change} beside {chars} at {size}");
    }
    // A short price is not blown up past what a usual one gets.
    assert_eq!(
        price_size(318.0, 300.0, None, 1),
        price_size(318.0, 300.0, None, 7)
    );
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Market Data widget on its default market, with its
/// data services as the shell provides them, under two buttons: one sends
/// Bybit's ETH/USDT to the blue link color, as a pick in the Everything
/// Bar's search does, one makes the pane too short to stack the price and
/// its change, and one makes it as short as a resize can.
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
    layout::spawn(&mut workspace, WidgetKind::MarketData);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let button = |name: &'static str, press: Rc<dyn Fn(&mut StoredWorkspace)>| {
        view()
            .h_full()
            .px(px(8.0))
            .role(AccessibilityRole::Button)
            .label(name)
            .test_id(name)
            .on_press(move || workspace.update(|state| press(state)))
            .child(text(name))
    };
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .h(px(24.0))
                .flex_none()
                .flex_row()
                .child(button(
                    "send-ether",
                    Rc::new(|state| {
                        let ether = market("bybit", "ETH", "USDT", "perp");
                        layout::link_market(state, LinkColor::Blue, &ether, None);
                    }),
                ))
                .child(button("lower", Rc::new(|state| set_rows(state, 21))))
                .child(button("shorten", Rc::new(|state| set_rows(state, 6)))),
        )
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// Makes every pane of `workspace` `rows` grid rows tall, in every
/// breakpoint's layout.
fn set_rows(workspace: &mut StoredWorkspace, rows: u32) {
    for page in &mut workspace.pages {
        for pane in page.grid.layouts.iter_mut().flatten() {
            pane.rect.h = rows;
        }
    }
}

/// Hourly bars up to this hour, as `fetchOHLCV` answers: 60,000 a day ago,
/// between 59,500 and 62,000 since, 61,234.5 now (a tenth of it all for
/// ETH).
fn stub_bars(symbol: &str, now: f64) -> Value {
    let scale = if symbol.contains("ETH") { 0.1 } else { 1.0 };
    let this_hour = (now / 3_600_000.0).floor() * 3_600_000.0;
    let rows: Vec<Value> = (0..=40)
        .rev()
        .map(|ago| {
            let (open, high, low, close) = match ago {
                25..=40 => (50_000.0, 70_000.0, 40_000.0, 60_000.0),
                12 => (60_000.0, 62_000.0, 60_000.0, 60_000.0),
                6 => (60_000.0, 60_000.0, 59_500.0, 60_000.0),
                0 => (60_000.0, 61_500.0, 60_000.0, 61_234.5),
                _ => (60_000.0, 60_000.0, 60_000.0, 60_000.0),
            };
            json!([
                this_hour - f64::from(ago) * 3_600_000.0,
                open * scale,
                high * scale,
                low * scale,
                close * scale,
                12.5
            ])
        })
        .collect();
    Value::Array(rows)
}

/// Answers the stubbed Ferris's `POST`s: catalogs, statistics received
/// five seconds ago, and hourly candles.
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let exchange = body["exchange"].as_str().unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        json!([
            catalog_row(exchange, "BTC", "USDT", "perp"),
            catalog_row(exchange, "ETH", "USDT", "perp"),
        ])
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        stub_snapshot(exchange, now - 5_000.0)
    } else if request.url.ends_with("/v1/fetchOHLCV") {
        stub_bars(body["symbol"].as_str().unwrap_or_default(), now)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// Where a view with a test id is laid out: its left and top edges, its
/// width and its height.
fn frame(app: &Headless, test_id: &str) -> (f32, f32, f32, f32) {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    (
        node.bounds.origin.x.0,
        node.bounds.origin.y.0,
        node.bounds.size.width.0,
        node.bounds.size.height.0,
    )
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

#[test]
fn the_tile_shows_its_market_and_follows_its_link_and_its_pane() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&json!({
        "exchanges": [stub_exchange("bybit"), stub_exchange("binance")],
    }))
    .expect("the capabilities are JSON");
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
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // The default market's price (its newest candle's close), its change
    // from where it was a day ago, and that day's range.
    app.wait_for("61,234.5").unwrap();
    app.wait_for("1.250B").unwrap();
    for shown in [
        "BTC/USDT",
        "Bybit",
        "PERP",
        "USDT-M",
        "+2.06%",
        "+1,234.5",
        "59,500.0",
        "62,000.0",
        "24H VOLUME",
        "USDT",
        "FUNDING",
        "+0.01%",
        "per 8h",
        "OPEN INTEREST",
        "3.214B",
        "MARK",
        "61,230.1",
        "INDEX",
        "61,228.4",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(!app.shows("70,000.0") && !app.shows("40,000.0"));
    // Every field is asked for, as the Market Screener asks.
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
        body["exchange"] == "bybit"
            && body["fields"]
                .as_array()
                .is_some_and(|fields| fields.len() == 6)
    }));

    // The blocks are flush, top to bottom: the bar, the price, the range,
    // the statistics, which end at the body's bottom edge.
    let (left, top, width, height) = frame(&app, "market-data");
    let (bar_left, bar_top, bar_width, bar_height) = frame(&app, "market-data-market");
    assert!(near(bar_left, left) && near(bar_top, top) && near(bar_width, width));
    assert!(near(bar_height, 40.0), "{bar_height}");
    let (_, headline_top, headline_width, headline_height) = frame(&app, "market-data-headline");
    assert!(near(headline_top, top + 40.0) && near(headline_width, width));
    let (_, range_top, range_width, range_height) = frame(&app, "market-data-range");
    assert!(near(range_top, headline_top + headline_height));
    assert!(near(range_height, 37.0) && near(range_width, width));
    let (_, stats_top, stats_width, stats_height) = frame(&app, "market-data-stats");
    assert!(near(stats_top, range_top + range_height) && near(stats_width, width));
    assert!(near(stats_top + stats_height, top + height));
    // As many statistics across as fit at 150 each and their rows need,
    // in cells of one size that fill their row edge to edge.
    let fit = ((width / 150.0).floor() as usize).clamp(1, 5);
    let columns = 5_usize.div_ceil(5_usize.div_ceil(fit));
    let cells = ["volume", "funding", "open-interest", "mark", "index"]
        .map(|figure| frame(&app, &format!("market-data-{figure}")));
    assert!(near(stats_height, 45.0 * 5_usize.div_ceil(columns) as f32));
    for (at, (cell_left, cell_top, cell_width, cell_height)) in cells.into_iter().enumerate() {
        let (column, row) = (at % columns, at / columns);
        assert!(near(cell_height, 45.0), "{cells:?}");
        assert!(
            (cell_width - width / columns as f32).abs() < 1.0,
            "{cells:?}"
        );
        assert!((cell_left - (left + column as f32 * width / columns as f32)).abs() < 1.0);
        assert!(near(cell_top, stats_top + row as f32 * 45.0), "{cells:?}");
    }
    // The marker is where the price sits between the low and the high.
    let (track_left, _, track_width, _) = frame(&app, "market-data-range-track");
    let (marker_left, _, marker_width, marker_height) = frame(&app, "market-data-range-marker");
    assert!(near(marker_width, 2.0) && near(marker_height, 12.0));
    let sits = (61_234.5 - 59_500.0) / (62_000.0 - 59_500.0);
    assert!(
        (marker_left - track_left - sits * (track_width - 2.0)).abs() < 1.0,
        "{marker_left} in {track_left}+{track_width}"
    );

    // A market sent to its link color is the market it shows.
    app.press("id:send-ether").unwrap();
    app.wait_for("ETH/USDT").unwrap();
    app.wait_for("6,123.45").unwrap();
    assert!(app.shows("+2.06%") && app.shows("5,950.00") && app.shows("6,200.00"));
    assert!(!app.shows("BTC/USDT"));

    // Its bar opens the market picker; Binance's open interest, not read
    // yet, is absent, not zero, beside the statistics that are there.
    app.press("id:market-data-market").unwrap();
    app.wait_for("id:market-picker").unwrap();
    app.wait_for("Binance BTC/USDT PERP USDT-M").unwrap();
    app.press("Binance BTC/USDT PERP USDT-M").unwrap();
    app.wait_for_gone("id:market-picker", WAIT).unwrap();
    app.wait_for("Binance").unwrap();
    app.wait_for("61,234.5").unwrap();
    app.wait_for("61,230.1").unwrap();
    assert!(app.shows("1.250B") && !app.shows("3.214B"));
    assert!(app.shows(NONE));

    // Its settings: the link color and the market.
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-data-settings").unwrap();
    assert!(app.shows("Link Color") && app.shows("Market"));
    app.press("label:Close Market Data settings").unwrap();
    app.wait_for_gone("id:market-data-settings", WAIT).unwrap();
    // Nothing is asked for details nobody shows.
    assert!(contracts_asked(&network).is_empty());

    // A narrow pane has two statistics across, the last row filled out.
    app.set_viewport(Size::new(px(336.0), px(800.0))).unwrap();
    app.wait(std::time::Duration::from_millis(300)).unwrap();
    let (left, _, width, _) = frame(&app, "market-data");
    assert!(width < 340.0, "{width}");
    let (volume_left, volume_top, volume_width, _) = frame(&app, "market-data-volume");
    let (funding_left, funding_top, funding_width, _) = frame(&app, "market-data-funding");
    assert!(near(volume_left, left) && near(funding_left, left + volume_width));
    assert!(near(volume_top, funding_top) && near(volume_width + funding_width, width));
    let (_, mark_top, _, _) = frame(&app, "market-data-mark");
    assert!(near(mark_top, volume_top + 45.0));
    // The price is whole in it.
    let (price_left, _, price_width, _) = frame(&app, "market-data-price");
    assert!(price_left >= left && price_left + price_width <= left + width);
    assert!(app.shows("61,234.5"));

    // A pane too short to stack them has the change beside the price, at
    // the block's far edge, and the price whole beside it.
    app.press("id:lower").unwrap();
    app.wait_until("the price block in a row", WAIT, |screen| {
        let top = |id: &str| {
            screen
                .layout_nodes()
                .into_iter()
                .find(|node| node.test_id.as_deref() == Some(id))
                .map(|node| node.bounds.origin.y.0)
        };
        top("market-data-change") < top("market-data-moved")
    })
    .unwrap();
    let (left, _, width, height) = frame(&app, "market-data");
    let (_, headline_top, _, headline_height) = frame(&app, "market-data-headline");
    assert!(
        (56.0..96.0).contains(&headline_height),
        "{headline_height} in {height}"
    );
    let (price_left, price_top, price_width, price_height) = frame(&app, "market-data-price");
    let (change_left, change_top, change_width, _) = frame(&app, "market-data-change");
    let (moved_left, moved_top, moved_width, moved_height) = frame(&app, "market-data-moved");
    assert!(near(price_left, left + 12.0));
    assert!(price_left + price_width <= change_left.min(moved_left));
    assert!(near(change_left + change_width, left + width - 12.0));
    assert!(near(moved_left + moved_width, left + width - 12.0));
    assert!(price_top >= headline_top && change_top >= headline_top);
    assert!(price_top + price_height <= headline_top + headline_height);
    assert!(moved_top + moved_height <= headline_top + headline_height);
    assert!(app.shows("61,234.5") && app.shows("+2.06%") && app.shows("+1,234.5"));
    let (_, range_top, _, _) = frame(&app, "market-data-range");
    assert!(near(range_top, headline_top + headline_height));

    // The shortest pane is one row: the market, then its price.
    app.press("id:shorten").unwrap();
    app.wait_for("id:market-data-ticker").unwrap();
    let (left, top, width, height) = frame(&app, "market-data");
    assert!(height < 96.0, "{height}");
    let (who_left, who_top, who_width, who_height) = frame(&app, "market-data-market");
    let (price_left, _, price_width, price_height) = frame(&app, "market-data-headline");
    assert!(near(who_left, left) && near(who_top, top) && near(who_height, height));
    assert!(near(price_left, who_left + who_width) && near(price_height, height));
    assert!(near(price_left + price_width, left + width));
    assert!(app.shows("61,234.5") && app.shows("+2.06%") && app.shows("BTC/USDT"));
    assert!(!app.shows("24H VOLUME"));
}

/// Bybit's feeds, its perpetuals' statistics carrying a 24h price change
/// (as a backend from 2026-12-10 on advertises it): `field` for every
/// market, and `error` from the latest refresh.
fn day_snaps(field: Value, error: Option<ApiError>) -> Vec<FeedSnap> {
    let mut bybit = stub_exchange("bybit");
    bybit["marketStats"]["fields"]["perp"]["priceChange24h"] = json!({ "state": "supported" });
    let capabilities: Capabilities =
        serde_json::from_value(json!({ "exchanges": [bybit] })).unwrap();
    stats_scopes(
        &capabilities,
        &[MarketType::Perp.product()],
        &StatsFieldName::ALL,
    )
    .into_iter()
    .map(|scope| {
        assert!(scope.fields.contains(&StatsFieldName::PriceChange24h));
        let mut snapshot = stub_snapshot(&scope.exchange, AT);
        for market in snapshot["markets"].as_array_mut().into_iter().flatten() {
            market["fields"]["priceChange24h"] = field.clone();
        }
        let snapshot: StatsSnapshot = serde_json::from_value(snapshot).unwrap();
        FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), error.clone())
    })
    .collect()
}

/// A 24h price change available with `value`, received at [`AT`].
fn day_field(value: Value) -> Value {
    json!({ "state": "available", "value": value, "receivedTimestamp": AT })
}

/// What Bybit fills: the percentage, the high, the low and the open.
fn filled_day() -> Value {
    day_field(json!({
        "changePercent": 5.0, "highPrice": 62_000.0, "lowPrice": 58_000.0,
        "openPrice": 58_095.2, "previousClosePrice": null,
    }))
}

/// What Hyperliquid fills: the day's opening price alone.
fn open_alone() -> Value {
    day_field(json!({
        "changePercent": null, "highPrice": null, "lowPrice": null,
        "openPrice": 60_000.0, "previousClosePrice": null,
    }))
}

fn day_stats(field: Value, error: Option<ApiError>, now: f64) -> Stats {
    let bybit = MarketSelection::bybit_btc_usdt();
    stats_of(&bybit, &Discovery::Known, &day_snaps(field, error), now)
}

#[test]
fn the_last_24_hours_are_the_statistics_own_where_they_carry_them() {
    let bybit = MarketSelection::bybit_btc_usdt();
    let quote = |stats: &Stats, price: f64, held: &Held| {
        let live = live_of(None, None, Some(price));
        Quote::of(&bybit, live, held, stats.day.as_ref(), None)
    };

    // Every member filled: nothing is the candles' to say, and none are
    // held.
    let stats = day_stats(filled_day(), None, AT + 1_000.0);
    assert!(!stats.wants_candles());
    let day = stats.day.as_ref().expect("its statistics have answered");
    assert_eq!(
        (&day.change, &day.high, &day.low, day.from_open),
        (
            &DayStat::Known(0.05),
            &DayStat::Known(62_000.0),
            &DayStat::Known(58_000.0),
            false
        )
    );
    let read = quote(&stats, 61_000.0, &Held::default());
    assert_eq!((read.change.as_str(), read.tone), ("+5.00%", Tone::Up));
    // From where five percent puts the day's start: 61,000 / 1.05.
    assert_eq!(read.moved, "+2,904.8");
    assert_eq!(
        (read.low, read.high, read.position),
        (price_text(58_000.0), price_text(62_000.0), Some(0.75))
    );
    assert_eq!(
        read.day_hint,
        "75% of the way from the low to the high of the last 24 hours, by Bybit's statistics."
    );
    assert_eq!(read.notice, None);
    // A price past the statistics' range widens it, as with candles.
    let above = quote(&stats, 63_000.0, &Held::default());
    assert_eq!(
        (above.high, above.position),
        (price_text(63_000.0), Some(1.0))
    );
    // No change is a change: zero is the venue's figure, not an absence.
    let flat = day_stats(
        day_field(json!({
            "changePercent": 0.0, "highPrice": 61_000.0, "lowPrice": 61_000.0,
            "openPrice": null, "previousClosePrice": null,
        })),
        None,
        AT + 1_000.0,
    );
    let read = quote(&flat, 61_000.0, &Held::default());
    assert_eq!((read.change.as_str(), read.tone), ("0.00%", Tone::Plain));

    // The day's opening price and no percentage: the mark price (61,230.1)
    // against it. The high and low it does not fill are the candles'.
    let stats = day_stats(open_alone(), None, AT + 1_000.0);
    assert!(stats.wants_candles());
    let day = stats.day.as_ref().expect("its statistics have answered");
    assert!(day.from_open && day.high.is_missing() && day.low.is_missing());
    let change = day.change.known().expect("a change");
    assert!((change - 1_230.1 / 60_000.0).abs() < 1e-12, "{change}");
    let bars = bars(40);
    let held = Held {
        day: day_of(&bars, NOW),
        last: bars.last().map(|bar| bar.close),
        ..Held::default()
    };
    let read = quote(&stats, 120.0, &held);
    assert_eq!(read.change, "+2.05%");
    assert_eq!(
        (read.low.as_str(), read.high.as_str(), read.position),
        ("80.000", "130.000", Some(0.8))
    );
    assert_eq!(
        read.day_hint,
        "80% of the way from the low to the high of the last 24 hours, by Bybit's hourly \
         candles. The 24h change is Bybit's mark price against the price 24 hours ago."
    );
    // While those candles load, the change shows and the range waits.
    let loading = Held {
        loading: true,
        ..Held::default()
    };
    let read = quote(&stats, 120.0, &loading);
    assert_eq!((read.change.as_str(), read.low.as_str()), ("+2.05%", NONE));
    assert!(
        read.day_hint.ends_with("Loading the last 24 hours…"),
        "{}",
        read.day_hint
    );

    // The percentage alone (Nado): the range is the candles'.
    let percent = day_field(json!({
        "changePercent": -1.5, "highPrice": null, "lowPrice": null,
        "openPrice": null, "previousClosePrice": null,
    }));
    let stats = day_stats(percent, None, AT + 1_000.0);
    assert!(stats.wants_candles());
    assert_eq!(quote(&stats, 120.0, &held).change, "-1.50%");
}

#[test]
fn a_24h_figure_that_is_stale_or_unavailable_is_absent_with_its_reason() {
    let bybit = MarketSelection::bybit_btc_usdt();
    let quote = |stats: &Stats| {
        let live = live_of(None, None, Some(61_000.0));
        Quote::of(&bybit, live, &Held::default(), stats.day.as_ref(), None)
    };
    let absent = |read: &Quote| {
        assert_eq!(
            (read.change.as_str(), read.low.as_str(), read.high.as_str()),
            (NONE, NONE, NONE)
        );
        assert_eq!((read.moved.as_str(), read.position), ("", None));
        assert_eq!(read.tone, Tone::Plain);
    };

    // Past the exchange's freshness window: absent, and since when. What
    // the venue fills is not asked of the candles instead.
    let old = day_stats(filled_day(), None, AT + 120_000.0);
    assert!(!old.wants_candles());
    let read = quote(&old);
    absent(&read);
    assert!(
        read.day_hint
            .starts_with("Bybit's 24h price change has not been refreshed since "),
        "{}",
        read.day_hint
    );
    // Kept through a refresh that failed: the same.
    let offline = Some(ApiError::invalid_request("offline"));
    let kept = day_stats(filled_day(), offline, AT + 1_000.0);
    absent(&quote(&kept));
    // What the venue never fills stays the candles' while the rest is
    // stale: their history does not come and go with the freshness.
    let old = day_stats(open_alone(), None, AT + 120_000.0);
    assert!(old.wants_candles());
    assert!(matches!(
        old.day.as_ref().map(|day| &day.change),
        Some(DayStat::Absent(_))
    ));

    // Unavailable, with the venue's reason.
    let none = json!({ "state": "unavailable", "value": null, "reason": "missing-upstream-row" });
    let stats = day_stats(none, None, AT + 1_000.0);
    assert!(!stats.wants_candles());
    let read = quote(&stats);
    absent(&read);
    assert_eq!(
        read.day_hint,
        "Bybit has no 24h price change for this market right now (missing-upstream-row)."
    );

    // Marked unsupported for the market, or not advertised at all (an
    // older backend): the candles say everything, as before.
    let unsupported = json!({ "state": "unsupported", "value": null });
    let stats = day_stats(unsupported, None, AT + 1_000.0);
    assert_eq!(stats.day, Some(DayStats::MISSING));
    let before = stats_of(&bybit, &Discovery::Known, &snaps(&bybit, Some, None), AT);
    assert_eq!(before.day, Some(DayStats::MISSING));
    assert!(before.wants_candles());
    // Nothing is known of them, and nothing asked for, until the
    // statistics answer.
    let waiting = stats_of(&bybit, &Discovery::Loading, &[], AT);
    assert_eq!(waiting.day, None);
    assert!(!waiting.wants_candles());
    let read = Quote::of(&bybit, None, &Held::default(), None, None);
    absent(&read);
    assert_eq!(read.day_hint, "Loading the last 24 hours…");

    // A member that is text fails the snapshot, as a volume's does.
    let mut snapshot = stub_snapshot("bybit", AT);
    snapshot["markets"][0]["fields"]["priceChange24h"] = day_field(json!({
        "changePercent": "5.0", "highPrice": null, "lowPrice": null,
        "openPrice": null, "previousClosePrice": null,
    }));
    assert!(serde_json::from_value::<StatsSnapshot>(snapshot).is_err());
}

#[test]
fn the_details_shown_are_saved_in_their_order_and_none_at_first() {
    assert!(MarketDataSettings::default().details().is_empty());
    let both = MarketDataSettings::default()
        .toggling(Detail::Liquidation)
        .toggling(Detail::Contract);
    assert_eq!(
        saved(&both),
        json!({ "details": ["liquidation", "contract"] })
    );
    assert_eq!(MarketDataSettings::from(saved(&both)), both);
    let moved = both.clone().moving(Detail::Contract, true);
    assert_eq!(moved.details(), [Detail::Contract, Detail::Liquidation]);
    // Nothing past an end, and one that is not shown does not move.
    for still in [
        moved.clone().moving(Detail::Contract, true),
        moved.clone().moving(Detail::Liquidation, false),
        moved.clone().moving(Detail::Index, true),
    ] {
        assert_eq!(still, moved);
    }
    let one = moved.toggling(Detail::Contract);
    assert_eq!(one.details(), [Detail::Liquidation]);
    assert_eq!(saved(&one.toggling(Detail::Liquidation)), json!({}));
    // One twice is one, and one nobody knows is none.
    let read = MarketDataSettings::from(json!({
        "details": ["index", "index", "orders", 3, "tiers"]
    }));
    assert_eq!(read.details(), [Detail::Index, Detail::Tiers]);
    assert!(
        MarketDataSettings::from(json!({ "details": "index" }))
            .details()
            .is_empty()
    );
}

/// Bybit's BTC/USDT as `CONTRACT.md` shapes a contract, with every part.
fn whole_contract() -> Value {
    let mut contract = example();
    for (member, value) in [
        ("exchange", json!("bybit")),
        ("tickSize", json!(0.1)),
        ("minOrderSize", json!(0.001)),
        ("fundingIntervalMs", json!(28_800_000)),
        ("fundingCap", json!(0.00333)),
        ("listedAt", json!(1_585_526_400_000_u64)),
        (
            "index",
            json!([
                { "exchange": "bybit", "symbol": "BTCUSDT", "weight": 0.3068 },
                { "exchange": "binance", "symbol": "BTCUSDT", "weight": null },
            ]),
        ),
        (
            "insuranceFund",
            json!({ "scope": "pool", "balances": [{ "asset": "USDT", "amount": 394_974_612.6 }] }),
        ),
    ] {
        contract[member] = value;
    }
    contract
}

fn contract(reply: &Value) -> Contract {
    Contract::read(reply).unwrap()
}

#[test]
fn a_fact_reads_with_its_unit_or_says_who_does_not_publish_it() {
    let bybit = MarketSelection::bybit_btc_usdt();
    let read = |reply: &Value| -> Vec<(String, Option<String>, String)> {
        facts(&contract(reply), &bybit)
            .into_iter()
            .map(|line| (line.name, line.value, line.hint))
            .collect()
    };
    let lines = read(&whole_contract());
    let reads = |name: &str| {
        let line = lines.iter().find(|line| line.0 == name).unwrap();
        line.1.clone().unwrap_or_else(|| line.2.clone())
    };
    assert_eq!(reads("Tick"), "0.1 USDT");
    assert_eq!(reads("Smallest order"), "0.001 BTC");
    assert_eq!(reads("Funding interval"), "8h");
    assert_eq!(reads("Funding cap"), "±0.333% per 8h");
    assert_eq!(reads("Listed"), "2020-03-30");
    assert_eq!(reads("Delists"), "Not published by Bybit.");
    assert_eq!(reads("Insurance fund"), "395M USDT");
    assert!(lines.iter().all(|line| line.0 != "Contract size"));

    // Orders counted in contracts, and a part that failed.
    let mut lots = whole_contract();
    lots["contractSize"] = json!(0.001);
    lots["minOrderSize"] = json!(1);
    lots["insuranceFund"] = Value::Null;
    lots["failed"] = json!(["insuranceFund"]);
    let lines = read(&lots);
    let line = |name: &str| lines.iter().find(|line| line.0 == name).unwrap().clone();
    assert_eq!(line("Smallest order").1.as_deref(), Some("1"));
    assert_eq!(line("Contract size").1.as_deref(), Some("0.001 BTC"));
    assert_eq!(line("Insurance fund").2, "Could not be read from Bybit.");

    // Why a part is missing, where that is said.
    let mut told = whole_contract();
    told["fundingCap"] = Value::Null;
    told["reasons"] = json!({ "fundingCap": "Bybit pays it by the moon" });
    let cap = read(&told).into_iter().find(|line| line.0 == "Funding cap");
    assert_eq!(
        cap.unwrap().2,
        "Not published by Bybit. Bybit pays it by the moon."
    );
}

#[test]
fn a_coin_margined_contract_counts_dollars_or_nothing_that_is_named() {
    // Bybit's BTCUSD: a contract is 1 USD.
    let mut row = catalog_row("bybit", "BTC", "USD", "perp");
    row["category"] = json!("inverse");
    row["settle"] = json!("BTC");
    let inverse = MarketSelection::from_catalog(&row, "bybit").unwrap();
    let read = |unit: Value, size: f64, market: &MarketSelection| {
        let mut reply = whole_contract();
        reply["tierUnit"] = json!("base");
        reply["contractUnit"] = unit;
        reply["contractSize"] = json!(size);
        reply["minOrderSize"] = json!(1);
        let lines = facts(&contract(&reply), market);
        let value = |name: &str| {
            let line = lines.iter().find(|line| line.name == name);
            line.and_then(|line| line.value.clone()).unwrap_or_default()
        };
        [value("Smallest order"), value("Contract size")]
    };
    assert_eq!(read(json!("quote"), 1.0, &inverse), ["1 USD", ""]);
    assert_eq!(read(json!("quote"), 100.0, &inverse), ["1", "100 USD"]);
    // An older Ferris does not say what it counts.
    assert_eq!(read(Value::Null, 1.0, &inverse), ["1", "1"]);
    assert_eq!(read(Value::Null, 100.0, &inverse), ["1", "100"]);
    let linear = MarketSelection::bybit_btc_usdt();
    assert_eq!(read(Value::Null, 1.0, &linear), ["1 BTC", ""]);
    assert_eq!(read(json!("base"), 1.0, &linear), ["1 BTC", ""]);
}

#[test]
fn a_position_is_liquidated_as_the_exchanges_tiers_say_or_not_at_all() {
    let whole = contract(&whole_contract());
    let tiers = whole.tiers.clone().unwrap();
    assert_eq!(bound(&tiers[0], "USDT"), "Up to 150M USDT");
    assert_eq!(bound(&tiers[1], "USDT"), "Above 150M USDT");

    let at = |contract: &Contract, kind, direction, written| {
        liquidation(contract, kind, direction, written).map(|at| (at * 100.0).round() / 100.0)
    };
    let written = ["49000", "1", "20x"];
    let perp = MarketType::Perp;
    assert_eq!(at(&whole, perp, Direction::Long, written), Ok(47_139.24));
    assert_eq!(at(&whole, perp, Direction::Short, written), Ok(50_814.81));
    for unwritten in [["", "1", "20"], ["49000", "", "20"], ["49000", "1", "1,5"]] {
        let read = at(&whole, perp, Direction::Long, unwritten);
        assert_eq!(read, Err(UNWRITTEN.to_owned()));
    }
    let above = at(&whole, perp, Direction::Long, ["49000", "1", "41"]);
    assert_eq!(
        above,
        Err("At this size the most leverage is 40x.".to_owned())
    );

    // Past where the tiers end, with why they do.
    let mut cut = whole_contract();
    cut["contractUnit"] = json!("base");
    cut["tierUnit"] = json!("base");
    cut["tiers"] = json!([{ "from": 0, "to": 150, "maxLeverage": 100,
                            "maintenanceRate": 0.005, "deduction": 0 }]);
    cut["reasons"] = json!({ "tiers": "Beyond it Bitfinex's rates rise by a rule of its own" });
    let cut = contract(&cut);
    assert!(at(&cut, perp, Direction::Long, written).is_ok());
    assert_eq!(
        at(&cut, perp, Direction::Long, ["49000", "151", "20"]),
        Err(
            "Its tiers end at a size of 150. Beyond it Bitfinex's rates \
             rise by a rule of its own."
                .to_owned()
        )
    );

    // An option, an inverse contract, and a rate nobody publishes.
    let none = Err(NOT_AVAILABLE.to_owned());
    assert_eq!(
        at(&whole, MarketType::Option, Direction::Long, written),
        none
    );
    let mut inverse = whole_contract();
    inverse["tierUnit"] = json!("base");
    let mut unrated = whole_contract();
    unrated["tiers"][0]["maintenanceRate"] = Value::Null;
    for reply in [inverse, unrated] {
        assert_eq!(at(&contract(&reply), perp, Direction::Long, written), none);
    }
}

/// A workspace of one Market Data widget that shows every detail.
#[component]
fn Detailed() -> impl IntoElement {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::MarketData);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let saved = json!({ "details": ["liquidation", "contract", "tiers", "index"] });
    let settings = WidgetSettings::read(WidgetKind::MarketData, saved);
    assert!(layout::set_tab_settings(&mut workspace, widget, &settings));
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

/// The widget that shows every detail, over a Ferris that answers
/// `/v1/contract` with `status` and `answer`.
fn start_detailed(status: u16, answer: Value) -> (Headless, Arc<StubNetwork>) {
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply: StubReply| {
                let mut response = StubResponse::default();
                let body = if request.url.ends_with("/v1/capabilities") {
                    response.status = 200;
                    json!({ "exchanges": [stub_exchange("bybit")] })
                } else {
                    response.status = status;
                    answer.clone()
                };
                response.body = serde_json::to_vec(&body).unwrap();
                reply.send(response);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Detailed>());
    config.viewport = Size::new(px(1280.0), px(1600.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), network)
}

fn contracts_asked(network: &StubNetwork) -> Vec<String> {
    let sent = network.requests().into_iter().map(|request| request.url);
    sent.filter(|url| url.contains("/v1/contract")).collect()
}

#[test]
fn the_contracts_details_show_in_their_order_and_a_liquidation_is_read() {
    let (mut app, network) = start_detailed(200, whole_contract());
    app.wait_for("id:market-data-block-contract").unwrap();
    for shown in [
        "0.1 USDT",
        "±0.333% per 8h",
        "395M USDT",
        "40x",
        "1.25%",
        "30.68%",
    ] {
        app.wait_for(shown)
            .unwrap_or_else(|_| panic!("{shown}: {:?}", app.screen().texts()));
    }
    let asked = contracts_asked(&network);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].ends_with("/v1/contract?exchange=bybit&marketId=bybit%3Aperp%3ABTCUSDT"),
        "{asked:?}"
    );
    // Under the statistics, in the order they are saved in.
    let tops = [
        "market-data-stats",
        "market-data-block-liquidation",
        "market-data-block-contract",
    ]
    .map(|id| frame(&app, id).1);
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");

    app.type_text("id:market-data-liquidation-entry", "49000")
        .unwrap();
    app.type_text("id:market-data-liquidation-size", "1")
        .unwrap();
    assert!(
        app.screen()
            .matches(&format!("id:market-data-liquidation-long >> text:{NONE}"))
            .unwrap()
    );
    app.type_text("id:market-data-liquidation-leverage", "20")
        .unwrap();
    app.wait_for("id:market-data-liquidation-long >> text:47139.2")
        .unwrap();
    app.wait_for("id:market-data-liquidation-short >> text:50814.8")
        .unwrap();

    // The settings take a block away.
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-data-settings-details").unwrap();
    app.press("id:market-data-details-liquidation").unwrap();
    app.wait_for_gone("id:market-data-block-liquidation", WAIT)
        .unwrap();
}

#[test]
fn an_older_server_has_no_details_and_says_so() {
    let (mut app, _network) =
        start_detailed(404, json!({ "code": "NOT_FOUND", "message": "none" }));
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(!app.shows("Leverage tiers"));
    // The rest of the tile is as it was.
    app.wait_for("61,234.5").unwrap();
}

#[test]
fn details_whose_source_is_silent_say_that_they_are_the_last_there_are() {
    let mut stale = whole_contract();
    stale["stale"] = json!(true);
    let (mut app, _network) = start_detailed(200, stale);
    app.wait_for(
        "Bybit is not answering: these are the last contract details Lattice's backend has.",
    )
    .unwrap();
    assert!(app.shows("0.1 USDT") && app.shows("40x"));
}
