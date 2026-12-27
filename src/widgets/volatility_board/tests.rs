//! The Volatility Board's tests: what its settings save, what its plots draw
//! of a chain, and the widget over a stubbed Ferris.

use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_engine::HttpRequest;
use nsh_testing::{Headless, StubNetwork, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    curves::{Smile, points_text, range_text, smiling, term},
    session::{UNCOVERED, lines_of},
    settings::{Across, BoardSettings, MOST, Measure, Shows},
};
use crate::{
    data::ferris::{
        MarketSelection,
        options::{OptionsChain, VolatilityDay},
    },
    layout,
    link::LinkColor,
    widgets::{
        WidgetKind,
        common::{
            ferris_bench::{FERRIS, Routes, answer, asked, start, workspace, workspace_of},
            options::UNSERVED,
            plot::Range,
            xy_plot::{Gaps, Layer, Line},
        },
    },
};

const DAY: f64 = 86_400_000.0;
/// When the chain was read, and its expiries: 2, 12, 33 and 61 days on.
const NOW: f64 = 1_798_344_466_107.0;
const JANUARY: u64 = 1_801_209_600_000;
const EXPIRIES: [(u64, f64); 4] = [
    (1_798_531_200_000, 2.16),
    (1_799_395_200_000, 12.16),
    (JANUARY, 33.16),
    (1_803_628_800_000, 61.16),
];

/// Deribit's BTC, whose expiry in 12 days has no volatility at the money,
/// with three strikes an expiry: a call and a put at each.
fn chain() -> Value {
    let expiry = |(at, days): (u64, f64)| {
        let atm = match days {
            12.16 => Value::Null,
            33.16 => json!(58.81),
            _ => json!(50.0 + days / 10.0),
        };
        json!({
            "expiry": at, "days": days, "forward": 49493.55, "atmIv": atm, "call25Iv": 55.68,
            "put25Iv": 63.94, "riskReversal25": -8.26, "butterfly25": 1.0,
            "range1Sd": [41453, 59093], "maxPain": 52000, "callOpenInterest": 46157.6,
            "putOpenInterest": 38129.3, "volume24h": 223.5
        })
    };
    let strikes = [
        (45_000, 63.0, 0.75),
        (50_000, 58.44, 0.51),
        (55_000, 56.0, 0.25),
    ];
    let contracts = EXPIRIES.iter().flat_map(|(at, _)| {
        strikes.iter().flat_map(move |(strike, vol, delta)| {
            [
                json!([
                    format!("{at}-{strike}-C"),
                    at,
                    strike,
                    "C",
                    vol,
                    3242.22,
                    delta
                ]),
                json!([
                    format!("{at}-{strike}-P"),
                    at,
                    strike,
                    "P",
                    vol + 0.5,
                    100.0,
                    delta - 1.0
                ]),
            ]
        })
    });
    json!({
        "source": "Deribit", "sourceUrl": "https://www.deribit.com", "fetchedAt": NOW,
        "stale": false, "venue": "deribit", "underlying": "BTC", "coin": "BTC", "settle": "BTC",
        "quote": "USD", "indexPrice": 49362.57, "openInterestAt": null,
        "expiries": EXPIRIES.map(expiry),
        "columns": ["id", "expiry", "strike", "type", "markIv", "mark", "delta"],
        "contracts": contracts.collect::<Vec<_>>(),
    })
}

fn read(reply: &Value) -> OptionsChain {
    OptionsChain::read(reply).unwrap()
}

fn line(layer: &Layer) -> &Line {
    match layer {
        Layer::Line(line) => line,
        other => panic!("a line: {other:?}"),
    }
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &BoardSettings| serde_json::to_value(settings).unwrap();
    let defaults = BoardSettings::from(json!({}));
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        (defaults.shows(), defaults.measure(), defaults.across()),
        (Shows::Term, Measure::Atm, Across::Strike)
    );
    assert_eq!((defaults.range(), defaults.expiries()), (Range::Year, None));
    let chosen = json!({
        "venue": "bybit", "underlying": "ETH", "view": "smile", "measure": "rr",
        "smileExpiries": [JANUARY], "smileAxis": "delta", "range": "all", "linkColor": "red",
    });
    let read = BoardSettings::from(chosen.clone());
    assert_eq!(saved(&read), chosen);

    // A market of the color changes the coin alone.
    let sent = read.with_linked_market(MarketSelection::bybit_btc_usdt());
    assert_eq!(sent.pick().underlying(), "BTC");
    assert_eq!(saved(&sent)["venue"], "bybit");
    assert_eq!(
        (sent.shows(), sent.link()),
        (Shows::Smile, Some(LinkColor::Red))
    );

    let odd = json!({
        "venue": 1, "view": "surface", "measure": "vega", "smileExpiries": ["soon"],
        "smileAxis": 5, "range": "2y", "linkColor": "teal",
    });
    assert_eq!(saved(&BoardSettings::from(odd)), json!({}));
    let many = BoardSettings::from(json!({ "smileExpiries": [9, 8, 7, 6, 5, 4, 3, 3] }));
    assert_eq!(many.expiries().map(<[u64]>::len), Some(MOST));
}

#[test]
fn the_term_structure_has_58_81_at_33_days_and_a_gap_where_there_is_none() {
    let chain = read(&chain());
    let figure = term(&chain.expiries, Measure::Atm);
    let points = &line(&figure.layers[0]).points;
    assert_eq!(points[2], (33.16, Some(58.81)));
    assert_eq!(points[1], (12.16, None));
    assert_eq!(line(&figure.layers[0]).gaps, Gaps::Left);
    let Layer::Dots(dots) = &figure.layers[1] else {
        panic!("dots");
    };
    let days: Vec<f64> = dots.iter().map(|dot| dot.x).collect();
    assert_eq!(days, [2.16, 33.16, 61.16]);

    let skew = term(&chain.expiries, Measure::RiskReversal);
    assert_eq!(line(&skew.layers[0]).points[2], (33.16, Some(-8.26)));
    assert_eq!((skew.up.written)(-8.26), "-8.26");
    assert_eq!(points_text(1.0), "+1.00");
    assert_eq!(points_text(-0.001), "0.00");
    assert_eq!(range_text(Some((41_453.0, 59_093.0))), "41,453 – 59,093");
    assert_eq!(range_text(None), "—");
}

#[test]
fn a_smile_is_of_the_first_expiries_a_week_away_until_some_are_picked() {
    let chain = read(&chain());
    let days = |picked: Option<&[u64]>| -> Vec<f64> {
        let shown = smiling(&chain, picked);
        shown.iter().map(|expiry| expiry.days).collect()
    };
    assert_eq!(days(None), [12.16, 33.16, 61.16]);
    assert_eq!(days(Some(&[JANUARY])), [33.16]);
    // One that expired goes; when all did, it is as if none was picked.
    assert_eq!(days(Some(&[1_000, JANUARY])), [33.16]);
    assert_eq!(days(Some(&[1_000])), [12.16, 33.16, 61.16]);
}

#[test]
fn a_smile_takes_the_option_out_of_the_money_at_each_strike() {
    let mut reply = chain();
    let find = |reply: &Value, id: String| {
        let rows = reply["contracts"].as_array().unwrap();
        rows.iter().position(|row| row[0] == id.as_str()).unwrap()
    };
    let smile = |reply: &Value, across| {
        let chain = read(reply);
        let january = chain.expiry(JANUARY as f64).unwrap();
        let smile = Smile::of(&chain, &[january], across);
        let points = line(&smile.figure.layers[0]).points.clone();
        let title = smile.read(&chain, 0, 0).title;
        (points, title)
    };
    // Under the forward the put, over it the call.
    let (points, title) = smile(&reply, Across::Strike);
    let strikes = [
        (45_000.0, Some(63.5)),
        (50_000.0, Some(58.44)),
        (55_000.0, Some(56.0)),
    ];
    assert_eq!(points, strikes);
    assert_eq!(title, "29 Jan 27 · 45,000 put");
    // By delta the puts are at the left, as their strikes are.
    let (points, _) = smile(&reply, Across::Delta);
    let places: Vec<f64> = points.iter().map(|(x, _)| *x).collect();
    assert_eq!(places, [0.25, 0.49, 0.75]);

    // The other option's volatility where that one has none; none of either
    // is a gap.
    let put = find(&reply, format!("{JANUARY}-45000-P"));
    reply["contracts"][put][4] = Value::Null;
    let call = find(&reply, format!("{JANUARY}-50000-C"));
    reply["contracts"][call][4] = Value::Null;
    reply["contracts"][call + 1][4] = Value::Null;
    // One with hardly a chance left is out.
    let far = find(&reply, format!("{JANUARY}-55000-C"));
    reply["contracts"][far][6] = json!(0.004);
    let (points, title) = smile(&reply, Across::Strike);
    assert_eq!(points, [(45_000.0, Some(63.0)), (50_000.0, None)]);
    assert_eq!(title, "29 Jan 27 · 45,000 call");
}

#[test]
fn a_history_is_cut_to_its_range_and_keeps_what_is_missing() {
    let day = |at: f64, dvol, realized| VolatilityDay {
        time_ms: at * DAY,
        dvol,
        realized,
    };
    let days = [
        day(0.0, Some(95.0), None),
        day(100.0, Some(70.0), Some(80.0)),
        day(101.0, None, Some(81.0)),
        day(102.0, Some(61.64), Some(84.35)),
    ];
    let lines = |range| {
        let lines = lines_of(&days, range);
        let dvol: Vec<f64> = lines.dvol.0.iter().map(|bar| bar.close).collect();
        (dvol, lines.realized.0.as_ref().clone())
    };
    assert_eq!(
        lines(Range::Month),
        (vec![70.0, 61.64], vec![Some(80.0), Some(84.35)])
    );
    assert_eq!(lines(Range::All).1, [None, Some(80.0), Some(84.35)]);
    assert!(lines_of(&[], Range::All).dvol.0.is_empty());
}

/// Ferris with Deribit's BTC and ETH and Bybit's DOGE, all with one chain's
/// figures, and a history.
fn routes() -> Routes {
    let list = json!({ "fetchedAt": NOW, "stale": false, "venues": [
        { "venue": "deribit", "name": "Deribit", "underlyings": [
            { "id": "BTC", "coin": "BTC", "settle": "BTC", "quote": "USD" },
            { "id": "ETH", "coin": "ETH", "settle": "ETH", "quote": "USD" } ] },
        { "venue": "bybit", "name": "Bybit", "underlyings": [
            { "id": "DOGE", "coin": "DOGE", "settle": "USDT", "quote": "USDT" } ] },
    ] });
    let history = json!({
        "source": "Deribit", "sourceUrl": "https://www.deribit.com", "fetchedAt": NOW,
        "stale": false, "coin": "BTC", "realizedWindowDays": 30,
        "columns": ["time", "dvol", "realized"],
        "history": [[NOW - 2.0 * DAY, 95.04, null], [NOW - DAY, 61.64, 84.35]],
    });
    let gives = |body: Value| {
        StubRoute::Handler(Arc::new(move |_: HttpRequest, to: StubReply| {
            answer(to, 200, &body);
        }))
    };
    let of = |venue: &'static str, coin: &'static str| {
        let mut body = chain();
        body["venue"] = json!(venue);
        body["underlying"] = json!(coin);
        body["coin"] = json!(coin);
        (
            format!("GET {FERRIS}/v1/options/{venue}/{coin}*"),
            gives(body),
        )
    };
    vec![
        of("deribit", "BTC"),
        of("deribit", "ETH"),
        of("bybit", "DOGE"),
        (format!("GET {FERRIS}/v1/options"), gives(list)),
        (format!("GET {FERRIS}/v1/volatility/*"), gives(history)),
    ]
}

fn last(network: &StubNetwork, path: &str) -> String {
    let mut asked = asked(network);
    asked.retain(|route| route.starts_with(path));
    asked.pop().unwrap_or_default()
}

#[component]
fn Default() -> impl IntoElement {
    workspace_of(WidgetKind::VolatilityBoard, None)
}

#[component]
fn Doge() -> impl IntoElement {
    let doge = json!({ "underlying": "DOGE", "view": "history" });
    workspace_of(WidgetKind::VolatilityBoard, Some(doge))
}

/// The board, and a button that sends it ether.
#[component]
fn Sent() -> impl IntoElement {
    workspace(|workspace| {
        layout::spawn(workspace, WidgetKind::VolatilityBoard);
        let ether = MarketSelection {
            symbol: "ETH/USDT".into(),
            base: "ETH".into(),
            ..MarketSelection::bybit_btc_usdt()
        };
        layout::link_market(workspace, LinkColor::DEFAULT, &ether, None);
    })
}

/// Picks `choice` in the select or the menu called `name`.
fn pick(app: &mut Headless, name: &str, choice: &str) {
    app.press(&format!("label:{name}")).unwrap();
    app.press(choice).unwrap();
}

#[test]
fn the_three_views_show_what_each_asks_for() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Default>(), routes());
    app.wait_for("58.81%").unwrap();
    for shown in [
        "33",
        "49,494",
        "-8.26",
        "+1.00",
        "41,453 – 59,093",
        "—",
        "29 Jan 27",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    // The expiries alone, until the smile needs the contracts.
    let options = "/v1/options/deribit/";
    assert_eq!(
        last(&network, options),
        "/v1/options/deribit/BTC?contracts=false"
    );
    // A title plots its column.
    app.press("label:Plot 25Δ risk reversal").unwrap();
    app.wait_for("label:25Δ risk reversal by expiry").unwrap();

    pick(&mut app, "View", "role:option[Smile]");
    app.wait_for("3 expiries").unwrap();
    app.wait_until("the contracts", WAIT, |_| {
        last(&network, options) == "/v1/options/deribit/BTC"
    })
    .unwrap();
    app.press("id:volatility-board-expiries").unwrap();
    app.wait_for("29 Jan 27 · 33d").unwrap();
    app.press(&format!("id:volatility-board-expiry-{JANUARY}"))
        .unwrap();
    app.wait_for("2 expiries").unwrap();
    app.press_key("Escape").unwrap();

    pick(&mut app, "View", "role:option[History]");
    app.wait_for("id:volatility-board-dvol >> text:61.64%")
        .unwrap();
    assert!(app.shows("84.35%") && app.shows("-22.71"));
    assert_eq!(last(&network, "/v1/volatility/"), "/v1/volatility/BTC");
}

#[test]
fn a_coin_without_the_index_is_said_and_deribit_credited() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Doge>(), routes());
    app.wait_for(UNCOVERED).unwrap();
    app.wait_for("label:Open Deribit").unwrap();
    app.wait_for("Bybit DOGE").unwrap();
    assert_eq!(last(&network, "/v1/volatility/"), "");
    assert_eq!(last(&network, "/v1/options/"), "");
}

#[test]
fn a_market_sent_to_its_color_shows_its_coin() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Sent>(), routes());
    app.wait_for("58.81%").unwrap();
    assert!(app.shows("Deribit ETH"));
    assert_eq!(
        last(&network, "/v1/options/deribit/"),
        "/v1/options/deribit/ETH?contracts=false"
    );
}

#[test]
fn a_server_without_options_is_said_so_in_every_view() {
    let missing = || {
        let route = StubRoute::Handler(Arc::new(|_: HttpRequest, to: StubReply| {
            answer(to, 404, &json!({ "detail": "Not Found" }));
        }));
        vec![(format!("{FERRIS}/*"), route)]
    };
    let (mut app, _) = start(nsh_testing::windowed_root::<Default>(), missing());
    app.wait_for(UNSERVED).unwrap();
    pick(&mut app, "View", "role:option[Smile]");
    app.wait_for(UNSERVED).unwrap();
    pick(&mut app, "View", "role:option[History]");
    app.wait_for(UNSERVED).unwrap();
}
