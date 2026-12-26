use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Lifecycle, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Engine, Instrument, NONE, Row, State, instruments, quoted},
    settings::{AlertSettings, Condition, Kind, MOST, Refused, Span},
    trigger::{Gap, Phase, REARM_BAND, Reading, Track},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, MarketSelection, MarketType, Product, StatsFieldName,
            StatsSnapshot, stats_scopes, universe::FeedSnap,
        },
        net::ApiError,
    },
    layout,
    notify::{Level, Notice, Notifications},
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{WidgetKind, picker::Picker},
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
        "category": if exchange == "bybit" && perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A perpetual as the market picker hands it over.
fn perp(exchange: &str, base: &str, quote: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, quote, "perp"), exchange)
        .expect("a catalog row with a symbol")
}

fn btc() -> MarketSelection {
    perp("bybit", "BTC", "USDT")
}

fn condition(kind: Kind, typed: &str) -> Condition {
    Condition::new(kind, typed, Span::Hour).expect("a condition that can be kept")
}

#[test]
fn settings_save_only_the_alerts_and_read_leniently() {
    let saved = |settings: &AlertSettings| serde_json::to_value(settings).unwrap();
    // No alerts save nothing.
    let defaults = AlertSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(AlertSettings::from(json!({ "alerts": "all" })), defaults);
    assert_eq!(AlertSettings::from(json!("alerts")), defaults);

    // A level is kept as it was typed, a window only by a move, and
    // `paused` only while it is.
    let above = Condition::new(Kind::Above, " 62000 ", Span::Day).unwrap();
    assert_eq!(
        (above.typed(), above.level(), above.span()),
        ("62000", 62_000.0, None)
    );
    let rise = Condition::new(Kind::Rise, "+5", Span::FifteenMinutes).unwrap();
    assert_eq!(rise.span(), Some(Span::FifteenMinutes));
    let settings = defaults
        .clone()
        .adding(btc(), above.clone())
        .unwrap()
        .adding(btc(), rise)
        .unwrap()
        .pausing(2, true);
    let value = saved(&settings);
    assert_eq!(
        value["alerts"][0],
        json!({ "id": 1, "market": btc(), "when": "above", "value": "62000" })
    );
    assert_eq!(
        value["alerts"][1],
        json!({ "id": 2, "market": btc(), "when": "rise", "value": "5", "window": "15m", "paused": true })
    );
    assert_eq!(AlertSettings::from(value), settings);

    // How a condition is written in a line, and said.
    let texts = |kind: Kind, typed: &str| {
        let condition = Condition::new(kind, typed, Span::FourHours).unwrap();
        (condition.short(), condition.said())
    };
    for (kind, typed, short, said) in [
        (Kind::Above, "62000.5", "≥ 62,000.5", "above 62,000.5"),
        (Kind::Below, "0.000123", "≤ 0.000123", "below 0.000123"),
        (Kind::Rise, "5", "↑ 5% / 4h", "up 5% in 4h"),
        (Kind::Fall, "2.5", "↓ 2.5% / 4h", "down 2.5% in 4h"),
        (
            Kind::FundingAbove,
            "0.02",
            "Fund ≥ 0.02%",
            "funding above 0.02%",
        ),
        (
            Kind::FundingBelow,
            "-0.01",
            "Fund ≤ -0.01%",
            "funding below -0.01%",
        ),
    ] {
        assert_eq!(texts(kind, typed), (short.to_owned(), said.to_owned()));
    }

    // What cannot be kept, and why.
    for (kind, typed, refused) in [
        (Kind::Above, "", Refused::NoNumber),
        (Kind::Above, "abc", Refused::NoNumber),
        (Kind::Above, "1,5", Refused::NoNumber),
        (Kind::Above, "1.2.3", Refused::NoNumber),
        (Kind::Above, "1e5", Refused::NoNumber),
        (Kind::Below, "0", Refused::NotPositive),
        (Kind::Rise, "-5", Refused::NotPositive),
    ] {
        assert_eq!(
            Condition::new(kind, typed, Span::Hour),
            Err(refused),
            "{typed}"
        );
    }
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..btc()
    };
    let funding = condition(Kind::FundingBelow, "-0.01");
    assert_eq!(
        defaults.clone().adding(spot.clone(), funding.clone()),
        Err(Refused::NoFunding)
    );
    assert!(defaults.clone().adding(spot.clone(), above.clone()).is_ok());
    let mut full = defaults.clone();
    for _ in 0..MOST {
        full = full.adding(btc(), above.clone()).unwrap();
    }
    assert_eq!(full.adding(btc(), above.clone()), Err(Refused::Full));

    // A change keeps the alert's place and whether it is paused; one of an
    // alert that is gone adds it; × takes one out, and ids are not reused
    // while a later one is kept.
    let changed = settings
        .clone()
        .replacing(2, btc(), funding.clone())
        .unwrap();
    let second = changed.alert(2).unwrap();
    assert_eq!(
        (second.condition.kind(), second.paused),
        (Kind::FundingBelow, true)
    );
    assert_eq!(
        settings.clone().replacing(2, spot, funding.clone()),
        Err(Refused::NoFunding)
    );
    let added = settings.clone().replacing(9, btc(), funding).unwrap();
    assert_eq!(
        added
            .alerts()
            .iter()
            .map(|alert| alert.id)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let removed = added.without(1);
    assert_eq!(
        removed
            .alerts()
            .iter()
            .map(|alert| alert.id)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    assert!(!removed.clone().pausing(2, false).alert(2).unwrap().paused);
    assert_eq!(removed.clone().pausing(7, true), removed);

    // What cannot be read is dropped, alert by alert: no market, an
    // unknown kind, no level, a funding condition on a spot market, an id
    // kept already. A level saved as a number reads, and a move with no
    // window (or an unknown one) waits over an hour.
    let spot = serde_json::to_value(MarketSelection {
        kind: MarketType::Spot,
        ..btc()
    })
    .unwrap();
    let read = AlertSettings::from(json!({ "alerts": [
        null,
        "BTC",
        { "id": 1, "when": "above", "value": "1" },
        { "id": 1, "market": btc(), "when": "crosses", "value": "1" },
        { "id": 1, "market": btc(), "when": "above", "value": "soon" },
        { "id": 1, "market": btc(), "when": "above" },
        { "id": 1, "market": spot, "when": "funding-above", "value": "0.01" },
        { "id": -1, "market": btc(), "when": "above", "value": "1" },
        { "id": 4, "market": btc(), "when": "below", "value": 60000.5, "paused": "yes" },
        { "id": 4, "market": btc(), "when": "above", "value": "70000" },
        { "id": 6, "market": btc(), "when": "fall", "value": "3", "window": "1w" },
    ] }));
    let kept: Vec<(u32, String, bool)> = read
        .alerts()
        .iter()
        .map(|alert| (alert.id, alert.condition.short(), alert.paused))
        .collect();
    assert_eq!(
        kept,
        [
            (4, "≤ 60,000.5".to_owned(), false),
            (6, "↓ 3% / 1h".to_owned(), false),
        ]
    );
}

fn price(price: f64) -> Reading {
    Reading {
        price: Some(price),
        funding: None,
    }
}

fn funding(percent: f64) -> Reading {
    Reading {
        price: None,
        funding: Some(percent),
    }
}

/// How far `track`'s last reading was from firing it.
fn gap(track: &Track) -> f64 {
    match track.gauge().expect("a reading with a figure").gap {
        Gap::Price(share) => share,
        Gap::Funding(points) => points,
    }
}

#[test]
fn an_alert_fires_on_a_crossing_once_and_is_armed_again_when_the_price_comes_back() {
    let above = condition(Kind::Above, "100");
    let mut track = Track::new(&above);
    assert_eq!(track.phase(), Phase::Waiting);
    // A reading with no price says nothing.
    assert!(!track.take(&above, Reading::default(), 0.0));
    assert!(!track.take(&above, funding(0.01), 0.0));
    assert_eq!((track.phase(), track.gauge()), (Phase::Waiting, None));

    // Short of its level it is armed, and says how far it has to go.
    assert!(!track.take(&above, price(80.0), 1.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!((gap(&track) - 0.25).abs() < 1e-12);
    assert!(!track.take(&above, price(99.99), 2.0));
    assert_eq!(track.phase(), Phase::Armed);

    // The crossing fires it: at its level counts.
    assert!(track.take(&above, price(100.0), 3.0));
    assert_eq!(track.phase(), Phase::Triggered);
    // It does not fire again while the price stays past the level,
    for (at, past) in [100.0, 101.0, 250.0, 100.01].into_iter().enumerate() {
        assert!(!track.take(&above, price(past), 4.0 + at as f64), "{past}");
        assert_eq!(track.phase(), Phase::Triggered);
    }
    assert!(gap(&track) < 0.0);
    // nor when it dips under it by less than the margin and comes back: a
    // price resting on its level tells once.
    let margin = 100.0 * (1.0 - REARM_BAND);
    assert!(!track.take(&above, price(margin + 0.01), 10.0));
    assert_eq!(track.phase(), Phase::Triggered);
    assert!(!track.take(&above, price(100.5), 11.0));
    assert_eq!(track.phase(), Phase::Triggered);
    // A stream that stops changes nothing.
    assert!(!track.take(&above, Reading::default(), 12.0));
    assert_eq!((track.phase(), track.gauge()), (Phase::Triggered, None));

    // Back under the level by the margin, it is armed again, and the next
    // crossing fires it again.
    assert!(!track.take(&above, price(margin - 0.01), 13.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!(track.take(&above, price(100.3), 14.0));
    assert_eq!(track.phase(), Phase::Triggered);
    assert!(!track.take(&above, price(100.3), 15.0));
}

#[test]
fn a_level_already_passed_is_not_told_until_the_price_has_come_back_and_crossed_it() {
    // The price is under the level the alert waits for it to fall to when
    // the alert is first read: there was no crossing to tell of.
    let below = condition(Kind::Below, "100");
    let mut track = Track::new(&below);
    assert!(!track.take(&below, price(90.0), 0.0));
    assert_eq!(track.phase(), Phase::Past);
    assert!(!track.take(&below, price(50.0), 1.0));
    assert!(!track.take(&below, price(100.0), 2.0));
    assert!(!track.take(&below, price(100.05), 3.0));
    assert_eq!(track.phase(), Phase::Past);
    // Over it by the margin: armed. Then the fall to it fires.
    assert!(!track.take(&below, price(100.2), 4.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!(gap(&track) < 0.0);
    assert!(!track.take(&below, price(100.01), 5.0));
    assert!(track.take(&below, price(99.9), 6.0));
    assert_eq!(track.phase(), Phase::Triggered);
    assert!(!track.take(&below, price(99.0), 7.0));
    assert!(!track.take(&below, price(100.2), 8.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!(track.take(&below, price(100.0), 9.0));
}

#[test]
fn a_move_is_measured_from_the_windows_low_or_high_as_the_alert_has_read_it() {
    const MINUTE: f64 = 60_000.0;
    // Five percent over the lowest price of the last five minutes.
    let rise = Condition::new(Kind::Rise, "5", Span::FiveMinutes).unwrap();
    let mut track = Track::new(&rise);
    assert!(!track.take(&rise, price(102.0), 0.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!((gap(&track) - 0.05).abs() < 1e-12);
    // A lower price is what a rise is measured from.
    assert!(!track.take(&rise, price(100.0), MINUTE));
    assert!(!track.take(&rise, price(104.9), 2.0 * MINUTE));
    assert!(track.take(&rise, price(105.1), 3.0 * MINUTE));
    assert_eq!(track.gauge().unwrap().from, Some(100.0));
    // No more while it stays up; armed again once half of it is given
    // back, and told again when it is made again.
    assert!(!track.take(&rise, price(108.0), 3.1 * MINUTE));
    assert!(!track.take(&rise, price(103.0), 3.2 * MINUTE));
    assert_eq!(track.phase(), Phase::Triggered);
    assert!(!track.take(&rise, price(102.0), 3.3 * MINUTE));
    assert_eq!(track.phase(), Phase::Armed);
    assert!(track.take(&rise, price(105.5), 3.4 * MINUTE));

    // What is older than the window is forgotten: the low of 100 was read
    // more than five minutes before, so 104 is where the rise starts.
    let mut track = Track::new(&rise);
    assert!(!track.take(&rise, price(100.0), 0.0));
    assert!(!track.take(&rise, price(104.0), 6.0 * MINUTE));
    assert!(!track.take(&rise, price(106.0), 7.0 * MINUTE));
    assert_eq!(track.gauge().unwrap().from, Some(104.0));
    assert!(track.take(&rise, price(109.5), 8.0 * MINUTE));

    // A fall, from the highest.
    let fall = Condition::new(Kind::Fall, "10", Span::Hour).unwrap();
    let mut track = Track::new(&fall);
    assert!(!track.take(&fall, price(190.0), 0.0));
    assert!(!track.take(&fall, price(200.0), MINUTE));
    assert!(!track.take(&fall, price(181.0), 2.0 * MINUTE));
    assert!((gap(&track) + 1.0 / 181.0).abs() < 1e-12);
    assert!(track.take(&fall, price(179.0), 3.0 * MINUTE));
    assert_eq!(track.gauge().unwrap().from, Some(200.0));
    assert!(!track.take(&fall, price(150.0), 4.0 * MINUTE));
}

#[test]
fn a_funding_alert_reads_the_rate_and_fires_on_its_crossing() {
    let above = condition(Kind::FundingAbove, "0.02");
    let mut track = Track::new(&above);
    // A price is nothing to it.
    assert!(!track.take(&above, price(60_000.0), 0.0));
    assert_eq!(track.phase(), Phase::Waiting);
    assert!(!track.take(&above, funding(0.01), 1.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!((gap(&track) - 0.01).abs() < 1e-12);
    assert!(track.take(&above, funding(0.02), 2.0));
    assert!(!track.take(&above, funding(0.05), 3.0));
    assert!(!track.take(&above, funding(0.019), 4.0));
    assert_eq!(track.phase(), Phase::Armed);
    assert!(track.take(&above, funding(0.021), 5.0));

    // A level under zero, crossed downward.
    let below = condition(Kind::FundingBelow, "-0.01");
    let mut track = Track::new(&below);
    assert!(!track.take(&below, funding(0.0), 0.0));
    assert!(track.take(&below, funding(-0.0125), 1.0));
    assert!(!track.take(&below, funding(-0.02), 2.0));
}

/// What `engine` answers to its markets' statistics saying `price` and
/// `funding` at `now_ms`.
fn hear(engine: &mut Engine, price: f64, funding: f64, now_ms: f64) -> Vec<Notice> {
    engine.hear_statistics(|_| (Some(price), Some(funding)), now_ms)
}

fn shown(rows: &[Row]) -> Vec<(State, &str)> {
    rows.iter()
        .map(|row| (row.state, row.gap.as_str()))
        .collect()
}

#[test]
fn the_session_tells_of_each_alert_that_fires_and_starts_over_one_that_changed() {
    let settings = AlertSettings::default()
        .adding(btc(), condition(Kind::Above, "62000"))
        .unwrap()
        .adding(btc(), condition(Kind::FundingAbove, "0.02"))
        .unwrap();
    let mut engine = Engine::default();
    assert!(engine.sync(settings.alerts()));
    assert!(!engine.sync(settings.alerts()));
    assert_eq!(
        shown(&engine.rows()),
        [(State::Waiting, NONE), (State::Waiting, NONE)]
    );

    // Short of both levels: armed, with how far each has to go.
    assert!(hear(&mut engine, 61_000.0, 0.01, 0.0).is_empty());
    let rows = engine.rows();
    assert_eq!(
        shown(&rows),
        [(State::Armed, "+1.64%"), (State::Armed, "+0.0100%")]
    );
    assert_eq!(
        (rows[0].short.as_str(), rows[0].said.as_str()),
        ("≥ 62,000", "above 62,000")
    );
    assert_eq!(
        rows[0].reads,
        "Bybit BTC/USDT PERP USDT-M is at 61,000. Armed."
    );
    assert_eq!(
        rows[1].reads,
        "Bybit BTC/USDT PERP USDT-M funding is 0.01% per 8h. Armed."
    );

    // The price crosses: one notification, in words, from the widget.
    assert_eq!(
        hear(&mut engine, 62_010.5, 0.01, 1_000.0),
        [Notice::new(Level::Warning, "BTC/USDT above 62,000")
            .body("Bybit BTC/USDT PERP USDT-M is at 62,010.5.")
            .origin("Price Alerts")]
    );
    assert_eq!(
        shown(&engine.rows()),
        [(State::Triggered, "-0.02%"), (State::Armed, "+0.0100%")]
    );
    // Nothing more while it stays there; then the funding crosses.
    assert!(hear(&mut engine, 62_500.0, 0.01, 2_000.0).is_empty());
    assert_eq!(
        hear(&mut engine, 62_500.0, 0.025, 3_000.0),
        [Notice::new(Level::Warning, "BTC/USDT funding above 0.02%")
            .body("Bybit BTC/USDT PERP USDT-M funding is 0.025% per 8h.")
            .origin("Price Alerts")]
    );
    assert!(hear(&mut engine, 62_500.0, 0.025, 4_000.0).is_empty());

    // A paused alert reads nothing; run again, it starts over: the price
    // is past its level, so it waits for it to come back.
    let paused = settings.clone().pausing(1, true);
    assert!(engine.sync(paused.alerts()));
    assert!(hear(&mut engine, 61_000.0, 0.025, 5_000.0).is_empty());
    assert_eq!(
        shown(&engine.rows()),
        [(State::Paused, NONE), (State::Triggered, "-0.0050%")]
    );
    assert!(engine.sync(settings.alerts()));
    assert!(hear(&mut engine, 63_000.0, 0.025, 6_000.0).is_empty());
    assert_eq!(engine.rows()[0].state, State::Past);
    assert!(hear(&mut engine, 61_000.0, 0.025, 7_000.0).is_empty());
    assert_eq!(hear(&mut engine, 62_000.0, 0.025, 8_000.0).len(), 1);

    // A changed alert starts over too, and its line is another line; the
    // other keeps where it was.
    let before = engine.rows();
    let changed = settings
        .clone()
        .replacing(1, btc(), condition(Kind::Below, "60000"))
        .unwrap();
    assert!(engine.sync(changed.alerts()));
    assert!(hear(&mut engine, 62_000.0, 0.025, 9_000.0).is_empty());
    let rows = engine.rows();
    assert_eq!(
        shown(&rows),
        [(State::Armed, "-3.23%"), (State::Triggered, "-0.0050%")]
    );
    assert_ne!(rows[0].key, before[0].key);
    assert_eq!(rows[1].key, before[1].key);
    assert_eq!(
        hear(&mut engine, 59_990.0, 0.025, 10_000.0)[0].title,
        "BTC/USDT below 60,000"
    );

    // A deleted alert is gone, and one added later with its id is new.
    assert!(engine.sync(changed.clone().without(1).alerts()));
    assert_eq!(engine.rows().len(), 1);
    assert!(engine.sync(changed.alerts()));
    assert!(hear(&mut engine, 59_000.0, 0.025, 11_000.0).is_empty());
    assert_eq!(engine.rows()[0].state, State::Past);

    // A move says what it was measured from.
    let moved = AlertSettings::default()
        .adding(
            btc(),
            Condition::new(Kind::Fall, "2", Span::FifteenMinutes).unwrap(),
        )
        .unwrap();
    let mut engine = Engine::default();
    engine.sync(moved.alerts());
    assert!(hear(&mut engine, 60_000.0, 0.0, 0.0).is_empty());
    assert_eq!(shown(&engine.rows()), [(State::Armed, "-2.00%")]);
    assert_eq!(
        hear(&mut engine, 58_500.0, 0.0, 60_000.0),
        [Notice::new(Level::Warning, "BTC/USDT down 2% in 15m")
            .body(
                "Bybit BTC/USDT PERP USDT-M is at 58,500, 2.50% below its high of the last 15m (60,000)."
            )
            .origin("Price Alerts")]
    );
}

#[test]
fn a_live_price_is_read_where_an_exchange_streams_it_and_believed_while_it_agrees() {
    let eth = perp("hyperliquid", "ETH", "USDC");
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..eth.clone()
    };
    let settings = AlertSettings::default()
        .adding(eth.clone(), condition(Kind::Above, "3100"))
        .unwrap()
        .adding(eth.clone(), condition(Kind::Below, "2900"))
        .unwrap()
        .adding(eth.clone(), condition(Kind::FundingAbove, "0.02"))
        .unwrap()
        .adding(spot, condition(Kind::Above, "3100"))
        .unwrap()
        .adding(btc(), condition(Kind::Above, "62000"))
        .unwrap();
    // One hold per instrument, for the running alerts on a perpetual's
    // price: not for its funding, and not for a spot market.
    let ether: Instrument = ("hyperliquid".to_owned(), "ETH".to_owned());
    let bitcoin: Instrument = ("bybit".to_owned(), "BTC".to_owned());
    assert_eq!(instruments(settings.alerts()), [ether.clone(), bitcoin]);
    let funding_only = settings.clone().pausing(1, true).pausing(2, true);
    assert_eq!(instruments(funding_only.alerts()).len(), 1);

    // With no statistics yet the live price is the price.
    let mut engine = Engine::default();
    engine.sync(settings.alerts());
    assert!(engine.hear_live(&ether, Some(3_000.0), 0.0).is_empty());
    let states =
        |engine: &Engine| -> Vec<State> { engine.rows().iter().map(|row| row.state).collect() };
    assert_eq!(
        states(&engine),
        [
            State::Armed,
            State::Armed,
            State::Waiting,
            State::Waiting,
            State::Waiting
        ]
    );
    let fired = engine.hear_live(&ether, Some(3_101.0), 1.0);
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].title, "ETH/USDC above 3,100");
    assert!(engine.hear_live(&ether, Some(3_102.0), 2.0).is_empty());

    // One far from what the statistics say is another instrument's: the
    // statistics are believed, and nothing fires on it.
    let mut engine = Engine::default();
    engine.sync(settings.alerts());
    assert!(
        engine
            .hear_statistics(|_| (Some(3_000.0), None), 0.0)
            .is_empty()
    );
    assert!(engine.hear_live(&ether, Some(4_000.0), 1.0).is_empty());
    assert_eq!(engine.rows()[0].gap, "+3.33%");
    assert!(engine.hear_live(&ether, Some(3_050.0), 2.0).is_empty());
    assert_eq!(engine.rows()[0].gap, "+1.64%");
    // A stream that says no price any more leaves the statistics'.
    assert!(engine.hear_live(&ether, None, 3.0).is_empty());
    assert_eq!(engine.rows()[0].gap, "+3.33%");
    assert_eq!(engine.hear_live(&ether, Some(3_100.0), 4.0).len(), 1);
}

/// What a stubbed exchange supports: catalogs, and statistics of its
/// perpetuals' prices and funding, polled every `poll_ms`.
fn stub_exchange(id: &str, poll_ms: u64) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let supported = json!({ "state": "supported" });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": {
                "funding": supported,
                "lastPrice": supported,
                "markPrice": supported,
            } },
            "pollIntervalMs": poll_ms,
            "staleAfterMs": 60000,
        },
    })
}

/// Bybit's BTC/USDT perpetual's statistics, received at `received`: the
/// last price when there is one, its mark, and its funding.
fn stub_snapshot(last: Option<f64>, mark: f64, received: f64) -> Value {
    let priced = |amount: f64| {
        json!({
            "state": "available",
            "value": { "amount": amount.to_string(), "baseAsset": "BTC", "quoteAsset": "USDT" },
            "receivedTimestamp": received,
        })
    };
    let mut market = catalog_row("bybit", "BTC", "USDT", "perp");
    market["fields"] = json!({
        "markPrice": priced(mark),
        "funding": {
            "state": "available",
            "value": {
                "rate": "0.0001",
                "equivalents": { "eightHourPercent": "0.0125" },
                "paymentIntervalMs": 28_800_000,
            },
            "receivedTimestamp": received,
        },
    });
    if let Some(last) = last {
        market["fields"]["lastPrice"] = priced(last);
    }
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": 1, "enumerationComplete": true },
        "markets": [market],
    })
}

/// Bybit's feed holding `snapshot`, with `error` from its latest refresh.
fn snaps(snapshot: Value, error: Option<ApiError>) -> Vec<FeedSnap> {
    let capabilities: Capabilities =
        serde_json::from_value(json!({ "exchanges": [stub_exchange("bybit", 5_000)] })).unwrap();
    let fields = [
        StatsFieldName::Funding,
        StatsFieldName::LastPrice,
        StatsFieldName::MarkPrice,
    ];
    let snapshot: Rc<StatsSnapshot> = Rc::new(serde_json::from_value(snapshot).unwrap());
    stats_scopes(&capabilities, &[Product::Perp], &fields)
        .into_iter()
        .map(|scope| FeedSnap::new(Rc::new(scope), Some(snapshot.clone()), error.clone()))
        .collect()
}

#[test]
fn a_market_reads_its_statistics_last_price_or_mark_while_they_are_fresh() {
    const AT: f64 = 1_700_000_000_000.0;
    let fresh = snaps(stub_snapshot(Some(61_000.5), 61_002.0, AT), None);
    assert!(!fresh.is_empty());
    assert_eq!(
        quoted(&fresh, &btc(), AT + 1_000.0),
        (Some(61_000.5), Some(0.0125))
    );
    // Its mark, where the exchange says no last price.
    let marked = snaps(stub_snapshot(None, 61_002.0, AT), None);
    assert_eq!(quoted(&marked, &btc(), AT).0, Some(61_002.0));
    // A market the statistics do not list, or one with no catalog id.
    assert_eq!(
        quoted(&fresh, &perp("bybit", "ETH", "USDT"), AT),
        (None, None)
    );
    let unlisted = MarketSelection {
        market_id: None,
        ..btc()
    };
    assert_eq!(quoted(&fresh, &unlisted, AT), (None, None));
    // Past its exchange's freshness window, or after a refresh failed, a
    // figure is not what the market reads now.
    assert_eq!(quoted(&fresh, &btc(), AT + 60_000.0), (None, None));
    let failed = snaps(
        stub_snapshot(Some(61_000.5), 61_002.0, AT),
        Some(ApiError::network("offline")),
    );
    assert_eq!(quoted(&failed, &btc(), AT + 1_000.0), (None, None));
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";
/// What the stubbed statistics say Bybit's BTC/USDT last traded at.
static PRICE: AtomicU64 = AtomicU64::new(60_000);

/// A workspace of one Price Alerts widget with no alert, under the app's
/// notification center and data services as the shell provides them, and
/// what the center was last told.
#[component]
fn Harness() -> impl IntoElement {
    let center = Notifications::provide();
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::PriceAlerts);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let told = text(move || {
        let history = center.history();
        match history.first() {
            Some(posted) => format!(
                "told {}: {} | {} | {}",
                history.len(),
                posted.notice.title,
                posted.notice.body.as_deref().unwrap_or_default(),
                posted.notice.origin.as_deref().unwrap_or_default()
            ),
            None => "told 0".to_owned(),
        }
    });
    view()
        .size_full()
        .flex_col()
        .child(told)
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// Answers the stubbed Ferris's `POST`s: Bybit's catalog, and its
/// statistics received a second ago at [`PRICE`].
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let bybit = body["exchange"].as_str() == Some("bybit");
    let answer = if request.url.ends_with("/v1/fetchMarkets") && bybit {
        json!([
            catalog_row("bybit", "BTC", "USDT", "perp"),
            catalog_row("bybit", "ETH", "USDT", "perp"),
        ])
    } else if request.url.ends_with("/v1/fetchMarketStats") && bybit {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        let price = PRICE.load(Ordering::Relaxed) as f64;
        stub_snapshot(Some(price), price, now - 1_000.0)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// Where a view with a test id is laid out.
fn bounds(app: &Headless, test_id: &str) -> Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"))
        .bounds
}

#[test]
fn an_alert_is_set_fires_into_the_notification_center_and_is_paused_and_deleted() {
    let capabilities = json!({ "exchanges": [stub_exchange("bybit", 200)] });
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities).expect("the capabilities are JSON");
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

    // No alert yet: the form, the line that says so, and what an alert
    // cannot do.
    app.wait_for("No alerts").unwrap();
    for shown in [
        "Select market",
        "Price above",
        "Add",
        "Alerts run while this widget is in the workspace and Lattice is open.",
        "told 0",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    // Nothing is polled for no alert.
    let polled = |network: &StubNetwork| {
        network
            .requests()
            .into_iter()
            .filter(|request| request.url.ends_with("/v1/fetchMarketStats"))
            .filter_map(|request| match &request.body {
                HttpBody::Bytes(bytes) => serde_json::from_slice::<Value>(bytes).ok(),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(polled(&network).is_empty());

    // What cannot be kept says why: no market, then no level.
    app.press("id:price-alerts-add").unwrap();
    app.wait_for("Select a market first.").unwrap();
    app.press("id:price-alerts-market").unwrap();
    app.wait_for("id:market-picker").unwrap();
    app.wait_for("Bybit BTC/USDT PERP USDT-M").unwrap();
    app.press("Bybit BTC/USDT PERP USDT-M").unwrap();
    app.wait_for_gone("id:market-picker", WAIT).unwrap();
    app.wait_for("label:Change market: Bybit BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("Select a market first.", WAIT).unwrap();
    app.type_text("id:price-alerts-level", "\n").unwrap();
    app.wait_for("Enter the level as a plain number, like 62000 or 0.5.")
        .unwrap();

    // An alert above the price: armed, with how far the price has to go.
    app.type_text("id:price-alerts-level", "61000\n").unwrap();
    app.wait_for("≥ 61,000").unwrap();
    app.wait_for_gone("No alerts", WAIT).unwrap();
    // (A tag is written in capitals.)
    app.wait_for("ARMED").unwrap();
    app.wait_for("+1.67%").unwrap();
    for title in ["MARKET", "WHEN", "TO GO", "STATE"] {
        assert!(app.shows(title), "{title}");
    }
    assert!(app.shows("told 0"));
    // Its exchange's perpetuals are polled, for the prices alone.
    let asked = polled(&network);
    assert!(!asked.is_empty());
    assert!(
        asked
            .iter()
            .all(|body| body["fields"] == json!(["lastPrice", "markPrice"]))
    );

    // A line fills the pane: what the alert is, then the two square cells.
    let pane = bounds(&app, "price-alerts");
    let line = bounds(&app, "price-alerts-alert-1");
    let pause = bounds(&app, "price-alerts-pause-1");
    let delete = bounds(&app, "price-alerts-delete-1");
    let right = |bounds: &Bounds<Points>| bounds.origin.x.0 + bounds.size.width.0;
    assert!((line.origin.x.0 - pane.origin.x.0).abs() < 0.5, "{line:?}");
    assert!((right(&line) - pause.origin.x.0).abs() < 0.5, "{line:?}");
    assert!((right(&pause) - delete.origin.x.0).abs() < 0.5, "{pause:?}");
    assert!((right(&delete) - right(&pane)).abs() < 0.5, "{delete:?}");
    for cell in [&pause, &delete] {
        assert!((cell.size.width.0 - 30.0).abs() < 0.5, "{cell:?}");
        assert!((cell.size.height.0 - 30.0).abs() < 0.5, "{cell:?}");
    }
    let market = bounds(&app, "price-alerts-market");
    let level = bounds(&app, "price-alerts-level");
    assert!((market.size.height.0 - 36.0).abs() < 0.5, "{market:?}");
    assert!((level.size.height.0 - 36.0).abs() < 0.5, "{level:?}");
    assert!(
        (market.origin.x.0 - pane.origin.x.0).abs() < 0.5,
        "{market:?}"
    );

    // The price crosses the level: the center is told, once, however many
    // polls find it there.
    PRICE.store(62_000, Ordering::Relaxed);
    app.wait_for("TRIGGERED").unwrap();
    app.wait_for(
        "told 1: BTC/USDT above 61,000 | Bybit BTC/USDT PERP USDT-M is at 62,000. | Price Alerts",
    )
    .unwrap();
    app.wait(Duration::from_millis(700)).unwrap();
    assert!(app.shows("TRIGGERED"));
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.starts_with("told 1:"))
    );

    // Paused, it reads nothing; run again past its level, it waits for the
    // price to come back and tells nothing.
    app.press("id:price-alerts-pause-1").unwrap();
    app.wait_for("PAUSED").unwrap();
    app.wait_for("label:Resume alert: Bybit BTC/USDT PERP USDT-M above 61,000")
        .unwrap();
    app.press("id:price-alerts-pause-1").unwrap();
    app.wait_for("PAST").unwrap();
    // Back under it: armed again. Over it again: told again.
    PRICE.store(60_000, Ordering::Relaxed);
    app.wait_for("ARMED").unwrap();
    // The window is minimized meanwhile: it is told all the same, and only
    // the widget's line waits until somebody can see it.
    app.set_environment("the window is minimized", |env| {
        env.lifecycle = Lifecycle::Background;
    })
    .unwrap();
    app.wait(Duration::from_secs(3)).unwrap();
    PRICE.store(61_500, Ordering::Relaxed);
    app.wait_until("the second notification", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.starts_with("told 2:"))
    })
    .unwrap();
    assert!(app.shows("ARMED"));
    app.set_environment("the window is back", |env| {
        env.lifecycle = Lifecycle::Active;
    })
    .unwrap();
    app.wait_for("TRIGGERED").unwrap();

    // A narrow pane keeps the line's cells whole and in it.
    app.set_viewport(Size::new(px(320.0), px(500.0))).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    let pane = bounds(&app, "price-alerts");
    let gap = bounds(&app, "price-alerts-gap-1");
    let pause = bounds(&app, "price-alerts-pause-1");
    let delete = bounds(&app, "price-alerts-delete-1");
    assert!(right(&gap) <= pause.origin.x.0 + 0.5, "{gap:?}");
    assert!((right(&delete) - right(&pane)).abs() < 0.5, "{delete:?}");
    assert!((pause.size.width.0 - 30.0).abs() < 0.5, "{pause:?}");

    // × deletes it.
    app.press("id:price-alerts-delete-1").unwrap();
    app.wait_for("No alerts").unwrap();
    assert!(!app.shows("≥ 61,000"));
}
