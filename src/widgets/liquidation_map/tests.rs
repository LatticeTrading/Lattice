use std::{sync::Arc, time::Duration};

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubNetwork, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    settings::{LiquidationMapSettings, Range},
    tally::{Map, Mine, Place, Side, Stack},
    view,
};
use crate::{
    data::{
        ferris::{
            MarketSelection,
            census::{Census, Positions},
        },
        portfolio::Direction,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind,
        common::{
            ferris_bench::{FERRIS, Routes, answer, asked, services, start, workspace_of},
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

    let saved = json!({ "asset": "ETH", "range": "50", "showMine": false, "linkColor": "red" });
    let settings = LiquidationMapSettings::from(saved.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);

    let damaged = json!({
        "asset": 7, "range": "21", "showMine": "no", "venues": ["bybit", 3], "linkColor": "teal",
    });
    assert_eq!(LiquidationMapSettings::from(damaged), defaults);
    assert_eq!(LiquidationMapSettings::from(json!("BTC")), defaults);
    assert_eq!(
        settings.with_asset("  "),
        defaults
            .with_range(Range::P50)
            .with_mine(false)
            .with_link(Some(LinkColor::Red))
    );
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

/// The bars and lines of `figure`: where each is across, and how high.
type Points = Vec<(f64, Option<f64>)>;

fn drawn(figure: &Figure) -> (Vec<Points>, Vec<Points>) {
    let mut bars = Vec::new();
    let mut lines = Vec::new();
    for layer in &figure.layers {
        match layer {
            Layer::Bars(drawn) => bars.push(drawn.points.clone()),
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
    let figure = view::figure(&map);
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
    let figure = view::figure(&self::map(
        vec![stack("lighterxyz", &nothing, Range::P5)],
        Range::P5,
    ));
    assert_eq!(drawn(&figure).1.len(), 0);
    assert_eq!(figure.up.ends, Ends::Fixed(0.0, 1e6));
    assert!(
        view::figure(&self::map(Vec::new(), Range::P5))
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
                let (path, query) = crate::widgets::common::ferris_bench::route_of(&request);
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
