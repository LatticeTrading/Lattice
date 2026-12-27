//! How bars are made of what an exchange has, and that over a Ferris that is
//! not there: its HTTP is the test's stub network and its WebSocket a
//! scripted one, on a clock only the test moves.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{storage::Storage, time::Clock};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubRoute};
use serde_json::{Value, json};

use super::*;
use crate::{
    data::{DataServices, ferris::FerrisConfig, net::ScriptedSocket},
    format::civil_days,
    widgets::common::ferris_bench::{FERRIS, answer},
};

fn named(name: &str) -> Timeframe {
    Timeframe::parse(name).unwrap_or_else(|| panic!("{name}"))
}

/// Unix seconds of a day and a minute of it.
fn at(year: i64, month: i64, day: i64, minute: i64) -> f64 {
    (civil_days(year, month, day) * 86_400 + minute * 60) as f64
}

/// The minutes from `from` to before `to`, each opening at its number and
/// closing half above it, one traded, without those `missing` says.
fn minutes(from: f64, to: f64, missing: impl Fn(f64) -> bool) -> Vec<Candle> {
    let count = ((to - from) / 60.0) as usize;
    let bar = |number: usize| {
        let open = number as f64;
        Candle {
            time: from + open * 60.0,
            open,
            high: open + 1.0,
            low: open - 1.0,
            close: open + 0.5,
            volume: Some(1.0),
        }
    };
    let bars = (0..count).map(bar);
    bars.filter(|bar| !missing(bar.time)).collect()
}

fn folded(bars: &[Candle], timeframe: &str, whole: bool) -> Vec<Candle> {
    let mut into = Vec::new();
    fold(bars, named(timeframe), whole, &mut into);
    into
}

#[test]
fn minutes_fold_into_three_and_seven_over_a_gap() {
    let midnight = at(2026, 12, 27, 0);
    // The minutes from 00:04 to 00:12 are missing, all of the bars of 3m
    // that opened at 00:06 and 00:09 among them.
    let gap = |time: f64| (midnight + 240.0..midnight + 780.0).contains(&time);
    let bars = minutes(midnight, midnight + 1_200.0, gap);
    let bar = |minute: f64, open: f64, last: f64, count: f64| Candle {
        time: midnight + minute * 60.0,
        open,
        high: last + 1.0,
        low: open - 1.0,
        close: last + 0.5,
        volume: Some(count),
    };
    assert_eq!(
        folded(&bars, "3m", false),
        [
            bar(0.0, 0.0, 2.0, 3.0),
            bar(3.0, 3.0, 3.0, 1.0),
            // Opened while nothing traded: at its place all the same.
            bar(12.0, 13.0, 14.0, 2.0),
            bar(15.0, 15.0, 17.0, 3.0),
            bar(18.0, 18.0, 19.0, 2.0),
        ]
    );
    assert_eq!(
        folded(&bars, "7m", false),
        [
            bar(0.0, 0.0, 3.0, 4.0),
            bar(7.0, 13.0, 13.0, 1.0),
            bar(14.0, 14.0, 19.0, 6.0),
        ]
    );
}

#[test]
fn seven_minutes_begin_again_each_day() {
    let bars = minutes(at(2026, 12, 26, 1_428), at(2026, 12, 27, 8), |_| false);
    let made = folded(&bars, "7m", false);
    let opened: Vec<f64> = made.iter().map(|bar| bar.time).collect();
    assert_eq!(
        opened,
        [
            at(2026, 12, 26, 1_428),
            at(2026, 12, 26, 1_435),
            at(2026, 12, 27, 0),
            at(2026, 12, 27, 7),
        ]
    );
    // The day's last is five minutes long.
    assert_eq!(made[1].volume, Some(5.0));
}

#[test]
fn minutes_fold_into_weeks_from_monday_and_months_over_a_gap() {
    // From Monday 23 November 2026 to Sunday 3 January 2027, without the
    // week of 7 December and the first hours of the year.
    let (from, to) = (at(2026, 11, 23, 0), at(2027, 1, 3, 0));
    let gap = |time: f64| {
        (at(2026, 12, 7, 0)..at(2026, 12, 14, 0)).contains(&time)
            || (at(2027, 1, 1, 0)..at(2027, 1, 1, 300)).contains(&time)
    };
    let bars = minutes(from, to, gap);
    let number = |time: f64| (time - from) / 60.0;

    let weeks = folded(&bars, "1w", false);
    let opened: Vec<f64> = weeks.iter().map(|bar| bar.time).collect();
    assert_eq!(
        opened,
        [
            at(2026, 11, 23, 0),
            at(2026, 11, 30, 0),
            at(2026, 12, 14, 0),
            at(2026, 12, 21, 0),
            at(2026, 12, 28, 0),
        ]
    );
    assert_eq!(weeks[1].open, number(at(2026, 11, 30, 0)));
    assert_eq!(weeks[1].close, number(at(2026, 12, 7, 0)) - 0.5);
    assert_eq!(weeks[1].volume, Some(7.0 * 1_440.0));

    // November's beginning is not there: it is left out until it is, or
    // until there is nothing older.
    let months = folded(&bars, "1M", false);
    let opened: Vec<f64> = months.iter().map(|bar| bar.time).collect();
    assert_eq!(opened, [at(2026, 12, 1, 0), at(2027, 1, 1, 0)]);
    assert_eq!(months[0].open, number(at(2026, 12, 1, 0)));
    assert_eq!(months[0].high, number(at(2027, 1, 1, 0)));
    assert_eq!(months[0].volume, Some(24.0 * 1_440.0));
    assert_eq!(months[1].open, number(at(2027, 1, 1, 300)));
    let whole = folded(&bars, "1M", true);
    assert_eq!(whole.len(), 3);
    assert_eq!(whole[0].time, at(2026, 11, 1, 0));
}

#[test]
fn a_volume_one_bar_does_not_say_is_not_known_of_the_sum() {
    let mut bars = minutes(0.0, 360.0, |_| false);
    bars[1].volume = None;
    let volumes: Vec<_> = folded(&bars, "3m", false)
        .iter()
        .map(|bar| bar.volume)
        .collect();
    assert_eq!(volumes, [None, Some(3.0)]);
}

/// An exchange's capabilities: what its history and its stream of candles
/// list, if anything is said of it, whether it streams candles, and trades.
fn exchange(history: Value, stream: Value, candles: bool, trades: bool) -> Value {
    let feature = |supported: bool, timeframes: &Value| {
        let state = if supported {
            "supported"
        } else {
            "unsupported"
        };
        let products = if supported { &["perp"][..] } else { &[] };
        let mut feature = json!({ "state": state, "supportedProducts": products });
        if !timeframes.is_null() {
            feature["timeframes"] = json!({ "perp": timeframes });
        }
        feature
    };
    json!({ "exchanges": [{ "exchange": "lighterxyz", "features": {
        "fetchOhlcv": feature(true, &history),
        "fetchTrades": feature(true, &Value::Null),
        "realtime": {
            "ohlcv": feature(candles, &stream),
            "trades": feature(trades, &Value::Null),
        },
    } }] })
}

/// Lighter's as it is: history, no stream of candles, and trades.
fn lighter() -> Value {
    let listed = json!(["1m", "5m", "15m", "30m", "1h", "4h", "12h", "1d"]);
    exchange(listed, Value::Null, false, true)
}

fn market() -> MarketSelection {
    MarketSelection {
        exchange: "lighterxyz".to_owned(),
        symbol: "BTC/USDC".to_owned(),
        request_symbol: "BTC".to_owned(),
        quote: "USDC".to_owned(),
        market_id: Some("1".to_owned()),
        ..MarketSelection::bybit_btc_usdt()
    }
}

#[test]
fn a_timeframe_is_the_exchanges_own_or_made_of_the_largest_that_divides_it() {
    let of = |document: &Value, timeframe: &str| {
        let document: Capabilities = serde_json::from_value(document.clone()).expect("read");
        let recipe = Recipe::of(&document, &market(), named(timeframe));
        (recipe.base.to_string(), recipe.live)
    };
    let made = |base: &str, live: Live| (base.to_owned(), live);
    let listed = json!([
        "1s", "1m", "3m", "5m", "15m", "1h", "4h", "1d", "3d", "1w", "1M"
    ]);
    let all = exchange(listed.clone(), listed, true, true);
    for (timeframe, base) in [
        ("3m", "3m"),
        ("7m", "1m"),
        ("45m", "15m"),
        ("2h", "1h"),
        ("5h", "1h"),
        ("8h", "4h"),
        ("10s", "1s"),
        // On one grid whatever the exchange has.
        ("1d", "1d"),
        ("3d", "1d"),
        ("1w", "1d"),
        ("1M", "1d"),
    ] {
        assert_eq!(
            of(&all, timeframe),
            made(base, Live::Candles),
            "{timeframe}"
        );
    }

    // What only its history has is no use live.
    let some = exchange(json!(["1m", "3m", "1h"]), json!(["1m", "1h"]), true, true);
    assert_eq!(of(&some, "3m"), made("1m", Live::Candles));
    assert_eq!(of(&some, "1w"), made("1h", Live::Candles));

    // An older server says nothing: the seven of today.
    let silent = exchange(Value::Null, Value::Null, true, true);
    for (timeframe, base) in [("1m", "1m"), ("3m", "1m"), ("30m", "15m"), ("12h", "4h")] {
        assert_eq!(
            of(&silent, timeframe),
            made(base, Live::Candles),
            "{timeframe}"
        );
    }
    assert_eq!(of(&silent, "5s"), made("5s", Live::TradesAlone));
    let unknown = json!({ "exchanges": [] });
    assert_eq!(of(&unknown, "2h"), made("1h", Live::Candles));

    // Lighter streams no candles: its trades make the one forming.
    assert_eq!(of(&lighter(), "2h"), made("1h", Live::Trades));
    assert_eq!(of(&lighter(), "4h"), made("4h", Live::Trades));
    assert_eq!(of(&lighter(), "1w"), made("1d", Live::Trades));
    assert_eq!(of(&lighter(), "15s"), made("15s", Live::TradesAlone));
}

/// When every test begins: a day, 08:00 UTC, in Unix seconds.
const START: i64 = 1_800_000_000;
/// The storage key an app finds its stage by (the app and the test run on
/// different threads).
const RENDEZVOUS: &str = "lattice.test.made";

static STAGES: Mutex<Vec<Stage>> = Mutex::new(Vec::new());

/// The stubbed Ferris and what the app charts of it. Every clone is the same.
#[derive(Clone)]
struct Stage {
    timeframe: &'static str,
    socket: ScriptedSocket,
    api: Arc<Mutex<Api>>,
}

#[derive(Default)]
struct Api {
    capabilities: Value,
    /// When it is, in seconds since [`START`]: the exchange's newest bar is
    /// the one this is in.
    now: i64,
    /// The bodies of the requests for candles.
    asked: Vec<Value>,
}

/// The exchange's bar that opened at `time` (Unix seconds), a `step` long:
/// it opens at 100 and how many of them it is after [`START`].
fn given(time: i64, step: i64) -> Value {
    let open = 100.0 + ((time - START) / step) as f64;
    json!([time * 1_000, open, open + 1.0, open - 1.0, open + 0.5, 10.0])
}

impl Api {
    fn answer(&mut self, request: &HttpRequest, reply: StubReply) {
        let body: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        };
        let said = match request.url.rsplit('/').next().unwrap_or_default() {
            "capabilities" => self.capabilities.clone(),
            "fetchOHLCV" => {
                let step = named(body["timeframe"].as_str().unwrap_or_default()).seconds() as i64;
                let secs = |name: &str| body[name].as_i64().unwrap_or(0).div_euclid(1_000);
                let first = (secs("since") + step - 1).div_euclid(step);
                let last = secs("until").min(START + self.now).div_euclid(step);
                self.asked.push(body);
                let bars = (first..=last).take(1_000);
                bars.map(|bar| given(bar * step, step)).collect()
            }
            _ => json!([]),
        };
        answer(reply, 200, &said);
    }
}

/// Acknowledges what the app subscribes.
fn acknowledged(frame: &str) -> Vec<String> {
    let frame: Value = serde_json::from_str(frame).unwrap_or_default();
    if frame["op"] == "ping" {
        return vec![json!({ "type": "pong" }).to_string()];
    }
    let kind = format!("{}d", frame["op"].as_str().unwrap_or_default());
    let answer = json!({
        "type": kind, "op": frame["op"], "channel": frame["channel"], "topic": topic(&frame),
    });
    vec![answer.to_string()]
}

fn topic(frame: &Value) -> Value {
    json!({ "exchange": frame["exchange"], "symbol": frame["symbol"], "params": frame["params"] })
}

/// The market's candles, in text: the newest three, and how many there are.
#[component]
fn Charted() -> impl IntoElement {
    let id = Storage::get_item(RENDEZVOUS).expect("the test names its stage");
    let at: usize = id.parse().expect("a number");
    let stage = STAGES.lock().unwrap()[at].clone();
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "wss://ferris.test/v1/ws".to_owned(),
        transport: Some(stage.socket.transport()),
        ..FerrisConfig::production()
    });
    let told = signal(0_u64);
    let tell = move || told.update(|told| *told += 1);
    let feed = Rc::new(
        services
            .ferris
            .candles(&market(), named(stage.timeframe), tell),
    );
    let read = feed.clone();
    let newest = move || {
        told.get();
        read.with_candles(|bars| {
            let last = &bars[bars.len().saturating_sub(3)..];
            let bars = last.iter().map(|bar| {
                format!(
                    "{}:{}/{}/{}/{} x{}",
                    bar.time as i64 - START,
                    bar.open,
                    bar.high,
                    bar.low,
                    bar.close,
                    bar.volume.unwrap_or(f64::NAN)
                )
            });
            format!("bars {}.", bars.collect::<Vec<_>>().join(", "))
        })
    };
    let status = move || {
        told.get();
        format!(
            "{} kept, {} after, of trades {}, failed {}, catching up {}.",
            feed.with_candles(<[Candle]>::len),
            feed.appended(),
            feed.of_trades(),
            feed.failed() || feed.history_failed(),
            feed.catching_up(),
        )
    };
    view().child(text(newest)).child(text(status))
}

impl Stage {
    /// The app half a minute after [`START`], charting `timeframe` of an
    /// exchange with these `capabilities`.
    fn start(timeframe: &'static str, capabilities: Value) -> (Headless, Self) {
        let stage = Self {
            timeframe,
            socket: ScriptedSocket::new(acknowledged),
            api: Arc::new(Mutex::new(Api {
                capabilities,
                now: 30,
                ..Api::default()
            })),
        };
        let id = {
            let mut stages = STAGES.lock().unwrap();
            stages.push(stage.clone());
            stages.len() - 1
        };
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(START as u64 + 30);
        let clock = Clock::manual(start);
        let api = stage.api.clone();
        let route = StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
            api.lock().unwrap().answer(&request, reply);
        }));
        let network = StubNetwork::new([
            (format!("GET {FERRIS}/v1/*"), route.clone()),
            (format!("POST {FERRIS}/v1/*"), route),
        ])
        .with_clock(clock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Charted>());
        config.storage = Some(MemoryStorage::new([(
            RENDEZVOUS.to_owned(),
            id.to_string(),
        )]));
        config.network = Some(Arc::new(network));
        config.clock = clock;
        let mut app = Headless::start(config).expect("the app starts");
        app.run_for(Duration::from_secs(5)).unwrap();
        (app, stage)
    }

    /// Moves the clock to `to` seconds after [`START`], from `from`.
    fn pass(&self, app: &mut Headless, from: i64, to: i64) {
        self.api.lock().unwrap().now = to;
        app.run_for(Duration::from_secs((to - from) as u64))
            .unwrap();
    }

    /// The channels subscribed to, and the topic of the last one.
    fn subscribed(&self) -> (Vec<String>, Value) {
        let frames = self.socket.sent().into_iter();
        let frames: Vec<Value> = frames
            .filter_map(|frame| serde_json::from_str(&frame).ok())
            .filter(|frame: &Value| frame["op"] == "subscribe")
            .collect();
        let channels = frames
            .iter()
            .filter_map(|frame| frame["channel"].as_str().map(str::to_owned));
        (channels.collect(), frames.last().map_or(Value::Null, topic))
    }

    /// Streams a print of `amount` at `price`, `at` seconds after [`START`].
    fn prints(&self, app: &mut Headless, at: i64, price: f64, amount: f64) {
        let (_, topic) = self.subscribed();
        let print = json!({
            "id": format!("{at}-{price}"), "timestamp": (START + at) * 1_000,
            "price": price, "amount": amount, "side": "buy",
        });
        let frame = json!({ "type": "trades", "topic": topic, "data": [print] });
        self.socket.push(frame.to_string());
        app.run_for(Duration::from_secs(1)).unwrap();
    }

    /// The timeframes candles were asked for at.
    fn asked(&self) -> Vec<String> {
        let api = self.api.lock().unwrap();
        let mut asked: Vec<String> = api
            .asked
            .iter()
            .filter_map(|body| body["timeframe"].as_str().map(str::to_owned))
            .collect();
        asked.dedup();
        asked
    }
}

#[track_caller]
fn shows(app: &Headless, text: &str) {
    let screen = app.screen();
    let texts = screen.texts();
    let found = texts.iter().any(|shown| shown.contains(text));
    assert!(found, "no `{text}` in {texts:#?}");
}

#[test]
fn lighters_two_hours_are_live() {
    let (mut app, stage) = Stage::start("2h", lighter());
    // Its own hours, folded, and its trades: it has no stream of candles.
    assert_eq!(stage.asked(), ["1h"]);
    assert_eq!(stage.subscribed().0, ["trades"]);
    shows(&app, "-7200:98/100/97/99.5 x20, 0:100/101/99/100.5 x10.");
    shows(&app, "of trades false, failed false, catching up false.");

    // A print is on the chart at once, and adds to what traded.
    stage.prints(&mut app, 40, 120.0, 2.0);
    shows(&app, "0:100/120/99/120 x12.");

    // The hour closes: the exchange's own takes the place of what the prints
    // made of it, in the same two hours.
    stage.pass(&mut app, 36, 3_620);
    shows(&app, "0:100/102/99/101.5 x20.");
    stage.prints(&mut app, 3_630, 90.0, 3.0);
    shows(&app, "0:100/102/90/90 x23.");
    shows(&app, " 0 after, ");

    // The next two open with a print, before the exchange has them.
    stage.pass(&mut app, 3_621, 7_199);
    stage.api.lock().unwrap().now = 7_199;
    app.run_for(Duration::from_secs(2)).unwrap();
    stage.prints(&mut app, 7_200, 95.0, 1.0);
    shows(&app, "7200:95/95/95/95 x1.");
    shows(&app, " 1 after, ");
    shows(&app, "catching up false.");
}

#[test]
fn what_lighters_trades_missed_while_cut_comes_with_its_candles() {
    let (mut app, stage) = Stage::start("4h", lighter());
    stage.prints(&mut app, 40, 120.0, 2.0);
    shows(&app, "0:100/120/99/120 x12.");
    let asked = stage.api.lock().unwrap().asked.len();
    stage.socket.sever();
    stage.pass(&mut app, 36, 60);
    // It is asked at the first print since, not only once the bar closes.
    stage.prints(&mut app, 61, 130.0, 1.0);
    app.run_for(Duration::from_secs(5)).unwrap();
    assert_eq!(stage.api.lock().unwrap().asked.len(), asked + 1);
    shows(&app, "catching up false.");
}

#[test]
fn a_folded_history_goes_back_as_far_as_its_own_bars_need() {
    let listed = json!(["1m", "5m", "1h", "1d"]);
    let document = exchange(listed.clone(), listed, true, true);
    let (mut app, stage) = Stage::start("7m", document);
    app.run_for(Duration::from_secs(20)).unwrap();
    assert_eq!(stage.asked(), ["1m"]);
    assert_eq!(stage.subscribed().0, ["ohlcv"]);
    // At most 6,000 minutes at first, and none that came later counts as
    // newer than what a view looks at.
    let api = stage.api.lock().unwrap();
    let oldest = api.asked.iter().map(|body| {
        let since = body["since"].as_i64().expect("a time") / 1_000;
        (START - since) / 60
    });
    let oldest = oldest.max().expect("a request");
    assert!((5_900..=6_600).contains(&oldest), "{oldest} minutes");
    shows(&app, " 0 after, of trades false");
}

#[test]
fn seconds_are_made_of_trades_where_the_exchange_has_none() {
    let (mut app, stage) = Stage::start("10s", lighter());
    assert!(stage.asked().is_empty());
    assert_eq!(stage.subscribed().0, ["trades"]);
    shows(&app, "0 kept, 0 after, of trades true, failed false");
    stage.prints(&mut app, 41, 10.0, 1.0);
    stage.prints(&mut app, 43, 12.0, 1.5);
    stage.prints(&mut app, 65, 11.0, 1.0);
    shows(&app, "bars 40:10/12/10/12 x2.5, 60:11/11/11/11 x1.");
}
