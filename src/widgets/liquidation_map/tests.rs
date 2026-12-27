use std::{sync::Arc, time::Duration};

use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless, MemoryStorage, StubNetwork, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    cascade::{self, Book, Cascade, End, Round},
    session::Pinned,
    settings::{LiquidationMapSettings, Range},
    tally::{Map, Mine, Pin, Place, Side, Stack},
    view,
};
use crate::{
    data::{
        DataServices,
        ferris::{
            MarketSelection,
            census::{Census, Positions},
        },
        portfolio::Direction,
        wallet::{Reach, testing::StandIn},
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            ferris_bench::{
                FERRIS, Routes, answer, asked, route_of, services, start, workspace_of,
            },
            trade_bench::{self, Exchange, RENDEZVOUS},
            xy_plot::{Ends, Figure, Layer},
        },
        picker::Picker,
    },
};

/// When the stubbed positions were read, if a test does not say otherwise:
/// always now, for the app's clock is the computer's.
fn now() -> f64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as f64
}

/// A position of `size` coins liquidated at `price`, or as the word says.
fn held(account: u64, size: f64, price: Option<f64>, how: &str, read: f64) -> Value {
    json!(["1", null, account, null, size, price, how, "cross", read])
}

/// What Ferris answers of `positions` in a market marked at `mark`.
fn reply(mark: f64, positions: &[Value]) -> Value {
    json!({
        "fetchedAt": now(), "stale": false, "tracked": true, "markPrice": mark,
        "coverage": { "long": 0.72, "short": 0.76, "mappedLong": 0.68, "mappedShort": 0.71 },
        "columns": ["market", "address", "accountId", "name", "size", "liquidationPrice",
                    "liquidation", "marginMode", "readAt"],
        "positions": positions,
        "rest": { "long": 1_250.0, "short": 940.0, "positions": 812 },
    })
}

/// Lighter's in BTC, marked at 50,000: something in every place a position
/// can be in.
fn lighter() -> Value {
    let read = now();
    reply(
        50_000.0,
        &[
            held(1, 4.0, Some(49_000.0), "price", read), // 2% down
            held(2, 2.0, Some(48_950.0), "price", read), // 2.1% down
            held(3, 1.0, Some(50_500.0), "price", read), // a long the mark is past
            held(4, 3.0, Some(30_000.0), "price", read), // 40% down
            held(5, 5.0, None, "none", read),
            held(6, 6.0, None, "notRead", read),
            held(7, -2.0, Some(55_000.0), "price", read), // 10% up
            held(8, -1.0, Some(90_000.0), "price", read),
            held(9, -7.0, None, "none", read),
        ],
    )
}

fn stack(exchange: &'static str, reply: &Value, range: Range) -> Stack {
    let positions = Positions::read(reply).unwrap();
    let mark = positions.mark_price.unwrap();
    Stack::of(exchange, &positions, mark, range)
}

fn map(stacks: Vec<Stack>, range: Range) -> Map {
    Map {
        range,
        stacks,
        mine: Vec::new(),
    }
}

const fn long(step: usize) -> Place {
    Place {
        direction: Direction::Long,
        step,
    }
}

const fn short(step: usize) -> Place {
    Place {
        direction: Direction::Short,
        step,
    }
}

fn near(one: f64, other: f64) -> bool {
    (one - other).abs() < 1e-6 * other.abs().max(1.0)
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let defaults = LiquidationMapSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!((defaults.asset(), defaults.range()), ("BTC", Range::P20));
    assert!(defaults.mine());

    assert_eq!(defaults.venues(), ["lighterxyz", "hyperliquid"]);

    let saved = json!({
        "asset": "ETH", "venues": ["hyperliquid", "lighterxyz"], "range": "50", "showMine": false,
        "linkColor": "red",
    });
    let settings = LiquidationMapSettings::from(saved.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);

    let damaged = json!({
        "asset": 7, "range": "21", "showMine": "no", "venues": ["bybit", 3], "linkColor": "teal",
    });
    assert_eq!(LiquidationMapSettings::from(damaged), defaults);
    assert_eq!(LiquidationMapSettings::from(json!("BTC")), defaults);
}

#[test]
fn an_exchange_checked_goes_on_top_and_the_last_one_stays() {
    let both = LiquidationMapSettings::default();
    let one = both.clone().toggled("lighterxyz");
    assert_eq!(
        serde_json::to_value(&one).unwrap(),
        json!({ "venues": ["hyperliquid"] })
    );
    assert_eq!(one.clone().toggled("hyperliquid"), one);
    let turned = one.toggled("lighterxyz");
    assert_eq!(turned.venues(), ["hyperliquid", "lighterxyz"]);
    // Stacked as at first, there is nothing to save.
    let back = turned.toggled("hyperliquid").toggled("hyperliquid");
    assert_eq!(back, both);
}

#[test]
fn a_market_sent_to_the_map_is_mapped_by_its_coin() {
    let sent = |base: &str, dex: Option<&str>| {
        let market = MarketSelection {
            base: base.to_owned(),
            dex: dex.map(str::to_owned),
            ..MarketSelection::bybit_btc_usdt()
        };
        let settings = LiquidationMapSettings::default().with_linked_market(market);
        serde_json::to_value(settings).unwrap()
    };
    assert_eq!(sent("BTC", None), json!({}));
    assert_eq!(sent("1000PEPE", None), json!({ "asset": "1000PEPE" }));
    // A builder's market keeps whose it is: it is no market of the
    // exchange's own.
    assert_eq!(sent("TSLA", Some("xyz")), json!({ "asset": "xyz:TSLA" }));
}

#[test]
fn every_dollar_followed_is_in_one_place() {
    for range in [Range::P5, Range::P10, Range::P20, Range::P50] {
        let stack = stack("lighterxyz", &lighter(), range);
        let bars = |side: &Side| side.steps.iter().map(|step| step.value).sum::<f64>();
        // The whole of what the exchange's wallets hold, small positions
        // and all: 21 coins long and 10 short at 50,000.
        for (side, tracked) in [
            (&stack.long, 21.0 * 50_000.0 + 1_250.0),
            (&stack.short, 10.0 * 50_000.0 + 940.0),
        ] {
            let sum = bars(side) + side.beyond + side.without + side.unread + side.rest;
            assert!(near(sum, tracked), "{range:?}: {sum} is not {tracked}");
            assert!(near(side.total(), tracked), "{range:?}");
        }
        assert!(near(stack.long.without, 250_000.0));
        assert!(near(stack.long.unread, 300_000.0));
        assert!(near(stack.short.without, 350_000.0));
    }
    // What is off the map comes on it as it reaches further.
    let beyond = |range| stack("lighterxyz", &lighter(), range).long.beyond;
    assert!(near(beyond(Range::P20), 150_000.0));
    assert!(near(beyond(Range::P50), 0.0));
}

#[test]
fn a_position_is_in_the_step_its_liquidation_price_is_in() {
    let stack = stack("lighterxyz", &lighter(), Range::P20);
    // Half a percent a step: 2.0% and 2.1% are in the fifth, 10% is where
    // the twenty-first starts.
    let step = &stack.long.steps[4];
    assert!(near(step.value, 300_000.0));
    assert_eq!(step.wallets, 2);
    let largest: Vec<&str> = step.largest.iter().map(|w| w.called.as_str()).collect();
    assert_eq!(largest, ["Account 1", "Account 2"]);
    assert_eq!(stack.short.steps[20].wallets, 1);
    // A long whose price the mark is past goes at the next tick.
    assert!(near(stack.long.steps[0].value, 50_000.0));

    let map = map(vec![stack], Range::P20);
    assert!(near(map.running(long(3)), 50_000.0));
    assert!(near(map.running(long(4)), 350_000.0));
    assert!(near(map.running(short(39)), 100_000.0));
    // And a place on the axis is read back as the step drawn there.
    for place in [long(0), long(39), short(0), short(20)] {
        let (from, to) = map.between(place);
        let middle = 50_000.0 * (1.0 + (from + to) / 2.0);
        assert_eq!(map.at(middle), Some(place));
    }
    assert_eq!(map.at(30_000.0), None);
}

/// The bars of each exchange in `figure`, and its lines: where each is
/// across, and how high.
type Points = Vec<(f64, Option<f64>)>;

fn drawn(figure: &Figure) -> (Vec<Points>, Vec<Points>) {
    let mut bars = Vec::new();
    let mut lines = Vec::new();
    for layer in &figure.layers {
        match layer {
            Layer::Stack(stack) => bars.extend(stack.iter().map(|bars| bars.points.clone())),
            Layer::Line(drawn) => lines.push(drawn.points.clone()),
            _ => panic!("nothing else is drawn"),
        }
    }
    (bars, lines)
}

#[test]
fn the_plot_has_the_mark_in_the_middle_and_adds_up_outward() {
    let mut map = map(
        vec![stack("lighterxyz", &lighter(), Range::P20)],
        Range::P20,
    );
    map.mine.push(Mine {
        exchange: "lighterxyz",
        direction: Direction::Long,
        price: 45_000.0,
        mark: 50_000.0,
    });
    let figure = view::figure(&map, None);
    let Ends::Fixed(from, to) = figure.across.ends else {
        panic!("the axis ends where the range does");
    };
    assert!(near(from, 40_000.0) && near(to, 60_000.0));
    let marks: Vec<(f64, &str)> = figure
        .markers
        .iter()
        .map(|marker| (marker.x, marker.label.as_str()))
        .collect();
    assert_eq!(
        marks,
        [(50_000.0, "Mark 50000.0"), (45_000.0, "Your long 45000.0")]
    );
    let (bars, lines) = drawn(&figure);
    // Left to right, a bar for each step, those without anything too.
    assert_eq!((bars.len(), bars[0].len()), (1, 80));
    assert!(bars[0].windows(2).all(|pair| pair[0].0 < pair[1].0));
    let below = bars[0].iter().filter(|(x, _)| *x < 50_000.0);
    assert!(near(
        below.filter_map(|(_, height)| *height).sum(),
        350_000.0
    ));
    // The larger total is as high as the tallest bar, and the other on the
    // same scale.
    let (longs, shorts) = (lines[0][0].1.unwrap(), lines[1][39].1.unwrap());
    assert!(near(longs, 300_000.0), "{longs}");
    assert!(near(shorts, 300_000.0 * 100_000.0 / 350_000.0), "{shorts}");

    // Nothing within reach is an empty plot, not a broken one.
    let nothing = reply(50_000.0, &[]);
    let nothing = self::map(vec![stack("lighterxyz", &nothing, Range::P5)], Range::P5);
    let figure = view::figure(&nothing, None);
    assert_eq!(drawn(&figure).1.len(), 0);
    assert_eq!(figure.up.ends, Ends::Fixed(0.0, 1e6));
    assert!(
        view::figure(&self::map(Vec::new(), Range::P5), None)
            .layers
            .is_empty()
    );
}

#[test]
fn a_step_reads_its_prices_its_worth_and_its_largest_wallets() {
    let mut positions = lighter();
    positions["positions"][0][1] = json!("0x0400ad96331e0a3d41e75a1d7950b93e466d1173");
    positions["positions"][1][3] = json!("A vault with a rather long name");
    let map = map(
        vec![stack("lighterxyz", &positions, Range::P20)],
        Range::P20,
    );
    let read = |place, named: Option<&str>| {
        let read = view::read(&map, place, |_| named.map(str::to_owned)).unwrap();
        let rows: Vec<String> = read
            .rows
            .iter()
            .map(|(name, value, _)| format!("{name}: {value}"))
            .collect();
        (read.title, rows)
    };
    let (title, rows) = read(long(4), None);
    assert_eq!(title, "Longs liquidated, -2.00% to -2.50%");
    assert_eq!(
        rows,
        [
            "Price: 49000.0 to 48750.0",
            "Lighter: $300.0K, 2 wallets",
            "Running total: $350.0K",
            "0x0400…1173: $200.0K",
            "A vault with a rath…: $100.0K",
        ]
    );
    // The user's own name for a wallet comes first.
    assert_eq!(read(long(4), Some("Whale")).1[3], "Whale: $200.0K");
    let (title, rows) = read(short(0), None);
    assert_eq!(title, "Shorts liquidated, 0.00% to +0.50%");
    assert_eq!(rows[1..], ["Lighter: none followed", "Running total: $0"]);
}

/// Hyperliquid's in BTC, marked a little lower: a long 2% down, on the
/// account's margin, and a short 10% up.
fn hyperliquid() -> Value {
    let read = now();
    let mut reply = reply(
        49_900.0,
        &[
            held(1, 1.0, Some(48_902.0), "price", read),
            held(2, -2.0, Some(54_890.0), "price", read),
        ],
    );
    reply["coverage"] = json!({ "long": 0.30, "short": 0.35, "mappedLong": 0.27,
                                "mappedShort": 0.29 });
    reply["rest"] = json!({ "long": 0, "short": 0, "positions": 0 });
    reply
}

#[test]
fn exchanges_stand_on_each_other_by_how_far_from_their_own_mark_a_price_is() {
    let map = map(
        vec![
            stack("lighterxyz", &lighter(), Range::P20),
            stack("hyperliquid", &hyperliquid(), Range::P20),
        ],
        Range::P20,
    );
    // 2% down on each, though the prices differ.
    assert!(near(map.height(long(4)), 349_900.0));
    assert!(near(map.running(short(39)), 100_000.0 + 99_800.0));
    // The axis has the first one's prices.
    assert_eq!(map.mark(), Some(50_000.0));
    assert!(near(map.moved(44_910.0, 49_900.0).unwrap(), 45_000.0));

    // Each its own part of the bar.
    let (bars, _) = drawn(&view::figure(&map, None));
    let at = |bars: &Points, place: Place| {
        let (from, to) = map.between(place);
        let x = 50_000.0 * (1.0 + (from + to) / 2.0);
        bars.iter().find(|(at, _)| near(*at, x)).unwrap().1.unwrap()
    };
    assert_eq!(bars.len(), 2);
    assert!(near(at(&bars[0], long(4)), 300_000.0));
    assert!(near(at(&bars[1], long(4)), 49_900.0));
}

/// The census of [`lighter`]: BTC and ether.
fn census() -> Value {
    json!({ "venues": [{
        "exchange": "lighterxyz", "fetchedAt": now(), "stale": false, "state": "ready",
        "markets": [
            { "market": "0", "base": "ETH", "markPrice": 2_000.0, "openInterest": 9e8,
              "coverage": { "long": 0.5, "short": 0.5, "mappedLong": 0.4, "mappedShort": 0.3 } },
            { "market": "1", "base": "BTC", "markPrice": 50_000.0, "openInterest": 1.2e9,
              "coverage": { "long": 0.72, "short": 0.76, "mappedLong": 0.68,
                            "mappedShort": 0.71 } },
        ],
    }] })
}

/// Ferris answering `census`, and each market's positions as `positions`
/// has them, by the exchange and the market asked about.
fn routes(
    census: Value,
    positions: impl Fn(&str, &str) -> (u16, Value) + Send + Sync + 'static,
) -> Routes {
    vec![
        (
            format!("GET {FERRIS}/v1/census/*"),
            StubRoute::Handler(Arc::new(move |request, reply| {
                let (path, query) = route_of(&request);
                let exchange = path.split('/').nth(3).unwrap_or_default();
                let (_, market) = &query[0];
                let (status, body) = positions(exchange, market);
                answer(reply, status, &body);
            })),
        ),
        (
            format!("GET {FERRIS}/v1/census"),
            StubRoute::Handler(Arc::new(move |_, reply| answer(reply, 200, &census))),
        ),
    ]
}

fn both(_: &str, market: &str) -> (u16, Value) {
    if market == "1" {
        return (200, lighter());
    }
    let read = now();
    let mut ether = reply(2_000.0, &[held(1, 50.0, Some(1_900.0), "price", read)]);
    ether["coverage"] = json!({ "mappedLong": 0.4, "mappedShort": null });
    (200, ether)
}

#[component]
fn Alone() -> impl IntoElement {
    workspace_of(WidgetKind::LiquidationMap, Some(of_lighter()))
}

/// The settings of a map of Lighter alone.
fn of_lighter() -> Value {
    json!({ "venues": ["lighterxyz"] })
}

/// A map as a new one is.
#[component]
fn Whole() -> impl IntoElement {
    workspace_of(WidgetKind::LiquidationMap, None)
}

/// A map, and buttons that send ether and solana to its color.
#[component]
fn Linked() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::LiquidationMap);
    let widget = layout::widget_ids(&saved).into_iter().next().unwrap();
    let settings = WidgetSettings::read(WidgetKind::LiquidationMap, of_lighter());
    assert!(layout::set_tab_settings(&mut saved, widget, &settings));
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let button = |name: &'static str| {
        ui_button(name).on_press(move || {
            let market = MarketSelection {
                base: name.to_owned(),
                ..MarketSelection::bybit_btc_usdt()
            };
            workspace.update(|state| {
                layout::link_market(state, LinkColor::Blue, &market, None);
            });
        })
    };
    view()
        .size_full()
        .flex_col()
        .child(button("ETH"))
        .child(button("SOL"))
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

fn ui_button(name: &'static str) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(format!("send {name}"))
        .child(text("send"))
}

fn positions_asked(network: &StubNetwork) -> Vec<String> {
    let mut asked = asked(network);
    asked.retain(|asked| asked.starts_with("/v1/census/"));
    asked
}

const MAPPED: &str = "Lighter: 68% of longs, 71% of shorts";

#[test]
fn lighters_btc_is_mapped_with_how_much_of_it_is_known() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Linked>(),
        routes(census(), both),
    );
    app.wait_for(MAPPED).unwrap();
    assert_eq!(
        positions_asked(&network),
        ["/v1/census/lighterxyz/positions?market=1"]
    );
    assert!(app.shows("Longs $350.0K") && app.shows("Shorts $100.0K"));
    assert!(app.shows("$150.0K past -20%") && app.shows("$50.00K past +20%"));

    // The pointer reads the step under it, and the strip accounts for the
    // rest.
    app.hover("id:liquidation-map-xy").unwrap();
    app.wait_for("Running total").unwrap();
    app.hover("id:liquidation-map-covered-lighterxyz").unwrap();
    app.wait_until("the strip's tooltip", WAIT, |screen| {
        screen.texts().iter().any(|text| {
            text.contains(
                "Longs: $1.051M followed: $350.0K within 20%, $150.0K further away, $250.0K \
                 without a liquidation price, $300.0K whose price was not read, $1.250K in small \
                 positions.",
            )
        })
    })
    .unwrap();

    // Another range is another map of the same positions.
    app.press("label:Range").unwrap();
    app.press("role:option[±50%]").unwrap();
    app.wait_for("Longs $500.0K").unwrap();
    assert!(app.shows("$0 past -50%"));
    assert_eq!(positions_asked(&network).len(), 1);

    // A market sent to its color is mapped by its coin; what is not known
    // is a dash.
    app.press("label:send ETH").unwrap();
    app.wait_for("Lighter: 40% of longs, — of shorts").unwrap();
    assert!(app.shows("Longs $100.0K"));
    app.press("label:send SOL").unwrap();
    app.wait_until("nobody lists it", WAIT, |screen| {
        // In the strip, and in the middle of the plot.
        screen.count("text:Lighter doesn't list this market") == Ok(2)
    })
    .unwrap();
    assert!(!app.shows("Longs $100.0K"));

    // The bar's picker lists what is counted, the most open interest first.
    app.press("id:liquidation-map-asset").unwrap();
    app.wait_for("id:liquidation-map-pick-ETH").unwrap();
    app.press("id:liquidation-map-pick-BTC").unwrap();
    app.wait_for(MAPPED).unwrap();
}

#[test]
fn a_count_still_under_way_says_how_far_it_is() {
    let mut census = census();
    census["venues"][0]["state"] = json!("filling");
    let few = |_: &str, _: &str| {
        let mut few = lighter();
        few["coverage"] = json!({ "long": 0.34, "short": 0.3, "mappedLong": 0.2 });
        (200, few)
    };
    let (mut app, _network) = start(nsh_testing::windowed_root::<Alone>(), routes(census, few));
    app.wait_for("Lighter: Reading positions, 34% of longs so far")
        .unwrap();
    // What is there already shows.
    assert!(app.shows("Longs $350.0K"));
}

#[test]
fn old_positions_say_when_they_are_from() {
    let old = |_: &str, _: &str| {
        let read = 1_798_344_300_000.0;
        let held = [held(1, 4.0, Some(49_000.0), "price", read)];
        (200, reply(50_000.0, &held))
    };
    let (mut app, _network) = start(nsh_testing::windowed_root::<Alone>(), routes(census(), old));
    app.wait_for("Positions as of Dec 27 04:05.").unwrap();
    // How much is known is said all the same.
    assert!(app.shows(MAPPED));
}

/// A server that answers `status` and `code` to everything.
fn refusing(status: u16, code: &'static str) -> (Headless, Arc<StubNetwork>) {
    start(
        nsh_testing::windowed_root::<Alone>(),
        vec![(
            format!("GET {FERRIS}/*"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                answer(reply, status, &json!({ "code": code, "message": "no" }));
            })),
        )],
    )
}

#[test]
fn a_server_without_a_census_is_said_plainly() {
    for (status, code) in [(404, "NOT_FOUND"), (503, "CENSUS_OFF")] {
        let (mut app, _network) = refusing(status, code);
        app.wait_for(super::session::UNAVAILABLE).unwrap();
        app.wait(Duration::from_millis(50)).unwrap();
        assert!(app.shows("No positions to show."), "{code}");
        assert!(!app.shows("Loading positions…"), "{code}");
        assert!(!app.shows("Lighter: Loading…"), "{code}");
    }
}

#[test]
fn positions_that_do_not_come_say_why() {
    let failing = |_: &str, _: &str| (400, json!({ "code": "BROKEN", "message": "it broke" }));
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Alone>(),
        routes(census(), failing),
    );
    app.wait_for("Could not load Lighter's positions: it broke.")
        .unwrap();
    assert!(!app.shows("Longs $0"));
}

#[test]
fn the_picker_finds_a_coin_by_any_part_of_its_name() {
    let census = Census::read(&census()).unwrap();
    let assets = super::session::assets(&census, &["lighterxyz"]);
    let found = |typed: &str| {
        let found = super::session::found(&assets, typed);
        found.into_iter().map(|a| a.coin).collect::<Vec<_>>()
    };
    assert_eq!(found(""), ["BTC", "ETH"]);
    assert_eq!(found(" et "), ["ETH"]);
    assert!(found("doge").is_empty());
}

#[test]
fn the_registry_lists_the_map() {
    let kind = WidgetKind::from_id("liquidation-map").expect("it is registered");
    assert_eq!(kind.title(), "Liquidation Map");
    assert_eq!(kind.category(), Category::OrderFlow);
}

/// The census of both exchanges.
fn census_of_both() -> Value {
    let mut census = census();
    let venues = census["venues"].as_array_mut().unwrap();
    venues.push(json!({
        "exchange": "hyperliquid", "fetchedAt": now(), "stale": false, "state": "ready",
        "markets": [{ "market": "BTC", "base": "BTC", "markPrice": 49_900.0,
                      "openInterest": 1.26e9 }],
    }));
    census
}

fn of_both(exchange: &str, market: &str) -> (u16, Value) {
    match exchange {
        "hyperliquid" => (200, hyperliquid()),
        _ => both(exchange, market),
    }
}

const ON_HYPERLIQUID: &str = "Hyperliquid: 27% of longs, 29% of shorts";

#[test]
fn hyperliquid_stands_on_lighter_until_it_is_unchecked() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Whole>(),
        routes(census_of_both(), of_both),
    );
    app.wait_for(ON_HYPERLIQUID).unwrap();
    app.wait_for(MAPPED).unwrap();
    assert!(app.shows("Longs $399.9K") && app.shows("Shorts $199.8K"));
    let mut asked = positions_asked(&network);
    asked.sort();
    assert_eq!(
        asked,
        [
            "/v1/census/hyperliquid/positions?market=BTC",
            "/v1/census/lighterxyz/positions?market=1",
        ]
    );
    app.hover("id:liquidation-map-covered-hyperliquid").unwrap();
    app.wait_until("the note on cross margin", WAIT, |screen| {
        screen.texts().iter().any(|text| {
            text.contains("A cross-margin liquidation price moves with the wallet's other")
        })
    })
    .unwrap();

    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-map-settings").unwrap();
    app.press("id:liquidation-map-venue-hyperliquid").unwrap();
    app.wait_for_gone("id:liquidation-map-covered-hyperliquid", WAIT)
        .unwrap();
    assert!(!app.shows(ON_HYPERLIQUID) && app.shows(MAPPED));
    app.wait_for("Longs $350.0K").unwrap();
    assert!(app.shows("Shorts $100.0K"));
    // The one left cannot go, and the other comes back on top.
    app.press("id:liquidation-map-venue-hyperliquid").unwrap();
    app.wait_for(ON_HYPERLIQUID).unwrap();
}

/// A map of a market a builder runs on Hyperliquid.
#[component]
fn OfABuilder() -> impl IntoElement {
    let saved = json!({ "asset": "xyz:BTC" });
    workspace_of(WidgetKind::LiquidationMap, Some(saved))
}

#[test]
fn a_builders_market_is_not_taken_for_hyperliquids_own() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<OfABuilder>(),
        routes(census_of_both(), of_both),
    );
    // Another exchange has the coin all the same.
    app.wait_for(MAPPED).unwrap();
    app.wait_for("Hyperliquid: Builder markets aren't tracked")
        .unwrap();
    assert_eq!(
        positions_asked(&network),
        ["/v1/census/lighterxyz/positions?market=1"]
    );
}

/// A map, and a button that connects the wallet.
#[component]
fn Connected() -> impl IntoElement {
    let wallets = StandIn::new(Reach::Page, &["Rabby Wallet"]);
    let services = DataServices::provide_with(trade_bench::config(&wallets));
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::LiquidationMap);
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let wallet = services.wallet.clone();
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .role(AccessibilityRole::Button)
                .label("the wallet connects")
                .on_press(move || wallet.connect())
                .child(text("connect")),
        )
        .child(layout::workspace(workspace, picker))
}

#[test]
fn the_connected_wallets_own_liquidation_prices_are_marked() {
    let exchange = Exchange::new();
    let position = |coin: &str, liquidation: &str| {
        json!({ "type": "oneWay", "position": {
            "coin": coin, "szi": "0.1", "leverage": { "type": "cross", "value": 5 },
            "entryPx": "50000.0", "positionValue": "4990.0", "unrealizedPnl": "0.0",
            "returnOnEquity": "0.0", "liquidationPx": liquidation, "marginUsed": "998.0",
            "cumFunding": { "sinceOpen": "0.0" },
        } })
    };
    exchange.book.lock().unwrap().position = Some(position("BTC", "45210.0"));
    let mut routes = routes(census_of_both(), of_both);
    routes.extend(trade_bench::routes(&exchange));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Connected>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([(
        RENDEZVOUS.to_owned(),
        exchange.id.clone(),
    )]));
    config.network = Some(Arc::new(StubNetwork::new(routes)));
    let mut app = Headless::start(config).unwrap();

    let bars = "label:BTC liquidations by price, ±20%: Longs $399.9K, Shorts $199.8K";
    app.wait_for(bars).unwrap();
    app.press("label:the wallet connects").unwrap();
    app.wait_for(&format!("{bars}, Your long on Hyperliquid 45210.0"))
        .unwrap();
    // The setting takes it away.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-map-mine").unwrap();
    app.press("id:liquidation-map-mine").unwrap();
    app.wait_for(bars).unwrap();
}

#[test]
fn a_pinned_move_fills_what_it_takes_out() {
    let map = map(
        vec![
            stack("lighterxyz", &lighter(), Range::P20),
            stack("hyperliquid", &hyperliquid(), Range::P20),
        ],
        Range::P20,
    );
    // To 2% down: the first four steps, and who is liquidated just there.
    let pin = map.pin(long(3));
    assert!(near(pin.moved, -0.02));
    let effects = map.stacks.iter().map(|stack| {
        let price = stack.mark * (1.0 + pin.moved);
        let exits = &stack.long.exits;
        let made = cascade::run(pin.direction, exits, stack.mark, price, Book::Missing);
        (stack.exchange, made)
    });
    let pinned = Pinned {
        pin,
        effects: effects.collect(),
    };
    let figure = view::figure(&map, Some(&pinned));
    let marked = figure.markers.last().unwrap();
    assert_eq!(marked.label, "Pinned 49000.0");
    assert!(near(marked.x, 49_000.0));

    // Of each exchange what is taken out, then what stays.
    let (bars, _) = drawn(&figure);
    assert_eq!(bars.len(), 4);
    let sum = |bars: &Points, longs: bool| -> f64 {
        let side = bars.iter().filter(|(x, _)| (*x < 50_000.0) == longs);
        side.filter_map(|(_, height)| *height).sum()
    };
    let sums = |longs| [0, 1, 2, 3].map(|at| sum(&bars[at], longs));
    for (is, wanted) in sums(true)
        .into_iter()
        .zip([250_000.0, 100_000.0, 49_900.0, 0.0])
    {
        assert!(near(is, wanted), "{is} is not {wanted}");
    }
    for (is, wanted) in sums(false).into_iter().zip([0.0, 100_000.0, 0.0, 99_800.0]) {
        assert!(near(is, wanted), "{is} is not {wanted}");
    }
}

#[test]
fn a_cascade_reads_as_a_chain() {
    let read = |moved: f64, pin: f64, rounds: &[(f64, Option<f64>)], end: End| {
        let direction = if moved < 0.0 {
            Direction::Long
        } else {
            Direction::Short
        };
        let round = |(value, reached): &(f64, Option<f64>)| Round {
            value: *value,
            reached: *reached,
        };
        let made = Cascade {
            pin,
            rounds: rounds.iter().map(round).collect(),
            end,
            taken: 0,
            estimated: false,
        };
        view::chain(Pin { direction, moved }, &made)
    };
    let (first, second) = ((18e6, Some(48_150.0)), (2e6, Some(48_140.0)));
    assert_eq!(
        read(-0.02, 48_310.0, &[first, second], End::Stops),
        "To 48310.0 (-2%): $18.00M of longs forced out → selling reaches 48150.0 → $2.000M more \
         → stops at 48140.0"
    );
    assert_eq!(
        read(
            -0.02,
            48_310.0,
            &[first, second, (1e6, None)],
            End::BookEnds(47_100.0)
        ),
        "To 48310.0 (-2%): $18.00M of longs forced out → selling reaches 48150.0 → $3.000M more \
         in 2 rounds → book ends at 47100.0; further effect unknown"
    );
    assert_eq!(
        read(0.025, 50_000.0, &[(18e6, Some(50_010.0))], End::Stops),
        "To 50000.0 (+2.5%): $18.00M of shorts forced out → stops at 50010.0"
    );
    assert_eq!(
        read(0.005, 50_000.0, &[(18e6, None)], End::ShortOfPin(49_800.0)),
        "To 50000.0 (+0.5%): $18.00M of shorts forced out → book ends at 49800.0"
    );
    assert_eq!(
        read(-0.001, 49_950.0, &[], End::Stops),
        "To 49950.0 (-0.1%): no followed longs forced out"
    );
    // Where it gets to within a group of prices is not said as if it were
    // exact.
    let round = |value, reached| Round {
        value,
        reached: Some(reached),
    };
    let made = Cascade {
        pin: 45_000.0,
        rounds: vec![round(18e6, 44_210.0), round(2e6, 44_100.0)],
        end: End::Stops,
        taken: 0,
        estimated: true,
    };
    let pin = Pin {
        direction: Direction::Long,
        moved: -0.1,
    };
    assert_eq!(
        view::chain(pin, &made),
        "To 45000.0 (-10%): $18.00M of longs forced out → selling reaches about 44210.0 → \
         $2.000M more → stops at about 44100.0"
    );
}

/// [`routes`] with the catalogs of the two exchanges that have books, and
/// Lighter's.
fn routes_with_books(
    census: Value,
    positions: impl Fn(&str, &str) -> (u16, Value) + Send + Sync + 'static,
) -> Routes {
    let supported = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
        "mode": "websocket",
    });
    let exchange = |id: &str| {
        json!({ "exchange": id, "features": {
            "fetchMarkets": supported, "fetchOrderBook": supported,
            "realtime": { "orderbook": supported },
        } })
    };
    let capabilities = json!({ "exchanges": [exchange("lighterxyz"), exchange("hyperliquid")] });
    let mut routes = routes(census, positions);
    routes.push((
        format!("GET {FERRIS}/v1/capabilities"),
        StubRoute::Handler(Arc::new(move |_, reply| answer(reply, 200, &capabilities))),
    ));
    routes.push((
        format!("POST {FERRIS}/v1/*"),
        StubRoute::Handler(Arc::new(|request, reply| {
            let body = trade_bench::body_of(&request);
            let native = if body["exchange"] == "lighterxyz" {
                "1"
            } else {
                "BTC"
            };
            let answers = match route_of(&request).0.as_str() {
                "/v1/fetchMarkets" => json!([{
                    "exchange": body["exchange"], "symbol": "BTC/USDC", "base": "BTC",
                    "quote": "USDC", "type": "perp", "active": true, "settle": "USDC",
                    "marketId": format!("perp:{native}"), "exchangeMarketId": native,
                    "info": { "exchangeSymbol": "BTC" },
                }]),
                "/v1/fetchOrderBook" => json!({
                    "bids": [[49_900.0, 5.0], [49_700.0, 3.0], [49_600.0, 3.0]],
                    "asks": [[50_010.0, 5.0], [50_300.0, 3.0]],
                    "timestamp": now(), "amountUnit": "base",
                }),
                _ => json!([]),
            };
            answer(reply, 200, &answers);
        })),
    ));
    routes
}

/// The books asked for: whose, and in how many figures.
fn books(network: &StubNetwork) -> Vec<String> {
    let requests = network.requests();
    let books = requests
        .iter()
        .filter(|request| request.url.ends_with("/v1/fetchOrderBook"))
        .map(trade_bench::body_of);
    let mut books: Vec<String> = books
        .map(|body| format!("{} {}", body["exchange"], body["params"]["nSigFigs"]))
        .collect();
    books.sort();
    books
}

#[test]
fn a_press_pins_a_move_and_escape_or_a_second_press_lets_go_of_it() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Whole>(),
        routes_with_books(census_of_both(), of_both),
    );
    app.wait_for(MAPPED).unwrap();
    app.wait_for(ON_HYPERLIQUID).unwrap();
    assert!(books(&network).is_empty());

    // In the middle of the plot: the step beside the mark, where a long of
    // Lighter's is due. It is sold below the bid the price has fallen past.
    let press = |app: &mut Headless| {
        let still = Point::new(px(0.0), px(0.0));
        app.drag("id:liquidation-map-xy", still, DragOptions::default())
            .unwrap();
    };
    press(&mut app);
    const LIGHTER: &str = "To 49750.0 (-0.5%): $50.00K of longs forced out → stops at 49700.0";
    app.wait_for(LIGHTER).unwrap();
    assert!(app.shows("To 49650.5 (-0.5%): no followed longs forced out"));
    // How much is known is still said.
    assert!(app.shows(MAPPED));
    // Hyperliquid's few levels go on in three figures, whose 20 groups reach
    // twice as far as the move.
    app.wait(Duration::from_millis(700)).unwrap();
    assert_eq!(
        books(&network),
        [
            r#""hyperliquid" 3"#,
            r#""hyperliquid" null"#,
            r#""lighterxyz" null"#,
        ]
    );

    app.press_key("Escape").unwrap();
    app.wait_for_gone(LIGHTER, WAIT).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    press(&mut app);
    app.wait_for(LIGHTER).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    press(&mut app);
    app.wait_for_gone(LIGHTER, WAIT).unwrap();

    // Another coin's prices are not this one's.
    app.wait(Duration::from_millis(600)).unwrap();
    press(&mut app);
    app.wait_for(LIGHTER).unwrap();
    app.press("id:liquidation-map-asset").unwrap();
    app.wait_for("id:liquidation-map-pick-ETH").unwrap();
    app.press("id:liquidation-map-pick-ETH").unwrap();
    app.wait_for("Lighter: 40% of longs, — of shorts").unwrap();
    app.wait_until("nothing is pinned", WAIT, |screen| {
        screen.count("id:liquidation-map-effect-lighterxyz") == Ok(0)
    })
    .unwrap();
}

/// How the strip says that all of Jupiter is known.
const ON_JUPITER: &str = "Jupiter: 100% of longs and shorts";

/// The census of the exchanges shown at first, and of Jupiter.
fn census_of_three() -> Value {
    let mut census = census_of_both();
    let venues = census["venues"].as_array_mut().unwrap();
    venues.push(json!({
        "exchange": "jupiter", "source": "Jupiter", "fetchedAt": now(), "stale": false,
        "state": "ready",
        "markets": [{ "market": "BTC", "base": "BTC", "markPrice": 50_000.0,
                      "openInterest": 47e6 }],
    }));
    census
}

/// A long of Jupiter's beside the mark, and a short further off.
fn of_three(exchange: &str, market: &str) -> (u16, Value) {
    if exchange != "jupiter" {
        return of_both(exchange, market);
    }
    let mut positions = reply(
        50_000.0,
        &[
            held(1, 2.0, Some(49_800.0), "price", now()),
            held(2, -1.0, Some(52_000.0), "price", now()),
        ],
    );
    positions["coverage"] =
        json!({ "long": 1.0, "short": 1.0, "mappedLong": 1.0, "mappedShort": 1.0 });
    (200, positions)
}

#[test]
fn jupiter_is_left_out_until_it_is_checked_and_then_kept() {
    let shown = |saved: Value| LiquidationMapSettings::from(saved);
    assert_eq!(shown(json!({})).venues(), ["lighterxyz", "hyperliquid"]);
    let checked = shown(json!({})).toggled("jupiter");
    let saved = serde_json::to_value(&checked).unwrap();
    assert_eq!(
        saved,
        json!({ "venues": ["lighterxyz", "hyperliquid", "jupiter"] })
    );
    assert_eq!(shown(saved).venues(), checked.venues());
    assert_eq!(
        serde_json::to_value(checked.toggled("jupiter")).unwrap(),
        json!({})
    );
}

#[test]
fn jupiter_checked_adds_its_bars_and_a_move_of_its_price_has_no_effect() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Whole>(),
        routes_with_books(census_of_three(), of_three),
    );
    app.wait_for(ON_HYPERLIQUID).unwrap();
    app.wait_for("Longs $399.9K").unwrap();
    assert!(!app.shows(ON_JUPITER));
    let asks_jupiter = |network: &StubNetwork| {
        let asked = positions_asked(network);
        asked.iter().any(|path| path.contains("jupiter"))
    };
    assert!(!asks_jupiter(&network));

    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-map-venue-jupiter").unwrap();
    app.press("id:liquidation-map-venue-jupiter").unwrap();
    app.wait_for(ON_JUPITER).unwrap();
    app.wait_for("Longs $499.9K").unwrap();
    assert!(app.shows("Shorts $249.8K") && asks_jupiter(&network));
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:liquidation-map-settings", WAIT)
        .unwrap();

    let still = Point::new(px(0.0), px(0.0));
    app.drag("id:liquidation-map-xy", still, DragOptions::default())
        .unwrap();
    app.wait_for(
        "To 49750.0 (-0.5%): $100.0K of longs forced out → closed against its pool, no price \
         effect",
    )
    .unwrap();
    app.wait_for("To 49750.0 (-0.5%): $50.00K of longs forced out → stops at 49700.0")
        .unwrap();
    app.wait(Duration::from_millis(700)).unwrap();
    assert!(books(&network).iter().all(|book| !book.contains("jupiter")));
    app.hover("id:liquidation-map-effect-jupiter").unwrap();
    app.wait_until("why its price stays", WAIT, |screen| {
        let texts = screen.texts();
        texts
            .iter()
            .any(|text| text.contains("Jupiter has no order book"))
    })
    .unwrap();
}

/// A map with Jupiter checked.
#[component]
fn WithJupiter() -> impl IntoElement {
    let shown = json!({ "venues": ["lighterxyz", "jupiter"] });
    workspace_of(WidgetKind::LiquidationMap, Some(shown))
}

#[test]
fn a_server_that_does_not_count_jupiter_offers_none_and_says_so_where_it_is_checked() {
    let (mut app, _) = start(
        nsh_testing::windowed_root::<Whole>(),
        routes(census_of_both(), of_both),
    );
    app.wait_for(ON_HYPERLIQUID).unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-map-venue-hyperliquid")
        .unwrap();
    assert!(!app.shows("id:liquidation-map-venue-jupiter"));

    let (mut app, _) = start(
        nsh_testing::windowed_root::<WithJupiter>(),
        routes(census_of_both(), of_both),
    );
    app.wait_for(MAPPED).unwrap();
    app.wait_until("Jupiter is said not to be counted", WAIT, |screen| {
        let texts = screen.texts();
        texts
            .iter()
            .any(|text| text.starts_with("Jupiter: ") && text.contains("not"))
    })
    .unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-map-venue-jupiter").unwrap();
}
