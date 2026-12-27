use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Map, Value, json};

use super::{
    quadrant::{self, Wanted, board, reach},
    session::{
        self, Bars, Change, Direction, FIELDS, PRODUCTS, Polled, Quadrant, Row, TIMEFRAME, Tag,
        bars_change, past, reading,
    },
    settings::{LeastOi, MAX_MARKETS, OpenInterestSettings, Refused, Shown, Toggle, Window},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Candle, Capabilities, FerrisConfig, MarketSelection, MarketType, StatsSnapshot,
            recorder::{Missing, Recorded},
            stats_scopes,
            universe::FeedSnap,
        },
        net::ApiError,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    theme,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            ferris_bench::{self, FERRIS, Routes},
            xy_plot::Layer,
        },
        picker::Picker,
    },
};

/// A moment, in Unix milliseconds.
const AT: f64 = 1_700_000_000_000.0;
const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;

/// A catalog's row for a market, and the id its statistics share.
fn catalog_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{base}{quote}"),
        "exchangeMarketId": format!("{base}{quote}"),
        "category": if kind == "spot" { Value::Null } else { json!("linear") },
        "settle": if kind == "spot" { Value::Null } else { json!(quote) },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A perpetual as the market picker hands it over.
fn perp(exchange: &str, base: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, "USDT", "perp"), exchange)
        .expect("a catalog row with a symbol")
}

fn spot_of(market: &MarketSelection) -> MarketSelection {
    MarketSelection {
        kind: MarketType::Spot,
        ..market.clone()
    }
}

fn saved(settings: &OpenInterestSettings) -> Value {
    serde_json::to_value(settings).unwrap()
}

#[test]
fn the_registry_lists_the_tracker_as_a_linkable_market_widget() {
    let kind = WidgetKind::from_id("open-interest").expect("the tracker is registered");
    assert_eq!(kind, WidgetKind::OpenInterest);
    assert_eq!(kind.title(), "Open Interest Tracker");
    assert_eq!(kind.category(), Category::Market);
    assert!(!kind.description().is_empty());
    // Linked to the default color until told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.to_value(), json!({}));
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // A market sent to its color is its linked market; one without open
    // interest changes nothing.
    let ether = perp("binance", "ETH");
    let sent = red.with_market(&ether).expect("it takes a market");
    assert_eq!(
        sent.to_value(),
        json!({ "linkedMarket": ether, "linkColor": "red" })
    );
    assert_eq!(
        WidgetSettings::read(kind, sent.to_value()),
        sent,
        "what it saves reads back"
    );
    assert_eq!(red.with_market(&spot_of(&ether)), Some(red));

    // The Everything Bar's pick reaches it in a workspace, by its color.
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, kind);
    assert_eq!(layout::link_counts(&workspace)[LinkColor::Blue.index()], 1);
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Red, &ether, None),
        0
    );
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &ether, None),
        1
    );
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: Bybit's BTC/USDT perpetual, linked to blue,
    // the tag over an hour, every column.
    let defaults = OpenInterestSettings::default();
    let default_market = MarketSelection::bybit_btc_usdt();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.markets(), std::slice::from_ref(&default_market));
    assert_eq!(defaults.linked(), None);
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    assert_eq!(defaults.tag_window(), Window::Hour);
    assert!(Toggle::ALL.into_iter().all(|toggle| defaults.shows(toggle)));
    assert_eq!(defaults.windows(), Window::ALL);
    // And so do the defaults written out.
    let written = json!({
        "markets": [default_market], "linkColor": "blue", "tagWindow": "1h",
        "showCoins": true, "showUsd": true, "showHourChange": true, "showDayChange": true,
        "showPriceChange": true, "showPositioning": true,
    });
    assert_eq!(OpenInterestSettings::from(written), defaults);

    // What differs is saved, and reads back.
    let (btc, eth, sol) = (
        perp("bybit", "BTC"),
        perp("binance", "ETH"),
        perp("bybit", "SOL"),
    );
    let settings = defaults
        .clone()
        .with_markets(vec![btc.clone(), eth.clone()])
        .with_link(Some(LinkColor::Red))
        .with_tag_window(Window::Day)
        .with_toggle(Toggle::Usd, false)
        .with_toggle(Toggle::Day, false);
    assert_eq!(
        saved(&settings),
        json!({
            "markets": [btc, eth], "linkColor": "red", "tagWindow": "24h",
            "showUsd": false, "showDayChange": false,
        })
    );
    assert_eq!(OpenInterestSettings::from(saved(&settings)), settings);
    assert_eq!(settings.windows(), [Window::Hour]);
    // One saved before there was a quadrant is a table, as it was.
    assert_eq!(settings.view(), Shown::Table);
    let quadrant = settings
        .clone()
        .with_view(Shown::Quadrant)
        .with_exchange(Some("bybit".to_owned()))
        .with_least_oi(LeastOi::Fifty);
    let mut expected = saved(&settings);
    expected["view"] = json!("quadrant");
    expected["quadrantExchange"] = json!("bybit");
    expected["leastOi"] = json!("50m");
    assert_eq!(saved(&quadrant), expected);
    assert_eq!(OpenInterestSettings::from(expected), quadrant);
    let back = quadrant
        .with_view(Shown::Table)
        .with_exchange(Some(String::new()))
        .with_least_oi(LeastOi::Five);
    assert_eq!(back, settings);
    let odd = json!({ "view": "pie", "quadrantExchange": 3, "leastOi": 5 });
    assert_eq!(OpenInterestSettings::from(odd), defaults);
    assert!(!settings.shows(Toggle::Usd) && settings.shows(Toggle::Coins));
    let back = settings
        .clone()
        .with_markets(vec![default_market.clone()])
        .with_link(Some(LinkColor::DEFAULT))
        .with_tag_window(Window::Hour)
        .with_toggle(Toggle::Usd, true)
        .with_toggle(Toggle::Day, true);
    assert_eq!(back, defaults);
    // No color is the empty name.
    let unlinked = defaults.clone().with_link(None);
    assert_eq!(saved(&unlinked), json!({ "linkColor": "" }));
    assert_eq!(OpenInterestSettings::from(saved(&unlinked)).link(), None);
    assert_eq!(
        OpenInterestSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // Read leniently: what has no open interest is dropped, a repeat kept
    // once, a member of the wrong type read as its default.
    let spot = spot_of(&btc);
    let read = OpenInterestSettings::from(json!({
        "markets": [btc, spot, eth, btc, null, "BTC"],
        "linkedMarket": spot, "linkColor": 7, "tagWindow": "7d",
        "showCoins": "no", "showUsd": false,
    }));
    assert_eq!(read.watched(), [btc.clone(), eth.clone()]);
    assert_eq!(read.linked(), None);
    assert_eq!(read.link(), Some(LinkColor::DEFAULT));
    assert_eq!(read.tag_window(), Window::Hour);
    assert!(read.shows(Toggle::Coins) && !read.shows(Toggle::Usd));
    for damaged in [
        json!(null),
        json!("markets"),
        json!([1, 2]),
        json!({ "markets": "BTC", "linkColor": "mauve", "linkedMarket": 3 }),
        json!({ "markets": [spot, 3, { "exchange": "bybit" }] }),
    ] {
        assert_eq!(
            OpenInterestSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
    // An empty list is a choice, and kept; a list too long is cut.
    let none = OpenInterestSettings::from(json!({ "markets": [] }));
    assert!(none.markets().is_empty());
    assert_eq!(saved(&none), json!({ "markets": [] }));
    let many: Vec<MarketSelection> = (0..MAX_MARKETS + 5)
        .map(|at| perp("bybit", &format!("C{at}")))
        .collect();
    let full = OpenInterestSettings::from(json!({ "markets": many }));
    assert_eq!(full.watched().len(), MAX_MARKETS);

    // Changes: a market is added once, replaced in place and removed; what
    // cannot be done says why.
    let two = defaults
        .clone()
        .with_markets(vec![btc.clone(), eth.clone()]);
    assert_eq!(two.clone().adding(eth.clone()), Err(Refused::Duplicate));
    assert_eq!(two.clone().adding(spot_of(&sol)), Err(Refused::Unwatchable));
    assert_eq!(full.clone().adding(sol.clone()), Err(Refused::Full));
    let three = two.clone().adding(sol.clone()).unwrap();
    assert_eq!(three.markets(), [btc.clone(), eth.clone(), sol.clone()]);
    let swapped = two.clone().replacing(&btc.identity(), sol.clone()).unwrap();
    assert_eq!(swapped.markets(), [sol.clone(), eth.clone()]);
    assert_eq!(
        two.clone().replacing(&btc.identity(), eth.clone()),
        Err(Refused::Duplicate)
    );
    assert_eq!(
        swapped.clone().replacing(&btc.identity(), btc.clone()),
        Err(Refused::Gone)
    );
    assert_eq!(three.without(&eth.identity()).markets(), [btc.clone(), sol]);
    assert!(
        defaults
            .clone()
            .without(&MarketSelection::bybit_btc_usdt().identity())
            .markets()
            .is_empty()
    );
}

#[test]
fn a_linked_market_shows_first_in_place_of_the_one_sent_before() {
    let (btc, eth, sol) = (
        perp("bybit", "BTC"),
        perp("binance", "ETH"),
        perp("bybit", "SOL"),
    );
    let watching = OpenInterestSettings::default().with_markets(vec![btc.clone(), eth.clone()]);
    // The market sent shows first; the next one sent takes its place.
    let sent = watching.clone().with_linked_market(sol.clone());
    assert_eq!(sent.markets(), [sol.clone(), btc.clone(), eth.clone()]);
    assert_eq!(sent.linked(), Some(&sol));
    assert_eq!(saved(&sent)["linkedMarket"], json!(sol));
    assert_eq!(OpenInterestSettings::from(saved(&sent)), sent);
    // One watched already shows once, first, and stays watched.
    let again = sent.clone().with_linked_market(eth.clone());
    assert_eq!(again.markets(), [eth.clone(), btc.clone()]);
    assert_eq!(again.watched(), [btc.clone(), eth.clone()]);
    let rows = session::ordered(&again);
    let flags: Vec<bool> = rows.iter().map(|watched| watched.linked).collect();
    assert_eq!(flags, [true, false]);
    // One without open interest changes nothing.
    assert_eq!(sent.clone().with_linked_market(spot_of(&eth)), sent);
    // It is not added twice, is changed where it is, and × lets it go.
    assert_eq!(sent.clone().adding(sol.clone()), Err(Refused::Duplicate));
    let changed = sent
        .clone()
        .replacing(&sol.identity(), perp("bybit", "XRP"))
        .unwrap();
    assert_eq!(
        changed.linked().map(|linked| linked.base.as_str()),
        Some("XRP")
    );
    assert_eq!(changed.watched(), [btc.clone(), eth.clone()]);
    assert_eq!(sent.clone().without(&sol.identity()), watching);
    assert_eq!(again.without(&eth.identity()).markets(), [btc]);
}

#[test]
fn the_tag_is_read_from_the_signs_of_the_price_and_the_open_interest() {
    use Direction::{Down, Flat, Up};
    assert_eq!(Quadrant::of(Up, Up), Some(Quadrant::LongsOpening));
    assert_eq!(Quadrant::of(Down, Up), Some(Quadrant::ShortsOpening));
    assert_eq!(Quadrant::of(Down, Down), Some(Quadrant::LongsClosing));
    assert_eq!(Quadrant::of(Up, Down), Some(Quadrant::ShortsCovering));
    for (price, interest) in [(Flat, Up), (Up, Flat), (Flat, Flat), (Down, Flat)] {
        assert_eq!(Quadrant::of(price, interest), None);
    }
    let labels = [
        Quadrant::LongsOpening,
        Quadrant::ShortsOpening,
        Quadrant::LongsClosing,
        Quadrant::ShortsCovering,
    ]
    .map(Quadrant::label);
    assert_eq!(
        labels,
        [
            "Longs opening",
            "Shorts opening",
            "Longs closing",
            "Shorts covering"
        ]
    );
    assert!(Quadrant::LongsOpening.rising() && Quadrant::ShortsCovering.rising());
    assert!(!Quadrant::ShortsOpening.rising() && !Quadrant::LongsClosing.rising());

    // A direction is what shows: under half a hundredth of a percent is
    // flat.
    assert_eq!(Direction::of(0.00006), Up);
    assert_eq!(Direction::of(-0.00006), Down);
    assert_eq!(Direction::of(0.00004), Flat);
    assert_eq!(Direction::of(-0.00004), Flat);

    // A tag of a window's two changes: (price, open interest).
    let moved = Change::Moved;
    assert_eq!(
        Tag::of(&moved(0.01), &moved(0.03)),
        Tag::Is(Quadrant::LongsOpening)
    );
    assert_eq!(
        Tag::of(&moved(-0.01), &moved(0.03)),
        Tag::Is(Quadrant::ShortsOpening)
    );
    assert_eq!(
        Tag::of(&moved(-0.01), &moved(-0.03)),
        Tag::Is(Quadrant::LongsClosing)
    );
    assert_eq!(
        Tag::of(&moved(0.01), &moved(-0.03)),
        Tag::Is(Quadrant::ShortsCovering)
    );
    assert_eq!(Tag::of(&moved(0.01), &moved(0.0)), Tag::Flat);
    assert_eq!(Tag::of(&moved(0.00001), &moved(0.5)), Tag::Flat);
    // Either change on its way or not known is none of these, and says why.
    let of = |price: Change, interest: Change| Tag::of(&price, &interest);
    let unknown = || Change::Unknown(Missing::Until(AT));
    assert_eq!(of(moved(0.01), Change::Loading), Tag::Loading);
    assert_eq!(
        of(Change::Loading, unknown()),
        Tag::Unknown(Missing::Until(AT))
    );
    assert_eq!(
        of(Change::Unknown(Missing::Off), moved(0.03)),
        Tag::Unknown(Missing::Off)
    );
    assert_eq!(
        (
            Tag::Is(Quadrant::LongsClosing).text(),
            Tag::Flat.text(),
            Tag::Loading.text(),
            Tag::Unknown(Missing::Off).text()
        ),
        ("Longs closing", "Flat", "loading…", "—")
    );
}

fn bar(time: f64, open: f64, close: f64) -> Candle {
    Candle {
        time,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        volume: None,
    }
}

/// Five-minute bars from 25 hours before `now` (Unix milliseconds) to it:
/// at `then` until half an hour ago, at `since` after.
fn bars(now: f64, then: f64, since: f64) -> Vec<Candle> {
    let step = TIMEFRAME.seconds();
    let newest = (now / 1_000.0 / step).floor() * step;
    (0..=300)
        .rev()
        .map(|back| {
            let time = newest - f64::from(back) * step;
            let price = if back > 6 { then } else { since };
            bar(time, price, price)
        })
        .collect()
}

#[test]
fn a_prices_change_is_measured_from_the_candles() {
    let now = AT + 123_000.0;
    let moved = |bars: &[Candle], window| {
        bars_change(bars, window, now).map(|change| Change::Moved(change).text())
    };
    let risen = bars(now, 100.0, 101.0);
    assert_eq!(moved(&risen, Window::Hour).as_deref(), Some("+1.00%"));
    assert_eq!(moved(&risen, Window::Day).as_deref(), Some("+1.00%"));
    let fallen = bars(now, 100.0, 97.5);
    assert_eq!(moved(&fallen, Window::Hour).as_deref(), Some("-2.50%"));

    // Within the bar that held the moment: as far from its open to its
    // close as the moment is into it.
    let step = TIMEFRAME.seconds();
    let mut within = bars(now, 100.0, 110.0);
    let target = now / 1_000.0 - 3_600.0;
    let held = within
        .iter()
        .rposition(|bar| bar.time <= target)
        .expect("a bar an hour ago");
    let into = (target - within[held].time) / step;
    within[held] = bar(within[held].time, 80.0, 120.0);
    let expected = 110.0 / (80.0 + 40.0 * into) - 1.0;
    let measured = bars_change(&within, Window::Hour, now).unwrap();
    assert!((measured - expected).abs() < 1e-12, "{measured} {expected}");

    // Bars that do not reach a window back, hold nothing near that moment,
    // or have stopped measure nothing.
    let recent = &risen[risen.len() - 20..];
    assert_eq!(moved(recent, Window::Hour).as_deref(), Some("+1.00%"));
    assert_eq!(moved(recent, Window::Day), None);
    let mut holed = risen.clone();
    holed.retain(|bar| (bar.time - target).abs() > 1_200.0);
    assert_eq!(moved(&holed, Window::Hour), None);
    let stopped = &risen[..risen.len() - 10];
    assert_eq!(moved(stopped, Window::Hour), None);
    assert_eq!(moved(&[], Window::Hour), None);
}

/// What a stubbed exchange supports: catalogs, candles, and statistics of
/// its perpetuals' and futures' prices and open interest.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let fields = json!({
        "lastPrice": { "state": "supported" },
        "markPrice": { "state": "supported" },
        "openInterest": { "state": "supported" },
    });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every, "fetchOhlcv": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": fields, "future": fields },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// An exchange whose open interest Ferris reads market by market, so that it
/// lasts longer than its prices do.
fn stub_swept_exchange(id: &str) -> Value {
    let mut exchange = stub_exchange(id);
    exchange["marketStats"]["fieldStaleAfterMs"] = json!({ "openInterest": 660_000 });
    exchange
}

/// An exchange whose statistics have prices and no open interest.
fn stub_priced_exchange(id: &str) -> Value {
    let mut exchange = stub_exchange(id);
    for product in ["perp", "future"] {
        exchange["marketStats"]["fields"][product]
            .as_object_mut()
            .expect("the product's fields")
            .remove("openInterest");
    }
    exchange
}

fn capabilities() -> Value {
    json!({ "exchanges": [
        stub_exchange("bybit"),
        stub_swept_exchange("binance"),
        stub_priced_exchange("kucoin"),
    ] })
}

/// A market's statistics: its mark price and, unless null, its open
/// interest, received at `received`.
fn stub_stats(row: Value, mark: &str, interest: Value, received: f64) -> Value {
    let (base, quote) = (row["base"].clone(), row["quote"].clone());
    let field = |value: Value| json!({ "state": "available", "value": value, "receivedTimestamp": received });
    let mut fields = Map::new();
    fields.insert(
        "markPrice".to_owned(),
        field(json!({ "amount": mark, "baseAsset": base, "quoteAsset": quote })),
    );
    if !interest.is_null() {
        fields.insert("openInterest".to_owned(), field(interest));
    }
    let mut market = row;
    market["fields"] = Value::Object(fields);
    market
}

/// The stubbed statistics of one of `exchange`'s scopes, by its request's
/// `params`: four linear perpetuals, and nothing else. Binance's BTC has its
/// open interest from five minutes before, and its ETH none read yet.
fn stub_snapshot(exchange: &str, params: &Value, received: f64) -> Value {
    let inverse = params["category"] == "inverse";
    let mut markets = match params["type"].as_str() {
        Some("perp") if !inverse => vec![
            // Both denominations, as reported.
            stub_stats(
                catalog_row(exchange, "BTC", "USDT", "perp"),
                "60000",
                json!({ "openInterestAmount": 50_000.0, "openInterestValue": 3e9 }),
                received,
            ),
            // An amount alone: worth what the market trades at.
            stub_stats(
                catalog_row(exchange, "ETH", "USDT", "perp"),
                "3000",
                json!({ "openInterestAmount": 500_000.0 }),
                received,
            ),
            // A value alone: as many as it buys at the market's price.
            stub_stats(
                catalog_row(exchange, "SOL", "USDT", "perp"),
                "100",
                json!({ "openInterestValue": 1e8 }),
                received,
            ),
            // No open interest.
            stub_stats(
                catalog_row(exchange, "DOGE", "USDT", "perp"),
                "0.1",
                Value::Null,
                received,
            ),
        ],
        _ => Vec::new(),
    };
    if let ("binance", [btc, eth, ..]) = (exchange, markets.as_mut_slice()) {
        btc["fields"]["openInterest"]["receivedTimestamp"] = json!(received - 5.0 * MINUTE);
        eth["fields"]["openInterest"] = json!({
            "state": "unavailable", "value": null, "reason": "not-read-yet",
            "receivedTimestamp": null,
        });
    }
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

/// The statistics polled of the stubbed exchanges, received at `received`.
fn polled(received: f64) -> Polled {
    let capabilities: Capabilities = serde_json::from_value(capabilities()).unwrap();
    let snaps = stats_scopes(&capabilities, &PRODUCTS, &FIELDS)
        .into_iter()
        .map(|scope| {
            let params = Value::Object(scope.params.clone());
            let snapshot: StatsSnapshot =
                serde_json::from_value(stub_snapshot(&scope.exchange, &params, received)).unwrap();
            FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), None)
        })
        .collect();
    Polled {
        exchanges: vec!["binance".into(), "bybit".into(), "kucoin".into()],
        snaps,
    }
}

/// What the stubbed Ferris recorded as of [`AT`] of `exchanges`' BTC/USDT and
/// ETH/USDT: BTC's open interest a quarter more than an hour ago and a tenth
/// less than a day ago, ETH's from an hour ago alone. It has run for two
/// hours.
fn recorded_reply(exchanges: &str) -> Value {
    let mut rows = Vec::new();
    for exchange in exchanges.split(',') {
        let id = |base: &str| catalog_row(exchange, base, "USDT", "perp")["marketId"].clone();
        rows.push(json!([
            exchange,
            id("BTC"),
            3e9,
            6e4,
            25.0,
            -10.0,
            1.01,
            2.0
        ]));
        rows.push(json!([
            exchange,
            id("ETH"),
            1.5e9,
            3e3,
            -4.0,
            null,
            0.5,
            null
        ]));
    }
    json!({
        "source": "ferris", "recordedAt": AT, "stale": false,
        "readyAt": { "1h": AT - HOUR, "24h": AT + 22.0 * HOUR },
        "columns": ["exchange", "marketId", "oiUsd", "priceUsd", "oi1h", "oi24h", "price1h", "price24h"],
        "rows": rows,
    })
}

type Answer = Result<Option<Rc<Recorded>>, Missing>;

fn recorded() -> Answer {
    let reply = recorded_reply("bybit,binance");
    Ok(Some(Rc::new(Recorded::read(&reply).unwrap())))
}

fn row_over(
    market: &MarketSelection,
    polled: &Polled,
    recorded: &Answer,
    bars: Bars<'_>,
    window: Window,
    now: f64,
) -> Row {
    let settings = OpenInterestSettings::default().with_markets(vec![market.clone()]);
    let watched = session::ordered(&settings);
    let past = past(market, polled, recorded);
    session::row(&watched[0], polled, &past, bars, window, now)
}

fn row_of(
    market: &MarketSelection,
    polled: &Polled,
    recorded: &Answer,
    bars: Bars<'_>,
    now: f64,
) -> Row {
    row_over(market, polled, recorded, bars, Window::Hour, now)
}

#[test]
fn a_reading_gives_the_open_interest_or_says_why_there_is_none() {
    let polled = polled(AT);
    let now = AT + 1_000.0;
    let read = |market: &MarketSelection| reading(market, &polled, now);

    // Both denominations as reported; each worked out from the other at
    // the market's own price where only one is.
    let btc = read(&perp("bybit", "BTC"));
    let interest = btc.interest.expect("BTC's open interest");
    assert_eq!(
        (interest.amount, interest.value, interest.contracts),
        (Some(50_000.0), Some(3e9), false)
    );
    assert!(interest.fresh && btc.trouble.is_none());
    assert_eq!(btc.price, Some(60_000.0));
    let eth = read(&perp("bybit", "ETH")).interest.unwrap();
    assert_eq!((eth.amount, eth.value), (Some(500_000.0), Some(1.5e9)));
    let sol = read(&perp("bybit", "SOL")).interest.unwrap();
    assert_eq!((sol.amount, sol.value), (Some(1e6), Some(1e8)));
    // The default market has no catalog id: it is found by its pair.
    let default = read(&MarketSelection::bybit_btc_usdt());
    assert_eq!(default.interest, Some(interest));

    // Past its exchange's freshness window it still shows, as an old one.
    let old = reading(&perp("bybit", "BTC"), &polled, AT + 120_000.0);
    assert!(old.interest.is_some_and(|interest| !interest.fresh));

    // Binance's lasts longer than its prices: five minutes old it is fresh,
    // and past its own time it is not.
    let slow = read(&perp("binance", "BTC"));
    assert!(slow.interest.is_some_and(|interest| interest.fresh));
    let old = reading(&perp("binance", "BTC"), &polled, AT + 6.0 * MINUTE);
    assert!(old.interest.is_some_and(|interest| !interest.fresh));

    // No open interest, and why: the field is missing, the market is not
    // listed, its open interest is not read yet (its price still reads), or
    // the exchange publishes none.
    let why = |market: &MarketSelection| {
        let reading = read(market);
        assert_eq!(reading.interest, None, "{}", market.symbol);
        let trouble = reading.trouble.expect("a reason");
        (trouble.short, trouble.why)
    };
    assert_eq!(
        why(&perp("bybit", "DOGE")),
        (
            "unavailable",
            "Bybit has no open interest for DOGE/USDT right now.".to_owned()
        )
    );
    assert_eq!(
        why(&perp("bybit", "XRP")),
        (
            "not listed",
            "Bybit's statistics do not list XRP/USDT.".to_owned()
        )
    );
    assert_eq!(
        why(&perp("binance", "ETH")),
        (
            "—",
            "Not read yet: Binance's open interest comes in the first minutes, the largest \
             markets first."
                .to_owned()
        )
    );
    assert_eq!(read(&perp("binance", "ETH")).price, Some(3_000.0));
    assert_eq!(
        why(&perp("kucoin", "BTC")),
        (
            "not published",
            "KuCoin does not publish open interest for its perpetuals.".to_owned()
        )
    );

    // An exchange whose scopes are not known yet, and statistics still on
    // their way, are not trouble; ones that failed are.
    let unknown = read(&perp("okx", "BTC"));
    assert_eq!((unknown.interest, unknown.trouble), (None, None));
    let waiting = |error: Option<ApiError>| Polled {
        exchanges: vec!["bybit".into()],
        snaps: polled
            .snaps
            .iter()
            .filter(|snap| snap.scope.exchange == "bybit")
            .map(|snap| FeedSnap::new(snap.scope.clone(), None, error.clone()))
            .collect(),
    };
    let loading = reading(&perp("bybit", "BTC"), &waiting(None), now);
    assert_eq!((loading.interest, loading.trouble), (None, None));
    let failed = reading(
        &perp("bybit", "BTC"),
        &waiting(Some(ApiError::network("offline"))),
        now,
    );
    assert_eq!(failed.trouble.map(|trouble| trouble.short), Some("failed"));
}

#[test]
fn a_row_shows_the_open_interest_its_changes_and_its_tag() {
    let polled = polled(AT);
    let now = AT + 1_000.0;
    let btc = perp("bybit", "BTC");

    // Everything is there at once: 25% more open interest than an hour ago
    // with the price up is longs opening. The price's change comes from the
    // candles.
    let recorded = recorded();
    let risen = bars(now, 100.0, 101.0);
    let row = row_of(&btc, &polled, &recorded, Bars::Known(&risen), now);
    assert_eq!(
        (row.coins.as_str(), row.worth.as_str()),
        ("50.00K BTC", "$3.000B")
    );
    let texts = |changes: &[Change; 2]| changes.each_ref().map(Change::text);
    assert_eq!(texts(&row.interest), ["+25.00%", "-10.00%"]);
    assert_eq!(texts(&row.price), ["+1.00%", "+1.00%"]);
    assert_eq!(row.tag, Tag::Is(Quadrant::LongsOpening));
    assert!(row.trouble.is_none() && !row.stale && !row.linked);
    // The price turned since the recorder's last round: its cell says so,
    // and the tag stays that of one time. Over the day the open interest is
    // less: shorts covering.
    let fallen = bars(now, 100.0, 99.0);
    let turned = row_of(&btc, &polled, &recorded, Bars::Known(&fallen), now);
    assert_eq!(texts(&turned.price), ["-1.00%", "-1.00%"]);
    assert_eq!(turned.tag, Tag::Is(Quadrant::LongsOpening));
    let day = row_over(
        &btc,
        &polled,
        &recorded,
        Bars::Known(&fallen),
        Window::Day,
        now,
    );
    assert_eq!(day.tag, Tag::Is(Quadrant::ShortsCovering));
    // Where the recorder has no price the candles stand in.
    let mut priceless = recorded_reply("bybit");
    for row in priceless["rows"].as_array_mut().unwrap() {
        row[6] = Value::Null;
    }
    let priceless: Answer = Ok(Some(Rc::new(Recorded::read(&priceless).unwrap())));
    let short = row_of(&btc, &polled, &priceless, Bars::Known(&fallen), now);
    assert_eq!(short.tag, Tag::Is(Quadrant::ShortsOpening));

    // Until its candles are there, and where they do not reach, the price's
    // change is the recorder's.
    for bars in [Bars::Loading, Bars::Missing, Bars::Known(&[])] {
        let row = row_of(&btc, &polled, &recorded, bars, now);
        assert_eq!(texts(&row.price), ["+1.01%", "+2.00%"]);
        assert_eq!(row.tag, Tag::Is(Quadrant::LongsOpening));
    }

    // The default market has no catalog id: its statistics say it.
    let default = MarketSelection::bybit_btc_usdt();
    let found = row_of(&default, &polled, &recorded, Bars::Missing, now);
    assert_eq!(texts(&found.interest), ["+25.00%", "-10.00%"]);

    // What is not known says why: the recorder has not run for a day yet,
    // it does not have the market, or it has nothing at all.
    let ether = row_of(
        &perp("bybit", "ETH"),
        &polled,
        &recorded,
        Bars::Missing,
        now,
    );
    assert_eq!(texts(&ether.interest), ["-4.00%", "—"]);
    let ready = Missing::Until(AT + 22.0 * HOUR);
    assert_eq!(ether.interest[1], Change::Unknown(ready.clone()));
    assert_eq!(ether.price[1], Change::Unknown(ready));
    let unlisted = row_of(
        &perp("bybit", "SOL"),
        &polled,
        &recorded,
        Bars::Loading,
        now,
    );
    assert_eq!(unlisted.interest[0], Change::Unknown(Missing::Unlisted));
    assert_eq!(unlisted.price[0], Change::Loading);
    assert_eq!(unlisted.tag, Tag::Unknown(Missing::Unlisted));
    let off: Answer = Err(Missing::Off);
    let off = row_of(&btc, &polled, &off, Bars::Known(&risen), now);
    assert_eq!(off.tag, Tag::Unknown(Missing::Off));
    assert_eq!(
        (off.coins.as_str(), off.price[0].text().as_str()),
        ("50.00K BTC", "+1.00%")
    );
    let none: Answer = Ok(None);
    let awaited = row_of(&btc, &polled, &none, Bars::Known(&risen), now);
    assert_eq!(
        (&awaited.interest[0], &awaited.tag),
        (&Change::Loading, &Tag::Loading)
    );

    // What the other markets read: an amount at the market's price, a
    // value's amount, and a stale figure flagged.
    let eth = row_of(
        &perp("bybit", "ETH"),
        &polled,
        &recorded,
        Bars::Missing,
        now,
    );
    assert_eq!(
        (eth.coins.as_str(), eth.worth.as_str()),
        ("500.0K ETH", "$1.500B")
    );
    let sol = row_of(
        &perp("bybit", "SOL"),
        &polled,
        &recorded,
        Bars::Missing,
        now,
    );
    assert_eq!(
        (sol.coins.as_str(), sol.worth.as_str()),
        ("1.000M SOL", "$100.0M")
    );
    let old = row_of(&btc, &polled, &recorded, Bars::Missing, AT + 120_000.0);
    assert!(old.stale && old.coins == "50.00K BTC");

    // Binance's is not stale at five minutes old.
    let binance = row_of(
        &perp("binance", "BTC"),
        &polled,
        &recorded,
        Bars::Missing,
        now,
    );
    assert!(!binance.stale && binance.coins == "50.00K BTC");

    // A row without open interest says why, and still shows its price and
    // what was recorded.
    let binance = row_of(
        &perp("binance", "ETH"),
        &polled,
        &recorded,
        Bars::Known(&risen),
        now,
    );
    assert_eq!((binance.coins.as_str(), binance.worth.as_str()), ("—", "—"));
    assert_eq!(binance.price[0].text(), "+1.00%");
    assert_eq!(texts(&binance.interest), ["-4.00%", "—"]);
    assert!(binance.trouble.is_some_and(|trouble| trouble.passing));
}

/// A workspace of one Open Interest Tracker watching Bybit's BTC/USDT and
/// Binance's ETH/USDT perpetuals, with its data services as the shell
/// provides them.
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
    layout::spawn(&mut workspace, WidgetKind::OpenInterest);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let markets = [perp("bybit", "BTC"), perp("binance", "ETH")];
    let settings = WidgetSettings::read(WidgetKind::OpenInterest, json!({ "markets": markets }));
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

/// A request's JSON body.
fn body(request: &HttpRequest) -> Value {
    match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// Answers the stubbed Ferris's `POST`s: catalogs, statistics received
/// five seconds ago, and five-minute candles at 100 until half an hour ago
/// and 101 since.
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let asked = body(&request);
    let exchange = asked["exchange"].as_str().unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        json!(["BTC", "ETH"].map(|base| catalog_row(exchange, base, "USDT", "perp")))
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        stub_snapshot(exchange, &asked["params"], now - 5_000.0)
    } else if request.url.ends_with("/v1/fetchOHLCV") {
        let (since, until) = (
            asked["since"].as_f64().unwrap_or_default(),
            asked["until"].as_f64().unwrap_or_default(),
        );
        let step = TIMEFRAME.seconds() * 1_000.0;
        let first = (since / step).floor() * step;
        let bars: Vec<Value> = (0..)
            .map(|at| first + f64::from(at) * step)
            .take_while(|time| *time <= until)
            .map(|time| {
                let price = if time < now - 30.0 * MINUTE {
                    100.0
                } else {
                    101.0
                };
                json!([time, price, price, price, price, 1.0])
            })
            .collect();
        json!(bars)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

#[test]
fn the_changes_are_there_as_soon_as_the_table_opens() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("GET {FERRIS}/v1/recorder/markets*"),
            StubRoute::Handler(Arc::new(|request, reply| {
                let (_, query) = ferris_bench::route_of(&request);
                let exchanges = ferris_bench::member(&query, "exchange").unwrap_or_default();
                ferris_bench::answer(reply, 200, &recorded_reply(exchanges));
            })),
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

    // Bybit's open interest arrives, in coins and in dollars, and both its
    // changes with it, from one request for both exchanges. The price's
    // change comes from the candles.
    app.wait_for("50.00K BTC").unwrap();
    app.wait_for("+1.00%").unwrap();
    app.wait_for("-10.00%").unwrap();
    for shown in ["$3.000B", "+25.00%", "Longs opening", "BTC/USDT"] {
        assert!(app.shows(shown), "{shown}");
    }
    for title in [
        "Market",
        "OI",
        "OI value",
        "OI 1h",
        "Price 1h",
        "OI 24h",
        "Price 24h",
        "Positioning 1h",
        "X",
    ] {
        assert!(app.shows(title), "{title}");
    }
    // Binance's too, though its ETH is not read yet: its row shows a dash
    // for that, and a strip says that it comes.
    let awaited = "Not read yet: Binance's open interest comes in the first minutes, the largest \
                   markets first.";
    assert!(app.shows("-4.00%") && app.shows(awaited));
    let recorded = |network: &StubNetwork| -> Vec<String> {
        let asked = ferris_bench::asked(network).into_iter();
        asked
            .filter_map(|asked| Some(asked.strip_prefix("/v1/recorder/markets")?.to_owned()))
            .collect()
    };
    assert_eq!(recorded(&network), ["?exchange=binance,bybit"]);
    // Each exchange is asked for what it serves for all its markets.
    let fields_of = |exchange: &str| -> Vec<Value> {
        network
            .requests()
            .into_iter()
            .filter(|request| request.url.ends_with("/v1/fetchMarketStats"))
            .map(|request| body(&request))
            .filter(|body| body["exchange"] == exchange)
            .map(|body| body["fields"].clone())
            .collect()
    };
    let bybit = fields_of("bybit");
    assert!(!bybit.is_empty());
    assert!(
        bybit
            .iter()
            .all(|fields| *fields == json!(["openInterest", "markPrice", "lastPrice"])),
        "{bybit:?}"
    );
    let binance = fields_of("binance");
    assert!(!binance.is_empty());
    assert!(
        binance
            .iter()
            .all(|fields| *fields == json!(["openInterest", "markPrice", "lastPrice"])),
        "{binance:?}"
    );

    // The switches: the value's column goes, and the tag reads a day.
    app.press("Widget settings").unwrap();
    app.wait_for("id:open-interest-settings").unwrap();
    app.press("label:Show OI Value").unwrap();
    app.wait_for_gone("$3.000B", WAIT).unwrap();
    assert!(!app.shows("OI value"));
    app.press("id:open-interest-settings >> label:Positioning Window")
        .unwrap();
    app.press("role:option[24h]").unwrap();
    app.wait_for("Positioning 24h").unwrap();
    app.press("label:Close Open Interest Tracker settings")
        .unwrap();
    app.wait_for_gone("id:open-interest-settings", WAIT)
        .unwrap();

    // × removes a market, and what was said of it goes with it.
    app.press("label:Remove market: Binance ETH/USDT").unwrap();
    app.wait_for_gone(awaited, WAIT).unwrap();
    assert!(app.shows("50.00K BTC") && app.shows("-10.00%"));

    // "Add market" offers the perpetuals of the exchanges that report open
    // interest, Binance's too; one already watched is refused.
    app.press("id:open-interest-add-market").unwrap();
    app.wait_for("id:market-picker").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    app.wait_for("Binance ETH/USDT PERP USDT-M").unwrap();
    assert_eq!(app.screen().count("role:option").unwrap(), 4);
    app.press("Bybit BTC/USDT PERP USDT-M").unwrap();
    app.wait_for_gone("id:market-picker", WAIT).unwrap();
    assert!(app.shows("Market already added."));
    app.press("id:open-interest-add-market").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    app.press("Bybit ETH/USDT PERP USDT-M").unwrap();
    app.wait_for("label:Change market: Bybit ETH/USDT").unwrap();
    app.wait_for("500.0K ETH").unwrap();
    app.wait_for("-4.00%").unwrap();
    assert!(!app.shows("Market already added."));

    // With no market left the titles go, and "Add market" stays.
    app.press("label:Remove market: Bybit BTC/USDT").unwrap();
    app.press("label:Remove market: Bybit ETH/USDT").unwrap();
    app.wait_for_gone("OI 1h", WAIT).unwrap();
    assert!(app.shows("Add market"));
    assert!(app.shows("Add a perpetual or a future to track its open interest."));
}

/// The app over a Ferris whose recorder answers a request's query as
/// `answer` does.
fn over_a_recorder(
    answer: impl Fn(&[(String, String)], StubReply) + Send + Sync + 'static,
) -> Headless {
    let routes: Routes = vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(|_, reply| {
                ferris_bench::answer(reply, 200, &capabilities());
            })),
        ),
        (
            format!("GET {FERRIS}/v1/recorder/markets*"),
            StubRoute::Handler(Arc::new(move |request, reply| {
                answer(&ferris_bench::route_of(&request).1, reply);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ];
    ferris_bench::start(nsh_testing::windowed_root::<Harness>(), routes).0
}

#[test]
fn a_server_without_a_working_recorder_says_what_is_wrong_and_shows_the_rest() {
    let mut stopped = recorded_reply("bybit,binance");
    stopped["stale"] = json!(true);
    let refusal = |code: &str| json!({ "code": code, "message": "none" });
    for (status, reply, said) in [
        (
            503,
            refusal("RECORDER_OFF"),
            "The server does not record the markets",
        ),
        (
            404,
            refusal("NOT_FOUND"),
            "The server is too old to record the markets",
        ),
        (200, stopped, "Nothing has been recorded since Nov 14 "),
    ] {
        let mut app =
            over_a_recorder(move |_, answer| ferris_bench::answer(answer, status, &reply));
        app.wait_for("50.00K BTC").unwrap();
        app.wait_for("+1.00%").unwrap();
        app.wait_until(said, WAIT, |screen| {
            let mut texts = screen.texts().into_iter();
            texts.any(|text| text.starts_with(said))
        })
        .unwrap();
        // No old change shows as one of now, and none is made up.
        assert!(!app.shows("+25.00%") && !app.shows("Longs opening"));
        assert!(app.screen().count("text:—").unwrap() >= 6);
    }
}

#[test]
fn what_is_known_stays_while_another_set_of_exchanges_is_asked_for() {
    // The recorder answers for both exchanges, and not for one alone.
    let held: Arc<Mutex<Vec<StubReply>>> = Arc::default();
    let keep = held.clone();
    let mut app =
        over_a_recorder(
            move |query, reply| match ferris_bench::member(query, "exchange") {
                Some("bybit") => keep.lock().unwrap().push(reply),
                both => ferris_bench::answer(reply, 200, &recorded_reply(both.unwrap_or_default())),
            },
        );
    app.wait_for("-10.00%").unwrap();
    app.press("label:Remove market: Binance ETH/USDT").unwrap();
    app.wait_for_gone("-4.00%", WAIT).unwrap();
    app.settle();
    assert_eq!(held.lock().unwrap().len(), 1);
    assert!(app.shows("-10.00%") && app.shows("Longs opening"));
}

/// A recorded market: its exchange, its symbol, what is open in dollars, and
/// the changes of its price and of its open interest over an hour.
type Recording<'a> = (&'a str, &'a str, f64, Option<f64>, Option<f64>);

/// A recorder's reply with `rows`; a market's id is `<exchange>:<symbol>`. A
/// day is not covered.
fn recorded_of(rows: &[Recording<'_>]) -> Value {
    let row = |(exchange, symbol, worth, price, interest): &Recording<'_>| {
        json!([
            exchange,
            format!("{exchange}:{symbol}"),
            symbol,
            worth,
            1.0,
            price,
            interest
        ])
    };
    json!({
        "source": "ferris", "recordedAt": AT, "stale": false,
        "readyAt": { "1h": AT - HOUR, "24h": AT + 22.0 * HOUR },
        "columns": ["exchange", "marketId", "symbol", "oiUsd", "priceUsd", "price1h", "oi1h"],
        "rows": rows.iter().map(row).collect::<Vec<_>>(),
    })
}

fn wanted() -> Wanted {
    Wanted {
        window: Window::Hour,
        exchange: None,
        least: LeastOi::Five,
        own: Vec::new(),
        served: ["binance", "bybit", "kucoin"].map(str::to_owned).to_vec(),
    }
}

#[test]
fn four_markets_are_in_the_four_corners() {
    let reply = recorded_of(&[
        ("bybit", "UP/USDT", 4e7, Some(2.0), Some(3.0)),
        ("bybit", "SHORT/USDT", 9e6, Some(-2.0), Some(3.0)),
        ("binance", "COVER/USDT", 1.6e8, Some(2.0), Some(-3.0)),
        ("kucoin", "CLOSE/USDT", 1e7, Some(-2.0), Some(-3.0)),
    ]);
    let board = board(&Recorded::read(&reply).unwrap(), &wanted(), AT);
    assert_eq!(board.said(|_| String::new()), None);
    let figure = quadrant::figure(&board);
    let corners = figure.corners.expect("the corners are named");
    let Layer::Dots(dots) = &figure.layers[1] else {
        panic!("the named dots");
    };
    assert_eq!(dots.len(), 4);
    for dot in dots {
        // Clockwise from the top left, as the corners' names are.
        let corner = match (dot.x > 0.0, dot.y > 0.0) {
            (false, true) => 0,
            (true, true) => 1,
            (true, false) => 2,
            (false, false) => 3,
        };
        let expected = match dot.name.as_deref().unwrap() {
            "UP" => "Longs opening",
            "SHORT" => "Shorts opening",
            "COVER" => "Shorts covering",
            "CLOSE" => "Longs closing",
            other => panic!("{other}"),
        };
        assert_eq!(corners[corner], expected);
        let rises = dot.x > 0.0;
        assert_eq!(dot.ink == theme::POSITIVE, rises);
        assert_eq!(dot.ink == theme::NEGATIVE, !rises);
    }
    // The largest first, and half as wide with a quarter of its interest.
    assert_eq!(dots[0].name.as_deref(), Some("COVER"));
    assert!((dots[0].radius - 2.0 * dots[1].radius).abs() < 1e-9);
}

#[test]
fn the_quadrant_draws_what_is_picked_and_says_what_it_lacks() {
    let rows = [
        ("bybit", "BTC/USDT", 3e9, Some(1.0), Some(0.5)),
        ("binance", "BTC/USDT", 6e9, Some(1.0), Some(-0.5)),
        ("bybit", "TINY/USDT", 1e4, Some(1.0), Some(1.0)),
        ("bybit", "MINE/USDT", 2e4, Some(9.0), Some(9.0)),
        ("bybit", "NEW/USDT", 7e6, Some(1.0), None),
        ("bybit", "UNREAD/USDT", 0.0, None, None),
        ("bybit", "BTC/USDC", 1e9, Some(1.0), Some(0.5)),
    ];
    let recorded = Recorded::read(&recorded_of(&rows)).unwrap();
    let ask = Wanted {
        own: vec!["bybit:MINE/USDT".to_owned()],
        ..wanted()
    };
    let names = |ask: &Wanted| -> Vec<String> {
        let board = board(&recorded, ask, AT);
        let named = board.spots.into_iter().filter_map(|spot| spot.name);
        named.collect()
    };
    // Under the least open interest only the user's own shows; a coin named
    // twice says of which exchange.
    assert_eq!(
        names(&ask),
        ["BTC Binance", "BTC/USDT Bybit", "BTC/USDC Bybit", "MINE"]
    );
    let bybit = Wanted {
        exchange: Some("bybit".to_owned()),
        ..ask.clone()
    };
    assert_eq!(names(&bybit), ["BTC/USDT", "BTC/USDC", "MINE"]);

    // An exchange with nothing recorded is named, unless another is picked.
    let date = |at: f64| format!("t{}", (at - AT) / HOUR);
    let said = |ask: &Wanted| board(&recorded, ask, AT).said(date);
    assert_eq!(
        said(&ask).as_deref(),
        Some("Nothing is recorded of KuCoin.")
    );
    assert_eq!(said(&bybit), None);
    // Over a day none has a change yet: from when it will.
    let day = Wanted {
        window: Window::Day,
        ..ask.clone()
    };
    assert_eq!(
        said(&day).as_deref(),
        Some("24h changes from t22 for Binance, Bybit. Nothing is recorded of KuCoin.")
    );
    let empty = board(&recorded, &day, AT);
    assert!(empty.spots.is_empty());
    assert_eq!(
        empty.status(date),
        "No market with at least $5M of open interest has its 24h changes."
    );

    // At most twelve are named besides the user's own: the furthest out.
    let symbols: Vec<String> = (0..40).map(|at| format!("C{at}/USDT")).collect();
    let many: Vec<_> = symbols
        .iter()
        .enumerate()
        .map(|(at, symbol)| ("bybit", symbol.as_str(), 1e7, Some(at as f64), Some(0.0)))
        .collect();
    let many = board(&Recorded::read(&recorded_of(&many)).unwrap(), &wanted(), AT);
    let named = many.spots.iter().filter(|spot| spot.name.is_some());
    let mut named: Vec<f64> = named.map(|spot| (spot.price * 100.0).round()).collect();
    named.sort_by(f64::total_cmp);
    assert_eq!(named, (28..40).map(f64::from).collect::<Vec<_>>());
}

#[test]
fn an_axis_leaves_the_largest_fiftieth_to_its_edge() {
    let hundred = (1..=100).map(|at| f64::from(at) / 100.0);
    assert_eq!(reach(hundred.map(|size| -size)), 0.98);
    assert_eq!(reach([0.02, -0.03].into_iter()), 0.03);
    // Nothing moved, or nothing at all: still an axis.
    assert!(reach([0.0].into_iter()) > 0.0 && reach(std::iter::empty()) > 0.0);
}

#[test]
fn the_quadrant_needs_the_one_request_and_the_panel_shows_its_rows() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    let mut app = over_a_recorder(move |query, reply| {
        let exchange = ferris_bench::member(query, "exchange").map(str::to_owned);
        let of = exchange.clone().unwrap_or("bybit,binance".to_owned());
        kept.lock().unwrap().push(exchange);
        ferris_bench::answer(reply, 200, &recorded_reply(&of));
    });
    app.wait_for("50.00K BTC").unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("label:Show OI Value").unwrap();
    app.press("id:open-interest-settings >> label:View")
        .unwrap();
    app.press("role:option[Quadrant]").unwrap();
    app.wait_for("id:open-interest-quadrant-xy").unwrap();
    app.wait_for("label:Positioning over 1h: 0 Shorts opening, 2 Longs opening, 2 Shorts covering, 0 Longs closing")
        .unwrap();
    // Every exchange in one request, and the table is gone with its rows.
    assert_eq!(asked.lock().unwrap().last(), Some(&None));
    assert!(!app.shows("50.00K BTC") && !app.shows("label:Show OI Value"));
    app.press("id:open-interest-settings >> label:Exchange")
        .unwrap();
    app.press("role:option[Binance]").unwrap();
    app.wait_for("label:Positioning over 1h: 0 Shorts opening, 1 Longs opening, 1 Shorts covering, 0 Longs closing")
        .unwrap();
    assert_eq!(
        asked.lock().unwrap().last(),
        Some(&Some("binance".to_owned()))
    );
}
