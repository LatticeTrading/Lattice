use std::{rc::Rc, sync::Arc};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    time::unix_ms,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Closed, Kept, MAX_KEPT, MAX_SHOWN, Status, Sum},
    settings::{LiquidationFeedSettings, MIN_SIZES, Window, size_label},
    view::{price_text, total_text, value_text, waiting_text},
};
use crate::{
    data::{
        DataServices,
        ferris::{FerrisConfig, MarketSelection, Side, Trade, TradeRow},
    },
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{WidgetKind, WidgetSettings, common::books::testing::FERRIS, picker::Picker},
};

fn bybit() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

fn binance() -> MarketSelection {
    MarketSelection::binance_btc_usdt()
}

/// The market a feed watches until told otherwise.
fn hyperliquid() -> MarketSelection {
    LiquidationFeedSettings::default().markets().remove(0)
}

#[test]
fn settings_save_what_differs_and_read_leniently() {
    let saved = |settings: &LiquidationFeedSettings| serde_json::to_value(settings).unwrap();
    // Hyperliquid's BTC/USDC perpetual, every size, an hour: nothing saved.
    let defaults = LiquidationFeedSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    let market = hyperliquid();
    assert_eq!(
        (
            market.exchange.as_str(),
            market.symbol.as_str(),
            market.tags()
        ),
        ("hyperliquid", "BTC/USDC", "PERP USDC-M".to_owned())
    );
    assert_eq!((defaults.min_size(), defaults.window()), (0, Window::Hour));
    // The defaults picked again save nothing.
    let again = defaults
        .clone()
        .with_markets(vec![market.clone()])
        .with_min_size(0)
        .with_window(Window::Hour);
    assert_eq!(saved(&again), json!({}));

    // A market is watched once, in the order it was added.
    let added = defaults.clone().adding(bybit());
    assert_eq!(added.markets(), [market.clone(), bybit()]);
    assert_eq!(added.clone().adding(bybit()), added);
    let value = saved(&added);
    assert_eq!(value["markets"][1]["exchange"], "bybit");
    assert_eq!(LiquidationFeedSettings::from(value), added);

    // Another takes a market's place, or comes last when that one is not
    // watched; one already watched stays once, where it was.
    let replaced = added.clone().replacing(&market.identity(), binance());
    assert_eq!(replaced.markets(), [binance(), bybit()]);
    let appended = defaults.clone().replacing(&bybit().identity(), binance());
    assert_eq!(appended.markets(), [market.clone(), binance()]);
    let taken = added.clone().replacing(&market.identity(), bybit());
    assert_eq!(taken.markets(), [bybit()]);

    // The last market can go: an empty list is a choice.
    let none = added
        .clone()
        .without(&bybit().identity())
        .without(&market.identity());
    assert!(none.markets().is_empty());
    assert_eq!(saved(&none), json!({ "markets": [] }));
    assert_eq!(LiquidationFeedSettings::from(saved(&none)), none);

    // A minimum size is one of those offered: the next one under it.
    for (asked, kept) in [
        (0, 0),
        (999, 0),
        (1_000, 1_000),
        (75_000, 50_000),
        (u32::MAX, 1_000_000),
    ] {
        assert_eq!(defaults.clone().with_min_size(asked).min_size(), kept);
    }
    for size in MIN_SIZES {
        assert_eq!(defaults.clone().with_min_size(size).min_size(), size);
    }
    let filtered = defaults
        .clone()
        .with_min_size(100_000)
        .with_window(Window::FourHours);
    assert_eq!(
        saved(&filtered),
        json!({ "minSize": 100_000, "window": "4h" })
    );
    assert_eq!(LiquidationFeedSettings::from(saved(&filtered)), filtered);
    for window in Window::ALL {
        assert_eq!(Window::from_id(window.id()), Some(window));
        let kept = defaults.clone().with_window(window);
        assert_eq!(LiquidationFeedSettings::from(saved(&kept)).window(), window);
    }
    assert!(
        Window::ALL
            .iter()
            .all(|window| window.millis() <= Window::LONGEST.millis())
    );

    // What cannot be read is its default; a list naming no readable market
    // is the default one, and a repeat is watched once.
    let damaged = LiquidationFeedSettings::from(json!({
        "markets": "all",
        "minSize": "big",
        "window": "1w",
    }));
    assert_eq!(damaged, defaults);
    let unreadable = LiquidationFeedSettings::from(json!({ "markets": [null, 7] }));
    assert_eq!(unreadable, defaults);
    let listed = LiquidationFeedSettings::from(json!({
        "markets": [null, saved_market(&bybit()), saved_market(&bybit())],
        "minSize": -5,
        "window": 60,
    }));
    assert_eq!(listed.markets(), [bybit()]);
    assert_eq!((listed.min_size(), listed.window()), (0, Window::Hour));
    assert_eq!(LiquidationFeedSettings::from(json!("feed")), defaults);
}

fn saved_market(market: &MarketSelection) -> Value {
    serde_json::to_value(market).unwrap()
}

/// When the liquidations of [`liquidations_are_kept_filtered_and_added_up`]
/// are read.
const NOW: f64 = 1_700_000_000_000.0;
const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;

/// A feed's print numbered `sequence`, printed `ago` milliseconds before
/// [`NOW`].
fn print(
    sequence: u64,
    ago: f64,
    side: Side,
    price: f64,
    amount: f64,
    liquidation: bool,
) -> Rc<TradeRow> {
    Rc::new(TradeRow {
        trade: Trade {
            id: sequence.to_string(),
            side,
            price,
            amount,
            timestamp: NOW - ago,
            liquidation,
        },
        sequence,
    })
}

#[test]
fn liquidations_are_kept_filtered_and_added_up() {
    let (btc, eth) = (Rc::new(hyperliquid()), Rc::new(bybit()));
    let watched = || {
        [
            (0, btc.identity(), btc.clone()),
            (1, eth.identity(), eth.clone()),
        ]
    };
    let worth = |kept: &Kept, min: f64| -> Vec<f64> {
        kept.shown(min).iter().map(|event| event.value()).collect()
    };
    let sum = |value: f64, count: u32| Sum { value, count };

    // Of a feed's prints the liquidations are kept: not an ordinary print,
    // and not one from before the longest window.
    let prints = [
        print(0, 3.0 * HOUR, Side::Sell, 60_000.0, 0.5, true),
        print(1, 2.0 * MINUTE, Side::Buy, 61_000.0, 2.0, true),
        print(2, MINUTE, Side::Buy, 61_000.0, 1.0, false),
        print(3, 25.0 * HOUR, Side::Sell, 59_000.0, 1.0, true),
        print(4, 30_000.0, Side::Sell, 2_000.0, 0.25, true),
    ];
    let mut kept = Kept::default();
    assert_eq!(kept.add(0, &btc, &prints, 0, NOW), 5);
    assert_eq!(kept.count(), 3);
    // A forced sell closed a long, a forced buy a short; each is worth its
    // price times its amount. The newest is first.
    let shown = kept.shown(0.0);
    assert_eq!(
        shown.iter().map(|event| event.closed()).collect::<Vec<_>>(),
        [Closed::Long, Closed::Short, Closed::Long]
    );
    assert_eq!(worth(&kept, 0.0), [500.0, 122_000.0, 30_000.0]);
    assert_eq!(shown[0].key(), (0, 4));
    assert!(Rc::ptr_eq(&shown[1].market, &btc));

    // What was read is not read again; a print that arrives late goes
    // where it printed.
    assert_eq!(kept.add(0, &btc, &prints, 5, NOW), 5);
    assert_eq!(kept.count(), 3);
    let late = [
        prints[4].clone(),
        print(5, 90_000.0, Side::Buy, 100.0, 1.0, true),
    ];
    assert_eq!(kept.add(0, &btc, &late, 5, NOW), 6);
    assert_eq!(worth(&kept, 0.0), [500.0, 100.0, 122_000.0, 30_000.0]);

    // The minimum size hides what is worth less.
    assert_eq!(worth(&kept, 1_000.0), [122_000.0, 30_000.0]);
    assert_eq!(worth(&kept, 122_000.0), [122_000.0]);
    assert!(worth(&kept, 1_000_000.0).is_empty());

    // Another market's are told apart by its slot, whatever their numbers.
    let others = [print(4, 10_000.0, Side::Sell, 3_000.0, 10.0, true)];
    assert_eq!(kept.add(1, &eth, &others, 0, NOW), 5);
    assert_eq!(kept.shown(0.0)[0].key(), (1, 4));
    assert_ne!(kept.shown(0.0)[0], kept.shown(0.0)[1]);

    // The totals: each market's and every market's, each side's, over the
    // window, of what is worth the minimum or more.
    let hour = kept.totals(watched(), 0.0, NOW - Window::Hour.millis());
    assert_eq!(
        (hour.longs, hour.shorts),
        (sum(30_500.0, 2), sum(122_100.0, 2))
    );
    assert_eq!(
        (hour.of(Closed::Long), hour.of(Closed::Short)),
        (hour.longs, hour.shorts)
    );
    assert_eq!(hour.markets.len(), 2);
    assert_eq!(
        (hour.markets[0].longs, hour.markets[0].shorts),
        (sum(500.0, 1), sum(122_100.0, 2))
    );
    assert_eq!(
        (hour.markets[1].longs, hour.markets[1].shorts),
        (sum(30_000.0, 1), Sum::default())
    );
    assert_eq!(hour.markets[1].key, eth.identity());
    // Four hours reach the liquidation three hours back.
    let longer = kept.totals(watched(), 0.0, NOW - Window::FourHours.millis());
    assert_eq!(longer.markets[0].longs, sum(30_500.0, 2));
    assert_eq!(longer.longs, sum(60_500.0, 3));
    // A minute reaches two of them.
    let minute = kept.totals(watched(), 0.0, NOW - MINUTE);
    assert_eq!(
        (minute.longs, minute.shorts),
        (sum(30_500.0, 2), Sum::default())
    );
    let large = kept.totals(watched(), 1_000.0, NOW - Window::Day.millis());
    assert_eq!(
        (large.longs, large.shorts),
        (sum(60_000.0, 2), sum(122_000.0, 1))
    );
    // A market that is not among those watched is not counted.
    let alone = kept.totals([(1, eth.identity(), eth.clone())], 0.0, NOW - HOUR);
    assert_eq!(
        (alone.longs, alone.shorts),
        (sum(30_000.0, 1), Sum::default())
    );

    // What leaves the longest window is let go, and so is a market's when
    // it is no longer watched.
    kept.prune(NOW + 22.0 * HOUR);
    assert_eq!(kept.count(), 4);
    kept.keep_slots(&[1]);
    assert_eq!(worth(&kept, 0.0), [30_000.0]);
    kept.prune(NOW + 25.0 * HOUR);
    assert_eq!(kept.count(), 0);

    // No more than the cap are kept, the oldest going first, and no more
    // than the list's rows show.
    let many: Vec<_> = (0..MAX_KEPT as u64 + 10)
        .map(|at| print(at, HOUR - at as f64, Side::Buy, 1.0, 1.0, true))
        .collect();
    kept.add(0, &btc, &many, 0, NOW);
    assert_eq!(kept.count(), MAX_KEPT);
    let shown = kept.shown(0.0);
    assert_eq!(shown.len(), MAX_SHOWN);
    assert_eq!(shown[0].key(), (0, MAX_KEPT as u64 + 9));
    let all = kept.totals(watched(), 0.0, NOW - Window::Day.millis());
    assert_eq!(all.shorts, sum(MAX_KEPT as f64, MAX_KEPT as u32));
}

#[test]
fn figures_and_messages_read_as_the_feed_writes_them() {
    for (value, text) in [
        (0.0, "0"),
        (500.0, "500"),
        (4_000.0, "4.000K"),
        (30_000.0, "30.00K"),
        (122_000.0, "122.0K"),
        (1_240_000.0, "1.240M"),
        (7_151_000_000.0, "7.151B"),
        (f64::NAN, "--"),
    ] {
        assert_eq!(value_text(value), text);
    }
    for (price, text) in [
        (104_235.5, "104,235.5"),
        (60_000.0, "60,000.0"),
        (1_234.5, "1,234.50"),
        (12.3456, "12.346"),
        (0.012_345_6, "0.01235"),
    ] {
        assert_eq!(price_text(price), text);
    }
    for (size, label) in [
        (0, "Any"),
        (1_000, "1K"),
        (50_000, "50K"),
        (500_000, "500K"),
        (1_000_000, "1M"),
        (1_500, "1500"),
    ] {
        assert_eq!(size_label(size), label);
    }

    let sum = |value: f64, count: u32| Sum { value, count };
    assert_eq!(
        total_text(Closed::Long, sum(30_000.0, 1), Window::Hour),
        "Longs liquidated in the last 1h: 30.00K in 1 liquidation"
    );
    assert_eq!(
        total_text(Closed::Short, sum(1_240_000.0, 1_402), Window::Day),
        "Shorts liquidated in the last 24h: 1.240M in 1,402 liquidations"
    );

    // While no liquidation shows the feed says why, and what it can see.
    let status = |loading: bool, kept: usize| Status {
        loading,
        kept,
        ..Status::default()
    };
    assert_eq!(waiting_text(&status(true, 3), 1, 0), None);
    assert_eq!(
        waiting_text(&status(true, 0), 0, 0).as_deref(),
        Some("Connecting to the markets' trades…")
    );
    let none = waiting_text(&status(false, 0), 0, 50_000).unwrap();
    assert!(none.starts_with("No liquidations yet. Liquidations show for the markets watched"));
    assert!(none.contains("there is no feed of every market's"));
    assert_eq!(
        waiting_text(&status(false, 3), 0, 50_000).as_deref(),
        Some("None worth 50K or more yet: 3 smaller ones are hidden.")
    );
    assert_eq!(
        waiting_text(&status(true, 1), 0, 1_000_000).as_deref(),
        Some("None worth 1M or more yet: 1 smaller one is hidden.")
    );
}

/// A workspace of one Liquidation Feed watching Hyperliquid's BTC/USDC and
/// Bybit's BTC/USDT, with its data services as the shell provides them.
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
    layout::spawn(&mut workspace, WidgetKind::LiquidationFeed);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let watched = LiquidationFeedSettings::default().adding(bybit());
    let settings = WidgetSettings::read(
        WidgetKind::LiquidationFeed,
        serde_json::to_value(&watched).expect("settings are JSON"),
    );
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

/// Answers `fetchTrades` with the last seconds' prints. Hyperliquid's: an
/// ordinary one, a long of 30,000 liquidated and a short of 122,000.
/// Bybit's: a long of 4,000 liquidated.
fn stub_trades(request: HttpRequest, reply: StubReply) {
    let now = unix_ms();
    let liquidation = |id: &str, ago: f64, side: &str, price: f64, amount: f64| {
        json!({
            "id": id,
            "timestamp": now - ago,
            "price": price,
            "amount": amount,
            "side": side,
            "type": "LIQUIDATION",
        })
    };
    let trades = if body(&request)["exchange"] == "bybit" {
        json!([liquidation("1", 10_000.0, "sell", 1_000.0, 4.0)])
    } else {
        json!([
            { "id": "1", "timestamp": now - 40_000.0, "price": 59_000.5, "amount": 1.0, "side": "buy" },
            liquidation("2", 30_000.0, "sell", 60_000.0, 0.5),
            liquidation("3", 20_000.0, "buy", 61_000.0, 2.0),
        ])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&trades).expect("trades are JSON");
    reply.send(response);
}

/// Whether a view on screen matches `selector`.
fn on_screen(app: &Headless, selector: &str) -> bool {
    app.screen().matches(selector).unwrap()
}

/// Where a view with a test id is laid out: its left, top, width and
/// height.
fn bounds(app: &Headless, test_id: &str) -> [f32; 4] {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    let bounds = node.bounds;
    [
        bounds.origin.x.0,
        bounds.origin.y.0,
        bounds.size.width.0,
        bounds.size.height.0,
    ]
}

/// The settings saved in the feed's tab record, once its workspace is
/// saved: `null` while they are the defaults.
fn saved_settings(storage: &MemoryStorage) -> Option<Value> {
    fn of_tab(value: &Value) -> Option<Value> {
        match value {
            Value::Object(members) if members.get("kind") == Some(&json!("liquidation-feed")) => {
                Some(members.get("settings").cloned().unwrap_or_default())
            }
            Value::Object(members) => members.values().find_map(of_tab),
            Value::Array(list) => list.iter().find_map(of_tab),
            _ => None,
        }
    }
    let entries = storage.entries();
    let workspace: Value = serde_json::from_str(entries.get("lattice.workspace.v1")?).ok()?;
    of_tab(&workspace)
}

/// The harness in a window `width` points wide over the stubbed Ferris,
/// with its storage and its network.
fn start(width: f32) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let network = Arc::new(StubNetwork::new([(
        format!("POST {FERRIS}/v1/fetchTrades"),
        StubRoute::Handler(Arc::new(stub_trades)),
    )]));
    let storage = MemoryStorage::new([]);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(width), px(800.0));
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), storage, network)
}

/// The selector of a side's total in the bar, by what it says.
fn total(closed: &str, window: &str, sum: &str) -> String {
    format!("label:{closed} liquidated in the last {window}: {sum}")
}

#[test]
fn a_feed_shows_its_markets_liquidations_and_follows_its_settings() {
    let (mut app, storage, network) = start(1280.0);
    let saved = move || saved_settings(&storage);

    // The liquidations among each market's recent prints, with what each
    // was worth, and not the ordinary print; one snapshot a market.
    app.wait_for("122.0K").unwrap();
    app.wait_for("4.000K").unwrap();
    for shown in [
        "60,000.0", "61,000.0", "1,000.00", "30.00K", "BTC/USDC", "BTC/USDT",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(!app.shows("59,000.5"));
    let asked = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchTrades"))
        .count();
    assert_eq!(asked, 2);
    // The bar adds each side up over the hour; each market has its line.
    app.wait_for(&total("Longs", "1h", "34.00K in 2 liquidations"))
        .unwrap();
    assert!(on_screen(
        &app,
        &total("Shorts", "1h", "122.0K in 1 liquidation")
    ));
    for line in [
        "label:Hyperliquid BTC/USDC PERP USDC-M: longs 30.00K in 1 liquidation, shorts 122.0K in \
         1 liquidation",
        "label:Bybit BTC/USDT PERP USDT-M: longs 4.000K in 1 liquidation, shorts 0 in 0 \
         liquidations",
    ] {
        assert!(on_screen(&app, line), "{line}");
    }
    // Nothing is said while liquidations show, and no market is asked for.
    assert!(!on_screen(&app, "id:liquidation-feed-waiting"));
    assert!(!on_screen(&app, "id:liquidation-feed-failed"));
    assert!(!on_screen(&app, "id:liquidation-feed-add"));

    // The blocks meet edge to edge: the bar across the top, 40 points with
    // its line, its two totals side by side from its left edge and as
    // high as it is; then the markets' titles and a line each.
    let [left, top, width, _] = bounds(&app, "liquidation-feed");
    let bar = bounds(&app, "liquidation-feed-bar");
    assert_eq!(bar, [left, top, width, 40.0]);
    let (longs, shorts) = (
        bounds(&app, "liquidation-feed-longs"),
        bounds(&app, "liquidation-feed-shorts"),
    );
    assert_eq!((longs[0], longs[1], longs[3]), (left, top, 39.0));
    assert_eq!(
        (shorts[0], shorts[1], shorts[3]),
        (longs[0] + longs[2], top, 39.0)
    );
    // The selects have the rest of a pane with room for them, and the
    // liquidations every column one wide enough has.
    let roomy = width > 500.0;
    let selects = if roomy { 200.0 } else { 0.0 };
    assert_eq!(shorts[0] + shorts[2] + selects, left + width, "{width}");
    for (shown, expected) in [
        ("Min size", roomy),
        ("Window", roomy),
        ("(2)", roomy),
        // Titles and tags are set in capitals.
        ("LONGS 1H", !roomy),
        ("TIME", true),
        ("SIDE", true),
        ("VALUE", true),
        ("PRICE", width > 400.0),
        ("SIZE", width > 520.0),
    ] {
        assert_eq!(app.shows(shown), expected, "{shown} at {width}");
    }
    assert!((longs[2] - shorts[2]).abs() <= 1.0, "{longs:?} {shorts:?}");
    assert_eq!(
        bounds(&app, "liquidation-feed-markets"),
        [left, top + 40.0, width, 29.0 + 2.0 * 28.0]
    );

    // The settings panel lists the markets, and says what the list means.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-feed-settings").unwrap();
    assert!(on_screen(
        &app,
        "label:Replace Hyperliquid BTC/USDC PERP USDC-M"
    ));
    assert!(on_screen(&app, "label:Replace Bybit BTC/USDT PERP USDT-M"));
    assert!(
        app.shows("Liquidations show for these markets only: there is no feed of every market's.")
    );

    // A minimum size hides and uncounts what is worth less.
    app.press("Minimum size").unwrap();
    app.press("50K").unwrap();
    app.wait_until("the minimum size saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["minSize"] == 50_000)
    })
    .unwrap();
    app.wait_for(&total("Longs", "1h", "0 in 0 liquidations"))
        .unwrap();
    app.wait_for_gone("4.000K", WAIT).unwrap();
    assert!(app.shows("122.0K") && !app.shows("60,000.0"));

    // The window is the totals'.
    app.press("Totals window").unwrap();
    app.press("5m").unwrap();
    app.wait_for(&total("Shorts", "5m", "122.0K in 1 liquidation"))
        .unwrap();
    assert_eq!(
        saved().map(|settings| settings["window"].clone()),
        Some(json!("5m"))
    );

    // With none of the size to show, the feed says so.
    app.press("Minimum size").unwrap();
    app.press("1M").unwrap();
    app.wait_for("None worth 1M or more yet: 3 smaller ones are hidden.")
        .unwrap();
    app.wait_for_gone("61,000.0", WAIT).unwrap();
    app.press("Minimum size").unwrap();
    app.press("Any").unwrap();
    app.wait_for("4.000K").unwrap();

    // × stops watching a market: its liquidations go with it.
    app.press("label:Remove Bybit BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("4.000K", WAIT).unwrap();
    app.wait_for(&total("Longs", "5m", "30.00K in 1 liquidation"))
        .unwrap();
    assert!(app.shows("122.0K"));

    // With no market left the feed asks for one, and says what it follows.
    app.press("label:Remove Hyperliquid BTC/USDC PERP USDC-M")
        .unwrap();
    app.wait_until("no market saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["markets"] == json!([]))
    })
    .unwrap();
    app.wait_for_gone("122.0K", WAIT).unwrap();
    assert!(app.shows(
        "Liquidations show for the markets watched here only: there is no feed of every market's."
    ));
    // One piece in the middle of the body, no wider than its most and
    // with room around it.
    let piece = bounds(&app, "liquidation-feed-no-market");
    assert!(piece[2] <= 360.0 && piece[0] - left >= 16.0, "{piece:?}");
    assert!(
        (piece[0] - left - (left + width - piece[0] - piece[2])).abs() <= 1.0,
        "{piece:?}"
    );
    assert!(!on_screen(&app, "id:liquidation-feed-bar"));
    // "Add a market" opens the market picker, once the panel over it is
    // closed.
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:liquidation-feed-settings", WAIT)
        .unwrap();
    app.press("id:liquidation-feed-add").unwrap();
    app.wait_for("Search for symbol").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone("Search for symbol", WAIT).unwrap();
}

#[test]
fn a_narrow_feed_keeps_what_matters_most() {
    let (mut app, ..) = start(360.0);
    app.wait_for("122.0K").unwrap();
    app.wait_for("4.000K").unwrap();
    app.wait_for(&total("Longs", "1h", "34.00K in 2 liquidations"))
        .unwrap();
    let [left, top, width, _] = bounds(&app, "liquidation-feed");
    assert!(width <= 400.0, "{width}");

    // The bar's selects and counts are gone, the totals name the window
    // and share the whole bar.
    let (longs, shorts) = (
        bounds(&app, "liquidation-feed-longs"),
        bounds(&app, "liquidation-feed-shorts"),
    );
    assert_eq!((longs[0], longs[1], longs[3]), (left, top, 39.0));
    assert_eq!(shorts[0], longs[0] + longs[2]);
    assert_eq!(shorts[0] + shorts[2], left + width);
    for hidden in ["Min size", "Window", "(2)", "(1)"] {
        assert!(!app.shows(hidden), "{hidden}");
    }
    assert!(app.shows("LONGS 1H") && app.shows("SHORTS 1H"));

    // With several markets the liquidations say when, where, which side
    // and what they were worth: no price and no size.
    for shown in ["TIME", "MARKET", "SIDE", "VALUE", "30.00K", "BTC/USDC"] {
        assert!(app.shows(shown), "{shown}");
    }
    for hidden in ["PRICE", "SIZE", "60,000.0", "61,000.0", "1,000.00"] {
        assert!(!app.shows(hidden), "{hidden}");
    }

    // The settings panel has what the bar has no room for.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-feed-settings").unwrap();
    assert!(app.shows("Minimum size") && app.shows("Totals window"));
    // One market: its liquidations need no Market column, and have room
    // for their prices.
    app.press("label:Remove Bybit BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for("60,000.0").unwrap();
    assert!(app.shows("PRICE") && !app.shows("MARKET") && !app.shows("SIZE"));
    assert!(!on_screen(&app, "id:liquidation-feed-markets"));
}
