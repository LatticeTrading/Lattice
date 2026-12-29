use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use nsh_core::{
    MountItem, NodeId,
    element::Root,
    platform::{Idiom, Os},
    prelude::*,
    time::unix_ms,
};
use nsh_engine::{CacheLocation, CacheOptions, EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{
    DragOptions, Headless, MemoryStorage, Screen, StubNetwork, StubReply, StubResponse, StubRoute,
    TouchAction, TouchPointer, WAIT,
};
use serde_json::{Value, json};

use super::{
    drawings::{
        Anchor, Draft, Drawing, Emphasis, Grip, Ink, Item, Kind, Scale, hit, market_key, moved,
        paint,
    },
    events::{self, EventsShown},
    fast::Forming,
    indicators::{
        self, COLORS, Computed, Indicator,
        tests::{charted, ticked},
    },
    key_levels, marks, oi_profile, sessions,
    settings::{ChartSettings, Interval},
    style::{Redrawn, Style, heikin_ashi},
    timeframe,
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Candle, FerrisConfig, MarketSelection, Timeframe, Trade,
            events::{DAY_MS, Events},
        },
        net::ScriptedSocket,
    },
    layout,
    link::LinkColor,
    shell::clock::{Clock, ClockPrefs},
    storage::{self, StoredWorkspace},
    widgets::{
        WidgetKind,
        common::{
            books::testing::{Record, same},
            ferris_bench::{self, answer, route_of},
            intervals::CustomIntervals,
            plot::{Mode, Pane, Scene, Timeline, Viewport},
        },
        picker::Picker,
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    assert_eq!(saved(&ChartSettings::default()), json!({}));
    assert_eq!(
        ChartSettings::default().market(),
        MarketSelection::bybit_btc_usdt()
    );
    assert_eq!(
        ChartSettings::default().interval(),
        Interval::Candles(Timeframe::M1)
    );

    let market = MarketSelection {
        exchange: "hyperliquid".into(),
        ..MarketSelection::bybit_btc_usdt()
    };
    let settings = ChartSettings::default()
        .with_market(Some(market.clone()))
        .with_interval(Interval::Tick)
        .with_grid(false);
    let value = saved(&settings);
    assert_eq!(value["timeframe"], "tick");
    assert_eq!(value["showGrid"], false);
    assert_eq!(value.get("showOhlcOnHover"), None);
    assert_eq!(ChartSettings::from(value), settings);

    // The old app's other spellings, and what it could not read.
    let read = |timeframe: Value| ChartSettings::from(json!({ "timeframe": timeframe })).interval();
    assert_eq!(read(json!("60")), Interval::Candles(Timeframe::H1));
    assert_eq!(read(json!("1T")), Interval::Tick);
    assert_eq!(read(json!("4H")), Interval::Candles(Timeframe::H4));
    assert_eq!(read(json!("soon")), Interval::Candles(Timeframe::M1));
    assert_eq!(read(json!(5)), Interval::Candles(Timeframe::M1));
    // Any length is saved and read back as itself: a month is no minute, and
    // a second no tick.
    for saved_as in ["1M", "45m", "10s", "1s", "3d"] {
        let interval = read(json!(saved_as));
        let Interval::Candles(timeframe) = interval else {
            panic!("{saved_as} is a bar length");
        };
        assert_eq!(timeframe.to_string(), saved_as);
        let settings = ChartSettings::default().with_interval(interval);
        assert_eq!(saved(&settings), json!({ "timeframe": saved_as }));
    }
    let damaged = ChartSettings::from(json!({ "market": "BTC", "showGrid": "no" }));
    assert_eq!(damaged, ChartSettings::default());

    // Fast mode is off until it is turned on, which is all that is saved.
    assert!(!ChartSettings::default().fast());
    let fast = ChartSettings::default().with_fast(true);
    assert_eq!(saved(&fast), json!({ "fastMode": true }));
    assert!(ChartSettings::from(saved(&fast)).fast());
    assert_eq!(saved(&fast.with_fast(false)), json!({}));
    assert!(!ChartSettings::from(json!({ "fastMode": "yes" })).fast());
}

#[test]
fn the_style_is_saved_only_when_it_is_not_plain_candles() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    // A chart saved before there were styles is plain candles, and saves
    // as it did.
    let old = json!({ "timeframe": "15m", "showGrid": false, "fastMode": true });
    let read = ChartSettings::from(old.clone());
    assert_eq!(read.style(), Style::Candles);
    assert_eq!(saved(&read), old);
    assert_eq!(ChartSettings::default().style(), Style::Candles);
    assert_eq!(
        saved(&ChartSettings::default().with_style(Style::Candles)),
        json!({})
    );

    // Every other style is saved by its id and read back, beside what
    // else is saved.
    let ids = Style::ALL.map(Style::id);
    assert_eq!(
        ids,
        ["candles", "heikin-ashi", "hollow", "bars", "line", "area"]
    );
    for style in Style::ALL.into_iter().skip(1) {
        let settings = read.clone().with_style(style);
        let value = saved(&settings);
        assert_eq!(value["style"], style.id());
        assert_eq!(value["timeframe"], "15m");
        assert_eq!(ChartSettings::from(value), settings);
        assert_eq!(saved(&settings.with_style(Style::Candles)), old);
    }

    // One Lattice does not know, or of the wrong type, is plain candles.
    for odd in [json!("renko"), json!("Heikin-Ashi"), json!(2), json!(null)] {
        let read = ChartSettings::from(json!({ "style": odd }));
        assert_eq!(read, ChartSettings::default());
    }
}

/// A one-minute bar at `time`.
fn ohlc(time: f64, open: f64, high: f64, low: f64, close: f64) -> Candle {
    Candle {
        time,
        open,
        high,
        low,
        close,
        volume: Some(time),
    }
}

/// Four candles whose Heikin-Ashi bars are worked out by hand in
/// `heikin_ashi_bars_are_the_standard_formulas`.
fn four_candles() -> Vec<Candle> {
    vec![
        ohlc(0.0, 10.0, 14.0, 8.0, 12.0),
        ohlc(60.0, 12.0, 18.0, 11.0, 17.0),
        ohlc(120.0, 17.0, 17.5, 9.0, 10.0),
        ohlc(180.0, 10.0, 11.0, 9.5, 10.5),
    ]
}

#[test]
fn heikin_ashi_bars_are_the_standard_formulas() {
    let bars = four_candles();
    let mut drawn = vec![ohlc(9.0, 1.0, 1.0, 1.0, 1.0)];
    heikin_ashi(&bars, &mut drawn);
    assert_eq!(
        drawn,
        [
            // Closes at (10 + 14 + 8 + 12) / 4; the first opens at the
            // mean of its own candle's open and close, (10 + 12) / 2.
            ohlc(0.0, 11.0, 14.0, 8.0, 11.0),
            // Closes at (12 + 18 + 11 + 17) / 4, opens at (11 + 11) / 2;
            // its high and low are the candle's.
            ohlc(60.0, 11.0, 18.0, 11.0, 14.5),
            // Closes at (17 + 17.5 + 9 + 10) / 4, opens at (11 + 14.5) / 2.
            ohlc(120.0, 12.75, 17.5, 9.0, 13.375),
            // Closes at (10 + 11 + 9.5 + 10.5) / 4 and opens at
            // (12.75 + 13.375) / 2, above its candle's high: its own high.
            ohlc(180.0, 13.0625, 13.0625, 9.5, 10.25),
        ]
    );
    // A bar reaches at least as far as its candle, whose close is within
    // it, and keeps its time and volume.
    for (bar, candle) in drawn.iter().zip(&bars) {
        assert!(bar.high >= candle.high && bar.low <= candle.low);
        assert!((bar.low..=bar.high).contains(&candle.close));
        assert_eq!((bar.time, bar.volume), (candle.time, candle.volume));
    }
    // No candle, no bar.
    heikin_ashi(&[], &mut drawn);
    assert!(drawn.is_empty());
}

#[test]
fn a_style_redraws_its_bars_only_when_one_changed() {
    let mut bars = four_candles();
    let redrawn = Redrawn::default();
    let made = |bars: &[Candle]| {
        let mut made = Vec::new();
        heikin_ashi(bars, &mut made);
        made
    };
    // Only Heikin-Ashi draws other bars than the venue's.
    for style in Style::ALL {
        let drawn = redrawn.of(Some(style), &bars).map(|drawn| drawn.to_vec());
        assert_eq!(drawn.is_some(), style == Style::HeikinAshi, "{style:?}");
    }
    assert_eq!(
        redrawn.of(Some(Style::HeikinAshi), &bars).as_deref(),
        Some(&made(&bars)[..])
    );
    // A frame with nothing marked (a pan, a zoom) keeps what was made:
    // these bars are other ones, of which nothing was said.
    let before = made(&bars);
    bars[3].close = 20.0;
    assert_eq!(
        redrawn.of(Some(Style::HeikinAshi), &bars).as_deref(),
        Some(&before[..])
    );
    // Marked (the feed changed: fast mode's print on the newest candle),
    // they are made again.
    redrawn.mark();
    let after = made(&bars);
    assert_ne!(after, before);
    assert_eq!(after[3].close, (10.0 + 11.0 + 9.5 + 20.0) / 4.0);
    assert_eq!(
        redrawn.of(Some(Style::HeikinAshi), &bars).as_deref(),
        Some(&after[..])
    );
    // So are they for a series of another length, and after another
    // style was drawn between.
    bars.push(ohlc(240.0, 20.0, 21.0, 19.0, 20.5));
    assert_eq!(
        redrawn.of(Some(Style::HeikinAshi), &bars).map(|d| d.len()),
        Some(5)
    );
    assert!(redrawn.of(Some(Style::Bars), &bars).is_none());
    bars[0].open = 9.0;
    assert_eq!(
        redrawn.of(Some(Style::HeikinAshi), &bars).as_deref(),
        Some(&made(&bars)[..])
    );
}

#[test]
fn a_style_keeps_no_bars_once_it_draws_the_venues() {
    let bars = four_candles();
    // Left for another style or for ticks, even in a frame a bar changed
    // in (a print landed), the Heikin-Ashi bars are freed.
    for next in [Some(Style::Candles), None] {
        let redrawn = Redrawn::default();
        assert!(redrawn.of(Some(Style::HeikinAshi), &bars).is_some());
        assert_eq!(redrawn.kept(), 4);
        redrawn.mark();
        assert!(redrawn.of(next, &bars).is_none());
        assert_eq!(redrawn.kept(), 0, "{next:?}");
    }
}

#[test]
fn a_style_changes_what_is_drawn_and_nothing_that_is_said() {
    // Candles that fall hard after a climb: the Heikin-Ashi bar of the
    // last opens far above its candle's high.
    let mut bars: Vec<Candle> = (0..40)
        .map(|bar| {
            let open = 100.0 + f64::from(bar) * 10.0;
            ohlc(
                f64::from(bar) * 60.0,
                open,
                open + 12.0,
                open - 2.0,
                open + 10.0,
            )
        })
        .collect();
    bars.push(ohlc(2_400.0, 300.0, 301.0, 290.0, 295.0));
    let view = Viewport::showing(24.0).panned(-23.0, bars.len());
    let scene = |style: Style| {
        let redrawn = Redrawn::default();
        let drawn = redrawn.of(Some(style), &bars);
        Scene::build_with(
            &bars,
            drawn.as_deref(),
            &view,
            style.mode(),
            480.0,
            200.0,
            |_, _, _| None,
        )
    };
    let plain = scene(Style::Candles);
    // Only the newest candle is under the plot: the prices fit it.
    assert!(close(plain.fit.low, 290.0 - 0.88) && close(plain.fit.high, 301.0 + 0.88));

    let smoothed = scene(Style::HeikinAshi);
    let mut drawn = Vec::new();
    heikin_ashi(&bars, &mut drawn);
    let last = drawn[40];
    assert!(last.open > 400.0 && last.high == last.open, "{last:?}");
    assert_eq!(last.close, (300.0 + 301.0 + 290.0 + 295.0) / 4.0);
    // The fit makes room for the bar drawn, which reaches far above the
    // candle: its top is on the plot, not clipped...
    let room = (last.high - last.low) * 0.08;
    assert_eq!(last.low, 290.0);
    assert!(close(smoothed.fit.low, last.low - room));
    assert!(close(smoothed.fit.high, last.high + room));
    // (The tile's first bar is the one before the plot's left edge.)
    let top = smoothed.tiles[0].values[5];
    assert!((0.0..=1.0).contains(&top), "{top}");
    assert!(close(f64::from(top), 0.08 / 1.16));
    // ...and so is the venue's newest close, which the plot still marks,
    // as it still says the venue's prices of the hovered bar.
    assert_eq!(smoothed.last, plain.last);
    assert_eq!(smoothed.last.map(|last| last.close), Some(295.0));
    let marked = smoothed.prices.fraction(295.0);
    assert!((0.0..=1.0).contains(&marked), "{marked}");
    assert_eq!(smoothed.buckets, plain.buckets);
    assert!(smoothed.redrawn && !plain.redrawn);

    // The other styles draw the venue's candles: the same fit and
    // buckets, and nothing redrawn.
    for style in [Style::Hollow, Style::Bars, Style::Line, Style::Area] {
        let scene = scene(style);
        assert_eq!(scene.fit, plain.fit, "{style:?}");
        assert_eq!(scene.buckets, plain.buckets, "{style:?}");
        assert_eq!(scene.last, plain.last, "{style:?}");
        assert!(!scene.redrawn, "{style:?}");
    }
}

#[test]
fn the_link_color_is_saved_only_when_it_is_not_the_default() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    // Blue until told otherwise, which saves nothing.
    let settings = ChartSettings::default();
    assert_eq!(settings.link(), Some(LinkColor::Blue));
    assert_eq!(
        saved(&settings.clone().with_link(Some(LinkColor::Blue))),
        json!({})
    );

    let red = settings.clone().with_link(Some(LinkColor::Red));
    assert_eq!(saved(&red), json!({ "linkColor": "red" }));
    assert_eq!(
        ChartSettings::from(saved(&red)).link(),
        Some(LinkColor::Red)
    );
    // No color is the old app's empty name.
    let none = settings.with_link(None);
    assert_eq!(saved(&none), json!({ "linkColor": "" }));
    assert_eq!(ChartSettings::from(saved(&none)).link(), None);
    assert_eq!(
        ChartSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // A color Lattice does not know, or no name at all, is the default.
    for odd in [json!("purple"), json!(5)] {
        let read = ChartSettings::from(json!({ "linkColor": odd }));
        assert_eq!(read, ChartSettings::default());
    }

    // A market sent to the chart's color is its market, and nothing else.
    let market = MarketSelection {
        exchange: "hyperliquid".into(),
        ..MarketSelection::bybit_btc_usdt()
    };
    let sent = red.clone().with_linked_market(market.clone());
    assert_eq!(sent.market(), market);
    assert_eq!(sent.link(), Some(LinkColor::Red));
    assert_eq!(sent.interval(), red.interval());
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one chart, with its data services as the shell provides
/// them.
#[component]
fn Harness() -> impl IntoElement {
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::Chart);
    workspace_over(
        saved,
        FerrisConfig {
            http_base: FERRIS.to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        },
    )
}

/// The workspace the storage holds, as the shell opens it, over a Ferris
/// that refuses every topic as it does one of an exchange it does not
/// serve (its answer to such a one, 2026-12-27).
#[component]
fn Refused() -> impl IntoElement {
    let refusing = ScriptedSocket::new(|frame| {
        let frame: Value = serde_json::from_str(frame).unwrap_or_default();
        if frame["op"] != "subscribe" {
            return Vec::new();
        }
        let refusal = json!({
            "type": "error",
            "code": "INVALID_TOPIC",
            "message": "unsupported feature: unsupported exchange",
            "channel": frame["channel"],
            "topic": {
                "exchange": frame["exchange"],
                "symbol": frame["symbol"],
                "params": frame["params"],
            },
        });
        vec![refusal.to_string()]
    });
    let mut saved = storage::load();
    layout::normalize(&mut saved);
    workspace_over(
        saved,
        FerrisConfig {
            http_base: FERRIS.to_owned(),
            ws_url: "wss://ferris.test/v1/ws".to_owned(),
            transport: Some(refusing.transport()),
            ..FerrisConfig::production()
        },
    )
}

/// The workspace `saved`, with the data services over `ferris`.
fn workspace_over(saved: StoredWorkspace, ferris: FerrisConfig) -> impl IntoElement {
    let services = DataServices::provide_with(ferris);
    provide_context(Clock::restore());
    CustomIntervals::provide();
    let workspace = signal(saved);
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

/// The price a stubbed bar opens at: its number among all one-minute bars,
/// in a sawtooth from 1000 to 1099.
fn stub_price(bar: i64) -> f64 {
    1_000.0 + bar.rem_euclid(100) as f64
}

/// Answers `fetchOHLCV` with the one-minute bars of the range asked for,
/// at most a thousand from its start, as Ferris does for Bybit.
fn stub_candles(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let ms = |name: &str| body[name].as_i64().unwrap_or(0);
    let first = (ms("since") + 59_999).div_euclid(60_000);
    let rows: Vec<Value> = (first..=ms("until").div_euclid(60_000))
        .take(1_000)
        .map(|bar| {
            let (open, close) = (stub_price(bar), stub_price(bar + 1));
            json!([
                bar * 60_000,
                open,
                open.max(close) + 1.0,
                open.min(close) - 1.0,
                close,
                1.0
            ])
        })
        .collect();
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&rows).expect("rows are JSON");
    reply.send(response);
}

/// The workspace of `Harness` on a desktop `width` points wide, with
/// nothing stored yet, and its Ferris a stub network that answers
/// `fetchOHLCV` with `stub_candles` and each of `routes` as it says.
fn start_chart(
    width: f32,
    routes: impl IntoIterator<Item = (String, StubRoute)>,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let candles = (
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(stub_candles)),
    );
    let routes = std::iter::once(candles).chain(routes);
    start_chart_over(width, routes, CacheOptions::off())
}

/// The same with its Ferris answering `routes` alone, and its caches at
/// `cache`.
fn start_chart_over(
    width: f32,
    routes: impl IntoIterator<Item = (String, StubRoute)>,
    cache: CacheOptions,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let root = nsh_testing::windowed_root::<Harness>();
    start_root(root, MemoryStorage::new([]), width, routes, cache)
}

/// The app at `root` with what `storage` holds, over the same.
fn start_root(
    root: Root,
    storage: Arc<MemoryStorage>,
    width: f32,
    routes: impl IntoIterator<Item = (String, StubRoute)>,
    cache: CacheOptions,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let network = Arc::new(StubNetwork::new(routes));
    let mut config = EngineConfig::new(root);
    config.cache = cache;
    config.viewport = Size::new(px(width), px(800.0));
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), storage, network)
}

/// What the chart's tab saved as `name`.
fn saved_member(storage: &MemoryStorage, name: &str) -> Option<Value> {
    let entries = storage.entries();
    let workspace: Value = serde_json::from_str(entries.get("lattice.workspace.v1")?).ok()?;
    member(&workspace, name).cloned()
}

/// The list the chart's tab saved as `name`, empty when it saved none.
fn saved_list(storage: &MemoryStorage, name: &str) -> Vec<Value> {
    let listed = saved_member(storage, name);
    listed
        .and_then(|listed| listed.as_array().cloned())
        .unwrap_or_default()
}

/// Adds the indicator named `name` from the chart's menu, searched for by
/// its name.
fn add_indicator(app: &mut Headless, name: &str) {
    app.press("Indicators").unwrap();
    app.wait_for("id:chart-indicator-search").unwrap();
    app.type_text("id:chart-indicator-search", name).unwrap();
    let add = format!("Add {name}");
    app.wait_for(&add).unwrap();
    app.press(&add).unwrap();
}

/// The texts on screen that start with `prefix`.
fn texts_starting(app: &Headless, prefix: &str) -> Vec<String> {
    app.screen()
        .texts()
        .into_iter()
        .filter(|text| text.starts_with(prefix))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_chart_loads_its_candles_and_follows_the_pointer() {
    let (mut app, _, network) = start_chart(1280.0, []);
    let asked = move || {
        let histories = network.requests().into_iter();
        histories
            .filter(|request| request.url.ends_with("/v1/fetchOHLCV"))
            .count()
    };
    // The uniforms of every tile drawn, newest last.
    let layers = Arc::new(Mutex::new(Vec::<Vec<f32>>::new()));
    {
        let layers = layers.clone();
        app.observe(move |_, batch| {
            let drawn = batch.items.iter().filter_map(|item| match item {
                MountItem::Shader {
                    layer: Some(layer), ..
                } => Some(
                    layer
                        .uniforms
                        .iter()
                        .map(|word| f32::from_bits(*word))
                        .collect(),
                ),
                _ => None,
            });
            layers.lock().unwrap().extend(drawn);
        });
    }
    let newest = |word: usize| {
        layers
            .lock()
            .unwrap()
            .last()
            .map(|words: &Vec<f32>| words[word])
    };
    let pause = Duration::from_millis(200);

    // The 1m candles of Bybit's BTC/USDT, by default. Their history is
    // 1600 bars: the newest 500 in one reply, then the 1100 before them in
    // two, the first stopping at its thousandth bar.
    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();
    app.wait_until("the rest of the history", WAIT, |_| asked() == 3)
        .unwrap();
    // The newest 220 show, their prices fitted: the stub's 999 to 1100
    // with 8% of room, a price beside each grid row.
    assert!(app.shows("990.920"));
    // The plot is 512 points wide here, beside the drawing toolbar's 28:
    // two tiles of 110 slots, candles, on the grid.
    assert_eq!(newest(1), Some(110.0));
    assert_eq!(newest(3), Some(0.0));
    let grid = placed(&app, "chart-grid").expect("the grid");
    assert_eq!(grid.size.width.0, 512.0);
    let tiles = |app: &Headless| {
        [0, 1, -1].map(|at| placed(app, &format!("chart-tile-{at}")).map(|tile| tile.origin.x.0))
    };
    let left = grid.origin.x.0;
    assert_eq!(tiles(&app), [Some(left), Some(left + 256.0), None]);

    // The crosshair names the bar under the pointer and its price.
    assert_eq!(texts_starting(&app, "O ").len(), 0);
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    let hovered = texts_starting(&app, "T ");
    assert_eq!(hovered.len(), 1);
    for prefix in ["O ", "H ", "L ", "C "] {
        assert_eq!(texts_starting(&app, prefix).len(), 1, "{prefix}");
    }
    // The middle of the plot is the middle of the fitted prices.
    assert!(app.shows("1049.50"));

    // A drag pans: the bar under the pointer stays under it. The tiles
    // go with it, and none but the next two that way is drawn.
    let drawn = layers.lock().unwrap().len();
    app.drag(
        "id:chart-plot",
        Point::new(px(200.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(pause).unwrap();
    assert_eq!(texts_starting(&app, "T "), hovered);
    assert_eq!(layers.lock().unwrap().len(), drawn + 2);
    assert_eq!(
        tiles(&app),
        [Some(left + 200.0), Some(left + 456.0), Some(left - 56.0)]
    );
    assert_eq!(newest(1), Some(110.0));

    // A drag on the time axis zooms: 150 points left shows e^(-150/220)
    // of the slots.
    app.drag(
        "id:chart-time-axis",
        Point::new(px(-150.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(pause).unwrap();
    let per = newest(1).unwrap();
    assert!(
        (per - 110.0 * (-150.0_f32 / 220.0).exp()).abs() < 0.01,
        "{per}"
    );
    assert!(app.shows("1108.08"));

    // A drag on the price axis scales the prices about their middle (80
    // points down: e^0.5 of the span), which frees them...
    app.drag(
        "id:chart-price-axis",
        Point::new(px(0.0), px(80.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(pause).unwrap();
    assert!(app.shows("1146.08") && app.shows("952.918"));
    // ...so a drag on the plot now moves them too...
    app.drag(
        "id:chart-plot",
        Point::new(px(0.0), px(40.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait(pause).unwrap();
    assert!(!app.shows("1146.08"));
    // ...until a double click on an axis fits them again.
    for _ in 0..2 {
        app.drag(
            "id:chart-price-axis",
            Point::new(px(0.0), px(0.0)),
            DragOptions::default(),
        )
        .unwrap();
    }
    app.wait(pause).unwrap();
    assert!(app.shows("1108.08") && app.shows("990.920"));

    // Zoomed out past the oldest bar, those before it are asked for, though
    // the pointer rests, and no more once the plot has them.
    app.drag(
        "id:chart-time-axis",
        Point::new(px(700.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_until("a page of older candles", WAIT, |_| asked() > 3)
        .unwrap();
    app.wait_for_gone("Loading older candles...", WAIT).unwrap();
    app.wait(pause).unwrap();
    let pages = asked();
    app.wait(pause * 3).unwrap();
    assert_eq!(asked(), pages);
    assert!(!app.shows("Loading older candles..."));

    // The settings panel: the grid goes with its check.
    app.press("Widget settings").unwrap();
    app.wait_for("id:chart-settings").unwrap();
    app.press("Show Grid").unwrap();
    app.wait(pause).unwrap();
    let grid = placed(&app, "chart-grid").map(|grid| grid.size.width.0);
    assert_eq!(grid.unwrap_or_default(), 0.0);

    // Its select charts the timeframe picked.
    app.press("Timeframe").unwrap();
    app.press("5m").unwrap();
    app.wait_for("label:Timeframe 5m").unwrap();
}

/// The point at `time` and `price`.
fn point(time: f64, price: f64) -> Anchor {
    Anchor::at(time, price).expect("a time and a price")
}

/// The same number but for rounding.
fn close(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-6
}

/// The same point but for rounding.
fn same_point(left: Anchor, right: Anchor) -> bool {
    close(left.time(), right.time()) && close(left.price(), right.price())
}

#[test]
fn drawings_are_saved_with_their_market_and_read_leniently() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    assert!(ChartSettings::default().drawings().is_empty());
    assert!(ChartSettings::default().tools());
    let market = market_key(&MarketSelection::bybit_btc_usdt());
    assert_eq!(market, "bybit:BTC/USDT:USDT");

    let points = vec![point(60.0, 100.0), point(120.5, 101.25)];
    let trend = Drawing::new(Kind::Trend, &market, points).unwrap();
    let settings = ChartSettings::default()
        .with_drawings(vec![trend])
        .with_tools(false);
    let value = saved(&settings);
    assert_eq!(
        value,
        json!({
            "drawings": [{
                "type": "trend",
                "market": "bybit:BTC/USDT:USDT",
                "points": [[60.0, 100.0], [120.5, 101.25]],
            }],
            "showDrawingTools": false,
        })
    );
    assert_eq!(ChartSettings::from(value), settings);

    // A drawing has its kind's points, and a point is two numbers.
    assert!(Drawing::new(Kind::Fib, &market, vec![point(1.0, 2.0)]).is_none());
    // A horizontal line is one point, a rectangle two.
    let level = Drawing::new(Kind::Horizontal, &market, vec![point(60.0, 100.0)]).unwrap();
    let corners = vec![point(60.0, 100.0), point(180.0, 90.0)];
    assert!(Drawing::new(Kind::Horizontal, &market, corners.clone()).is_none());
    let zone = Drawing::new(Kind::Rectangle, &market, corners).unwrap();
    let both = ChartSettings::default().with_drawings(vec![level, zone]);
    let value = saved(&both);
    assert_eq!(
        value["drawings"],
        json!([
            { "type": "hline", "market": "bybit:BTC/USDT:USDT", "points": [[60.0, 100.0]] },
            {
                "type": "rect",
                "market": "bybit:BTC/USDT:USDT",
                "points": [[60.0, 100.0], [180.0, 90.0]],
            },
        ])
    );
    assert_eq!(ChartSettings::from(value), both);
    // A channel and a position are three points each.
    let three = vec![point(60.0, 100.0), point(180.0, 90.0), point(120.0, 80.0)];
    let two = vec![point(60.0, 100.0), point(180.0, 90.0)];
    assert!(Drawing::new(Kind::Channel, &market, two.clone()).is_none());
    assert!(Drawing::new(Kind::Position, &market, two).is_none());
    let channel = Drawing::new(Kind::Channel, &market, three.clone()).unwrap();
    let plan = Drawing::new(Kind::Position, &market, three).unwrap();
    let planned = ChartSettings::default().with_drawings(vec![channel, plan]);
    let value = saved(&planned);
    assert_eq!(
        value["drawings"],
        json!([
            {
                "type": "channel",
                "market": "bybit:BTC/USDT:USDT",
                "points": [[60.0, 100.0], [180.0, 90.0], [120.0, 80.0]],
            },
            {
                "type": "position",
                "market": "bybit:BTC/USDT:USDT",
                "points": [[60.0, 100.0], [180.0, 90.0], [120.0, 80.0]],
            },
        ])
    );
    assert_eq!(ChartSettings::from(value), planned);
    assert!(Anchor::at(f64::NAN, 1.0).is_none());
    // What is no drawing is left out: a kind Lattice does not know or
    // does not keep, too few points, no market, a price that is no number.
    let damaged = ChartSettings::from(json!({
        "drawings": [
            { "type": "trend", "market": "m", "points": [[1, 2], [3, 4]] },
            { "type": "arrow", "market": "m", "points": [[1, 2], [3, 4]] },
            { "type": "measure", "market": "m", "points": [[1, 2], [3, 4]] },
            { "type": "fib", "market": "m", "points": [[1, 2]] },
            { "type": "fib", "market": "", "points": [[1, 2], [3, 4]] },
            { "type": "fib", "market": "m", "points": [[1, "2"], [3, 4]] },
            "trend",
        ],
        "showDrawingTools": "no",
    }));
    let [kept] = damaged.drawings() else {
        panic!("one drawing reads: {:?}", damaged.drawings());
    };
    assert_eq!((kept.kind(), kept.market()), (Kind::Trend, "m"));
    assert_eq!(kept.points(), [point(1.0, 2.0), point(3.0, 4.0)]);
    assert!(damaged.tools());
    let none = ChartSettings::from(json!({ "drawings": "none" }));
    assert_eq!(none, ChartSettings::default());
}

/// A hundred one-minute bars from time 0, each from 100 to 200, and the
/// scene of a plot of 500 by 116 points showing the newest fifty: ten
/// points a slot from slot 50, and a point a price down from 208 (the
/// bars' range with its 8% of room).
fn plotted() -> (Vec<Candle>, Scene) {
    let bars: Vec<Candle> = (0..100)
        .map(|bar| Candle {
            time: f64::from(bar) * 60.0,
            open: 100.0,
            high: 200.0,
            low: 100.0,
            close: 200.0,
            volume: None,
        })
        .collect();
    let scene = Scene::build(&bars, &Viewport::showing(50.0), Mode::Candles, 500.0, 116.0);
    (bars, scene)
}

/// Colors that tell what drew what.
fn ink() -> Ink {
    let shade = |hue: f32| hsla(hue, 1.0, 0.5, 1.0);
    Ink {
        line: shade(0.0),
        dim: shade(0.1),
        text: shade(0.2),
        panel: shade(0.3),
        edge: shade(0.4),
        ground: shade(0.5),
        up: shade(0.6),
        down: shade(0.7),
        up_tint: shade(0.8),
        down_tint: shade(0.9),
        tint: shade(0.95),
    }
}

#[test]
fn a_scale_places_points_by_their_times_and_prices() {
    let (bars, scene) = plotted();
    let scale = Scale::new(&scene, Timeline::new(&bars, Some(60.0)));
    let spot = scale.spot(point(3_600.0, 158.0)).unwrap();
    assert!(close(spot.x, 100.0) && close(spot.y, 50.0) && close(spot.slot, 60.0));
    let under = scale.anchor(300.0, 100.0).unwrap();
    assert!(same_point(under, point(4_800.0, 108.0)));
    // Past the newest bar and off the plot, time and price go on.
    let ahead = scale.spot(point(7_200.0, 300.0)).unwrap();
    assert!(close(ahead.x, 700.0) && close(ahead.y, -92.0));

    // On another interval's bars a point is over the bar of its time:
    // five-minute bars, fifty points a slot from slot 10.
    let wider: Vec<Candle> = bars.iter().step_by(5).copied().collect();
    let scene = Scene::build(
        &wider,
        &Viewport::showing(10.0),
        Mode::Candles,
        500.0,
        116.0,
    );
    let scale = Scale::new(&scene, Timeline::new(&wider, Some(300.0)));
    assert!(close(scale.spot(point(3_600.0, 158.0)).unwrap().x, 100.0));
    assert!(close(scale.spot(point(3_750.0, 158.0)).unwrap().x, 125.0));

    // Without a bar a point is nowhere, and nowhere is a point.
    let empty = Scale::new(&scene, Timeline::new(&[], Some(300.0)));
    assert!(empty.spot(point(3_600.0, 158.0)).is_none());
    assert!(empty.anchor(100.0, 50.0).is_none());
}

#[test]
fn each_kind_is_painted_where_its_points_are() {
    let (bars, scene) = plotted();
    let scale = Scale::new(&scene, Timeline::new(&bars, Some(60.0)));
    let ink = ink();
    // From (100, 50) to (300, 100) on the plot.
    let (from, to) = (point(3_600.0, 158.0), point(4_800.0, 108.0));
    let painted = |kind: Kind, emphasis: Emphasis| {
        let item = Item {
            kind,
            points: vec![from, to],
            emphasis,
        };
        Record::of(&paint(&scale, &[item], &ink).finish())
    };
    let starts_at =
        |line: (f32, f32), x: f32, y: f32| (line.0 - x).abs() < 1e-3 && (line.1 - y).abs() < 1e-3;

    // A trend line: one line, and a handle on each point once picked.
    let trend = painted(Kind::Trend, Emphasis::Plain);
    assert_eq!((trend.lines.len(), trend.boxes.len()), (1, 0));
    assert!(starts_at(trend.lines[0].from, 100.0, 50.0));
    assert!(!trend.lines[0].dashed && trend.texts.is_empty());
    let picked = painted(Kind::Trend, Emphasis::Picked);
    assert_eq!((picked.lines.len(), picked.boxes.len()), (1, 2));
    let [left, top, width, height] = picked.boxes[0].0;
    assert!((left - 96.5).abs() <= 0.5 && (top - 46.5).abs() <= 0.5);
    assert_eq!((width, height), (7.0, 7.0));

    // A retracement: the dashed line between its points, then a line and
    // a name a level, from all of the move retraced down to none.
    let fib = painted(Kind::Fib, Emphasis::Plain);
    assert_eq!(fib.lines.len(), 8);
    assert!(fib.lines[0].dashed && starts_at(fib.lines[0].from, 100.0, 50.0));
    let levels = &fib.lines[1..];
    assert!(
        levels
            .iter()
            .all(|line| !line.dashed && (line.from.0 - 100.0).abs() < 1e-3)
    );
    assert_eq!(
        fib.words(),
        [
            "0 (108.000)",
            "0.236 (119.800)",
            "0.382 (127.100)",
            "0.5 (133.000)",
            "0.618 (138.900)",
            "0.786 (147.300)",
            "1 (158.000)",
        ]
    );

    // A measurement: a tinted box between its points, an arrow across it
    // and one down it, and what it measured.
    let measure = painted(Kind::Measure, Emphasis::Plain);
    assert_eq!(measure.lines.len(), 6);
    assert_eq!(measure.words(), ["-50.000 (-31.65%)", "20 bars, 20m"]);
    let (tint, _) = measure.boxes[0];
    assert!(close(f64::from(tint[0]), 100.0) && close(f64::from(tint[2]), 200.0));

    // A rectangle: its tint between its corners, and a line along each
    // edge, from its top left round.
    let zone = painted(Kind::Rectangle, Emphasis::Plain);
    assert_eq!((zone.lines.len(), zone.boxes.len()), (4, 1));
    let (tint, shade) = zone.boxes[0];
    let sides = tint.iter().zip([100.0_f32, 50.0, 200.0, 50.0]);
    assert!(
        sides
            .into_iter()
            .all(|(side, right)| (side - right).abs() < 1e-3)
    );
    assert!(same(shade, ink.tint) && zone.texts.is_empty());
    assert!(starts_at(zone.lines[0].from, 100.0, 50.0));
    assert!(starts_at(zone.lines[2].from, 300.0, 100.0));

    // A horizontal line: across the whole plot at its point's price,
    // which is written over its right end; picked, it has its one handle.
    let level = |emphasis: Emphasis| {
        let item = Item {
            kind: Kind::Horizontal,
            points: vec![point(3_600.0, 157.6)],
            emphasis,
        };
        Record::of(&paint(&scale, &[item], &ink).finish())
    };
    let across = level(Emphasis::Plain);
    assert_eq!((across.lines.len(), across.boxes.len()), (1, 0));
    assert!(starts_at(across.lines[0].from, 0.0, 50.5));
    assert_eq!(across.words(), ["157.600"]);
    let price = across.find("157.600");
    assert!((price.x - 454.0).abs() < 1e-3 && (price.y - 43.5).abs() < 1e-3);
    assert_eq!(level(Emphasis::Picked).boxes.len(), 1);

    // A kind of `points`, as it is painted.
    let drawn = |kind: Kind, points: Vec<Anchor>, emphasis: Emphasis| {
        let item = Item {
            kind,
            points,
            emphasis,
        };
        Record::of(&paint(&scale, &[item], &ink).finish())
    };

    // A channel: its tint between its two lines, the dashed line midway,
    // then the line between its first two points and the one alongside
    // it through its third, 20 points under it.
    let through = point(4_200.0, 113.0);
    let channel = drawn(Kind::Channel, vec![from, to, through], Emphasis::Plain);
    assert_eq!(
        (
            channel.lines.len(),
            channel.boxes.len(),
            channel.areas.len()
        ),
        (3, 0, 1)
    );
    assert!(channel.lines[0].dashed && starts_at(channel.lines[0].from, 100.0, 60.0));
    assert!(!channel.lines[1].dashed && starts_at(channel.lines[1].from, 100.0, 50.0));
    assert!(starts_at(channel.lines[2].from, 100.0, 70.0));
    let (corners, shade) = &channel.areas[0];
    let round = [(100.0, 50.0), (300.0, 100.0), (300.0, 120.0), (100.0, 70.0)];
    assert!(same(*shade, ink.tint) && corners.len() == round.len());
    assert!(
        corners
            .iter()
            .zip(round)
            .all(|(corner, (x, y))| starts_at(*corner, x, y)),
        "{corners:?}"
    );
    // Picked, it has a handle on each of its three points; being made,
    // it is its first line alone until that one's second point is placed.
    let picked = drawn(Kind::Channel, vec![from, to, through], Emphasis::Picked);
    assert_eq!(picked.boxes.len(), 3);
    let begun = drawn(Kind::Channel, vec![from, to], Emphasis::Picked);
    assert_eq!(
        (begun.lines.len(), begun.boxes.len(), begun.areas.len()),
        (1, 2, 0)
    );

    // A position, long from 157.6 to a target 30 over it with its stop 15
    // under it: the reward's zone and the risk's, a line along the
    // target, the stop and the entry, and what each says.
    let entry = point(3_600.0, 157.6);
    let long = vec![entry, point(4_800.0, 187.6), point(4_200.0, 142.6)];
    let position = drawn(Kind::Position, long.clone(), Emphasis::Plain);
    assert_eq!((position.lines.len(), position.boxes.len()), (3, 2));
    let sides = |zone: [f32; 4], right: [f32; 4]| {
        let sides = zone.iter().zip(right);
        sides
            .into_iter()
            .all(|(side, right)| (side - right).abs() < 1e-3)
    };
    let ((reward, made), (risk, lost)) = (position.boxes[0], position.boxes[1]);
    assert!(sides(reward, [100.0, 20.5, 200.0, 30.0]) && same(made, ink.up_tint));
    assert!(sides(risk, [100.0, 50.5, 200.0, 15.0]) && same(lost, ink.down_tint));
    let rows: Vec<(f32, Hsla)> = position
        .lines
        .iter()
        .map(|line| (line.from.1, line.color))
        .collect();
    for ((row, color), (at, right)) in
        rows.iter()
            .zip([(20.5, ink.up), (65.5, ink.down), (50.5, ink.line)])
    {
        assert!((row - at).abs() < 1e-3 && same(*color, right), "{rows:?}");
    }
    assert_eq!(
        position.words(),
        [
            "Target 187.600 (+19.04%)",
            "Stop 142.600 (-9.52%)",
            "Long 157.600  R:R 2.00",
        ]
    );
    // The target's and the stop's outside their lines, the entry's
    // beside its own, past the plan's right end.
    let target = position.find("Target 187.600 (+19.04%)");
    assert!((target.x - 102.0).abs() < 1e-3 && (target.y - 13.5).abs() < 1e-3);
    let stop = position.find("Stop 142.600 (-9.52%)");
    assert!((stop.y - 72.5).abs() < 1e-3 && same(stop.color, ink.down));
    let entered = position.find("Long 157.600  R:R 2.00");
    assert!((entered.x - 304.0).abs() < 1e-3 && (entered.y - 50.5).abs() < 1e-3);
    // Picked, its stop's handle is at the target's end of the stop's
    // line, whatever time the stop was placed at.
    let picked = drawn(Kind::Position, long, Emphasis::Picked);
    assert_eq!(picked.boxes.len(), 5);
    let [left, top, ..] = picked.boxes[4].0;
    assert!((left - 296.5).abs() <= 0.5 && (top - 62.0).abs() <= 0.5);
    // A target under the entry plans a short, which makes what the price
    // falls; being made, a plan is its reward alone.
    let short = vec![entry, point(4_800.0, 127.6), point(4_200.0, 172.6)];
    let position = drawn(Kind::Position, short, Emphasis::Plain);
    assert_eq!(
        position.words(),
        [
            "Target 127.600 (+19.04%)",
            "Stop 172.600 (-9.52%)",
            "Short 157.600  R:R 2.00",
        ]
    );
    let begun = drawn(
        Kind::Position,
        vec![entry, point(4_800.0, 187.6)],
        Emphasis::Plain,
    );
    assert_eq!((begun.lines.len(), begun.boxes.len()), (2, 1));
    assert_eq!(begun.words(), ["Target 187.600 (+19.04%)", "Long 157.600"]);

    // A point months off the plot asks nothing of the canvas beyond it.
    let far = Item {
        kind: Kind::Trend,
        points: vec![point(-90_000_000.0, 158.0), to],
        emphasis: Emphasis::Plain,
    };
    let far = Record::of(&paint(&scale, &[far], &ink).finish());
    assert!(far.lines[0].from.0 >= -8.001);
}

#[test]
fn drawings_of_a_stranger_ask_nothing_of_the_canvas_beyond_the_plot() {
    let (bars, scene) = plotted();
    let scale = Scale::new(&scene, Timeline::new(&bars, Some(60.0)));
    let ink = ink();
    let places = [
        point(3_600.0, 158.0),
        point(f64::MAX, f64::MAX),
        point(f64::MIN, f64::MIN),
        point(4_800.0, f64::MIN),
        point(f64::MAX, 0.0),
        point(3_600.0, 1e-300),
    ];
    for kind in Kind::ALL {
        for at in 0..places.len().pow(3) {
            let points = [at, at / places.len(), at / places.len().pow(2)];
            let points = points.map(|at| places[at % places.len()]);
            let item = Item {
                kind,
                points: points[..kind.anchors()].to_vec(),
                emphasis: Emphasis::Picked,
            };
            let painted = Record::of(&paint(&scale, &[item], &ink).finish());
            let lines = painted
                .lines
                .iter()
                .flat_map(|line| [line.from.0, line.from.1]);
            let texts = painted.texts.iter().flat_map(|text| [text.x, text.y]);
            let boxes = painted.boxes.iter().flat_map(|(sides, _)| *sides);
            for number in lines.chain(boxes) {
                assert!(number.abs() <= 520.0, "{kind:?} {points:?}: {number}");
            }
            for number in texts {
                // One that begins before the plot may reach into it.
                assert!(
                    number.is_finite() && number <= 520.0,
                    "{kind:?} {points:?}: {number}"
                );
            }
        }
    }
    // Nor are there more of them, or of indicators, than are drawn in time.
    let line = |price: usize| json!({ "type": "hline", "market": "m", "points": [[1, price]] });
    let settings = ChartSettings::from(json!({
        "drawings": (0..5_000).map(line).collect::<Vec<_>>(),
        "indicators": vec![json!({ "type": "ema" }); 5_000],
    }));
    let drawings = settings.drawings();
    assert_eq!(drawings.len(), 500);
    assert_eq!(drawings[499].points(), [point(1.0, 4_999.0)]);
    assert_eq!(settings.indicators().len(), 50);
}

#[test]
fn a_press_takes_a_point_or_a_line_and_a_drag_moves_what_it_took() {
    let (bars, scene) = plotted();
    let scale = Scale::new(&scene, Timeline::new(&bars, Some(60.0)));
    // A trend line from (100, 50) to (300, 100), and over it a
    // retracement from (200, 40) to (400, 90).
    let (from, to) = (point(3_600.0, 158.0), point(4_800.0, 108.0));
    let trend = Drawing::new(Kind::Trend, "m", vec![from, to]).unwrap();
    let ends = vec![point(4_200.0, 168.0), point(5_400.0, 118.0)];
    let fib = Drawing::new(Kind::Fib, "m", ends).unwrap();
    let drawings = [(0, &trend), (1, &fib)];
    let takes = |at: (f64, f64)| hit(&scale, &drawings, None, at);

    assert_eq!(takes((103.0, 52.0)), Some((0, Grip::Point(0))));
    assert_eq!(takes((160.0, 66.0)), Some((0, Grip::Body)));
    assert_eq!(takes((30.0, 110.0)), None);
    // A level of the retracement is its line as much as its diagonal.
    assert_eq!(takes((350.0, 66.0)), Some((1, Grip::Body)));
    assert_eq!(takes((300.0, 66.0)), Some((1, Grip::Body)));
    // Where two cross, the one on top is taken...
    assert_eq!(takes((250.0, 88.5)), Some((1, Grip::Body)));
    // ...but a point of the picked one before any other's.
    let other = Drawing::new(Kind::Trend, "m", vec![from, point(5_400.0, 198.0)]).unwrap();
    let stacked = [(0, &trend), (1, &other)];
    assert_eq!(
        hit(&scale, &stacked, None, (100.0, 50.0)),
        Some((1, Grip::Point(0)))
    );
    assert_eq!(
        hit(&scale, &stacked, Some(0), (100.0, 50.0)),
        Some((0, Grip::Point(0)))
    );

    // A point taken moves alone, by as much as the pointer did.
    let grabbed = scale.anchor(100.0, 50.0).unwrap();
    let pulled = moved(
        &scale,
        trend.points(),
        Grip::Point(0),
        grabbed,
        (120.0, 70.0),
    )
    .unwrap();
    assert!(same_point(pulled[0], point(3_720.0, 138.0)));
    assert_eq!(pulled[1], to);
    // The line taken moves whole.
    let grabbed = scale.anchor(200.0, 75.0).unwrap();
    let carried = moved(&scale, trend.points(), Grip::Body, grabbed, (210.0, 65.0)).unwrap();
    assert!(same_point(carried[0], point(3_660.0, 168.0)));
    assert!(same_point(carried[1], point(4_860.0, 118.0)));

    // A horizontal line is taken anywhere along the plot, at its price; a
    // rectangle by its edges and not its inside, which is the plot's.
    let level = Drawing::new(Kind::Horizontal, "m", vec![point(3_240.0, 137.6)]).unwrap();
    let zone = Drawing::new(Kind::Rectangle, "m", vec![from, to]).unwrap();
    let shapes = [(0, &level), (1, &zone)];
    let takes = |at: (f64, f64)| hit(&scale, &shapes, None, at);
    assert_eq!(takes((20.0, 72.0)), Some((0, Grip::Body)));
    assert_eq!(takes((40.0, 70.0)), Some((0, Grip::Point(0))));
    assert_eq!(takes((20.0, 80.0)), None);
    assert_eq!(takes((200.0, 52.0)), Some((1, Grip::Body)));
    assert_eq!(takes((300.0, 50.0)), Some((1, Grip::Body)));
    assert_eq!(takes((100.0, 50.0)), Some((1, Grip::Point(0))));
    assert_eq!(takes((200.0, 85.0)), None);

    // A channel is taken by either of its lines (the other is 20 points
    // under the first) and by the point the other goes through, and not
    // between them.
    let through = point(4_200.0, 113.0);
    let channel = Drawing::new(Kind::Channel, "m", vec![from, to, through]).unwrap();
    let alone = [(0, &channel)];
    let takes = |at: (f64, f64)| hit(&scale, &alone, None, at);
    assert_eq!(takes((200.0, 75.0)), Some((0, Grip::Body)));
    assert_eq!(takes((150.0, 82.0)), Some((0, Grip::Body)));
    assert_eq!(takes((200.0, 95.0)), Some((0, Grip::Point(2))));
    assert_eq!(takes((200.0, 85.0)), None);

    // A position is taken by its edges and not its zones, and its stop
    // where its handle is: at the target's end of the stop's line.
    let planned = vec![
        point(3_600.0, 157.6),
        point(4_800.0, 187.6),
        point(4_200.0, 142.6),
    ];
    let plan = Drawing::new(Kind::Position, "m", planned).unwrap();
    let alone = [(0, &plan)];
    let takes = |at: (f64, f64)| hit(&scale, &alone, None, at);
    assert_eq!(takes((300.0, 65.0)), Some((0, Grip::Point(2))));
    assert_eq!(takes((200.0, 65.0)), Some((0, Grip::Body)));
    assert_eq!(takes((100.0, 35.0)), Some((0, Grip::Body)));
    assert_eq!(takes((200.0, 35.0)), None);
    assert_eq!(takes((200.0, 58.0)), None);
    // The stop taken there moves to the price the pointer goes to, and
    // leaves the entry and the target where they were.
    let grabbed = scale.anchor(300.0, 65.0).unwrap();
    let pulled = moved(
        &scale,
        plan.points(),
        Grip::Point(2),
        grabbed,
        (310.0, 75.0),
    )
    .unwrap();
    assert_eq!(pulled[..2], plan.points()[..2]);
    assert!(close(pulled[2].price(), 132.6));
}

#[test]
fn a_draft_places_its_points_one_after_another() {
    let (first, second) = (point(60.0, 100.0), point(120.0, 110.0));
    let mut draft = Draft::begin(Kind::Trend, first);
    // Its first point is placed; the next follows the pointer from there.
    assert_eq!(draft.points(), [first, first]);
    draft.aim(second);
    assert_eq!(draft.points(), [first, second]);
    assert_eq!(draft.place(), Some(vec![first, second]));
    // One of a single point is that point, placed as it begins.
    let mut draft = Draft::begin(Kind::Horizontal, first);
    assert_eq!(draft.points(), [first]);
    assert_eq!(draft.place(), Some(vec![first]));
    // One of three: its second placed, the third follows from there.
    let third = point(180.0, 90.0);
    let mut draft = Draft::begin(Kind::Channel, first);
    assert_eq!(draft.points(), [first, first]);
    draft.aim(second);
    assert_eq!(draft.place(), None);
    assert_eq!(draft.points(), [first, second, second]);
    draft.aim(third);
    assert_eq!(draft.place(), Some(vec![first, second, third]));
}

/// What the drawings' canvas showed when it was last painted: where each
/// of its lines starts, how many rectangles it filled, and its texts.
#[derive(Clone, Default)]
struct Painted {
    lines: Vec<(f32, f32)>,
    boxes: usize,
    texts: Vec<String>,
}

/// Where layout put the view whose test id is `id`, in the window.
fn placed(app: &Headless, id: &str) -> Option<Bounds<Points>> {
    let nodes = app.screen().layout_nodes().into_iter();
    nodes
        .filter(|node| node.test_id.as_deref() == Some(id))
        .map(|node| node.bounds)
        .next()
}

/// What every canvas was last painted with, as the app goes.
#[derive(Clone, Default)]
struct Canvases(Arc<Mutex<HashMap<NodeId, Record>>>);

/// What the indicators' canvases show on the plot, side by side.
#[derive(Debug, Default, PartialEq)]
struct Indicated {
    /// The columns, and the segments of lines, that start on the plot.
    columns: usize,
    lines: usize,
    /// The levels, and the filled shapes on any of them.
    levels: usize,
    areas: usize,
    /// How far right on the plot the last of those segments starts.
    furthest: f32,
}

impl Canvases {
    fn of(app: &mut Headless) -> Self {
        let canvases = Self::default();
        let seen = canvases.clone();
        app.observe(move |_, batch| batch.items.iter().for_each(|item| seen.see(item)));
        canvases
    }

    fn see(&self, item: &MountItem) {
        if let MountItem::Canvas { id, drawing } = item {
            self.0.lock().unwrap().insert(*id, Record::of(drawing));
        }
    }

    fn indicated(&self, screen: &Screen) -> Indicated {
        let nodes = screen.layout_nodes();
        let is = |id: &Option<Arc<str>>, name: &str| {
            id.as_deref().is_some_and(|id| id.starts_with(name))
        };
        let plot = nodes.iter().find(|node| is(&node.test_id, "chart-plot"));
        let plot = plot.expect("the plot").bounds;
        let painted = self.0.lock().unwrap();
        let mut shown = Indicated::default();
        // A segment over the edge of two canvases is on both: told apart
        // by where it starts on the plot.
        let mut columns = std::collections::HashSet::new();
        let mut lines = std::collections::HashSet::new();
        for node in &nodes {
            let Some(record) = painted.get(&node.id) else {
                continue;
            };
            if is(&node.test_id, "chart-indicator-level-") {
                assert!(record.lines.len() == 1 && record.lines[0].dashed);
                shown.levels += 1;
            }
            if !is(&node.test_id, "chart-indicator-lines-") {
                continue;
            }
            let on = node.bounds.origin.x.0 - plot.origin.x.0;
            let fine = |at: f32| (at * 50.0).round() as i32;
            let width = plot.size.width.0;
            for ([x, y, ..], _) in &record.boxes {
                if (0.0..width).contains(&(on + x)) {
                    columns.insert((fine(on + x), fine(*y)));
                }
            }
            for line in &record.lines {
                let x = on + line.from.0;
                if !(0.0..width).contains(&x) {
                    continue;
                }
                lines.insert((fine(x), fine(line.from.1)));
                shown.furthest = shown.furthest.max(x);
            }
            shown.areas += record.areas.len();
        }
        (shown.columns, shown.lines) = (columns.len(), lines.len());
        shown
    }
}

/// The member `name` of the first object of `value` that has one.
fn member<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Object(members) => members
            .get(name)
            .or_else(|| members.values().find_map(|inner| member(inner, name))),
        Value::Array(items) => items.iter().find_map(|inner| member(inner, name)),
        _ => None,
    }
}

#[test]
fn drawings_are_made_picked_moved_and_removed_on_the_plot() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    let shown = Arc::new(Mutex::new(Painted::default()));
    {
        let shown = shown.clone();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if let MountItem::Canvas { drawing, .. } = item {
                    let record = Record::of(drawing);
                    *shown.lock().unwrap() = Painted {
                        lines: record.lines.iter().map(|line| line.from).collect(),
                        boxes: record.boxes.len(),
                        texts: record.words().into_iter().map(str::to_owned).collect(),
                    };
                }
            }
        });
    }
    let painted = move || shown.lock().unwrap().clone();
    let plot_width = |screen: &Screen| {
        let nodes = screen.layout_nodes().into_iter();
        let mut grids = nodes.filter(|node| node.test_id.as_deref() == Some("chart-grid"));
        grids.next().map(|grid| grid.bounds.size.width.0)
    };
    // What the chart's tab saved under `name`, and as its drawings.
    let saved = {
        let storage = storage.clone();
        move |name: &str| saved_member(&storage, name)
    };
    let drawings = move || saved_list(&storage, "drawings");
    let pause = Duration::from_millis(200);
    let by = |x: f32, y: f32| Point::new(px(x), px(y));

    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();

    // With the trend line's tool in hand, a drag on the plot (from its
    // middle) draws one instead of panning: it is saved on the market
    // charted, and picked, a handle on each of its points.
    app.press("Trend line").unwrap();
    app.drag("id:chart-plot", by(120.0, -60.0), DragOptions::default())
        .unwrap();
    app.wait_until("the trend line", WAIT, |_| drawings().len() == 1)
        .unwrap();
    app.wait(pause).unwrap();
    let made = drawings();
    assert_eq!(made[0]["type"], "trend");
    assert_eq!(made[0]["market"], "bybit:BTC/USDT:USDT");
    let line = painted();
    assert_eq!((line.lines.len(), line.boxes), (1, 2));
    // The plot is 512 points wide: its middle is where the drag began.
    let start = line.lines[0];
    assert!((start.0 - 256.0).abs() < 0.01, "{start:?}");

    // Escape unpicks it, and a click on it picks it again.
    app.press_key("Escape").unwrap();
    app.wait_until("no handles", WAIT, |_| painted().boxes == 0)
        .unwrap();
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("its handles", WAIT, |_| painted().boxes == 2)
        .unwrap();
    assert_eq!(drawings(), made);

    // A drag from its first point moves that point with the pointer and
    // leaves the other where it was.
    app.drag("id:chart-plot", by(40.0, 30.0), DragOptions::default())
        .unwrap();
    app.wait_until("the moved point", WAIT, |_| drawings() != made)
        .unwrap();
    app.wait(pause).unwrap();
    let moved = drawings();
    assert_eq!(moved.len(), 1);
    assert_ne!(moved[0]["points"][0], made[0]["points"][0]);
    assert_eq!(moved[0]["points"][1], made[0]["points"][1]);
    let end = painted().lines[0];
    assert!((end.0 - start.0 - 40.0).abs() < 0.01 && (end.1 - start.1 - 30.0).abs() < 0.01);

    // Delete removes the picked drawing.
    app.press_key("Delete").unwrap();
    app.wait_until("no drawing", WAIT, |_| drawings().is_empty())
        .unwrap();
    app.wait_until("an empty canvas", WAIT, |_| painted().lines.is_empty())
        .unwrap();

    // A measurement says what is between its points (80 points left of
    // the middle and 50 under it: older, and lower), is not saved, and
    // goes with the next press.
    app.press("Measure").unwrap();
    app.drag("id:chart-plot", by(-80.0, 50.0), DragOptions::default())
        .unwrap();
    app.wait_until("the measurement", WAIT, |_| painted().texts.len() == 2)
        .unwrap();
    let said = painted().texts;
    assert!(
        said[0].starts_with('-') && said[0].ends_with("%)"),
        "{said:?}"
    );
    assert!(said[1].starts_with("34 bars, 34m"), "{said:?}");
    assert!(drawings().is_empty());
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("no measurement", WAIT, |_| painted().texts.is_empty())
        .unwrap();

    // Escape puts a tool away: the drag after it draws nothing.
    app.press("Trend line").unwrap();
    app.press_key("Escape").unwrap();
    app.drag("id:chart-plot", by(60.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert!(drawings().is_empty() && painted().lines.is_empty());

    // A horizontal line by one click: it is across the plot at the price
    // pressed, which it says, with its one handle.
    app.press("Horizontal line").unwrap();
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("the horizontal line", WAIT, |_| drawings().len() == 1)
        .unwrap();
    assert_eq!(drawings()[0]["type"], "hline");
    assert_eq!(drawings()[0]["points"].as_array().map(Vec::len), Some(1));
    app.wait_until("its line and its price", WAIT, |_| {
        let level = painted();
        (level.lines.len(), level.boxes, level.texts.len()) == (1, 1, 1)
    })
    .unwrap();
    assert!(painted().lines[0].0.abs() < 0.01);
    app.press_key("Delete").unwrap();
    app.wait_until("no drawing", WAIT, |_| drawings().is_empty())
        .unwrap();

    // A rectangle by a drag, corner to corner: its tint, its four edges
    // and a handle on each of its points.
    app.press("Rectangle").unwrap();
    app.drag("id:chart-plot", by(120.0, -60.0), DragOptions::default())
        .unwrap();
    app.wait_until("the rectangle", WAIT, |_| drawings().len() == 1)
        .unwrap();
    assert_eq!(drawings()[0]["type"], "rect");
    app.wait_until("its edges", WAIT, |_| {
        let zone = painted();
        (zone.lines.len(), zone.boxes) == (4, 3)
    })
    .unwrap();
    app.press_key("Delete").unwrap();
    app.wait_until("no drawing", WAIT, |_| drawings().is_empty())
        .unwrap();
    app.wait_until("an empty canvas", WAIT, |_| painted().lines.is_empty())
        .unwrap();

    // A channel by a drag and a press: the drag draws its first line, and
    // the next press places the point its other line goes through (here
    // where the first began). Its dashed middle, its two lines and a
    // handle on each of its three points.
    app.press("Parallel channel").unwrap();
    app.drag("id:chart-plot", by(120.0, -60.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert!(drawings().is_empty());
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("the channel", WAIT, |_| drawings().len() == 1)
        .unwrap();
    assert_eq!(drawings()[0]["type"], "channel");
    assert_eq!(drawings()[0]["points"].as_array().map(Vec::len), Some(3));
    app.wait_until("its lines", WAIT, |_| {
        let channel = painted();
        (channel.lines.len(), channel.boxes) == (3, 3)
    })
    .unwrap();
    app.press_key("Delete").unwrap();
    app.wait_until("no drawing", WAIT, |_| drawings().is_empty())
        .unwrap();

    // A position the same way: its entry and its target by the drag (up
    // the plot: a long), its stop by the next press, here at the entry's
    // price, where it risks nothing yet. The reward's zone, its three
    // lines and handles, and what the target, the stop and the entry say.
    app.press("Long/short position").unwrap();
    app.drag("id:chart-plot", by(120.0, -60.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert!(drawings().is_empty());
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("the position", WAIT, |_| drawings().len() == 1)
        .unwrap();
    assert_eq!(drawings()[0]["type"], "position");
    assert_eq!(drawings()[0]["points"].as_array().map(Vec::len), Some(3));
    app.wait_until("its zones", WAIT, |_| {
        let plan = painted();
        (plan.lines.len(), plan.boxes, plan.texts.len()) == (3, 4, 3)
    })
    .unwrap();
    let said = painted().texts;
    assert!(
        said[0].starts_with("Target ") && said[0].contains("(+"),
        "{said:?}"
    );
    assert!(said[1].starts_with("Stop ") && said[1].ends_with("(+0.00%)"));
    assert!(said[2].starts_with("Long ") && !said[2].contains("R:R"));
    app.press_key("Delete").unwrap();
    app.wait_until("no drawing", WAIT, |_| drawings().is_empty())
        .unwrap();
    app.wait_until("an empty canvas", WAIT, |_| painted().lines.is_empty())
        .unwrap();

    // A retracement by two presses: a click places its first point, and
    // the next press, wherever it is let go, its second.
    app.press("Fib retracement").unwrap();
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert!(drawings().is_empty());
    app.drag("id:chart-plot", by(100.0, 80.0), DragOptions::default())
        .unwrap();
    app.wait_until("the retracement", WAIT, |_| drawings().len() == 1)
        .unwrap();
    app.wait(pause).unwrap();
    assert_eq!(drawings()[0]["type"], "fib");
    let levels = painted();
    assert_eq!((levels.lines.len(), levels.texts.len()), (8, 7));
    assert!(levels.texts[0].starts_with("0 (") && levels.texts[6].starts_with("1 ("));

    // Removing the market's drawings asks twice.
    app.press("Remove drawings").unwrap();
    app.wait_for("Remove 1 drawing?").unwrap();
    assert_eq!(drawings().len(), 1);
    app.press("Remove 1 drawing?").unwrap();
    app.wait_until("no drawings", WAIT, |_| drawings().is_empty())
        .unwrap();

    // The toolbar is 28 points of the chart's 626 while it is open, the
    // button that closes it in its bottom corner, and the plot's area
    // starts 12 points past it.
    let chart = placed(&app, "chart").expect("the chart");
    let toolbar = placed(&app, "chart-tools").expect("the toolbar");
    let close = placed(&app, "chart-tools-hide").expect("its bottom button");
    let beside = placed(&app, "chart-plot").expect("the plot");
    assert_eq!(chart.size.width.0, 626.0);
    assert_eq!(toolbar.size.width.0, 28.0);
    assert_eq!(beside.origin.x.0 - chart.origin.x.0, 40.0);
    assert_eq!(toolbar.size.height, chart.size.height);
    assert_eq!(close.origin.x, chart.origin.x);
    assert_eq!(close.bottom(), chart.bottom());
    assert_eq!(plot_width(app.screen()), Some(512.0));
    assert!(!app.screen().matches("Show drawing tools").unwrap());

    // Closed (which is saved), it takes no room: the plot has its width
    // too, and its tools are gone.
    assert_eq!(saved("showDrawingTools"), None);
    app.press("Hide drawing tools").unwrap();
    app.wait_for("Show drawing tools").unwrap();
    assert_eq!(saved("showDrawingTools"), Some(json!(false)));
    app.wait_until("the plot's whole width", WAIT, |screen| {
        plot_width(screen) == Some(540.0)
    })
    .unwrap();
    for gone in ["Hide drawing tools", "Trend line", "Remove drawings"] {
        assert!(!app.screen().matches(gone).unwrap(), "{gone}");
    }
    // Nothing beside the plot is the toolbar's then: the plot's area
    // starts at its own inset from the chart's left edge.
    let surface = placed(&app, "chart-plot").expect("the plot");
    assert_eq!(surface.origin.x.0 - chart.origin.x.0, 12.0);
    assert_eq!(surface.size.width.0, 540.0);
    // The badge that opens it floats on the plot: thin, all of it over
    // the plot's area, 4 points inside its left edge and halfway down it.
    let badge = placed(&app, "chart-tools-show").expect("the badge");
    assert_eq!((badge.size.width.0, badge.size.height.0), (10.0, 20.0));
    assert_eq!(badge.origin.x.0 - surface.origin.x.0, 4.0);
    assert!(badge.origin.y >= surface.origin.y && badge.bottom() <= surface.bottom());
    assert!(badge.right() <= surface.right());
    assert!((badge.center().y.0 - surface.center().y.0).abs() <= 0.5);

    // A press on the badge brings the toolbar out again.
    app.press("Show drawing tools").unwrap();
    app.wait_for("Hide drawing tools").unwrap();
    assert_eq!(saved("showDrawingTools"), None);
    app.wait_until("the plot beside the toolbar", WAIT, |screen| {
        plot_width(screen) == Some(512.0)
    })
    .unwrap();
    assert!(app.screen().matches("Trend line").unwrap());
    assert!(!app.screen().matches("Show drawing tools").unwrap());
}

/// One-minute bars from time 0, each all at its close of `closes`.
fn closing(closes: &[f64]) -> Vec<Candle> {
    let bars = closes.iter().enumerate();
    bars.map(|(bar, close)| Candle {
        time: bar as f64 * 60.0,
        open: *close,
        high: *close,
        low: *close,
        close: *close,
        volume: None,
    })
    .collect()
}

/// A `kind` of indicator computed with `inputs`, one a input of its kind.
fn indicator(kind: indicators::Kind, inputs: &[f64]) -> Indicator {
    let inputs = inputs.iter().enumerate();
    inputs.fold(Indicator::new(kind, &[]), |indicator, (at, value)| {
        indicator.with_input(at, *value)
    })
}

/// The colors the indicators' layer paints in, each told apart.
fn indicator_ink() -> indicators::Ink {
    let shade = |hue: f32| hsla(hue, 1.0, 0.5, 1.0);
    indicators::Ink {
        plain: [0.0, 0.1, 0.2, 0.3, 0.4].map(shade),
        quiet: [0.5, 0.6, 0.7, 0.8, 0.9].map(shade),
        rising: shade(0.45),
        falling: shade(0.95),
        rose: shade(0.25),
        fell: shade(0.75),
        guide: shade(0.15),
        filled_rising: shade(0.35),
        filled_falling: shade(0.85),
    }
}

/// Whether `line` has `values` at the bars from the first on, but for
/// rounding.
fn runs(line: &indicators::Line, values: &[Option<f64>]) -> bool {
    values
        .iter()
        .enumerate()
        .all(|(bar, value)| match (line.at(bar), value) {
            (Some(left), Some(right)) => close(left, *right),
            (None, None) => true,
            _ => false,
        })
}

#[test]
fn indicators_are_saved_with_their_inputs_and_read_leniently() {
    use indicators::Kind;
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    assert!(ChartSettings::default().indicators().is_empty());

    // One starts with its kind's inputs as they start, showing, in the
    // first color no other has.
    let ema = Indicator::new(Kind::Ema, &[]);
    assert_eq!(ema.title(), "EMA 20");
    assert_eq!((ema.color(), ema.hidden()), (LinkColor::Yellow, false));
    let bands = Indicator::new(Kind::Bands, std::slice::from_ref(&ema))
        .with_input(1, 2.5)
        .with_hidden(true);
    assert_eq!(bands.title(), "BB 20 2.5");
    assert_eq!(bands.color(), LinkColor::Blue);
    let settings = ChartSettings::default().with_indicators(vec![ema.clone(), bands]);
    let value = saved(&settings);
    assert_eq!(
        value,
        json!({
            "indicators": [
                { "type": "ema", "length": 20, "color": "yellow" },
                { "type": "bb", "length": 20, "mult": 2.5, "color": "blue", "hidden": true },
            ],
        })
    );
    assert_eq!(ChartSettings::from(value), settings);

    // A choice is saved by its name, and read by it in either case.
    let vwap = Indicator::new(Kind::Vwap, &[]);
    assert_eq!(vwap.title(), "VWAP Day");
    let weekly = vwap.clone().with_input(0, 1.0);
    assert_eq!(weekly.title(), "VWAP Week");
    let settings = ChartSettings::default().with_indicators(vec![vwap, weekly]);
    let value = saved(&settings);
    assert_eq!(
        value,
        json!({
            "indicators": [
                { "type": "vwap", "anchor": "day", "color": "yellow" },
                { "type": "vwap", "anchor": "week", "color": "yellow" },
            ],
        })
    );
    assert_eq!(ChartSettings::from(value), settings);
    let lenient = ChartSettings::from(json!({
        "indicators": [
            { "type": "vwap", "anchor": "MONTH" },
            { "type": "vwap", "anchor": "year" },
            { "type": "vwap", "anchor": 1 },
            { "type": "sma", "length": 50 },
        ],
    }));
    let titles: Vec<String> = lenient.indicators().iter().map(Indicator::title).collect();
    assert_eq!(titles, ["VWAP Month", "VWAP Day", "VWAP Week", "SMA 50"]);

    // A trend is saved with its range's length and its factor. It is not
    // drawn in a color of its own, so it takes none from the next.
    let trend = Indicator::new(Kind::Supertrend, &[]);
    assert_eq!(trend.title(), "ST 10 3");
    assert!(!Kind::Supertrend.colored() && Kind::Donchian.colored());
    let channels = Indicator::new(Kind::Donchian, std::slice::from_ref(&trend));
    assert_eq!(channels.title(), "DC 20");
    assert_eq!(channels.color(), LinkColor::Yellow);
    let settings =
        ChartSettings::default().with_indicators(vec![trend.with_input(1, 2.5), channels]);
    let value = saved(&settings);
    assert_eq!(
        value,
        json!({
            "indicators": [
                { "type": "supertrend", "length": 10, "factor": 2.5, "color": "yellow" },
                { "type": "donchian", "length": 20, "color": "yellow" },
            ],
        })
    );
    assert_eq!(ChartSettings::from(value), settings);

    // The four after those: channels about an average with their range's
    // length under a name of its own, a Hull average over nine bars, the
    // cloud's four lengths, and an anchored average, which has no input
    // and is saved with its anchor (`from`) once it has one.
    let keltner = Indicator::new(Kind::Keltner, &[]);
    let hull = Indicator::new(Kind::Hull, &[]);
    let cloud = Indicator::new(Kind::Ichimoku, &[]);
    let anchored = Indicator::new(Kind::Avwap, &[]);
    let titles = [&keltner, &hull, &cloud, &anchored].map(Indicator::title);
    assert_eq!(
        titles,
        ["KC 20 2 10", "HMA 9", "Ichimoku 9 26 52 26", "AVWAP"]
    );
    // Only an anchored kind takes an anchor, and only a time.
    assert_eq!(hull.clone().with_anchor(120.0), hull);
    assert_eq!(anchored.clone().with_anchor(f64::NAN), anchored);
    let from = anchored.clone().with_anchor(1_700_000_040.0);
    assert_eq!(from.anchor(), Some(1_700_000_040.0));
    let settings = ChartSettings::default().with_indicators(vec![
        keltner.with_input(1, 1.5).with_input(2, 14.0),
        hull,
        cloud.with_input(3, 30.0),
        anchored,
        from,
    ]);
    let value = saved(&settings);
    assert_eq!(
        value,
        json!({
            "indicators": [
                { "type": "kc", "length": 20, "mult": 1.5, "atr": 14, "color": "yellow" },
                { "type": "hma", "length": 9, "color": "yellow" },
                {
                    "type": "ichimoku",
                    "conversion": 9,
                    "base": 26,
                    "span": 52,
                    "displacement": 30,
                    "color": "yellow",
                },
                { "type": "avwap", "color": "yellow" },
                { "type": "avwap", "color": "yellow", "from": 1_700_000_040.0 },
            ],
        })
    );
    assert_eq!(ChartSettings::from(value), settings);
    // An anchor that is no time is none, a whole one is a time, and a
    // kind without one reads none.
    let lenient = ChartSettings::from(json!({
        "indicators": [
            { "type": "avwap", "from": "yesterday" },
            { "type": "avwap", "from": 120 },
            { "type": "ema", "from": 120 },
            { "type": "ichimoku", "base": 0, "span": "long" },
        ],
    }));
    let anchors: Vec<Option<f64>> = lenient.indicators().iter().map(Indicator::anchor).collect();
    assert_eq!(anchors, [None, Some(120.0), None, None]);
    assert_eq!(lenient.indicators()[3].title(), "Ichimoku 9 1 52 26");

    // Once every color is taken they go round again.
    let mut five: Vec<Indicator> = Vec::new();
    for _ in COLORS {
        let next = Indicator::new(Kind::Ema, &five);
        five.push(next);
    }
    let colors: Vec<LinkColor> = five.iter().map(Indicator::color).collect();
    assert_eq!(colors, COLORS);
    assert_eq!(Indicator::new(Kind::Tema, &five).color(), COLORS[0]);

    // An input takes the nearest of its values, and what it starts as
    // for no number.
    let length = |value: f64| ema.clone().with_input(0, value).inputs()[0];
    assert_eq!((length(0.0), length(20.4), length(1e9)), (1.0, 20.0, 500.0));
    assert_eq!(length(f64::NAN), 20.0);

    // What is no indicator is left out (a kind Lattice does not know),
    // and one that is reads with what it can: an input of the wrong type
    // as it starts, one out of its range as the nearest in it.
    let damaged = ChartSettings::from(json!({
        "indicators": [
            { "type": "ema", "length": "9", "color": "purple" },
            { "type": "tema", "length": 9000.4, "color": "red", "hidden": "yes" },
            { "type": "zigzag", "length": 14 },
            { "type": "bb", "length": 0, "mult": 2.2, "hidden": true },
            "ema",
        ],
    }));
    let read = damaged.indicators();
    let titles: Vec<String> = read.iter().map(Indicator::title).collect();
    assert_eq!(titles, ["EMA 20", "TEMA 500", "BB 1 2"]);
    let colors: Vec<LinkColor> = read.iter().map(Indicator::color).collect();
    assert_eq!(
        colors,
        [LinkColor::Yellow, LinkColor::Red, LinkColor::Yellow]
    );
    let hidden: Vec<bool> = read.iter().map(Indicator::hidden).collect();
    assert_eq!(hidden, [false, false, true]);
    let none = ChartSettings::from(json!({ "indicators": "ema" }));
    assert_eq!(none, ChartSettings::default());
}

#[test]
fn indicators_are_computed_from_the_closes() {
    use indicators::Kind;
    let rising = closing(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);

    // An average over three bars starts at the third, as their mean, and
    // then goes half the way to each close: a bar behind a steady rise.
    let ema = indicator(Kind::Ema, &[3.0]).lines(&rising);
    let [average] = ema.as_slice() else {
        panic!("an average is one line: {ema:?}");
    };
    let behind = [None, None, Some(2.0), Some(3.0), Some(4.0), Some(5.0)];
    assert!(runs(average, &behind) && average.at(6) == Some(6.0));
    assert!(!average.is_quiet() && average.at(7).is_none());

    // The triple one starts three averages in (each a bar, over two),
    // and is on a steady rise.
    let tema = indicator(Kind::Tema, &[2.0]).lines(&rising);
    let on = [None, None, None, Some(4.0), Some(5.0), Some(6.0), Some(7.0)];
    assert!(tema.len() == 1 && runs(&tema[0], &on), "{tema:?}");

    // Bands: the mean of the last bars, and two of their standard
    // deviations above and below it, drawn fainter.
    let spread = closing(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
    let bands = indicator(Kind::Bands, &[8.0, 2.0]).lines(&spread);
    let [basis, upper, lower] = bands.as_slice() else {
        panic!("bands are three lines: {bands:?}");
    };
    assert!(basis.at(6).is_none() && runs(basis, &[None; 7]));
    assert!(close(basis.at(7).unwrap(), 5.0));
    assert!(close(upper.at(7).unwrap(), 9.0) && close(lower.at(7).unwrap(), 1.0));
    assert_eq!(
        (basis.is_quiet(), upper.is_quiet(), lower.is_quiet()),
        (false, true, true)
    );
    // They move with the bars: flat closes have no spread.
    let narrow = indicator(Kind::Bands, &[2.0, 2.0]).lines(&closing(&[1.0, 3.0, 3.0]));
    assert!(runs(&narrow[0], &[None, Some(2.0), Some(3.0)]));
    assert!(runs(&narrow[1], &[None, Some(4.0), Some(3.0)]));
    assert!(runs(&narrow[2], &[None, Some(0.0), Some(3.0)]));

    // A simple average is the plain mean of the last bars: over three, a
    // bar behind a steady rise too.
    let sma = indicator(Kind::Sma, &[3.0]).lines(&rising);
    assert!(sma.len() == 1 && runs(&sma[0], &behind) && sma[0].at(6) == Some(6.0));
    let uneven = indicator(Kind::Sma, &[2.0]).lines(&closing(&[1.0, 3.0, 9.0, 4.0]));
    assert!(runs(&uneven[0], &[None, Some(2.0), Some(6.0), Some(6.5)]));

    // A volume-weighted average is what was paid a unit traded since its
    // period began, and starts over with the next: Sunday the 4th of
    // January 1970, the Monday after, Saturday the 31st and the 1st of
    // February, a unit traded in each.
    let days = [(3.0, 10.0), (4.0, 20.0), (30.0, 30.0), (31.0, 40.0)];
    let traded: Vec<Candle> = days
        .iter()
        .map(|(day, price)| {
            let bar = closing(&[*price])[0];
            Candle {
                time: day * 86_400.0,
                volume: Some(1.0),
                ..bar
            }
        })
        .collect();
    let vwap = |period: f64| indicator(Kind::Vwap, &[period]).lines(&traded).remove(0);
    let (daily, weekly, monthly) = (vwap(0.0), vwap(1.0), vwap(2.0));
    assert!(runs(
        &daily,
        &[Some(10.0), Some(20.0), Some(30.0), Some(40.0)]
    ));
    assert!(runs(
        &weekly,
        &[Some(10.0), Some(20.0), Some(30.0), Some(35.0)]
    ));
    assert!(runs(
        &monthly,
        &[Some(10.0), Some(15.0), Some(20.0), Some(40.0)]
    ));
    assert!(daily.restarts(0, 1) && weekly.restarts(1, 2) && !weekly.restarts(2, 3));
    assert!(!monthly.restarts(0, 2) && monthly.restarts(0, 3) && !monthly.restarts(3, 9));
    // What traded more weighs more, and a bar nothing traded in (or whose
    // venue does not say) leaves it where it was: nowhere before the
    // period's first trade.
    let mut sparse = closing(&[50.0, 10.0, 20.0, 90.0]);
    let volumes = [None, Some(1.0), Some(3.0), Some(0.0)];
    for (bar, volume) in sparse.iter_mut().zip(volumes) {
        bar.volume = volume;
    }
    let weighed = indicator(Kind::Vwap, &[]).lines(&sparse);
    assert!(runs(
        &weighed[0],
        &[None, Some(10.0), Some(17.5), Some(17.5)]
    ));

    // Donchian Channels are the highest high and the lowest low of the
    // last bars, and, fainter, the price midway between them.
    let ranges = [
        (5.0, 1.0),
        (6.0, 2.0),
        (4.0, 3.0),
        (7.0, 3.0),
        (3.0, 2.0),
        (2.0, 0.0),
    ];
    let ranging: Vec<Candle> = ranges
        .iter()
        .enumerate()
        .map(|(bar, (high, low))| Candle {
            time: bar as f64 * 60.0,
            open: *low,
            high: *high,
            low: *low,
            close: *low,
            volume: None,
        })
        .collect();
    let channels = indicator(Kind::Donchian, &[3.0]).lines(&ranging);
    let [basis, upper, lower] = channels.as_slice() else {
        panic!("channels are three lines: {channels:?}");
    };
    let highest = [None, None, Some(6.0), Some(7.0), Some(7.0), Some(7.0)];
    let lowest = [None, None, Some(1.0), Some(2.0), Some(2.0), Some(0.0)];
    let midway = [None, None, Some(3.5), Some(4.5), Some(4.5), Some(3.5)];
    assert!(runs(upper, &highest) && runs(lower, &lowest) && runs(basis, &midway));
    assert_eq!(
        (basis.is_quiet(), upper.is_quiet(), lower.is_quiet()),
        (true, false, false)
    );

    // Supertrend trails the bars by its factor of their average true
    // range (here over two bars, once): over them from its first value,
    // lower only while they stay under it, then under them from the bar
    // that closes over it (15, over 12), higher only, until one closes
    // under it (9, under 12.5). It starts over where it changes sides.
    let turning = closing(&[10.0, 12.0, 11.0, 15.0, 14.0, 9.0]);
    let trend = indicator(Kind::Supertrend, &[2.0, 1.0]).lines(&turning);
    let [trail] = trend.as_slice() else {
        panic!("a trend is one line: {trend:?}");
    };
    let trailed = [
        None,
        Some(13.0),
        Some(12.0),
        Some(12.5),
        Some(12.5),
        Some(12.375),
    ];
    assert!(runs(trail, &trailed), "{trail:?}");
    let sides: Vec<Option<bool>> = (1..6).map(|bar| trail.rising_at(bar)).collect();
    assert_eq!(
        sides,
        [
            Some(false),
            Some(false),
            Some(true),
            Some(true),
            Some(false)
        ]
    );
    assert!(trail.changes_sides() && trail.restarts(2, 3) && trail.restarts(4, 5));
    assert!(!trail.restarts(3, 4));
    // Another kind's line is no trend's: it has no side.
    assert!(!sma[0].changes_sides() && sma[0].rising_at(3).is_none());

    // Too few bars compute nothing, and a hidden one has no line.
    let long = indicator(Kind::Ema, &[20.0]).lines(&rising);
    assert!(runs(&long[0], &[None; 7]));
    let three = indicator(Kind::Ema, &[3.0]);
    let hidden = three.clone().with_hidden(true);
    assert!(hidden.lines(&rising).is_empty());

    // All of a chart's: how far they reach over some bars (what the
    // fitted prices make room for), and each one's lines while it is as
    // it was computed.
    let computed = charted(&[three.clone(), hidden.clone()], &rising);
    assert_eq!(computed.bars(), 7);
    assert_eq!(computed.reach(0, 7), Some((2.0, 6.0)));
    assert_eq!(computed.reach(3, 5), Some((3.0, 4.0)));
    assert_eq!(computed.reach(0, 2), None);
    assert!(
        computed
            .output_of(0, &three)
            .is_some_and(|output| output.lines.len() == 1)
    );
    assert!(computed.output_of(0, &hidden).is_none());
    assert!(computed.output_of(2, &three).is_none());
    assert!(!computed.is_empty() && !computed.is_blank());
    let unseen = charted(&[hidden], &rising);
    assert!(!unseen.is_empty() && unseen.is_blank());
    assert!(Computed::default().is_empty());
}

#[test]
fn indicator_lines_are_painted_through_their_buckets() {
    use indicators::Kind;
    // `plotted`'s bars, each closing a price above the one before, from
    // 100: an average over three is at 99 and its bar's number.
    let (mut bars, _) = plotted();
    for (bar, candle) in bars.iter_mut().enumerate() {
        candle.close = 100.0 + bar as f64;
    }
    let scene = Scene::build(&bars, &Viewport::showing(50.0), Mode::Candles, 500.0, 116.0);
    let ink = indicator_ink();
    let painted = |listed: &[Indicator], scene: &Scene| {
        let computed = charted(listed, &bars);
        Record::of(&indicators::paint(scene, &scene.whole(), &computed, &ink).finish())
    };
    let starts_at =
        |from: (f32, f32), x: f32, y: f32| (from.0 - x).abs() < 1e-3 && (from.1 - y).abs() < 1e-3;

    // One line through the middle of every bucket the scene has (the
    // fifty under the plot and the one before them), in its color: from
    // bar 49's 148, five points left of the plot, to bar 99's.
    let ema = indicator(Kind::Ema, &[3.0]);
    let line = painted(std::slice::from_ref(&ema), &scene);
    assert_eq!(line.lines.len(), 50);
    assert!(
        starts_at(line.lines[0].from, -5.0, 60.0),
        "{:?}",
        line.lines[0]
    );
    assert!(starts_at(line.lines[1].from, 5.0, 59.0));
    assert!(starts_at(line.lines[49].from, 485.0, 11.0));
    let yellow = ink.plain[LinkColor::Yellow.index()];
    assert!(line.lines.iter().all(|ruled| same(ruled.color, yellow)));
    assert!(line.lines.iter().all(|ruled| !ruled.dashed) && line.texts.is_empty());

    // It starts where its first value is: bar 59's, of sixty bars.
    let late = painted(&[indicator(Kind::Ema, &[60.0])], &scene);
    assert_eq!(late.lines.len(), 40);
    assert!((late.lines[0].from.0 - 95.0).abs() < 1e-3);

    // Bands are their basis and, fainter, the two about it; a hidden
    // indicator paints nothing, and the ones after it still do.
    let bands = Indicator::new(Kind::Bands, std::slice::from_ref(&ema));
    let hidden = ema.clone().with_hidden(true);
    let both = painted(&[hidden, bands], &scene);
    let blue = LinkColor::Blue.index();
    assert_eq!(both.lines.len(), 150);
    assert!(both.areas.is_empty());
    assert_eq!(both.ruled(ink.plain[blue]).len(), 50);
    assert_eq!(both.ruled(ink.quiet[blue]).len(), 100);

    // Where bars share a bucket (two each, on a plot a point a bar), the
    // line goes through the newest one's value over the bucket's middle:
    // from the second bucket, the first to hold a bar with one.
    let merged = Scene::build(
        &bars,
        &Viewport::showing(100.0),
        Mode::Candles,
        100.0,
        116.0,
    );
    assert_eq!(merged.bucket, 2);
    let line = painted(std::slice::from_ref(&ema), &merged);
    assert_eq!(line.lines.len(), 48);
    assert!(
        starts_at(line.lines[0].from, 3.0, 106.0),
        "{:?}",
        line.lines[0]
    );

    // A volume-weighted average is not joined across the start of its
    // period: midnight at bar 75 cuts one of its fifty lines out.
    let mut traded = bars.clone();
    for (bar, candle) in traded.iter_mut().enumerate() {
        candle.time = 86_400.0 + (bar as f64 - 75.0) * 60.0;
        candle.volume = Some(1.0);
    }
    let computed = charted(&[indicator(Kind::Vwap, &[])], &traded);
    let cut = Record::of(&indicators::paint(&scene, &scene.whole(), &computed, &ink).finish());
    assert_eq!(cut.lines.len(), 49);

    // A trend's line is in the bars' colors, a side at a time, and not
    // joined where it changes sides: under bars that rise a price each to
    // bar 74 (the rising ones' color through 26 of the buckets), over them
    // once they fall five a bar from bar 75 (the falling ones' through the
    // other 25).
    let mut turning = bars.clone();
    for (bar, candle) in turning.iter_mut().enumerate() {
        let price = if bar < 75 {
            100.0 + bar as f64
        } else {
            174.0 - 5.0 * (bar as f64 - 74.0)
        };
        (candle.open, candle.high, candle.low, candle.close) = (price, price, price, price);
    }
    let computed = charted(&[indicator(Kind::Supertrend, &[])], &turning);
    let sided = Record::of(&indicators::paint(&scene, &scene.whole(), &computed, &ink).finish());
    assert_eq!(sided.ruled(ink.rising).len(), 25);
    assert_eq!(sided.ruled(ink.falling).len(), 24);
    assert_eq!(sided.lines.len(), 49);
}

/// One-minute bars from time 0 of one price each (`prices`), in each of
/// which `volume` traded.
fn traded(prices: &[f64], volume: Option<f64>) -> Vec<Candle> {
    let mut bars = closing(prices);
    for bar in &mut bars {
        bar.volume = volume;
    }
    bars
}

#[test]
fn keltner_channels_are_an_average_and_bands_some_ranges_away() {
    use indicators::Kind;
    // Bars of one price each, a price above the one before: each one's
    // true range is 1 but the first's, which is 0.
    let rising = closing(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
    // The basis is the average over three: a bar behind the rise. The
    // range over two is the mean of the first two (0.5), then half the
    // way to each bar's: 0.75, 0.875, 0.9375. The bands are two of them
    // from the basis, from the first bar with both.
    let channels = indicator(Kind::Keltner, &[3.0, 2.0, 2.0]).lines(&rising);
    let [basis, upper, lower] = channels.as_slice() else {
        panic!("channels are three lines: {channels:?}");
    };
    assert!(runs(
        basis,
        &[None, None, Some(2.0), Some(3.0), Some(4.0), Some(5.0)]
    ));
    assert!(runs(
        upper,
        &[None, None, Some(3.5), Some(4.75), Some(5.875)]
    ));
    assert!(runs(
        lower,
        &[None, None, Some(0.5), Some(1.25), Some(2.125)]
    ));
    assert!(!basis.is_quiet() && upper.is_quiet() && lower.is_quiet());
    assert!(basis.at(6) == Some(6.0) && upper.at(7).is_none());

    // A range longer than the basis holds the bands back, not the basis:
    // over four it is 0.75 at the fourth bar (three ranges of 1 in four).
    let late = indicator(Kind::Keltner, &[2.0, 1.0, 4.0]).lines(&rising);
    assert!(runs(&late[0], &[None, Some(1.5), Some(2.5), Some(3.5)]));
    assert!(runs(&late[1], &[None, None, None, Some(4.25)]));
    assert!(runs(&late[2], &[None, None, None, Some(2.75)]));

    // As they start: over twenty bars, two ranges over ten away. Nothing
    // on fewer bars than either needs.
    let few = Indicator::new(Kind::Keltner, &[]).lines(&rising);
    assert!(few.iter().all(|line| line.reach(0, 7).is_none()));
    let flat = closing(&[5.0; 30]);
    let level = Indicator::new(Kind::Keltner, &[]).lines(&flat);
    assert!(level[0].at(18).is_none() && level[0].at(19) == Some(5.0));
    assert!(level[1].at(19) == Some(5.0) && level[2].at(29) == Some(5.0));
}

#[test]
fn a_hull_average_keeps_up_with_the_closes() {
    use indicators::Kind;
    // On a steady rise a weighted average over n is (n - 1) / 3 behind:
    // twice the one over two less the one over four is a third ahead, and
    // its average over two is on the closes. It starts where the one over
    // four has two values: the fifth bar.
    let rising = closing(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
    let hull = indicator(Kind::Hull, &[4.0]).lines(&rising);
    let [line] = hull.as_slice() else {
        panic!("a Hull average is one line: {hull:?}");
    };
    let on = [None, None, None, None, Some(5.0), Some(6.0), Some(7.0)];
    assert!(runs(line, &on) && line.at(7).is_none() && !line.is_quiet());

    // On closes that rise faster each bar: the averages over two are 6,
    // 29/3 and 43/3 from the fourth bar, the ones over four 4.5, 7.5 and
    // 11.5, so the differences are 7.5, 71/6 and 103/6, and their
    // averages over two 187/18 and 277/18.
    let faster = closing(&[1.0, 2.0, 4.0, 7.0, 11.0, 16.0]);
    let hull = indicator(Kind::Hull, &[4.0]).lines(&faster);
    let ahead = [
        None,
        None,
        None,
        None,
        Some(187.0 / 18.0),
        Some(277.0 / 18.0),
    ];
    assert!(runs(&hull[0], &ahead), "{hull:?}");

    // As it starts, over nine bars (four, and smoothed over three), its
    // first value is the eleventh bar's; an average over one bar is the
    // closes.
    let long = closing(&(0..20).map(f64::from).collect::<Vec<_>>());
    let hull = Indicator::new(Kind::Hull, &[]).lines(&long);
    assert!(hull[0].at(9).is_none() && close(hull[0].at(10).unwrap(), 10.0));
    assert!(close(hull[0].at(19).unwrap(), 19.0));
    // Over seven bars it smooths over two, the square root rounded down:
    // on a steady rise twice the average over three less the one over
    // seven is two thirds ahead, and its average over two a third ahead.
    // It starts on the eighth bar, where the one over seven has two values.
    let steady = closing(&(0..10).map(f64::from).collect::<Vec<_>>());
    let hull = indicator(Kind::Hull, &[7.0]).lines(&steady);
    assert!(hull[0].at(6).is_none(), "{hull:?}");
    assert!(close(hull[0].at(7).unwrap(), 7.0 + 1.0 / 3.0));
    assert!(close(hull[0].at(9).unwrap(), 9.0 + 1.0 / 3.0));
    let one = indicator(Kind::Hull, &[1.0]).lines(&faster);
    assert!(runs(&one[0], &[Some(1.0), Some(2.0), Some(4.0)]));
    assert!(
        Indicator::new(Kind::Hull, &[]).lines(&faster)[0]
            .at(5)
            .is_none()
    );
}

#[test]
fn the_ichimoku_cloud_is_displaced_ahead_of_its_bars_and_back() {
    use indicators::Kind;
    // Bars of one price each, a price above the one before. The
    // conversion line (over two) is half a price behind, the base line
    // (over three) one, span B (over four) one and a half, and span A is
    // midway between the first two. At a displacement of two the spans
    // are a bar ahead of the bars they were computed from, one past the
    // newest, and the closes are a bar back.
    let rising = closing(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let cloud = indicator(Kind::Ichimoku, &[2.0, 3.0, 4.0, 2.0]);
    let lines = cloud.lines(&rising);
    let [conversion, base, lead, lag, back] = lines.as_slice() else {
        panic!("a cloud is five lines: {lines:?}");
    };
    assert!(runs(
        conversion,
        &[
            None,
            Some(1.5),
            Some(2.5),
            Some(3.5),
            Some(4.5),
            Some(5.5),
            None
        ]
    ));
    assert!(runs(
        base,
        &[None, None, Some(2.0), Some(3.0), Some(4.0), Some(5.0), None]
    ));
    let ahead = [
        None,
        None,
        None,
        Some(2.25),
        Some(3.25),
        Some(4.25),
        Some(5.25),
        None,
    ];
    assert!(runs(lead, &ahead), "{lead:?}");
    let ahead = [
        None,
        None,
        None,
        None,
        Some(2.5),
        Some(3.5),
        Some(4.5),
        None,
    ];
    assert!(runs(lag, &ahead), "{lag:?}");
    let behind = [Some(2.0), Some(3.0), Some(4.0), Some(5.0), Some(6.0), None];
    assert!(runs(back, &behind), "{back:?}");
    assert_eq!((lead.end(), lag.end(), back.end()), (7, 7, 5));

    // The spans are in the bars' colors from end to end (A the rising
    // ones'), and the closes are fainter.
    assert_eq!(
        (lead.rising_at(3), lead.rising_at(6)),
        (Some(true), Some(true))
    );
    assert_eq!(lag.rising_at(5), Some(false));
    assert!(conversion.rising_at(3).is_none() && back.is_quiet() && !base.is_quiet());

    // Highs and lows, not closes: each line is midway between the highest
    // high and the lowest low of its bars.
    let mut ranging = rising.clone();
    for bar in &mut ranging {
        (bar.high, bar.low) = (bar.close + 2.0, bar.close - 1.0);
    }
    let lines = cloud.lines(&ranging);
    assert!(runs(&lines[0], &[None, Some(2.0), Some(3.0)]));
    assert!(runs(&lines[1], &[None, None, Some(2.5)]));

    // At a displacement of one nothing is displaced; as it starts, the
    // spans are 25 bars ahead and the closes 25 back, and on fewer bars
    // than a line needs it has no value.
    let level = indicator(Kind::Ichimoku, &[2.0, 3.0, 4.0, 1.0]).lines(&rising);
    assert!(runs(&level[2], &[None, None, Some(2.25)]) && level[2].end() == 6);
    assert!(runs(&level[4], &[Some(1.0), Some(2.0)]));
    let long = closing(&(0..60).map(f64::from).collect::<Vec<_>>());
    let lines = Indicator::new(Kind::Ichimoku, &[]).lines(&long);
    // Bar 25 is the first with a base line (12.5, and a conversion line
    // of 21): span A is their mean, 25 bars on.
    assert!(lines[0].at(7).is_none() && lines[0].at(8) == Some(4.0));
    assert!(lines[1].at(24).is_none() && lines[1].at(25) == Some(12.5));
    assert!(lines[2].at(49).is_none() && lines[2].at(50) == Some(16.75));
    assert!(lines[3].at(75).is_none() && lines[3].at(76) == Some(25.5));
    assert_eq!((lines[2].end(), lines[3].end()), (85, 85));
    assert!(lines[4].at(0) == Some(25.0) && lines[4].at(34) == Some(59.0));
    assert!(lines[4].at(35).is_none());
    let short = Indicator::new(Kind::Ichimoku, &[]).lines(&rising);
    assert!(
        short[..4]
            .iter()
            .all(|line| line.end() <= 6 && line.at(5).is_none())
    );
    // Closes displaced back past the first bar are gone.
    assert_eq!(short[4].end(), 0);
}

#[test]
fn the_fitted_prices_make_room_for_a_cloud_ahead_without_squeezing_the_bars() {
    use indicators::Kind;
    // A cloud whose every line is its bars' close, four bars ahead (or
    // back): past the newest of ten bars are the closes of bars 6 to 9.
    let cloud = indicator(Kind::Ichimoku, &[1.0, 1.0, 1.0, 5.0]);
    // The bars from `from` on go from `shown`'s low to its high.
    let room = |closes: &[f64], from: usize, to: usize, shown: (f64, f64)| {
        let bars = closing(closes);
        charted(std::slice::from_ref(&cloud), &bars).room(bars.len(), from, to, shown)
    };
    let spiked = [10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 30.0, 50.0, 10.0, 14.0];
    // Over the bars alone it is what the lines reach there, as before.
    assert_eq!(room(&spiked, 5, 10, (10.0, 50.0)), Some((10.0, 50.0)));
    assert_eq!(room(&spiked, 8, 10, (10.0, 14.0)), Some((10.0, 14.0)));
    let computed = charted(std::slice::from_ref(&cloud), &closing(&spiked));
    assert_eq!(computed.reach(8, 10), Some((10.0, 14.0)));
    assert_eq!(computed.end(), 14);
    // With the slots past the newest bar under the plot, the cloud there
    // (10 to 50) is made room for no further than half the span of what
    // shows over the bars (10 to 14) beyond it.
    assert_eq!(room(&spiked, 8, 14, (10.0, 14.0)), Some((10.0, 16.0)));
    // One that is near the bars shows whole.
    let near = [10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 9.0, 15.0, 10.0, 14.0];
    assert_eq!(room(&near, 8, 14, (10.0, 14.0)), Some((9.0, 15.0)));
    // The bars that show count with the lines over them: bars 8 and 9
    // reaching from 2 to 22 give the cloud ten more.
    let mut wide = closing(&spiked);
    for bar in &mut wide[8..] {
        (bar.low, bar.high) = (2.0, 22.0);
    }
    let computed = charted(std::slice::from_ref(&cloud), &wide);
    assert_eq!(
        computed.room(wide.len(), 8, 14, (2.0, 22.0)),
        Some((2.0, 32.0))
    );
    // No slot past the lines' end adds anything.
    assert_eq!(room(&spiked, 8, 40, (10.0, 14.0)), Some((10.0, 16.0)));

    // On the scene: fifty slots of which ten are past the newest bar.
    // The bars that show are 100 to 200, and so are the lines over them.
    // A cloud sixty bars ahead of bars that went to 1000 before the plot's
    // left edge is far over them in those ten slots: it is made room for
    // to 250, and no more.
    let (mut bars, _) = plotted();
    for bar in &mut bars[40..50] {
        bar.high = 1_000.0;
    }
    let view = Viewport {
        pan: -10.0,
        ..Viewport::showing(50.0)
    };
    let ahead = indicator(Kind::Ichimoku, &[1.0, 1.0, 1.0, 61.0]);
    let computed = charted(std::slice::from_ref(&ahead), &bars);
    assert_eq!(computed.reach(100, 110), Some((550.0, 550.0)));
    let alone = Scene::build(&bars, &view, Mode::Candles, 500.0, 116.0);
    assert_eq!((alone.left, alone.right), (60.0, 110.0));
    // It is asked about the bars under the plot and the slots after them.
    let fitted = Scene::build_with(
        &bars,
        None,
        &view,
        Mode::Candles,
        500.0,
        116.0,
        |from, to, shown| {
            assert_eq!((from, to), (60, 110));
            computed.room(bars.len(), from, to, shown)
        },
    );
    // Under them it asks for nothing: only the margin grows with the span.
    assert!(
        fitted.fit.low > 80.0 && alone.fit.low > 80.0,
        "{:?}",
        fitted.fit
    );
    assert!(alone.fit.high < 225.0, "{:?}", alone.fit);
    assert!(
        fitted.fit.high > 250.0 && fitted.fit.high < 275.0,
        "{:?}",
        fitted.fit
    );
}

#[test]
fn a_cloud_ahead_fits_the_bars_as_drawn_and_its_pane() {
    use indicators::{Kind, Placement};
    // A hundred bars at 150 but for bars 40 to 49 at 550, and bars 36 to
    // 39 and the newest four at 100. A cloud whose every line is its bars'
    // close sixty bars ahead is at 550 in the ten slots past the newest
    // bar, and at 100 under the newest four.
    let mut closes = [150.0; 100];
    closes[36..40].fill(100.0);
    closes[40..50].fill(550.0);
    closes[96..].fill(100.0);
    let bars = closing(&closes);
    let ahead = indicator(Kind::Ichimoku, &[1.0, 1.0, 1.0, 61.0]);

    // In a pane of its own, on fifty slots of which those ten are the
    // last, its scale fits it there too, not only the 100 to 150 it is
    // at over the bars.
    let view = Viewport {
        pan: -10.0,
        ..Viewport::showing(50.0)
    };
    let moved = ahead.clone().with_placement(Placement::Below);
    let computed = charted(std::slice::from_ref(&moved), &bars);
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 116.0);
    assert_eq!((scene.right, scene.bars_shown()), (110.0, Some((60, 100))));
    let scales = indicators::scales(&computed, &scene);
    let values = scales[0].as_ref().expect("its scale").values;
    // 100 to 550 and 8% of that either side.
    assert!(
        close(values.low, 64.0) && close(values.high, 586.0),
        "{values:?}"
    );

    // Over the bars, from the newest four on, the room it gets ahead is
    // half the span of the bars as the plot draws them. The venue's are
    // all at 100, which gives none; the Heikin-Ashi bar of the first of
    // them opens at the 150 before it, which gives 25.
    let computed = charted(std::slice::from_ref(&ahead), &bars);
    let view = Viewport {
        pan: -10.0,
        ..Viewport::showing(14.0)
    };
    let room = |drawn: Option<&[Candle]>| {
        let mut room = None;
        let also = |from, to, shown| {
            assert_eq!((from, to), (96, 110));
            room = computed.room(bars.len(), from, to, shown);
            room
        };
        Scene::build_with(&bars, drawn, &view, Mode::Candles, 500.0, 116.0, also);
        room
    };
    assert_eq!(room(None), Some((100.0, 100.0)));
    let redrawn = Redrawn::default();
    let drawn = redrawn
        .of(Some(Style::HeikinAshi), &bars)
        .expect("Heikin-Ashi bars");
    assert!(close(drawn[96].high, 150.0) && drawn[96].low == 100.0);
    let (low, high) = room(Some(&drawn)).expect("room");
    assert!(low == 100.0 && close(high, 175.0), "{high}");
}

#[test]
fn an_anchored_average_starts_at_its_anchors_bar_and_says_where() {
    use indicators::{Kind, Note};
    let anchored = |anchor: f64| Indicator::new(Kind::Avwap, &[]).with_anchor(anchor);
    // One-minute bars of one price each, a unit traded in each.
    let bars = traded(&[10.0, 20.0, 30.0, 40.0, 50.0, 60.0], Some(1.0));

    // Without an anchor it has no line, and says so.
    let unset = Indicator::new(Kind::Avwap, &[]);
    assert!(unset.lines(&bars).is_empty());
    assert_eq!(
        unset.note(&bars),
        Some(Note::Says("No anchor: pick a bar from its settings"))
    );

    // From the third bar's open it is the mean of the prices since, a
    // unit each: nothing before it, and it says the time it starts from.
    let third = anchored(120.0);
    let lines = third.lines(&bars);
    let [line] = lines.as_slice() else {
        panic!("an anchored average is one line: {lines:?}");
    };
    let since = [None, None, Some(30.0), Some(35.0), Some(40.0), Some(45.0)];
    assert!(runs(line, &since) && line.at(6).is_none());
    assert!(!line.restarts(0, 5));
    assert_eq!(third.note(&bars), Some(Note::From(120.0)));
    // It weighs what traded, as the period's does: three units at 40
    // after one at 30 is 37.5.
    let mut heavy = bars.clone();
    heavy[3].volume = Some(3.0);
    assert!(runs(
        &third.lines(&heavy)[0],
        &[None, None, Some(30.0), Some(37.5)]
    ));
    // The same as the day's average of the bars from there on.
    let day = indicator(Kind::Vwap, &[]).lines(&heavy[2..]);
    let both = (2..6).all(|bar| third.lines(&heavy)[0].at(bar) == day[0].at(bar - 2));
    assert!(both);

    // An anchor within a bar starts at that bar, and says its open: the
    // third's here, and on five-minute bars the candle it falls in.
    let within = anchored(150.0);
    assert!(runs(&within.lines(&bars)[0], &since));
    assert_eq!(within.note(&bars), Some(Note::From(120.0)));
    let mut five = traded(&[10.0, 20.0, 30.0], Some(1.0));
    for (bar, candle) in five.iter_mut().enumerate() {
        candle.time = bar as f64 * 300.0;
    }
    let lines = anchored(420.0).lines(&five);
    assert!(runs(&lines[0], &[None, Some(20.0), Some(25.0)]));
    assert_eq!(anchored(420.0).note(&five), Some(Note::From(300.0)));
    // Within the newest bar it is that bar's.
    assert!(runs(
        &anchored(330.0).lines(&bars)[0],
        &[None, None, None, None, None, Some(60.0)]
    ));

    // An anchor where the market has no bar (it was shut, or the venue
    // has a gap) starts at the first bar after it, and says that time.
    let mut gapped = bars.clone();
    for candle in &mut gapped[3..] {
        candle.time += 420.0;
    }
    let shut = anchored(300.0);
    assert!(runs(
        &shut.lines(&gapped)[0],
        &[None, None, None, Some(40.0), Some(45.0)]
    ));
    assert_eq!(shut.note(&gapped), Some(Note::From(600.0)));

    // Before the oldest bar loaded it draws nothing and says why: the
    // average from a later bar would be another number. After the newest
    // bar ended there is nothing to average yet.
    let early = anchored(-60.0);
    assert!(early.lines(&bars).is_empty());
    assert_eq!(
        early.note(&bars),
        Some(Note::Says("Anchor is before the loaded history"))
    );
    let late = anchored(400.0);
    assert!(late.lines(&bars).is_empty());
    assert_eq!(
        late.note(&bars),
        Some(Note::Says("Anchor is after the newest bar"))
    );
    // So it is with a single bar, or prints all at one time, of which how
    // long a bar lasts is not known: only an anchor at their time is in
    // them.
    for alone in [&bars[..1], &[bars[0]; 3][..]] {
        assert!(anchored(30.0).lines(alone).is_empty());
        assert_eq!(
            anchored(30.0).note(alone),
            Some(Note::Says("Anchor is after the newest bar"))
        );
        assert_eq!(anchored(0.0).note(alone), Some(Note::From(0.0)));
    }
    // Once the history reaches back to it, it shows.
    let mut older = traded(&[5.0], Some(1.0));
    older[0].time = -60.0;
    older.extend(bars.iter().copied());
    assert!(runs(
        &early.lines(&older)[0],
        &[Some(5.0), Some(7.5), Some(35.0 / 3.0)]
    ));
    assert_eq!(early.note(&older), Some(Note::From(-60.0)));

    // A series that says nothing of what traded has no value, and says
    // so; one in which nothing traded since says that.
    let silent = closing(&[10.0, 20.0, 30.0]);
    let lines = anchored(60.0).lines(&silent);
    assert!(lines.iter().all(|line| line.reach(0, 3).is_none()));
    assert_eq!(
        anchored(60.0).note(&silent),
        Some(Note::Says("This market reports no volume"))
    );
    let idle = traded(&[10.0, 20.0, 30.0], Some(0.0));
    assert!(anchored(60.0).lines(&idle)[0].reach(0, 3).is_none());
    assert_eq!(
        anchored(60.0).note(&idle),
        Some(Note::Says("Nothing traded since the anchor"))
    );
    // Volume from a later bar on: no value until then, and a line after.
    let mut waking = idle.clone();
    waking[2].volume = Some(2.0);
    assert!(runs(
        &anchored(60.0).lines(&waking)[0],
        &[None, None, Some(30.0)]
    ));
    assert_eq!(anchored(60.0).note(&waking), Some(Note::From(60.0)));

    // Ticks may share a time, and last next to nothing: an anchor at a
    // time takes every print of it, and one between prints starts at the
    // next.
    let mut ticks = traded(&[10.0, 20.0, 30.0, 40.0], Some(1.0));
    for (candle, time) in ticks.iter_mut().zip([0.0, 5.0, 5.0, 65.0]) {
        candle.time = time;
    }
    assert!(runs(
        &anchored(5.0).lines(&ticks)[0],
        &[None, Some(20.0), Some(25.0)]
    ));
    assert!(runs(
        &anchored(30.0).lines(&ticks)[0],
        &[None, None, None, Some(40.0)]
    ));

    // Without a bar it says nothing yet; hidden, nothing at all. What it
    // says is kept with its lines, for the indicator as it was computed.
    assert!(third.lines(&[]).is_empty() && third.note(&[]).is_none());
    let hidden = third.clone().with_hidden(true);
    assert!(hidden.lines(&bars).is_empty() && hidden.note(&bars).is_none());
    let listed = [indicator(Kind::Ema, &[2.0]), early.clone(), third.clone()];
    let computed = charted(&listed, &bars);
    assert_eq!(computed.note_of(0, &listed[0]), None);
    assert_eq!(
        computed.note_of(1, &early),
        Some(Note::Says("Anchor is before the loaded history"))
    );
    assert_eq!(computed.note_of(2, &third), Some(Note::From(120.0)));
    assert_eq!(computed.note_of(2, &within), None);
    assert_eq!(computed.note_of(3, &third), None);
}

#[test]
fn displaced_lines_and_fills_are_painted_past_the_newest_bar() {
    use indicators::Kind;
    // `plotted`'s hundred bars, each of one price, a price above the one
    // before from 100.
    let (mut bars, _) = plotted();
    for (bar, candle) in bars.iter_mut().enumerate() {
        let price = 100.0 + bar as f64;
        (candle.open, candle.high, candle.low, candle.close) = (price, price, price, price);
    }
    let ink = indicator_ink();
    let painted = |listed: &[Indicator], bars: &[Candle], scene: &Scene| {
        let computed = charted(listed, bars);
        Record::of(&indicators::paint(scene, &scene.whole(), &computed, &ink).finish())
    };
    let near = |left: f32, right: f32| (left - right).abs() < 1e-3;
    let cloud = Indicator::new(Kind::Ichimoku, &[]);
    let listed = std::slice::from_ref(&cloud);

    // The plot's fifty slots, the last ten of them past the newest bar:
    // slots 60 to 110, ten points each.
    let view = Viewport {
        pan: -10.0,
        ..Viewport::showing(50.0)
    };
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 116.0);
    assert_eq!((scene.left, scene.right, scene.bucket), (60.0, 110.0, 1));
    assert_eq!((scene.first_bucket, scene.buckets.len()), (59, 41));
    let shown = painted(listed, &bars, &scene);

    // The conversion and base lines go through the scene's 41 bars, in
    // the indicator's color and the one after it.
    let (yellow, blue, orange) = (
        LinkColor::Yellow.index(),
        LinkColor::Blue.index(),
        LinkColor::Orange.index(),
    );
    assert_eq!(shown.ruled(ink.plain[yellow]).len(), 40);
    assert_eq!(shown.ruled(ink.plain[blue]).len(), 40);
    // The closes, 25 bars back and fainter, end at bar 74: slots 59 to 74.
    let back = shown.ruled(ink.quiet[orange]);
    assert_eq!(back.len(), 15);
    assert!(near(back[14].from.0, 135.0), "{:?}", back[14]);
    // Span A, 25 bars ahead, goes on past the newest bar to the slot past
    // the plot's right edge (110): 52 slots from 59. Span B starts at
    // slot 76 (bar 51's, 25 on).
    let lead = shown.ruled(ink.rising);
    assert_eq!(lead.len(), 51);
    assert!(near(lead[0].from.0, -5.0) && near(lead[50].from.0, 495.0));
    // Its value at slot 109 is bar 84's: 175.75 (the mean of 180 and
    // 171.5 there), where the plot's prices put it.
    assert!(
        near(lead[50].from.1, scene.y_of(175.75) as f32),
        "{:?}",
        lead[50]
    );
    let lag = shown.ruled(ink.falling);
    assert_eq!(lag.len(), 34);
    assert!(near(lag[0].from.0, 165.0) && near(lag[33].from.0, 495.0));
    assert_eq!(shown.lines.len(), 40 + 40 + 15 + 51 + 34);

    // The cloud is one shape where both spans are (slots 76 to 110), A
    // over B all the way: along A and back along B, under the lines (it
    // is painted first), in the rising color.
    assert_eq!(shown.areas.len(), 1);
    let (corners, color) = &shown.areas[0];
    assert!(same(*color, ink.filled_rising));
    assert_eq!(corners.len(), 70);
    assert!(near(corners[0].0, 165.0) && near(corners[34].0, 505.0));
    assert!(near(corners[35].0, 505.0) && near(corners[69].0, 165.0));
    // At slot 76 A is bar 51's 142.75 and B its 125.5.
    assert!(near(corners[0].1, scene.y_of(142.75) as f32));
    assert!(near(corners[69].1, scene.y_of(125.5) as f32));

    // With the newest bar at the plot's right edge span A is painted
    // from its first value (slot 50) to the slot past the edge.
    let edge = Scene::build(&bars, &Viewport::showing(50.0), Mode::Candles, 500.0, 116.0);
    let shown = painted(listed, &bars, &edge);
    assert_eq!(shown.ruled(ink.rising).len(), 50);
    assert_eq!(shown.ruled(ink.plain[yellow]).len(), 50);
    // An indicator without a displaced line is painted to the newest bar
    // and no further, as it was.
    let ema = indicator(Kind::Ema, &[3.0]);
    let alone = painted(std::slice::from_ref(&ema), &bars, &scene);
    assert_eq!(alone.lines.len(), 40);
    assert!(alone.areas.is_empty());
    assert!(near(alone.lines[39].from.0, 385.0));

    // Where bars share a bucket (two each), a displaced line is read at
    // each bucket's last slot past the newest bar too.
    let wide = Viewport {
        pan: -20.0,
        ..Viewport::showing(100.0)
    };
    let merged = Scene::build(&bars, &wide, Mode::Candles, 100.0, 116.0);
    assert_eq!((merged.bucket, merged.left, merged.right), (2, 20.0, 120.0));
    let shown = painted(listed, &bars, &merged);
    // Span A from bucket 25 (bar 50 is its first) to bucket 61, the one
    // past the right edge. Its last line starts over bucket 60, at the
    // value of slot 121: bar 96's.
    let lead = shown.ruled(ink.rising);
    assert_eq!(lead.len(), 36);
    assert!(near(lead[0].from.0, 31.0) && near(lead[35].from.0, 101.0));
    assert!(
        near(lead[35].from.1, merged.y_of(187.75) as f32),
        "{:?}",
        lead[35]
    );

    // Bars that rise and then fall: A (the faster) is over B on the way
    // up and under it once they have fallen, so the cloud is two shapes,
    // one in each color, that meet where the spans cross.
    let mut turning = bars.clone();
    for (bar, candle) in turning.iter_mut().enumerate() {
        let price = if bar < 60 {
            100.0 + bar as f64
        } else {
            159.0 - 2.0 * (bar as f64 - 59.0)
        };
        (candle.open, candle.high, candle.low, candle.close) = (price, price, price, price);
    }
    let scene = Scene::build(&turning, &view, Mode::Candles, 500.0, 116.0);
    let shown = painted(listed, &turning, &scene);
    assert_eq!(shown.areas.len(), 2);
    let (rising, falling) = (&shown.areas[0], &shown.areas[1]);
    assert!(same(rising.1, ink.filled_rising) && same(falling.1, ink.filled_falling));
    // The first ends where the second starts: on both lines at once.
    let along = rising.0.len() / 2;
    let (cross, start) = (rising.0[along], falling.0[0]);
    assert!(
        near(cross.0, start.0) && near(cross.1, start.1),
        "{cross:?} {start:?}"
    );
    assert!(rising.0.len() % 2 == 1 && falling.0.len() % 2 == 1);
    assert!(cross.0 > rising.0[0].0 && cross.0 < falling.0[falling.0.len() / 2].0);
    // Every corner of the first has A over B (up the plot): each corner
    // along A is no lower than the one on B at the same slot.
    let pairs = (0..along).map(|at| (rising.0[at], rising.0[rising.0.len() - 1 - at]));
    assert!(pairs.clone().all(|(a, b)| near(a.0, b.0) && a.1 <= b.1));
    assert!(pairs.count() > 1);

    // A hidden cloud paints nothing.
    let hidden = painted(&[cloud.with_hidden(true)], &bars, &scene);
    assert!(hidden.lines.is_empty() && hidden.areas.is_empty());
}

#[test]
fn indicators_are_added_hidden_set_and_removed_on_the_plot() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    // What the canvases show, and how opaque each view is.
    let canvases = Canvases::default();
    let opacities = Arc::new(Mutex::new(HashMap::<NodeId, f32>::new()));
    {
        let (canvases, opacities) = (canvases.clone(), opacities.clone());
        app.observe(move |_, batch| {
            for item in &batch.items {
                canvases.see(item);
                if let MountItem::ViewStyle { id, style } = item {
                    opacities.lock().unwrap().insert(*id, style.opacity);
                }
            }
        });
    }
    // The view whose test id is `id`.
    let node = |screen: &Screen, id: &str| -> Option<NodeId> {
        let nodes = screen.layout_nodes().into_iter();
        nodes
            .filter(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.id)
            .next()
    };
    // Whether the row's control whose test id ends with `name` shows.
    let control = |screen: &Screen, name: &str| -> bool {
        let control = node(screen, &format!("chart-indicator-0-{name}")).expect("the control");
        opacities.lock().unwrap().get(&control).copied() == Some(1.0)
    };
    // The lines the indicators' layer shows.
    let lines = |screen: &Screen| canvases.indicated(screen).lines;
    // What the chart's tab saved as its indicators.
    let saved = move || saved_list(&storage, "indicators");
    // The text after `name` on screen: a row's values after its name.
    let after = |screen: &Screen, name: &str| -> Option<String> {
        let texts = screen.texts();
        let at = texts.iter().position(|text| *text == name)?;
        texts.get(at + 1).map(|text| (*text).to_owned())
    };
    let pause = Duration::from_millis(200);

    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();
    assert!(saved().is_empty() && lines(app.screen()) == 0);

    // The badges float on the plot beside its header, level with it. The
    // timeframe's is 8 points right of the 18 characters the header says
    // (7.2 points each, from 14), on a whole point; the indicators' is 4
    // points right of that one (its two characters, 6 points each, and 6
    // either side), and says its name after its icon (12 points and 4).
    let surface = placed(&app, "chart-plot").expect("the plot");
    let (left, top) = (surface.origin.x.0 - 12.0, surface.origin.y.0 - 12.0);
    let timeframe = placed(&app, "chart-timeframe").expect("the timeframe's badge");
    assert_eq!(
        (timeframe.size.width.0, timeframe.size.height.0),
        (24.0, 16.0)
    );
    assert_eq!(
        (timeframe.origin.x.0 - left, timeframe.origin.y.0 - top),
        (152.0, 14.0)
    );
    let badge = placed(&app, "chart-indicators").expect("the badge");
    assert_eq!((badge.size.width.0, badge.size.height.0), (88.0, 16.0));
    assert_eq!(
        (badge.origin.x.0 - left, badge.origin.y.0 - top),
        (180.0, 14.0)
    );
    assert!(app.shows("INDICATORS"));

    // Its menu lists the kinds in their groups, under a search field that
    // has the focus. What is typed narrows them to those whose names, whole
    // or short, have it, each still under its group.
    app.press("Indicators").unwrap();
    app.wait_for("id:chart-indicator-menu").unwrap();
    assert!(app.shows("Overlays") && app.shows("Simple Moving Average"));
    app.type_text("id:chart-indicator-search", "rsi").unwrap();
    app.wait_for_gone("Overlays", WAIT).unwrap();
    assert!(app.shows("Oscillators") && app.shows("Stochastic RSI"));
    assert!(app.shows("Relative Strength Index") && !app.shows("Rate of Change"));
    app.type_text("id:chart-indicator-search", "zzz").unwrap();
    app.wait_for("No indicators match.").unwrap();
    // Escape closes it with nothing added, and it opens with nothing typed.
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:chart-indicator-menu", WAIT).unwrap();
    app.press("Indicators").unwrap();
    app.wait_for("Overlays").unwrap();
    // Enter adds the first kind found, as it starts, and closes the menu.
    app.type_text("id:chart-indicator-search", "average exp\n")
        .unwrap();
    app.wait_for_gone("id:chart-indicator-menu", WAIT).unwrap();
    app.wait_until("the average", WAIT, |_| saved().len() == 1)
        .unwrap();
    assert_eq!(
        saved(),
        [json!({ "type": "ema", "length": 20, "color": "yellow" })]
    );
    // It is drawn through the 220 slots that show, a segment from each to
    // the next...
    app.wait_until("its line", WAIT, |screen| lines(screen) == 219)
        .unwrap();
    // ...and listed under the header, with its value at the newest bar:
    // within the stub's prices.
    app.wait_for("EMA 20").unwrap();
    let row = placed(&app, "chart-indicator-0").expect("its row");
    assert_eq!((row.origin.x.0 - left, row.origin.y.0 - top), (10.0, 32.0));
    assert_eq!(row.size.height.0, 18.0);
    let newest = after(app.screen(), "EMA 20").expect("its value");
    let value: f64 = newest.parse().expect("a price");
    assert!((1_000.0..1_100.0).contains(&value), "{newest}");
    assert!(app.shows("1108.08"));

    // Its controls show while the pointer is over its row.
    const CONTROLS: [&str; 3] = ["hide", "settings", "remove"];
    assert!(CONTROLS.iter().all(|name| !control(app.screen(), name)));
    app.hover("id:chart-indicator-0").unwrap();
    app.wait_until("the row's controls", WAIT, |screen| {
        CONTROLS.iter().all(|name| control(screen, name))
    })
    .unwrap();

    // With the pointer on the plot, they are gone, the hovered bar's
    // prices show under the row (22 points below where it starts), and
    // the row has the average at that bar, which is not the newest.
    app.hover("id:chart-plot").unwrap();
    app.wait_until("the hovered bar's average", WAIT, |screen| {
        after(screen, "EMA 20").is_some_and(|hovered| hovered != newest)
    })
    .unwrap();
    assert!(CONTROLS.iter().all(|name| !control(app.screen(), name)));
    let hover = placed(&app, "chart-hover").expect("the hovered bar's prices");
    assert_eq!(hover.origin.y.0 - top, 54.0);

    // Hidden, it is off the plot and stays in the legend, without a
    // value; shown again, it is back.
    app.press("Hide EMA 20").unwrap();
    app.wait_until("no line", WAIT, |screen| lines(screen) == 0)
        .unwrap();
    assert_eq!(saved()[0]["hidden"], true);
    assert!(app.shows("EMA 20") && !app.screen().matches("Hide EMA 20").unwrap());
    assert!(!app.shows(&newest));
    // What shows it again stays, with the pointer elsewhere.
    app.wait_until("the control that shows it", WAIT, |screen| {
        control(screen, "hide")
    })
    .unwrap();
    assert!(!control(app.screen(), "remove"));
    app.press("Show EMA 20").unwrap();
    app.wait_until("its line again", WAIT, |screen| lines(screen) == 219)
        .unwrap();
    assert_eq!(saved()[0].get("hidden"), None);

    // Its settings: its length, typed, and its color, picked.
    app.press("EMA 20 settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    app.clear("id:chart-indicator-length").unwrap();
    app.type_text("id:chart-indicator-length", "50\n").unwrap();
    app.wait_for("EMA 50").unwrap();
    assert_eq!(saved()[0]["length"], 50);
    app.press("Color").unwrap();
    app.press("Orange").unwrap();
    app.wait_until("its color", WAIT, |_| saved()[0]["color"] == "orange")
        .unwrap();
    app.press("Close EMA settings").unwrap();
    app.wait_for_gone("id:chart-indicator-settings", WAIT)
        .unwrap();

    // Another takes the first color that is free, and the row under the
    // first. Bands are three lines, and reach past the bars where the
    // stub's prices fall back: the fitted prices make room for them.
    add_indicator(&mut app, "Bollinger Bands");
    app.wait_for("BB 20 2").unwrap();
    assert_eq!(
        saved()[1],
        json!({ "type": "bb", "length": 20, "mult": 2.0, "color": "yellow" })
    );
    app.wait_until("four lines", WAIT, |screen| lines(screen) == 4 * 219)
        .unwrap();
    let second = placed(&app, "chart-indicator-1").expect("the bands' row");
    assert_eq!(second.origin.y.0 - top, 50.0);
    app.wait_for_gone("1108.08", WAIT).unwrap();

    // Removed, they are gone from the plot, the legend and the settings.
    app.press("Remove BB 20 2").unwrap();
    app.wait_until("the average alone", WAIT, |_| saved().len() == 1)
        .unwrap();
    app.wait_for("1108.08").unwrap();

    // A trend's line is in the bars' colors: its settings have its range's
    // length and its factor, and no color to pick.
    add_indicator(&mut app, "Supertrend");
    app.wait_for("ST 10 3").unwrap();
    assert_eq!(
        saved()[1],
        json!({ "type": "supertrend", "length": 10, "factor": 3.0, "color": "yellow" })
    );
    app.wait_until("its line too", WAIT, |screen| lines(screen) > 219)
        .unwrap();
    app.press("ST 10 3 settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    assert!(app.shows("ATR Length") && app.shows("Factor"));
    assert!(!app.screen().matches("Color").unwrap());
    app.press("Close ST settings").unwrap();
    app.wait_for_gone("id:chart-indicator-settings", WAIT)
        .unwrap();
    app.press("Remove ST 10 3").unwrap();
    app.wait_until("the average alone", WAIT, |_| saved().len() == 1)
        .unwrap();

    app.press("Remove EMA 50").unwrap();
    app.wait_until("no indicator", WAIT, |_| saved().is_empty())
        .unwrap();
    app.wait_until("no line", WAIT, |screen| lines(screen) == 0)
        .unwrap();
    app.wait(pause).unwrap();
    assert!(!app.shows("EMA 50") && placed(&app, "chart-indicator-0").is_none());
}

#[test]
fn an_indicators_placement_is_saved_where_it_is_not_its_kinds() {
    use indicators::{Kind, Placement};
    let saved = |listed: Vec<Indicator>| {
        let settings = ChartSettings::default().with_indicators(listed);
        let value = serde_json::to_value(&settings).unwrap();
        // What is saved reads back as it was.
        assert_eq!(ChartSettings::from(value.clone()), settings);
        value["indicators"].clone()
    };

    // Where each kind starts, nothing is saved of where it is or how tall
    // its pane.
    for kind in Kind::ALL {
        let value = &saved(vec![Indicator::new(kind, &[])])[0];
        assert_eq!(value.get("placement"), None, "{}", kind.name());
        assert_eq!(value.get("height"), None, "{}", kind.name());
    }
    assert_eq!(
        saved(vec![
            Indicator::new(Kind::Volume, &[]),
            Indicator::new(Kind::Rsi, &[]),
        ]),
        json!([
            { "type": "volume", "color": "yellow" },
            { "type": "rsi", "length": 14, "color": "yellow" },
        ])
    );

    // Moved, it is saved where it is, and its pane's height once that is
    // not a pane's own.
    let moved = vec![
        Indicator::new(Kind::Volume, &[]).with_placement(Placement::Below),
        Indicator::new(Kind::Rsi, &[]).with_placement(Placement::Over),
        Indicator::new(Kind::Ema, &[])
            .with_placement(Placement::Below)
            .with_share(0.3),
        Indicator::new(Kind::Rsi, &[]).with_share(2.0),
    ];
    assert_eq!(
        saved(moved.clone()),
        json!([
            { "type": "volume", "color": "yellow", "placement": "pane" },
            { "type": "rsi", "length": 14, "color": "yellow", "placement": "overlay" },
            {
                "type": "ema", "length": 20, "color": "yellow",
                "placement": "pane", "height": 0.3,
            },
            { "type": "rsi", "length": 14, "color": "yellow", "height": 0.6 },
        ])
    );
    // A pane each that is drawn below, top to bottom, with its share.
    assert_eq!(indicators::shares(&moved), [0.2, 0.3, 0.6]);
    assert_eq!(indicators::placed(&moved, Placement::Over), [1]);
    assert_eq!(indicators::legend_height(&moved), 18.0);

    // An indicator saved before there were panes has no placement: it is
    // where its kind is, and saved again as it was.
    let old = json!({
        "indicators": [
            { "type": "ema", "length": 20, "color": "yellow" },
            { "type": "bb", "length": 20, "mult": 2.5, "color": "blue", "hidden": true },
            { "type": "vwap", "anchor": "week", "color": "orange" },
        ],
    });
    let read = ChartSettings::from(old.clone());
    assert!(
        read.indicators()
            .iter()
            .all(|indicator| indicator.placement() == Placement::Over)
    );
    assert!(indicators::shares(read.indicators()).is_empty());
    assert_eq!(serde_json::to_value(&read).unwrap(), old);

    // Read leniently: an unknown placement is its kind's, a height out of
    // a pane's range the nearest in it, one that is no number a pane's
    // own.
    let lenient = ChartSettings::from(json!({
        "indicators": [
            { "type": "ema", "placement": "sideways", "height": "tall" },
            { "type": "rsi", "placement": 3, "height": 0.001 },
        ],
    }));
    let read = lenient.indicators();
    assert_eq!(
        (read[0].placement(), read[0].share()),
        (Placement::Over, 0.2)
    );
    assert_eq!(
        (read[1].placement(), read[1].share()),
        (Placement::Below, 0.08)
    );
}

#[test]
fn the_strength_index_is_wilders_over_the_closes() {
    use indicators::Kind;
    let rsi = |closes: &[f64], length: f64| {
        let mut lines = indicator(Kind::Rsi, &[length]).lines(&closing(closes));
        assert_eq!(lines.len(), 1);
        lines.remove(0)
    };
    // Over two changes: the first value is at bar 2, half of what moved
    // having been up; then the means are smoothed, a rise of 2 making
    // them 1.25 up and 0.25 down.
    let line = rsi(&[10.0, 11.0, 10.0, 12.0, 12.0], 2.0);
    assert!(line.at(1).is_none());
    assert!(close(line.at(2).unwrap(), 50.0));
    assert!(close(line.at(3).unwrap(), 100.0 * 1.25 / 1.5));
    // A bar that did not move halves both: the index stays.
    assert!(close(line.at(4).unwrap(), 100.0 * 1.25 / 1.5));
    // Bars that only rose read 100, ones that only fell 0, ones that
    // never moved 50.
    let rising: Vec<f64> = (0..30).map(f64::from).collect();
    assert!(close(rsi(&rising, 14.0).at(29).unwrap(), 100.0));
    assert!(rsi(&rising, 14.0).at(13).is_none());
    let falling: Vec<f64> = (0..30).map(|bar| 100.0 - f64::from(bar)).collect();
    assert!(close(rsi(&falling, 14.0).at(14).unwrap(), 0.0));
    assert!(close(rsi(&[5.0; 20], 14.0).at(19).unwrap(), 50.0));
    // Too few bars have none.
    assert!(runs(&rsi(&rising[..14], 14.0), &[None; 14]));
    // It is never off its scale.
    let jagged: Vec<f64> = (0..200)
        .map(|bar| 100.0 + f64::from(bar * 37 % 23))
        .collect();
    let line = rsi(&jagged, 14.0);
    assert!((14..200).all(|bar| (0.0..=100.0).contains(&line.at(bar).unwrap())));

    assert_eq!(Indicator::new(Kind::Rsi, &[]).title(), "RSI 14");
}

#[test]
fn indicators_on_their_own_scale_are_painted_in_a_strip_or_a_pane() {
    use indicators::{Kind, Placement};
    let ink = indicator_ink();
    // `plotted`'s hundred bars on a plot of fifty: each traded its number
    // and one, the even ones rising and the odd ones falling.
    let (mut bars, _) = plotted();
    for (bar, candle) in bars.iter_mut().enumerate() {
        candle.volume = Some(bar as f64 + 1.0);
        if bar % 2 == 1 {
            (candle.open, candle.close) = (200.0, 100.0);
        }
    }
    let view = Viewport::showing(50.0);
    let scene = || Scene::build(&bars, &view, Mode::Candles, 500.0, 116.0);
    let paned = |computed: &Computed, height: f32| {
        let scene = scene();
        let scales = indicators::scales(computed, &scene);
        let mut top = scene.height;
        let panes = scales.into_iter().map(|scale| {
            let pane = Pane { top, height, scale };
            top += height;
            pane
        });
        scene.with_panes(panes.collect())
    };
    let near = |left: f32, right: f32| (left - right).abs() < 1e-3;

    // Volume over the bars: a column a bucket (the fifty under the
    // plot) along the bottom fifth of
    // the plot (23 of its 116 points), the tallest that shows a little
    // under the strip's top, each seven tenths of its slot wide and in
    // the color of its bar's rise or fall.
    let volume = Indicator::new(Kind::Volume, &[]);
    let computed = charted(std::slice::from_ref(&volume), &bars);
    assert!(!computed.is_blank());
    let over = Record::of(&indicators::paint(&scene(), &scene().whole(), &computed, &ink).finish());
    assert!(over.lines.is_empty() && over.texts.is_empty());
    assert_eq!(over.boxes.len(), 50);
    let ([left, top, width, height], color) = over.boxes[49];
    let tall = 23.0 * 100.0 / 108.0;
    assert!(
        near(left, 491.5) && near(width, 7.0),
        "{:?}",
        over.boxes[49]
    );
    assert!(near(top, 116.0 - tall) && near(height, tall));
    assert!(same(color, ink.fell));
    assert!(same(over.boxes[48].1, ink.rose));
    assert!(over.boxes.iter().all(|(place, _)| place[1] >= 93.0));
    // It leaves the bars' fitted prices alone.
    assert_eq!(computed.reach(0, 100), None);
    // Its row says what traded in the bar under the pointer, else in the
    // newest, in the color of that bar.
    let said = |computed: &Computed, indicator: &Indicator, scene: &Scene, x: Option<f32>| {
        indicators::said(computed, 0, indicator, scene, x).expect("its row's values")
    };
    let newest = said(&computed, &volume, &scene(), None);
    assert_eq!(
        (newest.text().as_str(), newest.rising()),
        ("100.00", Some(false))
    );
    let hovered = said(&computed, &volume, &scene(), Some(4.0));
    assert_eq!(
        (hovered.text().as_str(), hovered.rising()),
        ("51.00", Some(true))
    );
    // With the newest bar panned out of view, still the newest.
    let back = Viewport {
        pan: 20.0,
        ..Viewport::showing(50.0)
    };
    let panned = Scene::build(&bars, &back, Mode::Candles, 500.0, 116.0);
    let newest = said(&computed, &volume, &panned, None);
    assert_eq!(
        (newest.text().as_str(), newest.rising()),
        ("100.00", Some(false))
    );
    // Large amounts in thousands to trillions, one that rounds to a
    // thousand of its size in the next; below that, the decimals of what
    // an amount rounds to.
    let text = Indicator::new(Kind::Volume, &[]).text();
    let written = [
        0.999_94,
        0.999_96,
        999.0,
        999.994,
        999.996,
        1_000.0,
        19_340.0,
        999_949.0,
        999_950.0,
        1_250_000.0,
        999_994_999.0,
        999_999_999.0,
        1_250_000_000.0,
        2.5e12,
        1.5e15,
    ]
    .map(text);
    assert_eq!(
        written,
        [
            "0.9999", "1.00", "999.00", "999.99", "1.0k", "1.0k", "19.3k", "999.9k", "1.00M",
            "1.25M", "999.99M", "1.00B", "1.25B", "2.50T", "1500.00T",
        ]
    );

    // In a pane it fills the pane, under the plot, on a scale from
    // nothing to a little over the most that shows.
    let below = volume.clone().with_placement(Placement::Below);
    let computed = charted(std::slice::from_ref(&below), &bars);
    let scene_below = paned(&computed, 50.0);
    let scale = scene_below.panes[0]
        .scale
        .clone()
        .expect("the pane's scale");
    assert_eq!((scale.values.low, scale.values.high), (0.0, 108.0));
    assert_eq!((scale.text)(1_500.0), "1.5k");
    let pane = Record::of(
        &indicators::paint(&scene_below, &scene_below.whole(), &computed, &ink).finish(),
    );
    assert_eq!(pane.boxes.len(), 50);
    let ([_, top, _, height], _) = pane.boxes[49];
    assert!(near(top, 166.0 - 50.0 * 100.0 / 108.0) && near(top + height, 166.0));
    assert!(pane.boxes.iter().all(|(place, _)| place[1] >= 116.0));

    // Where the plot merges bars, a column is what traded in all of its
    // bucket's: the scene's sum, not a bar's.
    let many: Vec<Candle> = (0..2_000)
        .map(|bar| Candle {
            time: f64::from(bar) * 60.0,
            volume: Some(1.5),
            ..bars[0]
        })
        .collect();
    let merged = Scene::build(
        &many,
        &Viewport::showing(1_000.0),
        Mode::Candles,
        500.0,
        116.0,
    );
    assert_eq!(merged.bucket, 4);
    let computed = charted(std::slice::from_ref(&volume), &many);
    assert_eq!(said(&computed, &volume, &merged, None).text(), "6.00");
    let record = Record::of(&indicators::paint(&merged, &merged.whole(), &computed, &ink).finish());
    assert!(near(record.boxes[0].0[3], 23.0 / 1.08));

    // Hidden, it paints nothing and says nothing.
    let hidden = volume.clone().with_hidden(true);
    let computed = charted(std::slice::from_ref(&hidden), &bars);
    assert!(computed.is_blank());
    assert!(indicators::said(&computed, 0, &hidden, &scene(), None).is_none());

    // The strength index in its pane: its line on 0 to 100 whatever
    // shows, under the plot, with 70 and 30 dashed across the pane and
    // named on its axis.
    let rsi = Indicator::new(Kind::Rsi, &[]);
    let computed = charted(std::slice::from_ref(&rsi), &bars);
    let scene_below = paned(&computed, 50.0);
    let pane = &scene_below.panes[0];
    assert_eq!(
        pane.values().map(|range| (range.low, range.high)),
        Some((0.0, 100.0))
    );
    assert_eq!(
        pane.labels(),
        [(15.0, "70.00".to_owned()), (35.0, "30.00".to_owned())]
    );
    assert_eq!(indicators::levels(&scene_below, &computed), [131.5, 151.5]);
    let record = Record::of(
        &indicators::paint(&scene_below, &scene_below.whole(), &computed, &ink).finish(),
    );
    let line = &record.lines;
    assert_eq!(line.len(), 50);
    assert!(
        line.iter()
            .all(|ruled| (116.0..=166.0).contains(&ruled.from.1))
    );
    let yellow = ink.plain[LinkColor::Yellow.index()];
    assert!(line.iter().all(|ruled| same(ruled.color, yellow)));
    assert_eq!(computed.reach(0, 100), None);
    // Over the bars it is in the strip along the bottom, without its
    // levels, and still off the bars' prices.
    let over = rsi.clone().with_placement(Placement::Over);
    let computed = charted(std::slice::from_ref(&over), &bars);
    assert!(indicators::levels(&scene(), &computed).is_empty());
    let record =
        Record::of(&indicators::paint(&scene(), &scene().whole(), &computed, &ink).finish());
    assert_eq!(record.lines.len(), 50);
    assert!(record.lines.iter().all(|ruled| !ruled.dashed));
    assert!(
        record
            .lines
            .iter()
            .all(|ruled| (93.0..=116.0).contains(&ruled.from.1))
    );
    assert_eq!(computed.reach(0, 100), None);

    // An average moved to a pane is on a scale fitted to what shows of
    // it, and no longer asks the bars' prices for room.
    let ema = indicator(Kind::Ema, &[3.0]);
    let computed = charted(std::slice::from_ref(&ema), &bars);
    assert!(computed.reach(0, 100).is_some());
    let moved = ema.with_placement(Placement::Below);
    let computed = charted(std::slice::from_ref(&moved), &bars);
    assert_eq!(computed.reach(0, 100), None);
    let scene_below = paned(&computed, 50.0);
    let range = scene_below.panes[0].values().expect("a fitted range");
    // The closes go 100 and 200 by turns: it swings a third of the way
    // in from each.
    assert!((125.0..134.0).contains(&range.low) && (166.0..175.0).contains(&range.high));
    let record = Record::of(
        &indicators::paint(&scene_below, &scene_below.whole(), &computed, &ink).finish(),
    );
    assert_eq!(record.lines.len(), 50);
    assert!(record.lines.iter().all(|ruled| ruled.from.1 >= 116.0));

    // A pane whose indicator is not there yet (the settings change a
    // frame before the plot's panes) paints nothing, and nothing breaks.
    let record =
        Record::of(&indicators::paint(&scene(), &scene().whole(), &computed, &ink).finish());
    assert!(record.lines.is_empty());
}

/// What each piece of `scene`'s bars is painted with, by its number.
fn pieces(scene: &Scene, computed: &Computed) -> Vec<(i64, nsh_core::canvas::Drawing)> {
    let ink = indicator_ink();
    let painted = |piece| indicators::paint(scene, piece, computed, &ink).finish();
    let pieces = scene.pieces();
    pieces
        .iter()
        .map(|piece| (piece.number, painted(piece)))
        .collect()
}

#[test]
fn indicators_are_painted_a_piece_of_the_bars_at_a_time() {
    use indicators::Kind;
    let bars: Vec<Candle> = (0..400)
        .map(|bar| {
            let price = 100.0 + 10.0 * (f64::from(bar) / 9.0).sin();
            ohlc(
                f64::from(bar) * 60.0,
                price,
                price + 1.0,
                price - 1.0,
                price + 0.5,
            )
        })
        .collect();
    let listed = [
        indicator(Kind::Ema, &[5.0]),
        Indicator::new(Kind::Volume, &[]),
    ];
    let computed = charted(&listed, &bars);
    // Fifty slots of ten points from bar 200, prices that do not follow
    // the bars.
    let view = |pan: f64| Viewport {
        prices: Some(crate::widgets::common::plot::Prices {
            low: 80.0,
            high: 120.0,
        }),
        ..Viewport::showing(50.0).panned(pan, 400)
    };
    let scene = Scene::build(&bars, &view(150.0), Mode::Candles, 500.0, 116.0);
    let ink = indicator_ink();
    let whole = indicators::paint(&scene, &scene.whole(), &computed, &ink);
    let whole = Record::of(&whole.finish());
    // Side by side the pieces are what the plot was painted with in one:
    // every line starts where it did, and every column stands there.
    let near = |left: f32, right: f32| (left - right).abs() < 1e-3;
    let mut columns = 0;
    let mut ruled = vec![false; whole.lines.len()];
    for (piece, (_, painted)) in scene.pieces().iter().zip(pieces(&scene, &computed)) {
        let record = Record::of(&painted);
        let (left, width) = scene.place(piece);
        for (known, seen) in whole.lines.iter().zip(&mut ruled) {
            *seen |= record.lines.iter().any(|line| {
                near(left + line.from.0, known.from.0) && near(line.from.1, known.from.1)
            });
        }
        // Whatever starts on it is where the plot has it.
        for line in &record.lines {
            let x = left + line.from.0;
            let on = (0.0..500.0).contains(&x) && (0.0..width).contains(&line.from.0);
            assert!(!on || whole.lines.iter().any(|known| near(known.from.0, x)));
        }
        columns += record
            .boxes
            .iter()
            .filter(|([x, ..], _)| (0.0..width).contains(x) && (0.0..500.0).contains(&(left + x)))
            .count();
    }
    assert!(ruled.iter().all(|seen| *seen), "{ruled:?}");
    assert_eq!(columns, 50);

    // The newest bar moved: only the piece it is on is painted another way.
    let scene = Scene::build(&bars, &view(0.0), Mode::Candles, 500.0, 116.0);
    let before = pieces(&scene, &computed);
    let mut moved = bars.clone();
    moved[399].close += 0.7;
    let next = Scene::build(&moved, &view(0.0), Mode::Candles, 500.0, 116.0);
    let after = pieces(&next, &charted(&listed, &moved));
    let changed: Vec<i64> = (before.iter().zip(&after))
        .filter(|(before, after)| before != after)
        .map(|(before, _)| before.0)
        .collect();
    // Bar 399 is at 490 to 500 points: the second piece of 256.
    assert_eq!(changed, [1]);

    // Where nothing shows, a piece is painted with nothing at all.
    let late = charted(&[indicator(Kind::Ema, &[380.0])], &bars);
    let first = &pieces(&scene, &late)[0];
    assert!(first.1.ops.is_empty(), "{:?}", first.1);
}

#[test]
fn a_piece_is_painted_again_only_when_a_scale_moves_and_always_then() {
    use crate::widgets::common::plot::{Plot, Prices};
    use nsh_core::element::{Runtime, create_root};
    // What trades jumps at bar 1,950, near the plot's right edge at first:
    // panned out of view, volume over the bars is on another scale.
    let bars: Vec<Candle> = (0..2_000)
        .map(|bar| {
            let price = 100.0 + 10.0 * (f64::from(bar) / 9.0).sin();
            let mut candle = ohlc(
                f64::from(bar) * 60.0,
                price,
                price + 1.0,
                price - 1.0,
                price,
            );
            candle.volume = Some(if bar == 1_950 { 90.0 } else { 9.0 });
            candle
        })
        .collect();
    let steady = [
        Indicator::new(indicators::Kind::Ichimoku, &[]),
        Indicator::new(indicators::Kind::Rsi, &[]),
    ];
    let fitted = [
        steady[0].clone(),
        Indicator::new(indicators::Kind::Volume, &[]),
    ];
    let runtime = Runtime::default();
    let _entered = runtime.enter();
    // Slots wider than a bucket needs, and several bars to one.
    for (visible, listed, moves) in [
        (73.3, &steady, false),
        (900.0, &steady, false),
        (73.3, &fitted, true),
    ] {
        let computed = charted(listed, &bars);
        let (root, ()) = create_root(|| {
            let plot = Plot::new(Mode::Candles, visible);
            plot.size.set((500.0, 116.0));
            let mut before: Option<(indicators::Laid, HashMap<_, _>)> = None;
            let mut moved = false;
            for pan in [40.0, 40.4, 47.0, 45.1, 52.0, 58.0, 57.7, 30.0] {
                plot.viewport.set(Viewport {
                    pan,
                    prices: Some(Prices {
                        low: 80.0,
                        high: 120.0,
                    }),
                    ..Viewport::showing(visible)
                });
                let (_, scene) = plot.frame(&bars, 0, Mode::Candles);
                let scales = indicators::scales(&computed, &scene).into_iter();
                let panes = scales.map(|scale| Pane {
                    top: 116.0,
                    height: 50.0,
                    scale,
                });
                let scene = scene.with_panes(panes.collect());
                let laid = indicators::Laid::of(&scene, &computed);
                let painted: HashMap<_, _> = pieces(&scene, &computed).into_iter().collect();
                if let Some((was, known)) = &before {
                    let both = painted.iter().filter_map(|(number, painted)| {
                        Some((number, known.get(number)?, painted))
                    });
                    let mut again = 0;
                    for (number, known, painted) in both {
                        again += 1;
                        // What would be left as it was is what would be
                        // painted.
                        assert!(
                            known == painted || *was != laid,
                            "{visible} {pan}: piece {number}"
                        );
                    }
                    assert!(again > 0, "{visible} {pan}");
                    moved |= *was != laid;
                }
                before = Some((laid, painted));
            }
            assert_eq!(moved, moves, "{visible}");
        });
        root.dispose();
    }
}

#[test]
fn volume_says_plainly_where_there_is_none() {
    use indicators::{Kind, Note, Placement};
    let ink = indicator_ink();
    let view = Viewport::showing(50.0);
    for placement in Placement::ALL {
        let volume = Indicator::new(Kind::Volume, &[]).with_placement(placement);
        let listed = std::slice::from_ref(&volume);
        let boxes = |computed: &Computed, scene: Scene| {
            let scales = indicators::scales(computed, &scene);
            let top = scene.height;
            let panes = scales.into_iter().map(|scale| Pane {
                top,
                height: 50.0,
                scale,
            });
            let scene = scene.with_panes(panes.collect());
            Record::of(&indicators::paint(&scene, &scene.whole(), computed, &ink).finish())
                .boxes
                .len()
        };

        // A venue that sends no volume: no column, no zero, and the row
        // says why, wherever the pointer is.
        let (bars, scene) = plotted();
        assert!(bars.iter().all(|bar| bar.volume.is_none()));
        let computed = charted(listed, &bars);
        assert_eq!(
            computed.note_of(0, &volume),
            Some(Note::Says("This market reports no volume"))
        );
        assert!(indicators::said(&computed, 0, &volume, &scene, None).is_none());
        assert!(indicators::said(&computed, 0, &volume, &scene, Some(40.0)).is_none());
        assert!(
            indicators::scales(&computed, &scene)
                .iter()
                .all(Option::is_none)
        );
        assert_eq!(boxes(&computed, scene), 0);

        // A tick chart: its points are trades, not bars, so it has none
        // whatever each traded.
        let ticks: Vec<Candle> = bars
            .iter()
            .map(|bar| Candle {
                volume: Some(2.0),
                ..*bar
            })
            .collect();
        let computed = ticked(listed, &ticks);
        let scene = Scene::build(&ticks, &view, Mode::Line, 500.0, 116.0);
        assert_eq!(
            computed.note_of(0, &volume),
            Some(Note::Says("No volume on a tick chart"))
        );
        assert!(indicators::said(&computed, 0, &volume, &scene, None).is_none());
        assert_eq!(boxes(&computed, scene), 0);

        // Bars of which only some have it: a column each that has, and
        // "--" at one that has not.
        let mut some = ticks.clone();
        for bar in &mut some[..75] {
            bar.volume = None;
        }
        let computed = charted(listed, &some);
        let scene = Scene::build(&some, &view, Mode::Candles, 500.0, 116.0);
        let said = |x| indicators::said(&computed, 0, &volume, &scene, x).unwrap();
        assert_eq!(computed.note_of(0, &volume), None);
        assert_eq!(
            (said(None).text().as_str(), said(Some(4.0)).text().as_str()),
            ("2.00", "--")
        );
        assert_eq!(boxes(&computed, scene), 25);

        // Before any bar there is nothing to say yet.
        let computed = charted(listed, &[]);
        let scene = Scene::build(&[], &view, Mode::Candles, 500.0, 116.0);
        assert!(indicators::said(&computed, 0, &volume, &scene, None).is_none());
        assert_eq!(computed.note_of(0, &volume), None);
    }
    // The other kinds chart ticks as they do bars.
    let ema = indicator(Kind::Ema, &[3.0]);
    let (bars, scene) = plotted();
    let computed = ticked(std::slice::from_ref(&ema), &bars);
    let said = indicators::said(&computed, 0, &ema, &scene, None).unwrap();
    assert!(computed.note_of(0, &ema).is_none() && said.text() == "200.000");
}

#[test]
fn indicators_move_between_the_bars_and_panes_of_their_own() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    let canvases = Canvases::of(&mut app);
    // The columns, lines and levels the indicators' canvases show.
    let layer = |screen: &Screen| -> (usize, usize, usize) {
        let shown = canvases.indicated(screen);
        (shown.columns, shown.lines, shown.levels)
    };
    let saved = move || saved_list(&storage, "indicators");
    let after = |screen: &Screen, name: &str| -> Option<String> {
        let texts = screen.texts();
        let at = texts.iter().position(|text| *text == name)?;
        texts.get(at + 1).map(|text| (*text).to_owned())
    };

    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();
    // The plot's surface: its area, and the panes once it has some.
    let surface = placed(&app, "chart-plot").expect("the plot");
    let (top, room) = (surface.origin.y.0, surface.size.height.0);
    assert!(placed(&app, "chart-pane-0").is_none());

    // Volume is not on a chart until it is added. It starts over the
    // bars: a column each of the 220 slots that show, no pane,
    // its row under the header with what traded in the newest.
    // Typed in full it is the row Enter adds, though others with the word
    // are over it.
    app.press("Indicators").unwrap();
    app.type_text("id:chart-indicator-search", "volume\n")
        .unwrap();
    app.wait_until("volume", WAIT, |_| saved().len() == 1)
        .unwrap();
    assert_eq!(saved(), [json!({ "type": "volume", "color": "yellow" })]);
    app.wait_until("its columns", WAIT, |screen| layer(screen) == (220, 0, 0))
        .unwrap();
    assert_eq!(after(app.screen(), "Vol").as_deref(), Some("1.00"));
    let row = placed(&app, "chart-indicator-0").expect("its row");
    assert_eq!(row.origin.y.0 - (top - 12.0), 32.0);
    assert!(placed(&app, "chart-pane-0").is_none());
    assert!(app.shows("1108.08"), "the bars' prices are as they were");

    // Its settings move it to a pane of its own: a fifth of the plot's
    // height under the area, which keeps the rest, with its row in the
    // pane's corner and its values named on the pane's axis.
    app.press("Vol settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    assert!(!app.screen().matches("Color").unwrap());
    app.press("Placement").unwrap();
    app.press("Pane below").unwrap();
    app.wait_until("its placement", WAIT, |_| {
        saved()[0].get("placement") == Some(&json!("pane"))
    })
    .unwrap();
    app.wait_for("id:chart-pane-0").unwrap();
    let pane = placed(&app, "chart-pane-0").expect("its pane");
    let tall = (room * 0.2).round();
    assert_eq!(pane.size.height.0, tall);
    assert_eq!(pane.origin.y.0 - top, room - tall);
    app.wait_until("its columns", WAIT, |screen| layer(screen) == (220, 0, 0))
        .unwrap();
    let row = placed(&app, "chart-indicator-0").expect("its row");
    assert_eq!(row.origin.y.0 - pane.origin.y.0, 4.0);
    // A quarter, a half and three quarters down a scale from nothing to
    // a little over the one that traded in each bar.
    assert!(app.shows("0.8100") && app.shows("0.5400") && app.shows("0.2700"));

    // The strength index starts in a pane: under the first, with its
    // line, its two levels dashed across it and named on its axis.
    add_indicator(&mut app, "Relative Strength Index");
    app.wait_for("RSI 14").unwrap();
    assert_eq!(
        saved()[1],
        json!({ "type": "rsi", "length": 14, "color": "yellow" })
    );
    app.wait_for("id:chart-pane-1").unwrap();
    app.wait_until("its line and levels", WAIT, |screen| {
        layer(screen) == (220, 219, 2)
    })
    .unwrap();
    let first = placed(&app, "chart-pane-0").expect("the first pane");
    let second = placed(&app, "chart-pane-1").expect("the second pane");
    assert_eq!((first.size.height.0, second.size.height.0), (tall, tall));
    assert_eq!(first.origin.y.0 - top, room - 2.0 * tall);
    assert_eq!(second.origin.y.0, first.origin.y.0 + tall);
    assert!(app.shows("70.00") && app.shows("30.00"));
    let value: f64 = after(app.screen(), "RSI 14")
        .and_then(|value| value.parse().ok())
        .expect("its value");
    assert!((0.0..=100.0).contains(&value));

    // Dragging a pane's divider up makes it taller, the area giving the
    // room, and its height is saved with its indicator.
    app.drag(
        "id:chart-pane-1-divider",
        Point::new(px(0.0), px(-40.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_until("its height", WAIT, |_| saved()[1].get("height").is_some())
        .unwrap();
    let share = saved()[1]["height"].as_f64().expect("a share");
    assert!(
        (f64::from((tall + 40.0) / room) - share).abs() < 0.002,
        "{share}"
    );
    let taller = placed(&app, "chart-pane-1").expect("the second pane");
    assert_eq!(taller.size.height.0, (share as f32 * room).round());
    assert_eq!(taller.origin.y.0 + taller.size.height.0, top + room);
    assert_eq!(saved()[0].get("height"), None);

    // A drag the system cancels puts the pane back as tall as it was, on
    // the share its indicator saved.
    let down = TouchAction::Down {
        target: "id:chart-pane-1-divider".into(),
        position: Some(Point::new(px(20.0), px(3.0))),
    };
    let up = TouchAction::Move {
        position: Point::new(px(20.0), px(-27.0)),
    };
    app.touch(&[TouchPointer::new(1, vec![down, up])]).unwrap();
    let tall_as = |height: f32| {
        move |screen: &Screen| {
            let mut nodes = screen.layout_nodes().into_iter();
            nodes.any(|node| {
                node.test_id.as_deref() == Some("chart-pane-1")
                    && node.bounds.size.height.0 == height
            })
        }
    };
    app.wait_until("the drag", WAIT, tall_as(taller.size.height.0 + 30.0))
        .unwrap();
    app.touch(&[TouchPointer::new(1, vec![TouchAction::Cancel])])
        .unwrap();
    app.wait_until("its height back", WAIT, tall_as(taller.size.height.0))
        .unwrap();
    assert_eq!(saved()[1]["height"].as_f64(), Some(share));

    // Moved over the bars, the index gives its pane up and is drawn
    // along the bottom of the area, without its levels.
    app.press("RSI 14 settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    app.press("Placement").unwrap();
    app.press("Over bars").unwrap();
    app.wait_until("its placement", WAIT, |_| {
        saved()[1].get("placement") == Some(&json!("overlay"))
    })
    .unwrap();
    app.wait_for_gone("id:chart-pane-1", WAIT).unwrap();
    app.wait_until("its line alone", WAIT, |screen| {
        layer(screen) == (220, 219, 0)
    })
    .unwrap();
    assert!(!app.shows("70.00"));
    let row = placed(&app, "chart-indicator-1").expect("its row");
    assert_eq!(row.origin.y.0 - (top - 12.0), 32.0);

    // Removed, they leave the plot as it was.
    app.press("Remove RSI 14").unwrap();
    app.wait_until("volume alone", WAIT, |_| saved().len() == 1)
        .unwrap();
    app.press("Remove Vol").unwrap();
    app.wait_until("no indicator", WAIT, |_| saved().is_empty())
        .unwrap();
    app.wait_for_gone("id:chart-pane-0", WAIT).unwrap();
    app.wait_until("nothing painted", WAIT, |screen| layer(screen) == (0, 0, 0))
        .unwrap();
    assert!(app.shows("1108.08"));
}

#[test]
fn an_anchored_average_is_anchored_by_a_click_and_not_a_drag_on_the_plot() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    let canvases = Canvases::of(&mut app);
    // The lines and the filled shapes the indicators' canvases show, and
    // how far right on the plot the last segment of a line starts.
    let painted = |screen: &Screen| -> (usize, usize, f32) {
        let shown = canvases.indicated(screen);
        (shown.lines, shown.areas, shown.furthest)
    };
    let layer = |screen: &Screen| -> (usize, usize) {
        let (lines, areas, _) = painted(screen);
        (lines, areas)
    };
    let saved = move || saved_list(&storage, "indicators");
    let pause = Duration::from_millis(200);
    let by = |x: f32, y: f32| Point::new(px(x), px(y));

    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();

    // Added from the menu it has no anchor yet, draws nothing, and its
    // row says what the next click on the plot does.
    add_indicator(&mut app, "Anchored VWAP");
    app.wait_for("AVWAP").unwrap();
    app.wait_for("Click a bar to anchor it").unwrap();
    assert_eq!(saved(), [json!({ "type": "avwap", "color": "yellow" })]);
    assert_eq!(layer(app.screen()), (0, 0));

    // A drag neither pans the plot nor picks: the bar under the plot's
    // middle is the one there before it.
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    let hovered = texts_starting(&app, "T ");
    assert_eq!(hovered.len(), 1);
    app.drag("id:chart-plot", by(60.0, 0.0), DragOptions::default())
        .unwrap();
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    assert_eq!(texts_starting(&app, "T "), hovered);
    assert!(app.shows("Click a bar to anchor it"));
    assert_eq!(saved()[0].get("from"), None);

    // Escape puts the pick away: the row says it has no anchor.
    app.press_key("Escape").unwrap();
    app.wait_for("No anchor: pick a bar from its settings")
        .unwrap();
    assert!(!app.shows("Click a bar to anchor it"));
    // A click on the plot is then the plot's, and anchors nothing.
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert_eq!(saved()[0].get("from"), None);

    // Its settings say so too, and arm the pick again; the panel closes.
    app.press("AVWAP settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    assert!(app.shows("Anchor") && app.shows("Not set") && app.shows("Color"));
    app.press("Pick the anchor on the chart").unwrap();
    app.wait_for_gone("id:chart-indicator-settings", WAIT)
        .unwrap();
    app.wait_for("Click a bar to anchor it").unwrap();

    // The click on the plot's middle anchors it at the bar there: a
    // minute's open, saved with it. Its line is drawn from there on (not
    // through all the plot's slots), and its row says from when.
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("its anchor", WAIT, |_| saved()[0].get("from").is_some())
        .unwrap();
    let first = saved()[0]["from"].as_f64().expect("a time");
    assert_eq!(first % 60.0, 0.0);
    app.wait_until("its line", WAIT, |screen| {
        let (lines, areas) = layer(screen);
        (20..219).contains(&lines) && areas == 0
    })
    .unwrap();
    app.wait_for_gone("Click a bar to anchor it", WAIT).unwrap();
    let notes = texts_starting(&app, "from ");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let drawn_from = layer(app.screen()).0;

    // The next press is the plot's again: a drag pans it to older bars
    // and leaves the anchor. Picked again from its settings, the click on
    // the plot's middle moves the anchor to the older bar now there, and
    // the line grows.
    app.drag("id:chart-plot", by(100.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait(pause).unwrap();
    assert_eq!(saved()[0]["from"].as_f64(), Some(first));
    app.press("AVWAP settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    assert!(!app.shows("Not set"));
    app.press("Pick the anchor on the chart").unwrap();
    app.wait_for("Click a bar to anchor it").unwrap();
    app.drag("id:chart-plot", by(0.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("its anchor moved", WAIT, |_| {
        saved()[0]["from"].as_f64().is_some_and(|from| from < first)
    })
    .unwrap();
    app.wait_until("a longer line", WAIT, |screen| layer(screen).0 > drawn_from)
        .unwrap();

    // Removed while its pick is armed, the pick goes with it.
    app.press("AVWAP settings").unwrap();
    app.press("Pick the anchor on the chart").unwrap();
    app.wait_for("Click a bar to anchor it").unwrap();
    app.press("Remove AVWAP").unwrap();
    app.wait_until("no indicator", WAIT, |_| saved().is_empty())
        .unwrap();
    app.wait_for_gone("Click a bar to anchor it", WAIT).unwrap();

    // A cloud has its four lengths in its settings, five lines and its
    // filled area on the plot, more of them once the plot is panned past
    // the newest bar.
    add_indicator(&mut app, "Ichimoku Cloud");
    app.wait_for("Ichimoku 9 26 52 26").unwrap();
    app.wait_until("its lines and its cloud", WAIT, |screen| {
        let (lines, areas) = layer(screen);
        lines > 4 * 219 && areas >= 1
    })
    .unwrap();
    // The plot was left looking at older bars (the drags above): every
    // line goes to its right edge, 512 points along.
    let (.., furthest) = painted(app.screen());
    assert!(furthest > 512.0 - 512.0 / 220.0, "{furthest}");
    app.press("Ichimoku 9 26 52 26 settings").unwrap();
    app.wait_for("id:chart-indicator-settings").unwrap();
    for name in ["Conversion", "Base", "Span B", "Displacement", "Color"] {
        assert!(app.shows(name), "{name}");
    }
    app.press("Close Ichimoku settings").unwrap();
    app.wait_for_gone("id:chart-indicator-settings", WAIT)
        .unwrap();
    assert!(texts_starting(&app, "from ").is_empty());
    // Panned well past the newest bar (300 of the plot's 512 points right
    // of it, 220 slots across), the spans go on 25 slots, in the slots no
    // bar has: to the middle of the slot there, whose segment starts a
    // slot before.
    let slot = 512.0 / 220.0;
    let last = 512.0 - 300.0 + 25.0 * slot - 1.5 * slot;
    app.drag("id:chart-plot", by(-400.0, 0.0), DragOptions::default())
        .unwrap();
    app.wait_until("the cloud past the newest bar", WAIT, |screen| {
        let (_, areas, furthest) = painted(screen);
        areas >= 1 && (furthest - last).abs() < 0.6
    })
    .unwrap();
}

#[test]
fn the_timeframe_badge_charts_the_interval_picked() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    // What the chart's tab saved as its timeframe.
    let saved = move || saved_member(&storage, "timeframe");
    // How far right of the plot's view's left edge the view `id` starts.
    let from_left = |app: &Headless, id: &str| -> f32 {
        let surface = placed(app, "chart-plot").expect("the plot");
        let view = placed(app, id).expect("the view");
        view.origin.x.0 - (surface.origin.x.0 - 12.0)
    };

    // The header leaves the interval to the badge beside it: 1m, the
    // default, which saves nothing.
    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for("label:Timeframe 1m").unwrap();
    assert_eq!(saved(), None);

    // Its menu lists every interval; a press on one charts it and closes
    // the menu.
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-menu").unwrap();
    for interval in ["tick", "1s", "3m", "8h", "1w", "1M"] {
        let row = format!("chart-timeframe-{interval}");
        assert!(placed(&app, &row).is_some(), "{row}");
    }
    app.press("id:chart-timeframe-15m").unwrap();
    app.wait_for_gone("id:chart-timeframe-menu", WAIT).unwrap();
    app.wait_for("label:Timeframe 15m").unwrap();
    app.wait_until("the timeframe saved", WAIT, |_| {
        saved() == Some(json!("15m"))
    })
    .unwrap();
    // The badge is as wide as what it says, a character more, and the
    // indicators' moved over by it.
    let badge = placed(&app, "chart-timeframe").expect("the badge");
    assert_eq!(badge.size.width.0, 30.0);
    assert_eq!(from_left(&app, "chart-timeframe"), 152.0);
    assert_eq!(from_left(&app, "chart-indicators"), 186.0);

    // Escape closes the menu and changes nothing.
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-menu").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:chart-timeframe-menu", WAIT).unwrap();
    assert_eq!(saved(), Some(json!("15m")));

    // Ticks are one of them, and the default one saves nothing again.
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-tick").unwrap();
    app.wait_for("label:Timeframe Tick").unwrap();
    app.wait_until("ticks saved", WAIT, |_| saved() == Some(json!("tick")))
        .unwrap();
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-1m").unwrap();
    app.wait_for("label:Timeframe 1m").unwrap();
    app.wait_until("nothing saved", WAIT, |_| saved().is_none())
        .unwrap();
}

#[test]
fn an_interval_of_the_users_own_joins_its_units_line() {
    let of = |names: &[&str]| -> Vec<Timeframe> {
        let parsed = names.iter().map(|name| Timeframe::parse(name));
        parsed.collect::<Option<_>>().expect("bar lengths")
    };
    let listed = |custom: &[&str], charted: Interval| -> Vec<String> {
        let lines = timeframe::lines(&of(custom), charted);
        let line = |line: &Vec<Interval>| {
            let names: Vec<String> = line.iter().map(|interval| interval.label()).collect();
            names.join(" ")
        };
        lines.iter().map(line).collect()
    };
    assert_eq!(
        listed(&[], Interval::Tick),
        [
            "Tick",
            "1s 5s 15s 30s",
            "1m 3m 5m 15m 30m",
            "1h 2h 4h 8h 12h",
            "1d 3d 1w 1M"
        ]
    );
    // One charted is listed though it is not kept (a layout from elsewhere).
    let charted = Interval::Candles(of(&["2w"])[0]);
    assert_eq!(
        listed(&["90m", "10s", "45m", "3M"], charted),
        [
            "Tick",
            "1s 5s 10s 15s 30s",
            "1m 3m 5m 15m 30m 45m 90m",
            "1h 2h 4h 8h 12h",
            "1d 3d 1w 2w 1M 3M"
        ]
    );
}

#[test]
fn an_interval_is_added_charted_and_removed_in_the_menu() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    let charted = {
        let storage = storage.clone();
        move || saved_member(&storage, "timeframe")
    };
    let kept = move || -> Value {
        let entries = storage.entries();
        let settings = entries.get("lattice.settings.v1").map(String::as_str);
        let settings: Value = serde_json::from_str(settings.unwrap_or("{}")).unwrap();
        settings["custom_intervals"].clone()
    };
    app.wait_for("label:Timeframe 1m").unwrap();
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-custom").unwrap();

    // What is no interval is said, and nothing is charted.
    app.type_text("id:chart-timeframe-custom", "x").unwrap();
    app.press("id:chart-timeframe-add").unwrap();
    app.wait_for("Not an interval. Try 45m, 10s, 2h, 3d, 2w or 1M.")
        .unwrap();
    assert_eq!((charted(), kept()), (None, Value::Null));

    // One is charted, kept, and in the menu from then on.
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:chart-timeframe-menu", WAIT).unwrap();
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-custom").unwrap();
    app.type_text("id:chart-timeframe-custom", "7").unwrap();
    app.press("id:chart-timeframe-add").unwrap();
    app.wait_for_gone("id:chart-timeframe-menu", WAIT).unwrap();
    app.wait_for("label:Timeframe 7m").unwrap();
    app.wait_until("the interval saved", WAIT, |_| {
        charted() == Some(json!("7m")) && kept() == json!(["7m"])
    })
    .unwrap();
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-remove-7m").unwrap();
    assert!(placed(&app, "chart-timeframe-remove-5m").is_none());

    // Its × takes it off the list, and the chart stays on it.
    app.press("id:chart-timeframe-remove-7m").unwrap();
    app.wait_for_gone("id:chart-timeframe-remove-7m", WAIT)
        .unwrap();
    assert_eq!(kept(), Value::Null);
    assert_eq!(charted(), Some(json!("7m")));
    app.press("id:chart-timeframe-1h").unwrap();
    app.wait_for("label:Timeframe 1h").unwrap();
    app.press("id:chart-timeframe").unwrap();
    app.wait_for("id:chart-timeframe-menu").unwrap();
    assert!(placed(&app, "chart-timeframe-7m").is_none());
}

#[test]
fn hidden_badges_take_no_room_in_a_narrow_pane() {
    let (mut app, ..) = start_chart(400.0, []);
    // How far the view `id` ends left of the plot's area's right edge.
    let short = |app: &Headless, id: &str| -> f32 {
        let area = placed(app, "chart-plot").expect("the plot");
        let view = placed(app, id).expect("the view");
        (area.origin.x.0 + area.size.width.0) - (view.origin.x.0 + view.size.width.0)
    };

    // Too narrow for the header and every badge, the last ends at the
    // plot's area, and the header before the first, with the whole of it in
    // its tooltip.
    app.wait_for("BTC/USDT").unwrap();
    assert!(!app.shows("BTC/USDT  ·  Bybit"));
    let header = placed(&app, "chart-header").expect("the header");
    let first = placed(&app, "chart-timeframe").expect("the first badge");
    assert!(header.origin.x.0 + header.size.width.0 <= first.origin.x.0);
    assert!(appears(&app, "chart-title"));
    app.wait_for("label:Fast mode").unwrap();
    assert_eq!(short(&app, "chart-style"), 0.0);

    // A tick chart hides fast mode's and the style's: the indicators'
    // is then the last, and ends there.
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-tick").unwrap();
    app.wait_for("label:Timeframe Tick").unwrap();
    app.wait_for_gone("label:Fast mode", WAIT).unwrap();
    assert_eq!(short(&app, "chart-indicators"), 0.0);
}

#[test]
fn fast_mode_makes_the_newest_candles_from_prints() {
    let bar = |time: f64, open: f64, high: f64, low: f64, close: f64| Candle {
        time,
        open,
        high,
        low,
        close,
        volume: Some(5.0),
    };
    // What the chart shows: the venue's candles with the prints' over them.
    let made = |forming: &Forming, venue: &[Candle]| {
        let mut bars = venue.to_vec();
        forming.apply(&mut bars);
        bars
    };
    // One-minute candles; the clock says 200 seconds.
    let now = 200_000.0;
    let venue = vec![
        bar(60.0, 10.0, 11.0, 9.0, 10.5),
        bar(120.0, 10.5, 12.0, 10.0, 11.0),
    ];
    let mut forming = Forming::new(Timeframe::M1);

    // Without a candle of the venue's to count from, a print is not placed.
    forming.print(130.0, 11.5, 1.0, now);
    assert!(!forming.anchored());
    assert_eq!(made(&forming, &venue), venue);
    forming.feed(venue.last().copied(), now);
    assert!(forming.anchored());
    // Nor is one before the venue's newest candle, one that is no price,
    // or one stamped long past the clock.
    forming.print(119.0, 50.0, 1.0, now);
    forming.print(130.0, 0.0, 1.0, now);
    forming.print(130.0, f64::NAN, 1.0, now);
    forming.print(900.0, 50.0, 1.0, now);
    assert_eq!(made(&forming, &venue), venue);

    // The candle still forming keeps the venue's open and volume; its high
    // and low reach the prints', and it closes at the latest one, however
    // late an earlier one arrives.
    forming.print(130.0, 12.5, 1.0, now);
    forming.print(150.0, 9.5, 2.0, now);
    forming.print(140.0, 11.25, 1.0, now);
    let bars = made(&forming, &venue);
    assert_eq!(bars[0], venue[0]);
    assert_eq!(bars[1..], [bar(120.0, 10.5, 12.5, 9.5, 9.5)]);

    // A minute the venue has not opened yet is a candle of its prints
    // alone, from its first to its last, and the one before keeps its
    // close.
    forming.print(185.0, 9.75, 3.0, now);
    forming.print(181.0, 9.6, 1.0, now);
    forming.print(190.0, 9.9, 0.5, now);
    let bars = made(&forming, &venue);
    assert_eq!(bars.len(), 3);
    assert_eq!(bars[1], bar(120.0, 10.5, 12.5, 9.5, 9.5));
    assert_eq!(
        bars[2],
        Candle {
            volume: Some(4.5),
            ..bar(180.0, 9.6, 9.9, 9.6, 9.9)
        }
    );

    // Once the venue opens it, the minute before is the venue's again, and
    // the new one is the venue's with the prints over it.
    let venue = vec![
        venue[0],
        bar(120.0, 10.5, 12.0, 9.0, 9.4),
        bar(180.0, 9.4, 9.8, 9.4, 9.8),
    ];
    forming.feed(venue.last().copied(), now + 500.0);
    let bars = made(&forming, &venue);
    assert_eq!(bars[..2], venue[..2]);
    assert_eq!(bars[2..], [bar(180.0, 9.4, 9.9, 9.4, 9.9)]);

    // The venue's candle moving long after the last print says the trades
    // are behind: its close shows, until the next print.
    let venue = vec![venue[0], venue[1], bar(180.0, 9.4, 9.8, 9.3, 9.35)];
    forming.feed(venue.last().copied(), now + 3_000.0);
    assert_eq!(made(&forming, &venue)[2], bar(180.0, 9.4, 9.9, 9.3, 9.35));
    forming.print(200.0, 9.45, 1.0, now + 3_100.0);
    assert_eq!(made(&forming, &venue)[2], bar(180.0, 9.4, 9.9, 9.3, 9.45));
}

#[test]
fn fast_mode_places_a_liquidation_and_no_deleverage_or_priceless_print() {
    let read = |print: Value| Trade::from_value(&print, 0.0).expect("a print");
    let print = |price: Value, forced: Value| {
        read(json!({
            "id": "1", "timestamp": 1_000.0, "side": "sell", "amount": 2.0,
            "price": price, "type": null, "forced": forced,
        }))
    };
    // An ordinary print, and a liquidation, at what they traded at.
    assert_eq!(print(json!(9.5), Value::Null).candle_price(), Some(9.5));
    assert_eq!(
        print(json!(9.5), json!("liquidation")).candle_price(),
        Some(9.5)
    );
    // A deleverage is off the book, whatever price it names.
    assert_eq!(print(json!(9.5), json!("deleverage")).candle_price(), None);
    // A forced print with no price has none: not a price of zero, which a
    // candle would take for a wick to nothing.
    for forced in ["liquidation", "deleverage", "something newer"] {
        for price in [Value::Null, json!(0), json!("0.00")] {
            let read = print(price.clone(), json!(forced));
            assert_eq!(read.price, None, "{forced} at {price}");
            assert_eq!(read.candle_price(), None, "{forced} at {price}");
        }
    }
    // The old `type` says nothing: it is the venue's order type.
    let typed = read(json!({
        "id": "2", "timestamp": 1_000.0, "side": "sell", "amount": 2.0, "price": 9.5,
        "type": "LIQUIDATION",
    }));
    assert_eq!((typed.forced, typed.candle_price()), (None, Some(9.5)));
}

/// What the stubbed print traded at: above every stubbed candle. The
/// stubbed deleverage, a second after it, is reported higher still.
const PRINT: &str = "1150.25";
const DELEVERAGE: &str = "1190.75";

/// Answers `fetchTrades` with one print at [`PRINT`] and a deleverage at
/// [`DELEVERAGE`] after it. The print is stamped at the start of the next
/// minute, which is the stubbed venue's newest candle whatever second the
/// test runs at: the chart asks for candles a bar past the clock and
/// [`stub_candles`] answers the whole range. (Stamped half a minute past
/// the clock, it fell before that candle and so was not placed, in the
/// first half of every minute.)
fn stub_trades(_request: HttpRequest, reply: StubReply) {
    let at = (unix_ms() / 60_000.0).floor() * 60_000.0 + 60_000.0;
    let trades = json!([
        { "id": "1", "timestamp": at, "price": PRINT, "amount": 2.0, "side": "buy" },
        {
            "id": "2",
            "timestamp": at + 1_000.0,
            "price": DELEVERAGE,
            "amount": 1.0,
            "side": "sell",
            "type": null,
            "forced": "deleverage",
        },
    ]);
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&trades).expect("trades are JSON");
    reply.send(response);
}

#[test]
fn the_fast_mode_badge_makes_the_newest_candle_from_trades() {
    let trades = (
        format!("POST {FERRIS}/v1/fetchTrades"),
        StubRoute::Handler(Arc::new(stub_trades)),
    );
    let (mut app, storage, network) = start_chart(1280.0, [trades]);
    let asked = move || {
        let requests = network.requests().into_iter();
        requests
            .filter(|request| request.url.ends_with("/v1/fetchTrades"))
            .count()
    };
    // What the chart's tab saved as its fast mode.
    let saved = move || saved_member(&storage, "fastMode");

    // The badge is right of the indicators', and off: the candles are the
    // venue's, whose trades are not asked for, and nothing is saved.
    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for("1108.08").unwrap();
    app.wait_for("label:Fast mode").unwrap();
    let indicators = placed(&app, "chart-indicators").expect("the indicators' badge");
    let badge = placed(&app, "chart-fast").expect("the badge");
    assert_eq!(badge.size.width.0, 66.0);
    assert_eq!(
        badge.origin.x.0,
        indicators.origin.x.0 + indicators.size.width.0 + 4.0
    );
    assert!(!app.shows(PRINT));
    assert_eq!((asked(), saved()), (0, None));

    // A press turns it on: the newest candle reaches the print and closes
    // at it, not at the deleverage after it, which is not placed.
    app.press("id:chart-fast").unwrap();
    app.wait_until("fast mode saved", WAIT, |_| saved() == Some(json!(true)))
        .unwrap();
    app.wait_for(PRINT).unwrap();
    assert!(!app.shows(DELEVERAGE));
    assert_eq!(asked(), 1);

    // Another turns it off: the venue's candles again, and nothing saved.
    app.press("id:chart-fast").unwrap();
    app.wait_until("nothing saved", WAIT, |_| saved().is_none())
        .unwrap();
    app.wait_for_gone(PRINT, WAIT).unwrap();
    app.wait_for("1108.08").unwrap();

    // A tick chart is its market's trades already, and has no such badge.
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-tick").unwrap();
    app.wait_for("label:Timeframe Tick").unwrap();
    app.wait_for_gone("label:Fast mode", WAIT).unwrap();
}

#[test]
fn the_style_badge_draws_the_candles_another_way() {
    let (mut app, storage, _) = start_chart(1280.0, []);
    // The uniforms of the tile drawn last.
    let layer = Arc::new(Mutex::new(Vec::<f32>::new()));
    {
        let layer = layer.clone();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if let MountItem::Shader {
                    layer: Some(drawn), ..
                } = item
                {
                    let words = drawn.uniforms.iter().map(|word| f32::from_bits(*word));
                    *layer.lock().unwrap() = words.collect();
                }
            }
        });
    }
    // How the last tile was drawn (the view's fourth word and the one
    // after the baseline), and its first bar's prices down the plot.
    let look = || {
        let words = layer.lock().unwrap();
        (words[3], words[5])
    };
    let first = || layer.lock().unwrap()[24..28].to_vec();
    // What the chart's tab saved as its style.
    let saved = move || saved_member(&storage, "style");
    // What the newest price's tag says.
    let marked = |app: &Headless| -> Option<String> {
        let screen = app.screen();
        let texts = screen.texts().into_iter();
        let mut said = texts.filter(|text| {
            let within = format!("id:chart-last-price >> text:{text}");
            !text.is_empty() && screen.matches(&within).unwrap_or(false)
        });
        said.next().map(str::to_owned)
    };
    // Picks `style` in the badge's menu and waits for it to be saved.
    let pick = |app: &mut Headless, style: Style| {
        app.press("id:chart-style").unwrap();
        app.wait_for("id:chart-style-menu").unwrap();
        app.press(&format!("id:chart-style-{}", style.id()))
            .unwrap();
        app.wait_for_gone("id:chart-style-menu", WAIT).unwrap();
        app.wait_for(&format!("label:Chart style {}", style.label()))
            .unwrap();
    };
    let pause = Duration::from_millis(200);

    // The badge is the last beside the header, right of fast mode's, and
    // says plain candles, which saves nothing.
    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for_gone("Loading historical candles...", WAIT)
        .unwrap();
    app.wait_for("1108.08").unwrap();
    app.wait_for("label:Chart style Candles").unwrap();
    assert!(app.shows("CANDLES"));
    let fast = placed(&app, "chart-fast").expect("fast mode's badge");
    let badge = placed(&app, "chart-style").expect("the badge");
    assert_eq!((badge.size.width.0, badge.size.height.0), (54.0, 16.0));
    assert_eq!(badge.origin.x.0, fast.origin.x.0 + fast.size.width.0 + 4.0);
    assert_eq!(badge.origin.y.0, fast.origin.y.0);
    assert_eq!(saved(), None);
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    let (plain, price) = (first(), marked(&app).expect("the newest price"));
    let hovered: Vec<String> = ["T ", "O ", "H ", "L ", "C "]
        .iter()
        .flat_map(|prefix| texts_starting(&app, prefix))
        .collect();
    assert_eq!(hovered.len(), 5);
    assert_eq!(look(), (0.0, 0.0));
    assert!(!app.shows("Real prices"));

    // Its menu lists every style; Heikin-Ashi is candles of other bars,
    // while the newest price and the hovered bar's prices stay the
    // venue's, which the box says.
    app.press("id:chart-style").unwrap();
    app.wait_for("id:chart-style-menu").unwrap();
    for style in Style::ALL {
        let row = format!("chart-style-{}", style.id());
        assert!(placed(&app, &row).is_some(), "{row}");
    }
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:chart-style-menu", WAIT).unwrap();
    assert_eq!(saved(), None);
    pick(&mut app, Style::HeikinAshi);
    app.wait_until("the style saved", WAIT, |_| {
        saved() == Some(json!("heikin-ashi"))
    })
    .unwrap();
    app.wait_until("other bars", WAIT, |_| first() != plain)
        .unwrap();
    assert_eq!(look(), (0.0, 0.0));
    assert!(app.shows("HEIKIN-ASHI"));
    let wide = placed(&app, "chart-style").expect("the badge");
    assert_eq!(wide.size.width.0, 78.0);
    app.hover("id:chart-plot").unwrap();
    app.wait_for("Real prices").unwrap();
    for line in &hovered {
        assert!(app.shows(line), "{line}");
    }
    assert_eq!(marked(&app), Some(price.clone()));

    // Hollow candles and bars are the venue's candles, drawn another way.
    pick(&mut app, Style::Hollow);
    app.wait_until("hollow candles", WAIT, |_| look() == (0.0, 1.0))
        .unwrap();
    assert_eq!(first(), plain);
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    assert!(!app.shows("Real prices"));
    pick(&mut app, Style::Bars);
    app.wait_until("bars", WAIT, |_| look() == (0.0, 2.0))
        .unwrap();
    assert_eq!(saved(), Some(json!("bars")));

    // A line and an area are their closes, each still named by its day
    // and time, as a candle is.
    pick(&mut app, Style::Line);
    app.wait_until("a line", WAIT, |_| look() == (1.0, 0.0))
        .unwrap();
    pick(&mut app, Style::Area);
    app.wait_until("an area", WAIT, |_| look() == (1.0, 1.0))
        .unwrap();
    app.hover("id:chart-plot").unwrap();
    app.wait(pause).unwrap();
    assert!(app.shows(&hovered[0]), "{}", hovered[0]);
    assert_eq!(marked(&app), Some(price));

    // A tick chart is a line already: no badge, and its line is plain
    // whatever the candles' style.
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-tick").unwrap();
    app.wait_for("label:Timeframe Tick").unwrap();
    app.wait_for_gone("label:Chart style Area", WAIT).unwrap();
    assert_eq!(saved(), Some(json!("area")));

    // Plain candles again save nothing.
    app.press("id:chart-timeframe").unwrap();
    app.press("id:chart-timeframe-1m").unwrap();
    app.wait_for("label:Chart style Area").unwrap();
    pick(&mut app, Style::Candles);
    app.wait_until("nothing saved", WAIT, |_| saved().is_none())
        .unwrap();
    app.wait_until("plain candles", WAIT, |_| look() == (0.0, 0.0))
        .unwrap();
}

/// Whether the view `id` is on screen and shown.
fn appears(app: &Headless, id: &str) -> bool {
    let shown = format!("id:{id}");
    app.screen().matches(&shown).unwrap()
}

#[test]
fn a_chart_of_the_last_runs_candles_says_so_and_no_price_until_the_new_ones_come() {
    let dir = std::env::temp_dir().join(format!("lattice-chart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = || CacheOptions::at(CacheLocation::Dir(dir.clone()));
    let route = format!("POST {FERRIS}/v1/fetchOHLCV");
    let answers = StubRoute::Handler(Arc::new(stub_candles));
    let (mut app, ..) = start_chart_over(1280.0, [(route.clone(), answers)], cache());
    app.wait_until("the candles", Duration::from_secs(10), |screen| {
        screen.matches("id:chart-last-price").unwrap()
    })
    .unwrap();
    drop(app);

    // The next run's requests wait.
    let held = Arc::new(Mutex::new(Vec::new()));
    let holds = held.clone();
    let holding = StubRoute::Handler(Arc::new(move |request, reply| {
        holds.lock().unwrap().push((request, reply));
    }));
    let (mut app, ..) = start_chart_over(1280.0, [(route, holding)], cache());
    let not_live = "NOT LIVE · candles from last time, loading new ones...";
    app.wait_until(
        "the last run's candles",
        Duration::from_secs(10),
        |screen| screen.texts().contains(&not_live),
    )
    .unwrap();
    // No newest price anywhere, on the axis or beside it.
    assert!(!appears(&app, "chart-last-price"));
    // The last run's candles show before the new ones are asked for, and
    // the request draws nothing, which is when `wait_until` looks again.
    let asked = || held.lock().unwrap().len();
    let since = std::time::Instant::now();
    while asked() == 0 && since.elapsed() < WAIT {
        app.wait(Duration::from_millis(10)).unwrap();
    }
    assert_eq!(asked(), 1);

    for (request, reply) in held.lock().unwrap().drain(..) {
        stub_candles(request, reply);
    }
    app.wait_until("the new candles", Duration::from_secs(10), |screen| {
        screen.matches("id:chart-last-price").unwrap()
    })
    .unwrap();
    assert!(!app.shows(not_live));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A storage that holds a workspace of one chart saved with `settings`.
fn holding(settings: &Value) -> Arc<MemoryStorage> {
    // As wide as the window at each of the grid's widths.
    let layouts = [8, 16, 24, 40, 48].map(|columns| {
        json!([{
            "id": 1, "active_tab": 1, "rect": { "x": 0, "y": 0, "w": columns, "h": 40 },
            "tabs": [{ "id": 1, "title": "Chart", "kind": "chart", "settings": settings }],
        }])
    });
    let workspace = json!({
        "version": 1, "active_page_id": 1, "next_page_id": 2,
        "pages": [{ "id": 1, "grid": { "layouts": layouts, "next_id": 2, "next_tab_id": 2 } }],
    });
    MemoryStorage::new([("lattice.workspace.v1".to_owned(), workspace.to_string())])
}

/// The market a second one is in the tests.
fn ether() -> Value {
    json!({
        "exchange": "bybit", "symbol": "ETH/USDT", "base": "ETH", "quote": "USDT",
        "requestSymbol": "ETH/USDT:USDT", "exchangeSymbol": "ETHUSDT", "type": "perp",
        "category": "linear",
    })
}

/// The chart saved with `settings`, over the stubbed candles.
fn start_saved(settings: &Value) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let candles = StubRoute::Handler(Arc::new(stub_candles));
    start_root(
        nsh_testing::windowed_root::<Refused>(),
        holding(settings),
        1280.0,
        [(format!("POST {FERRIS}/v1/fetchOHLCV"), candles)],
        CacheOptions::off(),
    )
}

#[test]
fn a_second_market_is_saved_beside_the_first_and_only_then() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    assert_eq!(saved(&ChartSettings::default()), json!({}));
    let settings = ChartSettings::from(json!({ "secondMarket": ether() }));
    assert_eq!(settings.compared(), MarketSelection::from_value(&ether()));
    assert_eq!(saved(&settings), json!({ "secondMarket": ether() }));
    // A market the chart is sent is the first one's.
    let sent = settings
        .clone()
        .with_linked_market(MarketSelection::binance_btc_usdt());
    assert_eq!(sent.compared(), settings.compared());
    assert_eq!(sent.market(), MarketSelection::binance_btc_usdt());
    // What is no market is none.
    let odd = ChartSettings::from(json!({ "secondMarket": "ETH", "secondAs": 5 }));
    assert_eq!(odd, ChartSettings::default());
}

#[test]
fn two_markets_made_into_one_have_a_name_and_drawings_of_their_own() {
    let of = |second: Value, how: &str| {
        let settings = json!({ "market": ether(), "secondMarket": second, "secondAs": how });
        let read = ChartSettings::from(settings.clone());
        assert_eq!(
            ChartSettings::from(serde_json::to_value(&read).unwrap()),
            read
        );
        read.charted()
    };
    let with = |changes: Value| {
        let mut market = ether();
        for (name, value) in changes.as_object().expect("members") {
            market[name] = value.clone();
        }
        market
    };
    let bitcoin = with(json!({ "symbol": "BTC/USDT", "requestSymbol": "BTC/USDT:USDT" }));
    let ratio = of(bitcoin.clone(), "ratio");
    assert_eq!(ratio.title(), "ETH/USDT ÷ BTC/USDT  ·  Bybit");
    assert_eq!(ratio.key(), "bybit:ETH/USDT:USDT|ratio|bybit:BTC/USDT:USDT");
    assert_eq!(
        of(bitcoin.clone(), "spread").title(),
        "ETH/USDT \u{2212} BTC/USDT  ·  Bybit"
    );
    // Compared, it is the first market's chart, with its drawings.
    let compared = of(bitcoin, "compare");
    assert_eq!(compared.title(), "ETH/USDT  ·  Bybit");
    assert_eq!(compared.key(), "bybit:ETH/USDT:USDT");
    // What the two share is said once.
    let binance = of(with(json!({ "exchange": "binance" })), "premium");
    assert_eq!(binance.title(), "ETH/USDT  ·  Bybit premium to Binance");
    let spot = with(json!({ "type": "spot", "requestSymbol": "ETH/USDT" }));
    let spot = of(spot, "ratio");
    assert_eq!(spot.title(), "ETH/USDT PERP ÷ SPOT  ·  Bybit");
}

#[test]
fn a_title_with_little_room_loses_its_exchange_first() {
    let bitcoin = serde_json::to_value(MarketSelection::bybit_btc_usdt()).unwrap();
    let ratio = json!({ "market": ether(), "secondMarket": bitcoin, "secondAs": "ratio" });
    let within = |settings: &Value, most: usize| {
        ChartSettings::from(settings.clone())
            .charted()
            .title_within(most)
    };
    let whole = "ETH/USDT ÷ BTC/USDT  ·  Bybit";
    assert_eq!(within(&ratio, whole.chars().count()), whole);
    assert_eq!(within(&ratio, 28), "ETH/USDT ÷ BTC/USDT");
    assert_eq!(within(&ratio, 19), "ETH/USDT ÷ BTC/USDT");
    assert_eq!(within(&ratio, 12), "ETH/USDT ÷ \u{2026}");
    assert_eq!(within(&ratio, 0), "");
    assert_eq!(within(&json!({ "market": ether() }), 10), "ETH/USDT");
    // Two exchanges are what the two markets differ in: they are cut last.
    let mut binance = ether();
    binance["exchange"] = json!("binance");
    let premium = json!({ "market": ether(), "secondMarket": binance, "secondAs": "premium" });
    assert_eq!(within(&premium, 18), "ETH/USDT  ·  Bybi\u{2026}");
}

#[test]
fn a_line_on_a_ratio_stays_with_it_and_never_shows_on_either_market() {
    let bitcoin = serde_json::to_value(MarketSelection::bybit_btc_usdt()).unwrap();
    let (mut app, storage, _) = start_saved(&json!({
        "market": ether(), "secondMarket": bitcoin, "secondAs": "ratio",
    }));
    let drawings = {
        let storage = storage.clone();
        move || saved_list(&storage, "drawings")
    };
    app.wait_for("ETH/USDT ÷ BTC/USDT  ·  Bybit").unwrap();
    // The stubbed prices are the same for both.
    app.wait_for("1.000").unwrap();
    assert!(appears(&app, "chart-title"));
    app.press("Trend line").unwrap();
    app.drag(
        "id:chart-plot",
        Point::new(px(120.0), px(-60.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_until("the line", WAIT, |_| drawings().len() == 1)
        .unwrap();
    let made = drawings();
    assert_eq!(
        made[0]["market"],
        "bybit:ETH/USDT:USDT|ratio|bybit:BTC/USDT:USDT"
    );

    // Whether the chart has a drawing: only then can they be removed.
    let has_one = |app: &mut Headless| app.press("id:chart-tools-remove").is_ok();
    let shown_as = |app: &mut Headless, how: &str| {
        app.press("Widget settings").unwrap();
        app.press("label:Shown As").unwrap();
        app.press(&format!("role:option[{how}]")).unwrap();
        app.press_key("Escape").unwrap();
    };
    // Plain ETH, with BTC over it.
    shown_as(&mut app, "Compare");
    app.wait_for("ETH/USDT  ·  Bybit").unwrap();
    assert!(!appears(&app, "chart-title"));
    assert!(!has_one(&mut app));
    shown_as(&mut app, "Spread");
    app.wait_for("ETH/USDT \u{2212} BTC/USDT  ·  Bybit")
        .unwrap();
    assert!(!has_one(&mut app));
    // And back.
    shown_as(&mut app, "Ratio");
    app.wait_for("ETH/USDT ÷ BTC/USDT  ·  Bybit").unwrap();
    assert!(has_one(&mut app));
    assert_eq!(drawings(), made);
}

#[test]
fn a_pair_names_the_market_that_is_missing_and_says_when_both_are_one() {
    let bitcoin = MarketSelection::bybit_btc_usdt();
    let settings = |market: &Value| json!({ "market": market, "secondMarket": bitcoin, "secondAs": "premium" });
    let one = serde_json::to_value(&bitcoin).unwrap();
    let (mut app, ..) = start_saved(&settings(&one));
    app.wait_for("Both sides are the same market").unwrap();

    // The first market's history is refused, and every topic is.
    let route = StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
        let HttpBody::Bytes(body) = &request.body else {
            return stub_candles(request, reply);
        };
        if String::from_utf8_lossy(body).contains("ETH/USDT") {
            let mut response = StubResponse::default();
            response.status = 400;
            return reply.send(response);
        }
        stub_candles(request, reply);
    }));
    let (mut app, ..) = start_root(
        nsh_testing::windowed_root::<Refused>(),
        holding(&settings(&ether())),
        1280.0,
        [(format!("POST {FERRIS}/v1/fetchOHLCV"), route)],
        CacheOptions::off(),
    );
    app.wait_for("ETH/USDT Bybit: Live data is unavailable for this market.")
        .unwrap();
}

#[test]
fn a_compared_market_has_a_row_that_takes_it_away() {
    let (mut app, storage, network) = start_saved(&json!({ "secondMarket": ether() }));
    app.wait_for("BTC/USDT  ·  Bybit").unwrap();
    app.wait_for("ETH/USDT Bybit").unwrap();
    // The stubbed prices are the same for both, and so are their moves.
    app.wait_until("both moves", WAIT, |screen| {
        let texts = screen.texts();
        let own = texts
            .iter()
            .filter(|text| text.ends_with('%'))
            .find_map(|text| text.strip_prefix("BTC/USDT ").map(str::to_owned));
        own.is_some_and(|own| texts.iter().any(|text| text.ends_with(&format!("  {own}"))))
    })
    .unwrap();
    assert!(appears(&app, "chart-compare"));
    let symbols: Vec<Value> = network
        .requests()
        .iter()
        .filter(|request| request.url.ends_with("/v1/fetchOHLCV"))
        .filter_map(|request| match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice::<Value>(bytes).ok(),
            _ => None,
        })
        .map(|body| body["symbol"].clone())
        .collect();
    assert!(symbols.contains(&json!("ETH/USDT:USDT")), "{symbols:?}");

    app.press("id:chart-compare-remove").unwrap();
    app.wait_for_gone("id:chart-compare-row", WAIT).unwrap();
    app.wait_until("nothing saved", WAIT, |_| {
        saved_member(&storage, "secondMarket").is_none()
    })
    .unwrap();
    assert!(!appears(&app, "chart-compare"));
}

#[test]
fn a_compared_market_says_why_it_has_no_line() {
    for (settings, says) in [
        (
            json!({ "secondMarket": ether(), "timeframe": "tick" }),
            "Not on tick or second charts",
        ),
        (
            json!({ "secondMarket": ether(), "timeframe": "5s" }),
            "Not on tick or second charts",
        ),
        (
            json!({ "market": ether(), "secondMarket": ether() }),
            "Both sides are the same market",
        ),
    ] {
        let (mut app, ..) = start_saved(&settings);
        app.wait_for(says).unwrap();
        assert!(app.shows("ETH/USDT Bybit"));
    }
}

#[test]
fn a_saved_chart_of_an_exchange_that_is_gone_keeps_its_market_and_says_so() {
    // As Lattice 0.2 saved a chart of Perpl, which it no longer has.
    let market = json!({
        "exchange": "perpl", "symbol": "BTC/USD", "base": "BTC", "quote": "USD",
        "requestSymbol": "BTC/USD", "exchangeSymbol": "BTC", "type": "perp",
    });
    let dir = std::env::temp_dir().join(format!("lattice-chart-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let open = |history: StubRoute| {
        start_root(
            nsh_testing::windowed_root::<Refused>(),
            holding(&json!({ "market": market })),
            1280.0,
            [(format!("POST {FERRIS}/v1/fetchOHLCV"), history)],
            CacheOptions::at(CacheLocation::Dir(dir.clone())),
        )
    };
    let refused = || {
        let mut response = StubResponse::default();
        response.status = 400;
        response.body =
            br#"{"code":"UNSUPPORTED_EXCHANGE","message":"exchange `perpl` is not supported"}"#
                .to_vec();
        StubRoute::Response(response)
    };

    // It opens on its market, under the exchange's id and initials.
    let (mut app, storage, _) = open(refused());
    app.wait_for("BTC/USD  ·  perpl").unwrap();
    app.wait_for("Live data is unavailable for this market.")
        .unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:chart-market").unwrap();
    assert!(app.shows("PE"));
    // What is saved next keeps it too, until another is picked.
    app.press("Show Grid").unwrap();
    app.wait_until("the change saved", WAIT, |_| {
        saved_member(&storage, "showGrid") == Some(json!(false))
    })
    .unwrap();
    assert_eq!(saved_member(&storage, "market"), Some(market.clone()));
    app.press("id:chart-market").unwrap();
    app.wait_for("Search for symbol").unwrap();
    drop(app);

    // Candles kept from when it was served are not said to be on their way.
    let (mut app, ..) = open(StubRoute::Handler(Arc::new(stub_candles)));
    app.wait_until("the candles", WAIT, |screen| {
        screen.matches("id:chart-last-price").unwrap()
    })
    .unwrap();
    drop(app);
    let (mut app, ..) = open(refused());
    app.wait_for("NOT LIVE · candles from last time, this market is unavailable")
        .unwrap();
    assert!(!appears(&app, "chart-last-price"));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Capabilities that say Bybit has the pasts `history`; an older server's
/// for null.
fn stub_histories(history: Value) -> (String, StubRoute) {
    let document = json!({ "exchanges": [
        { "exchange": "bybit", "features": {}, "history": history },
    ] });
    (
        format!("GET {FERRIS}/v1/capabilities"),
        StubRoute::Handler(Arc::new(move |_, reply| answer(reply, 200, &document))),
    )
}

/// Answers `market-history` with a point each five minutes of the range
/// asked for, the first of them `begins` minutes ago; funding every hour.
fn stub_past(begins: i64) -> (String, StubRoute) {
    let answers = move |request: HttpRequest, reply| {
        let (_, query) = route_of(&request);
        let number = |name: &str| {
            ferris_bench::member(&query, name).and_then(|value| value.parse::<i64>().ok())
        };
        let now = unix_ms() as i64;
        let funding = ferris_bench::member(&query, "metric") == Some("funding");
        assert_eq!(
            ferris_bench::member(&query, "interval"),
            (!funding).then_some("5m")
        );
        let step = if funding { 3_600_000 } else { 300_000 };
        let first = (now - begins * 60_000).div_euclid(step) + 1;
        let end = (number("until").unwrap_or(now) - 1).div_euclid(step);
        let from = first.max(end + 1 - number("limit").unwrap_or(500));
        let points: Vec<Value> = (from..=end)
            .map(|at| {
                if funding {
                    json!([at * step, 0.00125, step, 10.95])
                } else {
                    json!([at * step, 1_000.0 + (at % 10) as f64, null])
                }
            })
            .collect();
        let columns = if funding {
            json!(["time", "ratePercent", "intervalMs", "annualizedPercent"])
        } else {
            json!(["time", "amount", "value"])
        };
        let older = (from > first).then_some(from * step);
        let body = json!({ "columns": columns, "points": points, "older": older });
        answer(reply, 200, &body);
    };
    (
        format!("GET {FERRIS}/v1/market-history*"),
        StubRoute::Handler(Arc::new(answers)),
    )
}

/// Bybit's BTC/USDT perpetual, or its spot pair, as its catalog gives them.
fn listed(kind: &str) -> Value {
    json!({
        "exchange": "bybit", "symbol": "BTC/USDT", "base": "BTC", "quote": "USDT",
        "requestSymbol": if kind == "spot" { "BTC/USDT" } else { "BTC/USDT:USDT" },
        "exchangeSymbol": "BTCUSDT", "type": kind,
        "category": if kind == "spot" { "spot" } else { "linear" },
        "marketId": format!("the {kind}"),
    })
}

/// A past of funding and open interest, for perpetuals.
fn of_perps() -> Value {
    json!({
        "funding": { "state": "supported", "products": ["perp"], "intervals": [] },
        "openInterest": { "state": "supported", "products": ["perp"], "intervals": ["5m", "1h"] },
        "longShortAccounts": { "state": "unsupported", "reason": "None of those" },
    })
}

/// The chart saved with `settings`, over a Bybit that has `history`, and a
/// past that began `begins` minutes ago.
fn start_with_past(
    settings: Value,
    history: Value,
    begins: i64,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let candles = (
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(stub_candles)),
    );
    let routes = [candles, stub_histories(history), stub_past(begins)];
    let root = nsh_testing::windowed_root::<Refused>();
    start_root(
        root,
        holding(&settings),
        1280.0,
        routes,
        CacheOptions::off(),
    )
}

/// What was asked of the market's past.
fn pasts_asked(network: &StubNetwork) -> Vec<String> {
    let mut asked = ferris_bench::asked(network);
    asked.retain(|asked| asked.starts_with("/v1/market-history"));
    asked
}

#[test]
fn the_past_of_the_market_is_drawn_under_its_bars() {
    let settings = json!({
        "market": listed("perp"),
        "indicators": [
            { "type": "funding", "color": "yellow" },
            { "type": "oi", "unit": "coins", "show": "level", "color": "blue" },
            { "type": "lsr", "of": "all accounts", "color": "orange" },
            { "type": "premium", "color": "green", "hidden": true },
        ],
    });
    // It began a hundred minutes ago, which is on the plot.
    let (mut app, storage, network) = start_with_past(settings, of_perps(), 100);
    app.wait_for("1Y 10.95%").unwrap();
    app.wait_until("open interest", WAIT, |_| {
        pasts_asked(&network)
            .iter()
            .any(|asked| asked.contains("metric=openInterest"))
    })
    .unwrap();
    // The market is named by its id, funding without an interval, and what
    // there is none of, or is hidden, is not asked for.
    let asked = pasts_asked(&network);
    assert!(
        asked
            .iter()
            .all(|asked| asked.contains("marketId=the+perp"))
    );
    assert_eq!(
        asked
            .iter()
            .filter(|asked| asked.contains("metric=funding"))
            .count(),
        1
    );
    app.wait_for("None of those").unwrap();
    // Both say since when, on the day it was.
    app.wait_until("where they begin", WAIT, |screen| {
        let texts = screen.texts();
        texts
            .iter()
            .filter(|text| text.starts_with("from "))
            .count()
            == 2
    })
    .unwrap();

    // Down puts the first pane under the second, and its settings go along.
    let title = |app: &Headless, pane: usize| {
        let row = placed(app, &format!("chart-indicator-{pane}")).expect("a row");
        row.origin.y.0
    };
    let (first, second) = (title(&app, 0), title(&app, 1));
    assert!(first < second);
    app.press("Funding settings").unwrap();
    app.wait_for("id:chart-indicator-down").unwrap();
    app.press("Move down").unwrap();
    app.wait_until("the other order", WAIT, |_| {
        let saved = saved_list(&storage, "indicators");
        saved[0]["type"] == "oi" && saved[1]["type"] == "funding"
    })
    .unwrap();
    app.wait_for("Funding settings").unwrap();
    app.press("Move up").unwrap();
    app.wait_until("the first order", WAIT, |_| {
        saved_list(&storage, "indicators")[0]["type"] == "funding"
    })
    .unwrap();
}

#[test]
fn a_spot_market_or_an_older_server_has_no_past_and_is_not_asked() {
    let saved = |kind: &str| {
        json!({
            "market": listed(kind),
            "indicators": [{ "type": "funding", "color": "yellow" }],
        })
    };
    let (mut app, _, network) = start_with_past(saved("spot"), of_perps(), 100);
    app.wait_for("A spot market has none").unwrap();
    assert!(pasts_asked(&network).is_empty());
    let (mut app, _, network) = start_with_past(saved("perp"), Value::Null, 100);
    app.wait_for("History isn't available").unwrap();
    assert!(pasts_asked(&network).is_empty());
}

#[test]
fn a_pair_asks_for_neither_markets_past() {
    let mut second = listed("perp");
    second["symbol"] = json!("ETH/USDT");
    second["requestSymbol"] = json!("ETH/USDT:USDT");
    let settings = json!({
        "market": listed("perp"), "secondMarket": second, "secondAs": "ratio",
        "indicators": [{ "type": "funding", "color": "yellow" }],
    });
    let (mut app, _, network) = start_with_past(settings, of_perps(), 100);
    app.wait_for("BTC/USDT ÷ ETH/USDT  ·  Bybit").unwrap();
    app.wait_for("1.000").unwrap();
    app.wait_for("Not on a ratio or spread").unwrap();
    assert!(pasts_asked(&network).is_empty());
    // Compared, the chart is the first market's again, and so is its past.
    app.press("Widget settings").unwrap();
    app.press("label:Shown As").unwrap();
    app.press("role:option[Compare]").unwrap();
    app.wait_until("the funding", WAIT, |_| !pasts_asked(&network).is_empty())
        .unwrap();
}

/// Unix seconds of midnight UTC of a day of 2027, by its month and day.
fn on_2027(month: i64, date: i64) -> f64 {
    let mut day = 20_819; // 2027-01-01
    while crate::format::civil_date(day) != (2027, month, date) {
        day += 1;
    }
    day as f64 * 86_400.0
}

#[test]
fn sessions_open_by_their_own_clocks() {
    // When `name` opens on a day of 2027, in minutes after midnight UTC.
    let opens = |name: &str, month: i64, date: i64| -> Option<i64> {
        let from = on_2027(month, date);
        let all = sessions::opens(from, from);
        let mut marks = all
            .iter()
            .flatten()
            .filter(|mark| mark.name == name && (from..from + 86_400.0).contains(&mark.time));
        let first = marks.next().map(|mark| ((mark.time - from) / 60.0) as i64);
        assert!(marks.next().is_none());
        first
    };
    // New York's 09:30 is 14:30 UTC on the Friday before its clocks go
    // forward (Sunday, March 14) and 13:30 on the Monday after; back again
    // on November 7.
    assert_eq!(opens("NY", 3, 12), Some(14 * 60 + 30));
    assert_eq!(opens("NY", 3, 15), Some(13 * 60 + 30));
    assert_eq!(opens("NY", 11, 5), Some(13 * 60 + 30));
    assert_eq!(opens("NY", 11, 8), Some(14 * 60 + 30));
    // London's change on March 28 and October 31, both the month's last
    // Sundays, the second also its last day.
    assert_eq!(opens("LDN", 3, 26), Some(8 * 60));
    assert_eq!(opens("LDN", 3, 29), Some(7 * 60));
    assert_eq!(opens("LDN", 10, 29), Some(7 * 60));
    assert_eq!(opens("LDN", 11, 1), Some(8 * 60));
    // Deep in summer and winter.
    assert_eq!(
        (opens("NY", 7, 1), opens("LDN", 7, 1)),
        (Some(810), Some(420))
    );
    assert_eq!(
        (opens("NY", 1, 4), opens("LDN", 12, 31)),
        (Some(870), Some(480))
    );
    // Tokyo has one clock; every day has its midnight, and a weekend no
    // open.
    assert_eq!(
        (opens("TYO", 3, 12), opens("TYO", 7, 1)),
        (Some(0), Some(0))
    );
    for name in ["NY", "LDN", "TYO"] {
        assert_eq!((opens(name, 3, 13), opens(name, 3, 14)), (None, None));
    }
    assert_eq!(opens("D", 3, 13), Some(0));
}

/// Daily candles from `from` to the day before `to`: each opens at its
/// number, from 100, and goes from a half under that to a half over it.
fn days(from: f64, to: f64) -> Vec<Candle> {
    let count = ((to - from) / 86_400.0) as i32;
    let day = |day: i32| {
        let price = 100.0 + f64::from(day);
        ohlc(
            from + f64::from(day) * 86_400.0,
            price,
            price + 0.5,
            price - 0.5,
            price,
        )
    };
    (0..count).map(day).collect()
}

#[test]
fn key_levels_are_the_last_periods_reach_and_the_current_opens() {
    let named = |days: &[Candle], now: f64, step: f64| -> Vec<(&'static str, f64)> {
        let levels = key_levels::levels(days, now, step);
        levels
            .iter()
            .map(|level| (level.name, level.price))
            .collect()
    };
    // The first day of a month, March 1st 2027, a Monday: the day, the week
    // and the month all began on it. From January 25th (100, a Monday) on,
    // it is day 35: 135.
    let (first, march) = (on_2027(1, 25), on_2027(3, 1));
    let held = days(first, march + 86_400.0);
    let noon = march + 12.0 * 3_600.0;
    assert_eq!(
        named(&held, noon, 60.0),
        [
            ("PDH", 134.5),
            ("PDL", 133.5),
            ("DO", 135.0),
            // February 22nd to 28th.
            ("PWH", 134.5),
            ("PWL", 127.5),
            ("WO", 135.0),
            // All of February: from day 7.
            ("PMH", 134.5),
            ("PML", 106.5),
            ("MO", 135.0),
        ]
    );
    let levels = key_levels::levels(&held, noon, 60.0);
    assert!(levels.iter().all(|level| level.from == march));

    // The day before, all three periods are the earlier ones; January is
    // not whole, so its high is not the month's.
    let before = march - 3_600.0;
    let levels = key_levels::levels(&held[..35], before, 60.0);
    let of = |name: &str| levels.iter().find(|level| level.name == name);
    assert_eq!(of("PDH").map(|level| level.price), Some(133.5));
    assert_eq!(
        of("WO").map(|level| (level.price, level.from)),
        Some((128.0, on_2027(2, 22)))
    );
    assert_eq!(
        of("MO").map(|level| (level.price, level.from)),
        Some((107.0, on_2027(2, 1)))
    );
    assert!(of("PMH").is_none() && of("PML").is_none());

    // Before the new day's candle is there its open is unknown, and the
    // last day is the one that was.
    let waiting = named(&held[..35], noon, 60.0);
    assert!(waiting.contains(&("PDH", 134.5)) && !waiting.iter().any(|(name, _)| *name == "DO"));
    // Candles that stopped days ago say nothing of the last day.
    assert!(
        !named(&held[..30], noon, 60.0)
            .iter()
            .any(|(name, _)| *name == "PDH")
    );

    // A period's show on bars shorter than it.
    let names = |step: f64| -> Vec<&str> {
        named(&held, noon, step)
            .iter()
            .map(|(name, _)| *name)
            .collect()
    };
    let (day, week) = (86_400.0, 604_800.0);
    assert_eq!(names(day), ["PWH", "PWL", "WO", "PMH", "PML", "MO"]);
    assert_eq!(names(week), ["PMH", "PML", "MO"]);
    assert!(names(30.0 * day).is_empty() && named(&[], noon, 60.0).is_empty());
}

#[test]
fn marks_that_would_overlap_join_or_make_way() {
    // A hundred hourly bars from 100 to 200, ten points each on a plot of
    // fifty.
    let bars: Vec<Candle> = (0..100)
        .map(|bar| ohlc(f64::from(bar) * 3_600.0, 150.0, 200.0, 100.0, 150.0))
        .collect();
    let scene = Scene::build(&bars, &Viewport::showing(50.0), Mode::Candles, 500.0, 116.0);
    let times = || Timeline::new(&bars, Some(3_600.0));
    let level = |name, price, from| marks::Level { name, price, from };
    let placed = marks::place(
        &scene,
        times(),
        &[
            level("A", 150.0, 60.0 * 3_600.0),
            level("B", 180.0, 0.0),
            level("C", 151.0, 60.0 * 3_600.0),
            level("D", 150.0, 60.0 * 3_600.0),
            level("E", 300.0, 0.0),
        ],
        &[],
        40.0,
    );
    // Down the plot, B alone, and the three that are near share a name; E
    // is off the plot, whose prices stay the bars'.
    let names: Vec<&str> = placed.names.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["B", "C A D"]);
    // Each line from its own moment on: bar 60 is a hundred points in, bar
    // 0 left of the plot.
    let starts: Vec<f64> = placed.levels.iter().map(|(x, _)| x.round()).collect();
    assert_eq!(starts, [0.0, 100.0, 100.0, 100.0]);

    // Moments: one at the place of another shares its line, one too near to
    // another of a group before its own is left out, and so are two of one
    // group too near to each other.
    let mark = |name, bar: f64| marks::Mark {
        name,
        time: bar * 3_600.0,
    };
    let groups = [
        vec![mark("D", 60.0), mark("D", 84.0)],
        vec![mark("N", 74.0), mark("N", 81.0)],
        vec![mark("L", 63.0), mark("L", 79.0)],
        vec![mark("T", 60.0), mark("T", 84.0), mark("T", 105.0)],
        vec![mark("X", 94.0), mark("X", 97.0)],
    ];
    let shown = |apart: f64| -> Vec<(f64, String)> {
        let mut moments = marks::place(&scene, times(), &[], &groups, apart).moments;
        moments.sort_by(|left, right| left.0.total_cmp(&right.0));
        moments
    };
    assert_eq!(
        shown(40.0),
        [
            (100.5, "D T".to_owned()),
            (240.5, "N".to_owned()),
            (290.5, "L".to_owned()),
            (340.5, "D T".to_owned()),
        ]
    );
    // Where nothing need be apart, all that show do.
    assert_eq!(shown(0.0).len(), 8);

    // What is painted: a line each, down the plot and across it, and the
    // names.
    let ink = marks::Ink {
        level: hsla(0.1, 1.0, 0.5, 1.0),
        moment: hsla(0.2, 1.0, 0.5, 1.0),
        name: hsla(0.3, 1.0, 0.5, 1.0),
        ground: hsla(0.4, 1.0, 0.5, 1.0),
    };
    let placed = marks::place(&scene, times(), &[level("A", 150.0, 0.0)], &groups, 40.0);
    let record = Record::of(&marks::paint(&placed, &ink).finish());
    assert_eq!(record.ruled(ink.moment).len(), 4);
    assert_eq!(record.ruled(ink.level).len(), 1);
    assert_eq!(record.words(), ["D T", "D T", "N", "L", "A"]);
}

#[test]
fn key_levels_are_on_a_chart_once_its_settings_say_so() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    assert!(!ChartSettings::default().key_levels());
    let on = ChartSettings::default().with_key_levels(true);
    assert_eq!(saved(&on), json!({ "keyLevels": true }));
    assert_eq!(ChartSettings::from(saved(&on)), on);
    assert_eq!(saved(&on.with_key_levels(false)), json!({}));
    assert!(!ChartSettings::from(json!({ "keyLevels": "yes" })).key_levels());

    // Daily candles are asked for only once they are wanted, and the chart
    // says so when there are none.
    let answer = |request: HttpRequest, reply: StubReply| {
        let body: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        };
        if body["timeframe"] == "1d" {
            let mut response = StubResponse::default();
            response.status = 500;
            reply.send(response);
        } else {
            stub_candles(request, reply);
        }
    };
    let candles = (
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(answer)),
    );
    let (mut app, storage, network) = start_chart_over(1280.0, [candles], CacheOptions::off());
    let daily = move || {
        let asked = network.requests().into_iter();
        asked
            .filter(|request| {
                matches!(&request.body, HttpBody::Bytes(bytes)
            if String::from_utf8_lossy(bytes).contains("\"1d\""))
            })
            .count()
    };
    app.wait_for("1108.08").unwrap();
    assert!(placed(&app, "chart-marks").is_none() && daily() == 0);
    app.press("Widget settings").unwrap();
    app.wait_for("id:chart-settings").unwrap();
    app.press("Key Levels & Sessions").unwrap();
    app.wait_until("the setting", WAIT, |_| {
        saved_member(&storage, "keyLevels") == Some(json!(true))
    })
    .unwrap();
    app.wait_for("No daily candles for key levels").unwrap();
    // The days and the sessions are marked all the same.
    assert!(daily() > 0 && placed(&app, "chart-marks").is_some());
    app.press("Key Levels & Sessions").unwrap();
    app.wait_for_gone("No daily candles for key levels", WAIT)
        .unwrap();
    assert!(placed(&app, "chart-marks").is_none());
}

/// 13 January 2027, 13:30 UTC, in Unix seconds: when the CPI is out.
const CPI: f64 = 1_799_847_000.0;

/// An event of `kind` about `topic` at `at` (Unix milliseconds), with `more`
/// of its members.
fn event(title: &str, kind: &str, topic: &str, at: f64, more: Value) -> Value {
    let mut event = json!({
        "id": title, "source": "bls", "kind": kind, "topic": topic, "importance": "high",
        "title": title, "at": at, "precision": "minute", "assets": [],
    });
    let members = event.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    event
}

/// The CPI with its figures, as the contract's example has it.
fn cpi() -> Value {
    let more = json!({ "values": [
        { "name": "CPI, month on month", "unit": "percent", "actual": null, "previous": -0.08 },
    ] });
    event("US CPI, December", "release", "cpi", CPI * 1_000.0, more)
}

/// `events` as Ferris sends them.
fn sent(events: &[Value]) -> Value {
    json!({ "timestamp": 0, "total": events.len(), "sources": [], "events": events })
}

/// What a chart marks of `events` a day before the CPI.
fn marked(events: &[Value], shown: EventsShown) -> Vec<marks::Dated> {
    let events = Events::read(&sent(events)).unwrap();
    let now = CPI * 1_000.0 - DAY_MS;
    events::dated(&events, shown, now, ClockPrefs::default())
}

/// Eighty bars of `step` seconds, the last but nine of them the one
/// `CPI` is in, on a plot of all of them ten points each.
fn about_the_cpi(step: f64) -> (Vec<Candle>, Scene) {
    let last = (CPI / step).floor() * step;
    let bars: Vec<Candle> = (0..80)
        .map(|bar| {
            ohlc(
                last + (f64::from(bar) - 70.0) * step,
                150.0,
                200.0,
                100.0,
                150.0,
            )
        })
        .collect();
    let scene = Scene::build(&bars, &Viewport::showing(80.0), Mode::Candles, 800.0, 200.0);
    (bars, scene)
}

#[test]
fn a_release_is_marked_on_the_bar_it_falls_on() {
    let dated = marked(&[cpi()], EventsShown::Macro);
    assert_eq!(
        &*dated[0].text,
        "US CPI, December\nJan 13 13:30\nCPI, month on month previous -0.08%"
    );
    // At five minutes that bar opened at 13:30, at a day at midnight: either
    // way it is bar 70, whose middle is 705 points in.
    for step in [300.0, 86_400.0] {
        let (bars, scene) = about_the_cpi(step);
        let held = bars[70].time..bars[71].time;
        assert!(held.contains(&CPI) && (step > 300.0 || held.start == CPI));
        let dates = marks::place_dates(&scene, Timeline::new(&bars, Some(step)), &dated, step);
        let spots: Vec<marks::Spot> = dates.spots.iter().map(|(spot, _)| *spot).collect();
        assert_eq!(spots, [marks::Spot::Line(705.5)], "{step}");
        assert_eq!(dates.tags[0].0, "CPI");
    }
    // Ahead of the newest bar it is where time goes on to: the slot 14 on.
    let (bars, _) = about_the_cpi(300.0);
    let view = Viewport {
        pan: -20.0,
        ..Viewport::showing(80.0)
    };
    let scene = Scene::build(&bars[..60], &view, Mode::Candles, 800.0, 200.0);
    let times = Timeline::new(&bars[..60], Some(300.0));
    let dates = marks::place_dates(&scene, times, &dated, 300.0);
    assert_eq!(dates.spots[0].0, marks::Spot::Line(705.5));
}

#[test]
fn what_falls_on_one_bar_shares_a_tag_and_a_day_is_shaded() {
    let at = CPI * 1_000.0;
    let day = |more: Value| {
        let mut all = json!({ "precision": "day", "tentative": true });
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        event(
            "Glamsterdam",
            "upgrade",
            "other",
            at - 13.5 * 3_600_000.0,
            all,
        )
    };
    let listed = [
        event(
            "Real earnings",
            "release",
            "other",
            at,
            json!({ "importance": "medium" }),
        ),
        cpi(),
        event(
            "Fed decision",
            "fed",
            "decision",
            at + 7_200_000.0,
            json!({}),
        ),
        event(
            "Beige Book",
            "fed",
            "other",
            at,
            json!({ "importance": "low" }),
        ),
        event(
            "A listing",
            "notice",
            "listing",
            at,
            json!({ "assets": ["BTC"] }),
        ),
        event(
            "Maintenance",
            "notice",
            "maintenance",
            at,
            json!({ "exchange": "bybit" }),
        ),
        day(json!({ "assets": ["BTC"] })),
        event("No time", "fed", "decision", at, json!({ "at": null })),
    ];
    // Macro: releases and the Fed's of medium importance and up. With the
    // coin's, those that name it too, and nothing else that names none.
    let tags = |shown| -> Vec<&str> { marked(&listed, shown).iter().map(|one| one.tag).collect() };
    assert_eq!(tags(EventsShown::Macro), ["DATA", "CPI", "FOMC"]);
    let of_coin = marked(&listed, EventsShown::Coin);
    assert_eq!(
        tags(EventsShown::Coin),
        ["DATA", "CPI", "FOMC", "LIST", "UPGRADE"]
    );
    assert!(of_coin[4].text.contains("Jan 13, which may still move"));

    // At five minutes three fall on one bar, the most important naming their
    // tag, the decision is 24 bars on, off the plot, and the upgrade's day is
    // shaded from its midnight, before the plot, to the plot's end.
    let (bars, scene) = about_the_cpi(300.0);
    let times = Timeline::new(&bars, Some(300.0));
    let dates = marks::place_dates(&scene, times, &of_coin, 300.0);
    let spots: Vec<marks::Spot> = dates.spots.iter().map(|(spot, _)| *spot).collect();
    assert_eq!(
        spots,
        [marks::Spot::Day(0.0, 800.0), marks::Spot::Line(705.5)]
    );
    let tags: Vec<&str> = dates.tags.iter().map(|(tag, ..)| tag.as_str()).collect();
    assert_eq!(tags, ["UPGRADE", "CPI +2"]);
    // A line says all that is on it, near it and at its tag; a shade says
    // nothing but at its own.
    let said = |x: f64, y: f64| dates.at(x, y).map_or(0, |texts| texts.len());
    assert_eq!((said(703.0, 20.0), said(715.0, 20.0)), (3, 0));
    assert_eq!((said(720.0, 185.0), said(10.0, 185.0)), (3, 1));
    assert_eq!((said(400.0, 185.0), said(10.0, 20.0)), (0, 0));

    // On daily bars all of it falls on one.
    let (bars, scene) = about_the_cpi(86_400.0);
    let times = Timeline::new(&bars, Some(86_400.0));
    let dates = marks::place_dates(&scene, times, &of_coin, 86_400.0);
    assert_eq!((dates.spots.len(), dates.tags[0].0.as_str()), (1, "CPI +4"));

    // Tags that would touch are one, though their lines are two.
    let close = [
        cpi(),
        event("Jobs", "release", "jobs", at + 300_000.0, json!({})),
    ];
    let (bars, scene) = about_the_cpi(300.0);
    let times = Timeline::new(&bars, Some(300.0));
    let dates = marks::place_dates(&scene, times, &marked(&close, EventsShown::Macro), 300.0);
    assert_eq!((dates.spots.len(), dates.tags.len()), (2, 1));
    assert_eq!(
        (dates.tags[0].0.as_str(), dates.tags[0].2.clone()),
        ("CPI +1", 0..2)
    );
}

#[test]
fn a_tag_with_no_room_right_of_its_line_does_not_cover_the_one_before() {
    // On the last bar and three before it: the last one's tag goes left of
    // its line, onto the other's.
    let at = |bars: f64| (CPI + bars * 300.0) * 1_000.0;
    let two = [
        event(
            "Jobs",
            "release",
            "jobs",
            at(6.0),
            json!({ "importance": "medium" }),
        ),
        event("US CPI", "release", "cpi", at(9.0), json!({})),
    ];
    let (bars, scene) = about_the_cpi(300.0);
    let place = |events: &[Value]| {
        let times = Timeline::new(&bars, Some(300.0));
        marks::place_dates(&scene, times, &marked(events, EventsShown::Macro), 300.0)
    };
    let dates = place(&two);
    assert_eq!((dates.spots.len(), dates.tags.len()), (2, 1));
    assert_eq!(
        (dates.tags[0].0.as_str(), dates.tags[0].2.clone()),
        ("CPI +1", 0..2)
    );
    // Alone it is left of its line, and on the plot.
    let (_, (from, to), _) = &place(&two[1..]).tags[0];
    assert!(*from > 0.0 && *to < 795.0, "{from} {to}");
}

#[test]
fn events_are_asked_for_in_steady_stretches_of_five_years_at_most() {
    let day = 86_400.0;
    let days = |view: (f64, f64)| {
        let (from, to) = events::stretch((view.0 * day, view.1 * day));
        (from / DAY_MS, to / DAY_MS)
    };
    for (from, to) in [
        (20_000.0, 20_000.2),
        (20_000.0, 20_009.0),
        (20_000.0, 20_220.0),
        (19_000.0, 20_220.0),
        (15_000.0, 20_220.0),
    ] {
        let asked = days((from, to));
        assert!(asked.1 >= to + 14.0, "{asked:?}");
        assert!(asked.1 - asked.0 <= 5.0 * 365.0, "{asked:?}");
        assert!(
            asked.0 <= from || asked.1 - asked.0 == 5.0 * 365.0,
            "{asked:?}"
        );
    }
    // A pan of a few bars asks for the same.
    assert_eq!(days((20_002.0, 20_002.2)), days((20_002.1, 20_002.3)));
}

/// The chart saved with `settings` over a Ferris that answers `events` with
/// `status` and `body`.
fn start_with_events(settings: &Value, status: u16, body: Value) -> (Headless, Arc<StubNetwork>) {
    let candles = (
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(stub_candles)),
    );
    let events = (
        format!("GET {FERRIS}/v1/events*"),
        StubRoute::Handler(Arc::new(move |_, reply| answer(reply, status, &body))),
    );
    let root = nsh_testing::windowed_root::<Refused>();
    let (app, _, network) = start_root(
        root,
        holding(settings),
        1280.0,
        [candles, events],
        CacheOptions::off(),
    );
    (app, network)
}

/// What was asked of `/v1/events`.
fn events_asked(network: &StubNetwork) -> Vec<String> {
    let mut asked = ferris_bench::asked(network);
    asked.retain(|asked| asked.starts_with("/v1/events"));
    asked
}

#[test]
fn events_are_on_a_chart_once_its_settings_say_so() {
    let saved = |settings: &ChartSettings| serde_json::to_value(settings).unwrap();
    for (shown, value) in [
        (EventsShown::Off, json!({})),
        (EventsShown::Macro, json!({ "events": "macro" })),
        (EventsShown::Coin, json!({ "events": "coin" })),
    ] {
        let settings = ChartSettings::default().with_events(shown);
        assert_eq!(saved(&settings), value);
        assert_eq!(ChartSettings::from(value), settings);
    }
    let odd = ChartSettings::from(json!({ "events": true }));
    assert_eq!(odd, ChartSettings::default());

    // Some about the middle of the plot, on the bars either side of it.
    let now = unix_ms();
    let cpis: Vec<Value> = (107..=112)
        .map(|ago| {
            event(
                "US CPI",
                "release",
                "cpi",
                now - f64::from(ago) * 60_000.0,
                json!({}),
            )
        })
        .collect();
    let held = sent(&cpis);
    let (mut app, network) = start_with_events(&json!({ "market": listed("perp") }), 200, held);
    app.wait_for("1108.08").unwrap();
    assert!(events_asked(&network).is_empty() && !appears(&app, "chart-dates"));
    app.press("Widget settings").unwrap();
    app.wait_for("id:chart-settings").unwrap();
    app.press("Events").unwrap();
    app.press("Macro").unwrap();
    app.wait_for("id:chart-dates").unwrap();
    let asked = events_asked(&network);
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].ends_with("&kinds=release,fed&importance=medium"),
        "{asked:?}"
    );

    // With the coin's, its market is named and every kind asked for.
    app.press("Events").unwrap();
    app.press("Macro and this coin").unwrap();
    app.wait_until("the coin's events", WAIT, |_| {
        events_asked(&network).len() == 2
    })
    .unwrap();
    let asked = events_asked(&network);
    assert!(
        asked[1].ends_with("&importance=medium&marketId=the%20perp"),
        "{asked:?}"
    );
    app.press("Close Chart settings").unwrap();
    app.wait_for("id:chart-dates").unwrap();

    // The pointer on its line has it say what it is: the middle of the 220
    // minutes that show.
    app.hover("id:chart-plot").unwrap();
    app.wait_until("what it says", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.starts_with("US CPI\n"))
    })
    .unwrap();
}

#[test]
fn a_chart_says_when_there_are_no_events_to_be_had() {
    let settings = json!({ "events": "macro" });
    let old = json!({ "code": "HTTP_ERROR", "message": "404 Not Found" });
    let (mut app, _) = start_with_events(&settings, 404, old);
    app.wait_for("Lattice's server does not have events yet")
        .unwrap();
    let refused = json!({ "code": "VALIDATION_ERROR", "message": "no" });
    let (mut app, _) = start_with_events(&settings, 400, refused);
    app.wait_for("Events unavailable").unwrap();
    assert!(!appears(&app, "chart-dates"));
}

/// An underlying of an options list.
fn underlying(coin: &str) -> Value {
    json!({ "id": coin, "coin": coin, "settle": coin, "quote": "USD" })
}

/// Bybit's chain of BTC as of now, ten days ahead.
fn bybit_chain() -> Value {
    let now = unix_ms();
    json!({
        "source": "Bybit", "fetchedAt": now, "stale": false, "venue": "bybit",
        "underlying": "BTC", "coin": "BTC", "settle": "USDT", "quote": "USDT",
        "expiries": [{
            "expiry": now + 10.0 * DAY_MS, "days": 10.0, "forward": 1_110.0, "atmIv": 50.0,
        }],
    })
}

/// The chart saved with `settings` over a Ferris whose options list is
/// `list`, or which has none.
fn start_with_options(
    settings: &Value,
    list: Option<Value>,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let listed = StubRoute::Handler(Arc::new(move |_, reply| match &list {
        Some(list) => answer(reply, 200, list),
        None => {
            let gone = json!({ "code": "HTTP_ERROR", "message": "404 Not Found" });
            answer(reply, 404, &gone);
        }
    }));
    let chain = StubRoute::Handler(Arc::new(|_, reply| answer(reply, 200, &bybit_chain())));
    start_root(
        nsh_testing::windowed_root::<Refused>(),
        holding(settings),
        1280.0,
        [
            (
                format!("POST {FERRIS}/v1/fetchOHLCV"),
                StubRoute::Handler(Arc::new(stub_candles)),
            ),
            (format!("GET {FERRIS}/v1/options/*"), chain),
            (format!("GET {FERRIS}/v1/options"), listed),
        ],
        CacheOptions::off(),
    )
}

/// What was asked about options.
fn options_asked(network: &StubNetwork) -> Vec<String> {
    let mut asked = ferris_bench::asked(network);
    asked.retain(|asked| asked.starts_with("/v1/options"));
    asked
}

#[test]
fn an_expected_move_is_added_once_and_opens_room_for_itself() {
    let list = json!({ "venues": [
        { "venue": "deribit", "underlyings": [underlying("ETH")] },
        { "venue": "bybit", "underlyings": [underlying("BTC")] },
    ] });
    let market = json!({ "market": listed("perp") });
    let (mut app, storage, network) = start_with_options(&market, Some(list));
    app.wait_for("1108.08").unwrap();
    assert!(options_asked(&network).is_empty());
    assert!(!appears(&app, "chart-expected-move"));
    add_indicator(&mut app, "Expected Move (Options)");
    app.wait_for("id:chart-expected-move").unwrap();
    app.wait_for("Expected Move \u{b7} Deribit").unwrap();
    // Deribit has no such coin here: it says whose they are.
    app.wait_for("Bybit's: Deribit has none").unwrap();
    assert_eq!(options_asked(&network).len(), 2);
    assert!(options_asked(&network)[1].starts_with("/v1/options/bybit/BTC?"));

    // Another is the same one again, shown if it was hidden.
    app.press("Hide Expected Move \u{b7} Deribit").unwrap();
    app.wait_until("it is gone", WAIT, |screen| {
        !screen.matches("id:chart-expected-move").unwrap()
    })
    .unwrap();
    add_indicator(&mut app, "Expected Move (Options)");
    app.wait_for("id:chart-expected-move").unwrap();
    app.wait(Duration::from_secs(1)).unwrap();
    assert_eq!(saved_list(&storage, "indicators").len(), 1);

    // Its settings say what it is, and offer no pane.
    app.press("Expected Move \u{b7} Deribit settings").unwrap();
    app.wait_for("Range implied by options, assuming a lognormal price")
        .unwrap();
    assert!(!app.shows("Placement"));
}

#[test]
fn a_chart_says_why_it_has_no_expected_move() {
    let with = |mut settings: Value| {
        settings["indicators"] = json!([{ "type": "move" }]);
        settings
    };
    // A server from before it had them.
    let (mut app, _, _) = start_with_options(&with(json!({})), None);
    app.wait_for("Lattice's server does not have options yet")
        .unwrap();
    // A coin nobody lists.
    let list = json!({ "venues": [{ "venue": "deribit", "underlyings": [underlying("ETH")] }] });
    let (mut app, _, _) = start_with_options(&with(json!({})), Some(list.clone()));
    app.wait_for("No options on BTC").unwrap();
    // A price in another coin, and two markets, ask for nothing.
    let mut in_bitcoin = ether();
    for (name, value) in [("symbol", "ETH/BTC"), ("quote", "BTC")] {
        in_bitcoin[name] = json!(value);
    }
    let (mut app, _, network) =
        start_with_options(&with(json!({ "market": in_bitcoin })), Some(list.clone()));
    app.wait_for("Needs a price in dollars").unwrap();
    assert!(options_asked(&network).is_empty());
    let two = json!({ "market": listed("perp"), "secondMarket": ether(), "secondAs": "ratio" });
    let (mut app, _, network) = start_with_options(&with(two), Some(list));
    app.wait_for("Not on a ratio or spread").unwrap();
    assert!(options_asked(&network).is_empty());
}

#[test]
fn a_view_ahead_leaves_room_and_takes_none_away() {
    let view = Viewport::showing(200.0);
    assert_eq!(view.ahead(0.2).pan, -40.0);
    assert_eq!(view.panned(50.0, 1_000).ahead(0.2).pan, -40.0);
    assert_eq!(view.panned(-90.0, 1_000).ahead(0.2).pan, -90.0);
}

#[test]
fn a_stretch_is_of_whole_bars_and_a_year_at_most() {
    let bars: Vec<Candle> = (0..100)
        .map(|bar| ohlc(f64::from(bar) * 300.0, 1.0, 1.0, 1.0, 1.0))
        .collect();
    // From the bar the left edge is in to the end of the one the right is in.
    assert_eq!(
        oi_profile::stretch(&bars, 10.2, 20.7),
        Some((3_000.0, Some(6_300.0)))
    );
    // With the newest on the plot it is up to now, and it starts with the
    // oldest there is.
    assert_eq!(oi_profile::stretch(&bars, -7.0, 99.5), Some((0.0, None)));
    assert_eq!(
        oi_profile::stretch(&bars, 50.0, 120.0),
        Some((15_000.0, None))
    );
    assert_eq!(oi_profile::stretch(&[], 0.0, 1.0), None);
    // Shorter bars go by the minute.
    let ticks: Vec<Candle> = (0..100)
        .map(|bar| ohlc(f64::from(bar) * 7.0, 1.0, 1.0, 1.0, 1.0))
        .collect();
    assert_eq!(
        oi_profile::stretch(&ticks, 10.0, 20.0),
        Some((60.0, Some(180.0)))
    );
    let days: Vec<Candle> = (0..1_000)
        .map(|bar| ohlc(f64::from(bar) * 86_400.0, 1.0, 1.0, 1.0, 1.0))
        .collect();
    assert_eq!(
        oi_profile::stretch(&days, 0.0, 1_000.0),
        Some((634.0 * 86_400.0, None))
    );
}

/// The chart saved with `settings` over a Ferris whose recorder answers what
/// open interest came and went at each price with `status` and `body`.
fn start_with_profile(
    settings: &Value,
    status: u16,
    body: Value,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let profile = StubRoute::Handler(Arc::new(move |_, reply| answer(reply, status, &body)));
    start_root(
        nsh_testing::windowed_root::<Refused>(),
        holding(settings),
        1280.0,
        [
            (
                format!("POST {FERRIS}/v1/fetchOHLCV"),
                StubRoute::Handler(Arc::new(stub_candles)),
            ),
            (format!("GET {FERRIS}/v1/recorder/oi-profile*"), profile),
        ],
        CacheOptions::off(),
    )
}

/// What was asked of `/v1/recorder/oi-profile`.
fn profiles_asked(network: &StubNetwork) -> Vec<String> {
    let mut asked = ferris_bench::asked(network);
    asked.retain(|asked| asked.starts_with("/v1/recorder/oi-profile"));
    asked
}

#[test]
fn open_interest_by_price_is_added_saved_and_hidden_as_any_other() {
    let rows = json!([[900, 1000, 310.2, 122.9], [1000, 1100, 95.0, 401.7]]);
    let recorded = json!({
        "source": "ferris", "stale": false, "coin": "BTC", "coveredFrom": 1_797_735_600_000_u64,
        "skippedSteps": 0, "net": 1240.5, "columns": ["low", "high", "added", "removed"],
        "rows": rows,
    });
    let market = json!({ "market": listed("perp") });
    let (mut app, storage, network) = start_with_profile(&market, 200, recorded);
    app.wait_for("1108.08").unwrap();
    assert!(profiles_asked(&network).is_empty());
    add_indicator(&mut app, "Open Interest Profile");
    app.wait_for("id:chart-interest-profile").unwrap();
    app.wait_for("OIP 60").unwrap();
    app.wait_for("+1.2k BTC").unwrap();
    assert!(!texts_starting(&app, "since ").is_empty());
    let asked = profiles_asked(&network);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("marketId=the%20perp&from="), "{asked:?}");
    assert!(
        asked[0].ends_with("&rows=60") && !asked[0].contains("&to="),
        "{asked:?}"
    );
    app.wait(Duration::from_secs(1)).unwrap();
    assert_eq!(
        saved_list(&storage, "indicators"),
        [json!({ "type": "oip", "rows": 60, "color": "yellow" })]
    );

    // Zoomed out it asks once, when that has rested, and what is there stays.
    for _ in 0..3 {
        app.wheel("id:chart-plot", Point::new(px(0.0), px(120.0)))
            .unwrap();
        app.wait(Duration::from_millis(50)).unwrap();
        assert!(appears(&app, "chart-interest-profile"));
    }
    app.wait_until("another stretch", WAIT, |_| {
        profiles_asked(&network).len() == 2
    })
    .unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    assert_eq!(profiles_asked(&network).len(), 2);

    app.press("Hide OIP 60").unwrap();
    app.wait_until("it is gone", WAIT, |screen| {
        !screen.matches("id:chart-interest-profile").unwrap()
    })
    .unwrap();
    app.press("Show OIP 60").unwrap();
    app.wait_for("id:chart-interest-profile").unwrap();
}

#[test]
fn a_chart_says_why_it_has_no_open_interest_by_price() {
    let with = |mut settings: Value| {
        settings["indicators"] = json!([{ "type": "oip" }]);
        settings
    };
    let refusal = |code: &str| json!({ "code": code, "message": "no" });
    let perp = with(json!({ "market": listed("perp") }));
    for (status, code, says) in [
        (
            404,
            "HTTP_ERROR",
            "Lattice's server does not have open interest by price yet",
        ),
        (404, "NOT_RECORDED", "Not recorded for this market"),
        (
            503,
            "RECORDER_OFF",
            "Lattice's server does not record open interest",
        ),
        (
            400,
            "VALIDATION_ERROR",
            "Open interest by price unavailable",
        ),
    ] {
        let (mut app, _, _) = start_with_profile(&perp, status, refusal(code));
        app.wait_for(says).unwrap();
        assert!(!appears(&app, "chart-interest-profile"));
    }
    // A spot market and two markets have none, and nothing is asked.
    let two = json!({ "market": listed("perp"), "secondMarket": ether(), "secondAs": "ratio" });
    for settings in [json!({ "market": listed("spot") }), two] {
        let (mut app, _, network) = start_with_profile(&with(settings), 200, json!({}));
        app.wait_for("No open interest").unwrap();
        assert!(profiles_asked(&network).is_empty());
    }
}
