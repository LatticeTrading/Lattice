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
use serde_json::{Map, Value, json};

use super::{
    session::{
        self, Bars, Basis, CADENCE, Change, Direction, FIELDS, MAX_SAMPLES, PRODUCTS, Polled,
        Quadrant, Row, Sample, Samples, TIMEFRAME, Tag, bars_change, minutes_text, reading, slack,
    },
    settings::{MAX_MARKETS, OpenInterestSettings, Refused, Toggle, Window},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Candle, Capabilities, FerrisConfig, MarketSelection, MarketType, StatsSnapshot,
            stats_scopes, universe::FeedSnap,
        },
        net::ApiError,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{Category, WidgetKind, WidgetSettings, picker::Picker},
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

fn sample(at: f64, interest: f64) -> Sample {
    Sample {
        at,
        interest,
        price: Some(100.0),
        lasts: 60_000.0,
    }
}

#[test]
fn a_window_warms_up_until_the_samples_span_it() {
    // A sample a minute at most.
    let mut samples = Samples::default();
    assert!(samples.record(Basis::Amount, sample(AT, 1_000.0)));
    assert!(!samples.record(Basis::Amount, sample(AT + CADENCE / 2.0, 1_001.0)));
    assert!(!samples.record(Basis::Amount, sample(AT - MINUTE, 999.0)));
    assert!(!samples.record(Basis::Amount, sample(f64::NAN, 999.0)));
    assert!(samples.record(Basis::Amount, sample(AT + MINUTE, 1_000.0)));
    assert_eq!(samples.len(), 2);

    // Two minutes in, an hour's change needs 58 more and a day's 1,438.
    let now = AT + 2.0 * MINUTE;
    let change = |samples: &Samples, window, now, current| {
        samples.change(Basis::Amount, window, now, current)
    };
    assert_eq!(
        change(&samples, Window::Hour, now, 1_050.0),
        Change::Warming(58)
    );
    assert_eq!(
        change(&samples, Window::Day, now, 1_050.0),
        Change::Warming(24 * 60 - 2)
    );
    assert_eq!(Change::Warming(58).text(), "warming up");
    assert_eq!(Change::Warming(58).direction(), None);
    assert_eq!(
        (minutes_text(58), minutes_text(120), minutes_text(1_438)),
        ("58m".to_owned(), "2h".to_owned(), "23h 58m".to_owned())
    );
    // With no sample at all the whole window is ahead.
    assert_eq!(
        change(&Samples::default(), Window::Hour, now, 1_050.0),
        Change::Warming(60)
    );

    // An hour of samples: the hour's change is measured from the sample
    // taken an hour ago, and the day's still warms up.
    for minute in 2..=61 {
        let at = AT + f64::from(minute) * MINUTE;
        assert!(samples.record(Basis::Amount, sample(at, 1_000.0 + f64::from(minute))));
    }
    let now = AT + 61.0 * MINUTE;
    let hour = change(&samples, Window::Hour, now, 1_050.0);
    assert_eq!(hour.text(), "+5.00%");
    assert_eq!(hour.direction(), Some(Direction::Up));
    assert_eq!(change(&samples, Window::Hour, now, 950.0).text(), "-5.00%");
    assert_eq!(
        change(&samples, Window::Hour, now, 1_000.0).direction(),
        Some(Direction::Flat)
    );
    assert_eq!(
        change(&samples, Window::Day, now, 1_050.0),
        Change::Warming(24 * 60 - 61)
    );
    // Between two samples the older one is measured from.
    let between = change(&samples, Window::Hour, now + 90_000.0, 1_102.2);
    assert_eq!(between.text(), "+10.00%");
    // The prices sampled with it measure the price's change the same way.
    assert_eq!(
        samples.price_change(Window::Hour, now, 101.0).text(),
        "+1.00%"
    );
    assert_eq!(
        samples.price_change(Window::Day, now, 101.0),
        Change::Warming(24 * 60 - 61)
    );
    // A figure counted otherwise is not measured against these.
    assert_eq!(
        samples.change(Basis::Value, Window::Hour, now, 1_050.0),
        Change::Warming(60)
    );
    // Nothing is measured from nothing.
    let mut zero = Samples::default();
    zero.record(Basis::Amount, sample(AT, 0.0));
    assert_eq!(
        change(&zero, Window::Hour, AT + HOUR, 10.0),
        Change::Unknown
    );
    assert_eq!(Change::Unknown.text(), "—");
}

#[test]
fn a_market_read_every_five_minutes_keeps_its_change_between_the_readings() {
    // Binance's smaller markets: a figure counts as fresh for eleven
    // minutes, and a sample comes with each reading.
    let mut samples = Samples::default();
    for reading in 0..=14 {
        let taken = Sample {
            lasts: 11.0 * MINUTE,
            ..sample(AT + f64::from(reading) * 5.0 * MINUTE, 1_000.0)
        };
        assert!(samples.record(Basis::Amount, taken));
    }
    for minute in 60..75 {
        let now = AT + f64::from(minute) * MINUTE;
        let change = samples.change(Basis::Amount, Window::Hour, now, 1_100.0);
        assert_eq!(change.text(), "+10.00%", "minute {minute}");
    }
}

#[test]
fn a_gap_in_the_samples_warms_up_again_and_the_ring_keeps_a_day() {
    // A sample may be a little older than the window, and no more.
    assert_eq!(slack(Window::Hour), 3.0 * MINUTE);
    assert_eq!(slack(Window::Day), 72.0 * MINUTE);
    let mut samples = Samples::default();
    samples.record(Basis::Amount, sample(AT, 1_000.0));
    let change = |samples: &Samples, now| samples.change(Basis::Amount, Window::Hour, now, 1_100.0);
    assert_eq!(change(&samples, AT + 62.0 * MINUTE).text(), "+10.00%");
    assert_eq!(change(&samples, AT + 64.0 * MINUTE), Change::Warming(60));
    // Sampling stopped for three hours: the hour's change waits for the
    // samples after the gap to be an hour old.
    samples.record(Basis::Amount, sample(AT + 3.0 * HOUR, 1_050.0));
    assert_eq!(
        change(&samples, AT + 3.0 * HOUR + MINUTE),
        Change::Warming(59)
    );
    assert_eq!(
        change(&samples, AT + 4.0 * HOUR + MINUTE).direction(),
        Some(Direction::Up)
    );

    // A sample in another basis starts again.
    samples.record(Basis::Value, sample(AT + 5.0 * HOUR, 5e7));
    assert_eq!(samples.len(), 1);

    // Twenty-six hours of samples: a day and its slack are kept, and the
    // day's change is measured from the sample of a day ago.
    let mut samples = Samples::default();
    let last = 26 * 60;
    for minute in 0..=last {
        let at = AT + f64::from(minute) * MINUTE;
        samples.record(Basis::Amount, sample(at, 1_000.0 + f64::from(minute)));
    }
    assert_eq!(samples.len(), 24 * 60 + 72 + 1);
    assert!(samples.len() <= MAX_SAMPLES);
    let now = AT + f64::from(last) * MINUTE;
    // A day ago it was 1,120.
    let day = samples.change(Basis::Amount, Window::Day, now, 1_232.0);
    assert_eq!(day.text(), "+10.00%");
    let hour = samples.change(Basis::Amount, Window::Hour, now, 2_500.0);
    assert_eq!(hour.text(), "0.00%");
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
        Tag::of(moved(0.01), moved(0.03)),
        Tag::Is(Quadrant::LongsOpening)
    );
    assert_eq!(
        Tag::of(moved(-0.01), moved(0.03)),
        Tag::Is(Quadrant::ShortsOpening)
    );
    assert_eq!(
        Tag::of(moved(-0.01), moved(-0.03)),
        Tag::Is(Quadrant::LongsClosing)
    );
    assert_eq!(
        Tag::of(moved(0.01), moved(-0.03)),
        Tag::Is(Quadrant::ShortsCovering)
    );
    assert_eq!(Tag::of(moved(0.01), moved(0.0)), Tag::Flat);
    assert_eq!(Tag::of(moved(0.00001), moved(0.5)), Tag::Flat);
    // It warms up with either change, for as long as the longer one.
    assert_eq!(Tag::of(moved(0.01), Change::Warming(12)), Tag::Warming(12));
    assert_eq!(
        Tag::of(Change::Warming(40), Change::Warming(12)),
        Tag::Warming(40)
    );
    assert_eq!(Tag::of(Change::Unknown, moved(0.03)), Tag::Unknown);
    assert_eq!(Tag::of(Change::Loading, Change::Warming(5)), Tag::Unknown);
    assert_eq!(
        (
            Tag::Is(Quadrant::LongsClosing).text(),
            Tag::Flat.text(),
            Tag::Warming(3).text(),
            Tag::Unknown.text()
        ),
        ("Longs closing", "Flat", "warming up", "—")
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

fn row_of(
    market: &MarketSelection,
    polled: &Polled,
    samples: Option<&Samples>,
    bars: Bars<'_>,
    now: f64,
) -> Row {
    let settings = OpenInterestSettings::default().with_markets(vec![market.clone()]);
    let watched = session::ordered(&settings);
    session::row(&watched[0], polled, samples, bars, Window::Hour, now)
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

    // A fresh reading is a sample, in the amount where there is one.
    let (basis, taken) = btc.sample(now).expect("a sample");
    assert_eq!(basis, Basis::Amount);
    assert_eq!(
        taken,
        Sample {
            at: AT,
            interest: 50_000.0,
            price: Some(60_000.0),
            lasts: 60_000.0,
        }
    );
    // Past its exchange's freshness window it still shows, and is not
    // sampled.
    let old = reading(&perp("bybit", "BTC"), &polled, AT + 120_000.0);
    assert!(old.interest.is_some_and(|interest| !interest.fresh));
    assert_eq!(old.sample(AT + 120_000.0), None);

    // Binance's lasts longer than its prices: five minutes old it is fresh
    // and a sample of when it was read, and past its own time it is not.
    let slow = read(&perp("binance", "BTC"));
    assert!(slow.interest.is_some_and(|interest| interest.fresh));
    let (_, taken) = slow.sample(now).expect("a sample");
    assert_eq!((taken.at, taken.lasts), (AT - 5.0 * MINUTE, 660_000.0));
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
    assert_eq!(read(&perp("binance", "ETH")).sample(now), None);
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

    // No sample yet: the figures show, the changes warm up, and the price's
    // change comes from the candles at once.
    let risen = bars(now, 100.0, 101.0);
    let fresh = row_of(&btc, &polled, None, Bars::Known(&risen), now);
    assert_eq!(
        (fresh.coins.as_str(), fresh.worth.as_str()),
        ("50.00K BTC", "$3.000B")
    );
    assert_eq!(
        fresh.interest,
        [Change::Warming(60), Change::Warming(1_440)]
    );
    assert_eq!(
        fresh.price.map(Change::text),
        ["+1.00%".to_owned(), "+1.00%".to_owned()]
    );
    assert_eq!(fresh.tag, Tag::Warming(60));
    assert!(fresh.trouble.is_none() && !fresh.stale && !fresh.linked);

    // An hour of samples: 40,000 an hour ago is a quarter more now, with
    // the price up: longs opening. A day's still warms up.
    let mut samples = Samples::default();
    samples.record(
        Basis::Amount,
        Sample {
            at: now - HOUR - MINUTE,
            interest: 40_000.0,
            price: Some(59_400.0),
            lasts: 60_000.0,
        },
    );
    let warm = row_of(&btc, &polled, Some(&samples), Bars::Known(&risen), now);
    assert_eq!(warm.interest[0].text(), "+25.00%");
    assert_eq!(warm.interest[1], Change::Warming(23 * 60 - 1));
    assert_eq!(warm.tag, Tag::Is(Quadrant::LongsOpening));
    // The price down instead: shorts opening.
    let fallen = bars(now, 100.0, 99.0);
    let short = row_of(&btc, &polled, Some(&samples), Bars::Known(&fallen), now);
    assert_eq!(short.tag, Tag::Is(Quadrant::ShortsOpening));
    // The tag over a day warms up with the day.
    let settings = OpenInterestSettings::default().with_markets(vec![btc.clone()]);
    let watched = session::ordered(&settings);
    let day = session::row(
        &watched[0],
        &polled,
        Some(&samples),
        Bars::Known(&risen),
        Window::Day,
        now,
    );
    assert_eq!(day.tag, Tag::Warming(23 * 60 - 1));

    // Candles on their way say so; with none that reach, the price's change
    // is measured from the prices sampled.
    let loading = row_of(&btc, &polled, Some(&samples), Bars::Loading, now);
    assert_eq!(loading.price, [Change::Loading; 2]);
    assert_eq!(loading.price[0].text(), "loading…");
    assert_eq!(loading.tag, Tag::Unknown);
    let sampled = row_of(&btc, &polled, Some(&samples), Bars::Missing, now);
    assert_eq!(sampled.price[0].text(), "+1.01%");
    assert_eq!(sampled.tag, Tag::Is(Quadrant::LongsOpening));
    let unreached = row_of(&btc, &polled, Some(&samples), Bars::Known(&[]), now);
    assert_eq!(unreached.price[0].text(), "+1.01%");

    // What the other markets read: an amount at the market's price, a
    // value's amount, and a stale figure flagged.
    let eth = row_of(&perp("bybit", "ETH"), &polled, None, Bars::Missing, now);
    assert_eq!(
        (eth.coins.as_str(), eth.worth.as_str()),
        ("500.0K ETH", "$1.500B")
    );
    let sol = row_of(&perp("bybit", "SOL"), &polled, None, Bars::Missing, now);
    assert_eq!(
        (sol.coins.as_str(), sol.worth.as_str()),
        ("1.000M SOL", "$100.0M")
    );
    let old = row_of(&btc, &polled, None, Bars::Missing, AT + 120_000.0);
    assert!(old.stale && old.coins == "50.00K BTC");

    // Binance's is not stale at five minutes old.
    let binance = row_of(&perp("binance", "BTC"), &polled, None, Bars::Missing, now);
    assert!(!binance.stale && binance.coins == "50.00K BTC");

    // A row without open interest says why, and still shows its price.
    let binance = row_of(
        &perp("binance", "ETH"),
        &polled,
        None,
        Bars::Known(&risen),
        now,
    );
    assert_eq!((binance.coins.as_str(), binance.worth.as_str()), ("—", "—"));
    assert_eq!(binance.interest, [Change::Unknown; 2]);
    assert_eq!(binance.price[0].text(), "+1.00%");
    assert_eq!(binance.tag, Tag::Unknown);
    assert!(binance.trouble.is_some_and(|trouble| trouble.passing));
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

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
fn the_table_shows_the_markets_warming_up_and_says_what_it_cannot_track() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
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

    // Bybit's open interest arrives, in coins and in dollars; its changes
    // warm up, and the widget says why. The price's change comes from the
    // candles.
    app.wait_for("50.00K BTC").unwrap();
    app.wait_for("+1.00%").unwrap();
    for shown in ["$3.000B", "warming up", "BTC/USDT"] {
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
    let said = |screen: &nsh_testing::Screen, start: &str| {
        screen.texts().iter().any(|text| text.starts_with(start))
    };
    assert!(said(app.screen(), "Lattice has no open interest history"));
    // Binance's ETH is not read yet: its row shows a dash, and a strip says
    // that it comes.
    let awaited = "Not read yet: Binance's open interest comes in the first minutes, the largest \
                   markets first.";
    assert!(app.shows("—") && app.shows(awaited));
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
    assert!(app.shows("50.00K BTC"));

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
    assert!(!app.shows("Market already added."));

    // With no market left the titles go, and "Add market" stays.
    app.press("label:Remove market: Bybit BTC/USDT").unwrap();
    app.press("label:Remove market: Bybit ETH/USDT").unwrap();
    app.wait_for_gone("OI 1h", WAIT).unwrap();
    assert!(app.shows("Add market"));
    assert!(app.shows("Add a perpetual or a future to track its open interest."));
}
