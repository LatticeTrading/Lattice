use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    chart::{Chart, Input, Look, Trouble, averaged, sampled},
    picker::choices,
    session::{UNSERVED, makeup, spelled},
    settings::{DataChartSettings, PRICE, Scale, Side, Smooth},
    view::values_of,
};
use crate::{
    data::ferris::{
        MarketSelection,
        series::{SeriesCatalog, SeriesHistory, SeriesPoint, SeriesStep, SeriesUnit},
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        WidgetKind, WidgetSettings,
        common::{
            ferris_bench::{
                FERRIS, Routes, answer, asked, member, reads, route_of, services, start,
                workspace_of,
            },
            figures::Sign,
            plot::{Figures, Mode, Prices, Range, Scene, Style, Viewport, polyline},
        },
        picker::Picker,
    },
};

const DAY: f64 = 86_400_000.0;
const LOOK: Look = Look {
    range: Range::All,
    scale: Scale::Values,
    style: Style::Line,
};

fn ids(settings: &DataChartSettings) -> Vec<String> {
    let lines = settings.lines().into_iter();
    lines.map(|line| line.id).collect()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &DataChartSettings| serde_json::to_value(settings).unwrap();
    let defaults = DataChartSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(ids(&defaults), [PRICE, "stablecoins.supply"]);
    assert_eq!(defaults.link(), Some(LinkColor::Blue));
    let written = json!({
        "lines": [{ "id": "price" }, { "id": "stablecoins.supply", "smooth": "raw" }],
        "range": "1y", "scale": "values", "style": "line", "showGrid": true,
        "linkColor": "blue",
    });
    assert_eq!(DataChartSettings::from(written), defaults);

    let whole = json!({
        "lines": [{ "id": "asset.*.revenue", "axis": "left", "smooth": "7d" }, { "id": "price" }],
        "range": "all", "scale": "change", "style": "area", "showGrid": false, "linkColor": "",
    });
    let settings = DataChartSettings::from(whole.clone());
    assert_eq!(saved(&settings), whole);
    assert_eq!(settings.lines()[0].axis, Some(Side::Left));
    assert_eq!(settings.lines()[0].smooth(), Smooth::Week);

    // A line of no name, twice the same and more than there is room for.
    let crowded = DataChartSettings::from(json!({
        "lines": [{ "id": " A.B " }, { "id": "a.b" }, 7, { "id": "" }, { "id": "c" },
                  { "id": "d", "axis": "up", "smooth": 3 }, { "id": "e" }, { "id": "f" }],
        "range": "5y", "scale": 1, "style": null,
    }));
    assert_eq!(ids(&crowded), ["a.b", "c", "d", "e"]);
    assert_eq!(
        (crowded.range(), crowded.scale()),
        (Range::Year, Scale::Values)
    );
    assert_eq!(DataChartSettings::from(json!({ "lines": [] })), defaults);
    assert_eq!(DataChartSettings::from(json!("chart")), defaults);

    // The lines' controls; a full chart takes no more, and one line stays.
    assert_eq!(crowded.clone().adding("g"), crowded);
    assert_eq!(ids(&crowded.clone().raising("d")), ["a.b", "d", "c", "e"]);
    assert_eq!(crowded.clone().raising("a.b"), crowded);
    let one = crowded.without("a.b").without("c").without("d");
    assert_eq!(ids(&one), ["e"]);
    assert!(!one.uses_market());
    assert_eq!(one.clone().without("e"), one);
    let changed = one.clone().with_axis("e", Some(Side::Left));
    assert_ne!(changed, one);
    assert_eq!(changed.with_axis("e", None), one);
}

#[test]
fn a_market_sent_to_it_changes_the_market_and_keeps_the_lines() {
    let mut other = MarketSelection::bybit_btc_usdt();
    other.base = "DOGE".to_owned();
    let settings = DataChartSettings::default()
        .adding("asset.*.revenue")
        .adding("asset.sol.fees");
    let sent = settings.clone().with_linked_market(other);
    assert_eq!(sent.market().base, "DOGE");
    assert_eq!(sent.lines(), settings.lines());
}

fn points(values: &[(f64, f64)]) -> Vec<SeriesPoint> {
    let points = values.iter().map(|(day, value)| SeriesPoint {
        time_ms: day * DAY,
        value: *value,
    });
    points.collect()
}

/// A line in `unit` through `values`, a day and a value each.
fn input(id: &str, unit: SeriesUnit, values: &[(f64, f64)]) -> Input {
    Input {
        unit,
        points: Rc::new(points(values)),
        trouble: None,
        ..Input::missing(id, id.to_uppercase(), Trouble::Loading)
    }
}

#[test]
fn a_weekly_line_holds_its_value_until_the_next_and_stops_at_its_last() {
    let weekly = points(&[(3.0, 1.0), (10.0, 2.0), (17.0, 3.0)]);
    let held = sampled(&weekly, 0, 20, DAY);
    assert_eq!(held[..3], [None; 3]);
    assert_eq!(held[3..10], [Some(1.0); 7]);
    assert_eq!(held[10..17], [Some(2.0); 7]);
    assert_eq!(held[17..], [Some(3.0), None, None]);
    // A chart that begins within a week begins with that week's.
    assert_eq!(
        sampled(&weekly, 8, 3, DAY),
        [Some(1.0), Some(1.0), Some(2.0)]
    );
    // Of several in one slot the newest counts.
    let hourly = points(&[(0.0, 1.0), (0.5, 2.0), (1.2, 3.0)]);
    assert_eq!(sampled(&hourly, 0, 2, DAY), [Some(2.0), Some(3.0)]);
    assert_eq!(sampled(&[], 0, 2, DAY), [None, None]);

    // Drawn beside a daily price, it is a level a week, on its own scale.
    let price: Vec<(f64, f64)> = (0..20).map(|day| (f64::from(day), 100.0)).collect();
    let mut lines = [
        input(PRICE, SeriesUnit::Price, &price),
        input(
            "weekly",
            SeriesUnit::Usd,
            &[(3.0, 1.0), (10.0, 2.0), (17.0, 3.0)],
        ),
    ];
    lines[1].step = SeriesStep::Week;
    let chart = Chart::of(&lines, LOOK, 20.0 * DAY);
    assert_eq!(*chart.lines[1].drawn, held);
    let view = Viewport::showing(20.0);
    let scene = Scene::build(&chart.bars, &view, Mode::Line, 400.0, 100.0);
    let left = chart.left_scales(&scene);
    let drawn = polyline(&scene, left[0], &chart.lines[1].drawn);
    assert_eq!(drawn.len(), 15);
    let levels: Vec<f32> = drawn.iter().map(|(_, y)| *y).collect();
    assert!(levels[..7].windows(2).all(|pair| pair[0] == pair[1]));
    assert!(levels[6] > levels[7] && levels[13] > levels[14]);
}

#[test]
fn a_mean_begins_once_it_has_its_days() {
    let daily: Vec<(f64, f64)> = (0..10)
        .map(|day| (f64::from(day), f64::from(day)))
        .collect();
    let mean = averaged(&points(&daily), Smooth::Week);
    let read: Vec<(f64, f64)> = mean
        .iter()
        .map(|point| (point.time_ms / DAY, point.value))
        .collect();
    assert_eq!(read, [(6.0, 3.0), (7.0, 4.0), (8.0, 5.0), (9.0, 6.0)]);
    assert!(averaged(&points(&daily), Smooth::Month).is_empty());
    // Of points a week apart, a week's mean is each.
    let weekly = points(&[(0.0, 1.0), (7.0, 5.0), (14.0, 3.0)]);
    let mean = averaged(&weekly, Smooth::Week);
    assert_eq!(mean, weekly[1..]);

    let mut short = input("short", SeriesUnit::Usd, &daily);
    short.smooth = Smooth::Month;
    short.points = Rc::default();
    let chart = Chart::of(&[short], LOOK, 10.0 * DAY);
    let why = Trouble::None("Fewer than 30 days of it".to_owned());
    assert_eq!((chart.own, &chart.lines[0].trouble), (None, &Some(why)));
}

#[test]
fn lines_share_an_axis_by_their_unit_and_a_price_by_its_coin() {
    let days: Vec<(f64, f64)> = (0..5).map(|day| (f64::from(day), 10.0)).collect();
    let of = |id: &str, unit, coin: &str| Input {
        coin: Some(coin.to_owned()),
        ..input(id, unit, &days)
    };
    let sides = |lines: &[Input]| {
        let chart = Chart::of(lines, LOOK, 5.0 * DAY);
        let lines = chart.lines.iter();
        let sides: Vec<_> = lines.map(|line| (line.side, line.scale)).collect();
        (sides, chart.own, chart.scales)
    };
    let (right, left) = ((Side::Right, 0), |scale| (Side::Left, scale));
    let price = of(PRICE, SeriesUnit::Price, "btc");
    let realized = of("a", SeriesUnit::Price, "btc");
    let (supply, revenue) = (
        of("b", SeriesUnit::Usd, "x"),
        of("c", SeriesUnit::Usd, "btc"),
    );
    let mood = of("d", SeriesUnit::Index, "x");
    // Lines in two units on the left have two scales.
    assert_eq!(
        sides(&[
            price.clone(),
            realized.clone(),
            supply.clone(),
            mood.clone()
        ]),
        (vec![right, right, left(0), left(1)], Some(0), 2)
    );
    assert_eq!(
        sides(&[price.clone(), supply.clone(), revenue]),
        (vec![right, left(0), left(0)], Some(0), 1)
    );
    // Nor does a small one share with a large one: it would be flat.
    let mut small = of("e", SeriesUnit::Usd, "x");
    small.points = Rc::new(points(&[(0.0, 0.5), (4.0, 0.9)]));
    let (sided, _, scales) = sides(&[price.clone(), supply.clone(), small]);
    assert_eq!((sided[2], scales), (left(1), 2));
    // A thousand of a coin is no price of it; a stock's name says whose
    // market it is on.
    let pepe = of("a", SeriesUnit::Price, "pepe");
    let (sided, ..) = sides(&[of(PRICE, SeriesUnit::Price, "kpepe"), pepe]);
    assert_eq!(sided[1], left(0));
    let nav = of("a", SeriesUnit::Price, "mstr");
    let (sided, ..) = sides(&[of(PRICE, SeriesUnit::Price, "xyz-mstr"), nav]);
    assert_eq!(sided[1], right);

    // A line moved goes where it was moved, and one stays on the right: the
    // plot's own.
    let moved = |line: &Input, axis| Input {
        axis: Some(axis),
        ..line.clone()
    };
    assert_eq!(
        sides(&[moved(&price, Side::Left), moved(&supply, Side::Right)]),
        (vec![left(0), right], Some(1), 1)
    );
    assert_eq!(
        sides(&[moved(&price, Side::Left), supply]),
        (vec![right, left(0)], Some(0), 1)
    );
}

#[test]
fn the_first_line_with_data_gives_the_start_and_the_rest_run_on() {
    let daily = |from: i32, to: i32| -> Vec<(f64, f64)> {
        (from..to)
            .map(|day| (f64::from(day), f64::from(day)))
            .collect()
    };
    // Revenue's last day is behind the price's.
    let revenue = input("revenue", SeriesUnit::Usd, &daily(100, 499));
    let price = input(PRICE, SeriesUnit::Price, &daily(50, 501));
    let look = Look {
        range: Range::Month,
        ..LOOK
    };
    let chart = Chart::of(&[revenue.clone(), price.clone()], look, 500.5 * DAY);
    // Thirty days back from the leading line's last point, on to the newest.
    assert_eq!(
        (chart.bars[0].time, chart.bars.len()),
        (468.0 * 86_400.0, 33)
    );
    assert_eq!((chart.lead, chart.mode), (Some(0), Mode::Line));
    // The plot's own line ends where its points do, its newest value being
    // its last.
    let drawn = chart.drawn.as_ref().unwrap();
    assert!(drawn[30].close == 498.0 && drawn[31].close.is_nan() && drawn[32].close.is_nan());
    assert_eq!(chart.bars[32].close, 498.0);
    assert_eq!(chart.lines[1].values[32], Some(500.0));
    assert_eq!(chart.lines[0].moved.as_ref().unwrap().1, Sign::Up);

    // One on its way leads nothing yet; one that ended before the chart
    // begins has none in it.
    let loading = Input::missing("later", "Later".to_owned(), Trouble::Loading);
    let ended = input("ended", SeriesUnit::Usd, &daily(0, 60));
    let chart = Chart::of(&[loading, price, ended], look, 500.5 * DAY);
    assert_eq!((chart.lead, chart.lines[0].values.len()), (Some(1), 31));
    assert_eq!(chart.lines[0].trouble, Some(Trouble::Loading));
    let why = Trouble::None("None in this range".to_owned());
    assert_eq!(chart.lines[2].trouble, Some(why));
    assert!(chart.lines[2].old && !chart.lines[1].old);
    assert_eq!(chart.lines[2].latest.unwrap().value, 59.0);
}

#[test]
fn a_line_alone_is_drawn_about_its_baseline_or_where_it_began() {
    let days = [(0.0, 4.0), (1.0, 6.0), (2.0, 5.0)];
    let chart = Chart::of(&[input("a", SeriesUnit::Usd, &days)], LOOK, 0.0);
    assert_eq!((chart.mode, chart.baseline), (Mode::Signed, Some(4.0)));
    assert_eq!(chart.figures, Figures::Of(SeriesUnit::Usd));
    let mut about = input("a", SeriesUnit::Coins, &[(0.0, -4.0), (1.0, 6.0)]);
    about.baseline = Some(0.0);
    let area = Look {
        style: Style::Area,
        ..LOOK
    };
    let chart = Chart::of(std::slice::from_ref(&about), area, 0.0);
    assert_eq!((chart.mode, chart.baseline), (Mode::SignedArea, Some(0.0)));
    assert_eq!(chart.lines[0].moved, Some(("+10".to_owned(), Sign::Up)));

    // As change, each begins at nothing; one that was below nothing has no
    // such share, and leads no chart.
    let change = Look {
        scale: Scale::Change,
        ..LOOK
    };
    let chart = Chart::of(&[about, input("a", SeriesUnit::Usd, &days)], change, 0.0);
    assert_eq!((chart.lead, chart.own), (Some(1), Some(1)));
    assert_eq!(*chart.lines[1].drawn, [Some(0.0), Some(0.5), Some(0.25)]);
    assert_eq!(chart.figures, Figures::Change);
    let why = Trouble::None("No % change from 0 or less".to_owned());
    assert_eq!(chart.lines[0].trouble, Some(why));
    assert_eq!(chart.scales, 0);
}

#[test]
fn values_on_the_left_are_under_the_rows_and_beside_each_other() {
    let days = [(0.0, 1.0e9), (1.0, 2.0e9)];
    let lines = [
        input(PRICE, SeriesUnit::Price, &days),
        input("a", SeriesUnit::Usd, &days),
        input("b", SeriesUnit::Index, &[(0.0, 20.0), (1.0, 80.0)]),
    ];
    let chart = Chart::of(&lines, LOOK, 0.0);
    let scale = |low, high| Prices { low, high };
    let values = values_of(&chart, &[scale(0.0, 6.0e9), scale(0.0, 60.0)], 600.0, 150.0);
    let read: Vec<(usize, f32, &str)> = values
        .iter()
        .map(|value| (value.line, value.middle, value.text.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            (1, 200.0, "$4.000B"),
            (1, 300.0, "$3.000B"),
            (1, 400.0, "$2.000B"),
            (1, 500.0, "$1.000B"),
            (2, 200.0, "40"),
            (2, 300.0, "30"),
            (2, 400.0, "20"),
            (2, 500.0, "10"),
        ]
    );
    assert!(values[0].left == 0.0 && values[4].left >= 42.0);
}

#[test]
fn the_picker_lists_the_markets_coin_first_and_saves_what_follows_it() {
    let info = |id: &str, name: &str, group: &str, asset: Option<&str>| {
        json!({ "id": id, "name": name, "group": group, "asset": asset,
                "pattern": asset.map(|coin| id.replace(coin, "*")) })
    };
    let catalog = |asset: Option<&str>, rows: Value| {
        SeriesCatalog::read(&json!({ "asset": asset, "series": rows })).unwrap()
    };
    let own = catalog(
        Some("hype"),
        json!([info(
            "asset.hype.revenue",
            "Hyperliquid revenue",
            "Protocols",
            Some("hype")
        )]),
    );
    let all = catalog(
        None,
        json!([
            info("us.fed-assets", "Fed assets", "US macro", None),
            info(
                "asset.sol.revenue",
                "Solana revenue",
                "Protocols",
                Some("sol")
            ),
            info(
                "asset.hype.revenue",
                "Hyperliquid revenue",
                "Protocols",
                Some("hype")
            ),
            info("us.effr", "Effective rate", "US macro", None),
        ]),
    );
    let mut market = MarketSelection::bybit_btc_usdt();
    market.base = "HYPE".to_owned();
    let listed = |own: Option<&SeriesCatalog>, wanted: &str| -> Vec<String> {
        let choices = choices(&market, own, &all, wanted).into_iter();
        choices.map(|choice| choice.id).collect()
    };
    assert_eq!(
        listed(Some(&own), ""),
        [
            PRICE,
            "asset.*.revenue",
            "us.fed-assets",
            "us.effr",
            "asset.sol.revenue"
        ]
    );
    // Words find the coin's own; what the server found follows.
    assert_eq!(listed(Some(&own), "hype rev")[0], "asset.*.revenue");
    assert_eq!(listed(Some(&own), "price")[0], PRICE);
    // Of a coin nobody knows the market is of, each is its own.
    assert!(listed(None, "").contains(&"asset.hype.revenue".to_owned()));
}

#[test]
fn the_strip_says_what_the_latest_value_is_made_of() {
    let history = |more: Value| {
        let mut reply = json!({
            "id": "asset.arb.value-secured", "name": "Arbitrum value secured", "unit": "usd",
            "history": [[1, 200.0]], "partial": true,
            "parts": [{ "name": "External", "value": 100.0 }, { "name": "Canonical", "value": 60.0 },
                      { "name": "Native", "value": 30.0 }, { "name": "Odd", "value": 1.0 }],
            "facts": [{ "label": "Stage", "value": "Stage 1" }],
        });
        for (name, value) in more.as_object().unwrap() {
            reply[name] = value.clone();
        }
        SeriesHistory::read(&reply).unwrap()
    };
    let made = makeup(&history(json!({})), false);
    assert_eq!(
        made.line,
        "External 50.0% · Canonical 30.0% · Native 15.0% · +1 more · Stage: Stage 1"
    );
    assert!(
        made.detail
            .contains("Odd $1\nStage: Stage 1\nThe last value may still change.")
    );
    // Shares of something are not shares of their sum.
    let shares = json!({ "unit": "percent", "history": [[1, 0.6]], "facts": [],
                         "parts": [{ "name": "Hyperliquid", "value": 0.6 }] });
    assert_eq!(
        makeup(&history(shares), true).line,
        "Arbitrum value secured: Hyperliquid 60.00%"
    );
    let bare = json!({ "parts": [], "facts": [], "note": "Standard contracts only." });
    assert_eq!(
        makeup(&history(bare), false).line,
        "Standard contracts only."
    );

    assert_eq!(spelled("protocol.aave-v3.tvl", ""), "Aave v3 tvl");
    assert_eq!(spelled("asset.*.revenue", "HYPE"), "HYPE revenue");
}

/// The days a stubbed series and a stubbed market have, up to today.
const DAYS: i64 = 400;

fn today() -> i64 {
    (nsh_core::time::unix_ms() / DAY).floor() as i64
}

/// The coins Ferris knows, each with what its revenue is a day, in millions.
const COINS: [(&str, f64); 2] = [("btc", 1.0), ("eth", 2.0)];

fn revenue_info(coin: &str) -> Value {
    json!({
        "id": format!("asset.{coin}.revenue"), "pattern": "asset.*.revenue",
        "name": format!("{} revenue", coin.to_uppercase()), "group": "Protocols", "asset": coin,
        "unit": "usd", "step": "day", "shape": "flow",
    })
}

fn supply_info() -> Value {
    json!({ "id": "stablecoins.supply", "pattern": null, "name": "Stablecoin supply",
            "group": "Stablecoins", "unit": "usd", "step": "day", "shape": "level" })
}

/// What the stubbed Ferris says of the series at `path`.
fn series(path: &str, query: &[(String, String)]) -> (u16, Value) {
    if path == "/v1/series" {
        let asked = member(query, "marketId");
        let coin = COINS
            .iter()
            .find(|(coin, _)| asked.is_some_and(|id| id.contains(&coin.to_uppercase())));
        let rows: Vec<Value> = match (asked, coin) {
            (Some(_), Some((coin, _))) => vec![revenue_info(coin)],
            (Some(_), None) => Vec::new(),
            (None, _) => {
                let mut rows = vec![supply_info()];
                rows.extend(COINS.iter().map(|(coin, _)| revenue_info(coin)));
                let wanted = member(query, "search").unwrap_or_default().to_lowercase();
                rows.retain(|row| {
                    row["name"]
                        .as_str()
                        .unwrap()
                        .to_lowercase()
                        .contains(&wanted)
                });
                rows
            }
        };
        let asset = coin.map(|(coin, _)| *coin);
        return (
            200,
            json!({ "total": rows.len(), "asset": asset, "series": rows }),
        );
    }
    let id = path.trim_start_matches("/v1/series/");
    let coin = COINS
        .iter()
        .find(|(coin, _)| id == format!("asset.{coin}.revenue"));
    let (mut reply, value) = match coin {
        Some((coin, millions)) => (revenue_info(coin), millions * 1e6),
        None if id == "stablecoins.supply" => (supply_info(), 300e9),
        None => {
            let said = json!({ "code": "SERIES_NOT_FOUND", "message": "no such series" });
            return (404, said);
        }
    };
    let history: Vec<Value> = (0..DAYS)
        .map(|ago| json!([(today() - DAYS + 1 + ago) as f64 * DAY, value]))
        .collect();
    reply["history"] = json!(history);
    reply["sourceName"] = json!("DefiLlama");
    reply["sourceUrl"] = json!("https://defillama.com");
    reply["credit"] = json!("Data: DefiLlama");
    (200, reply)
}

/// What a stubbed Ferris answers a series' path and query with.
type Answers = fn(&str, &[(String, String)]) -> (u16, Value);

/// A Ferris with Bybit's markets, their candles, and the series `answers`
/// gives.
fn routes(answers: Answers) -> Routes {
    let every = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
        "timeframes": { "perp": ["1d"] },
    });
    let capabilities = json!({ "exchanges": [
        { "exchange": "bybit", "features": { "fetchMarkets": every, "fetchOhlcv": every } },
    ] });
    fn body(request: &HttpRequest) -> Value {
        match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        }
    }
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
                answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                let rows = ["BTC", "ETH", "DOGE"].map(|base| {
                    json!({
                        "symbol": format!("{base}/USDT"), "base": base, "quote": "USDT",
                        "type": "perp", "category": "linear", "active": true, "settle": "USDT",
                        "marketId": format!("[\"bybit\",\"{base}\"]"),
                        "exchangeSymbol": format!("{base}USDT"),
                    })
                });
                answer(reply, 200, &json!(rows));
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchOHLCV"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
                let body = body(&request);
                let slot = |name: &str| body[name].as_f64().unwrap_or_default() / DAY;
                let first = (slot("since").ceil() as i64).max(today() - DAYS + 1);
                let last = (slot("until").floor() as i64).min(today());
                let rows: Vec<Value> = (first..=last)
                    .map(|day| json!([day as f64 * DAY, 90.0, 90.0, 90.0, 90.0, 1.0]))
                    .collect();
                answer(reply, 200, &json!(rows));
            })),
        ),
        (
            format!("GET {FERRIS}/v1/series*"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply: StubReply| {
                let (path, query) = route_of(&request);
                let (status, body) = answers(&path, &query);
                answer(reply, status, &body);
            })),
        ),
    ]
}

fn market(base: &str) -> MarketSelection {
    MarketSelection {
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// A chart of the price, the market's coin's revenue and stablecoins, with a
/// button that sends each market to its color.
#[component]
fn Linked() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::DataChart);
    let widget = layout::widget_ids(&saved).into_iter().next().unwrap();
    let lines = json!({ "lines": [
        { "id": "price" }, { "id": "asset.*.revenue" }, { "id": "stablecoins.supply" },
    ] });
    let settings = WidgetSettings::read(WidgetKind::DataChart, lines);
    assert!(layout::set_tab_settings(&mut saved, widget, &settings));
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let button = |name: &'static str, base: &'static str| {
        view()
            .px(px(8.0))
            .role(AccessibilityRole::Button)
            .label(name)
            .on_press(move || {
                workspace.update(|state| {
                    layout::link_market(state, LinkColor::Blue, &market(base), None);
                });
            })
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
                .child(button("send ether", "ETH"))
                .child(button("send doge", "DOGE")),
        )
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

#[test]
fn a_linked_market_changes_the_lines_of_its_coin_and_leaves_the_others() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), routes(series));
    app.wait_for("id:data-chart-line-1 >> text:$1.000M")
        .unwrap();
    app.wait_for("id:data-chart-line-0 >> text:90.000").unwrap();
    app.wait_for("id:data-chart-line-2 >> text:$300.0B")
        .unwrap();
    assert!(reads(&app, "data-chart-line-0", "BTC price"));
    assert!(reads(&app, "data-chart-line-1", "BTC revenue"));
    assert!(reads(&app, "data-chart-market", "Bybit BTC/USDT"));
    assert!(reads(&app, "data-chart-credits", "Data: DefiLlama"));

    app.press("label:send ether").unwrap();
    app.wait_for("id:data-chart-line-1 >> text:$2.000M")
        .unwrap();
    app.wait_for("id:data-chart-line-0 >> text:ETH price")
        .unwrap();
    assert!(reads(&app, "data-chart-line-1", "ETH revenue"));
    assert!(reads(&app, "data-chart-line-2", "$300.0B"));

    // A coin with no such series says so, and nothing is asked for it.
    app.press("label:send doge").unwrap();
    app.wait_for("id:data-chart-line-1 >> text:Not known for DOGE")
        .unwrap();
    assert!(reads(&app, "data-chart-line-1", "--"));
    assert!(reads(&app, "data-chart-line-2", "$300.0B"));
    let asked = asked(&network);
    let histories = asked.iter().filter(|path| path.starts_with("/v1/series/"));
    assert_eq!(histories.count(), 3, "{asked:?}");
    assert!(!app.shows("Could not"));
}

/// The chart as it is added.
#[component]
fn Added() -> impl IntoElement {
    workspace_of(WidgetKind::DataChart, None)
}

#[test]
fn a_series_is_added_in_two_presses_and_a_word_and_set_in_the_panel() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Added>(), routes(series));
    app.wait_for("id:data-chart-line-1 >> text:$300.0B")
        .unwrap();
    app.press("id:data-chart-add").unwrap();
    // What is charted is not offered again.
    app.wait_for("label:Chart ETH revenue").unwrap();
    assert!(
        !app.screen()
            .matches("label:Chart Stablecoin supply")
            .unwrap()
    );
    app.type_text("id:data-chart-picker >> label:Search series", "revenue")
        .unwrap();
    app.wait_for("label:Chart BTC revenue").unwrap();
    app.press("label:Chart BTC revenue").unwrap();
    app.wait_for("id:data-chart-line-2 >> text:$1.000M")
        .unwrap();
    app.wait_for_gone("id:data-chart-picker", WAIT).unwrap();

    app.press("Widget settings").unwrap();
    app.wait_for("id:data-chart-settings").unwrap();
    // The price is alone on the right, and stays there.
    app.wait_for("label:Axis of BTC revenue: Left").unwrap();
    app.press("label:Axis of BTC revenue: Left").unwrap();
    app.wait_for("label:Axis of BTC revenue: Right").unwrap();
    app.press("label:Move BTC revenue up").unwrap();
    app.wait_for("id:data-chart-line-1 >> text:BTC revenue")
        .unwrap();
    app.press("label:Remove Stablecoin supply").unwrap();
    app.wait_for_gone("id:data-chart-line-2", WAIT).unwrap();
}

#[test]
fn an_older_server_is_said_to_have_no_series_and_the_price_stays() {
    fn none(_: &str, _: &[(String, String)]) -> (u16, Value) {
        (404, Value::Null)
    }
    let (mut app, _network) = start(nsh_testing::windowed_root::<Added>(), routes(none));
    app.wait_for(UNSERVED).unwrap();
    app.wait_for("id:data-chart-line-0 >> text:90.000").unwrap();
    assert!(reads(&app, "data-chart-line-1", "Not available"));
    app.press("id:data-chart-add").unwrap();
    app.wait_for(&format!("id:data-chart-picker-said >> text:{UNSERVED}"))
        .unwrap();
}

/// The window's width under which [`Tabbed`] shows its second tab.
const NARROW: f32 = 1000.0;

/// A Data Chart with a Bitcoin Fees behind it in its pane, which shows
/// instead while the window is narrower than [`NARROW`]. That hides a tab
/// without a press: any press that hides one in the app is outside an open
/// menu, which closes it first.
#[component]
fn Tabbed() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::DataChart);
    layout::add_tab(&mut workspace, 1, WidgetKind::BitcoinFees);
    layout::activate_tab(&mut workspace, 1, 1);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let narrow = Rc::new(Cell::new(false));
    view()
        .size_full()
        .flex_col()
        .on_layout(move |bounds: &Bounds<Points>| {
            let is = bounds.size.width.0 < NARROW;
            if narrow.replace(is) != is {
                let shown = if is { 2 } else { 1 };
                workspace.update(|workspace| layout::activate_tab(workspace, 1, shown));
            }
        })
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

#[test]
fn a_menu_is_closed_when_its_tab_is_hidden() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Tabbed>(), routes(series));
    let open = |app: &Headless| app.screen().matches("id:data-chart-range-menu").unwrap();
    app.wait_for("id:data-chart-range").unwrap();
    app.press("id:data-chart-range").unwrap();
    app.wait_for("id:data-chart-range-menu").unwrap();
    // A resize alone leaves it open.
    app.set_viewport(Size::new(px(1100.0), px(800.0))).unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(open(&app));

    // Behind the other tab it is closed, and stays so when its own shows
    // again.
    app.set_viewport(Size::new(px(900.0), px(800.0))).unwrap();
    app.wait_for("id:bitcoin-fees").unwrap();
    app.set_viewport(Size::new(px(1280.0), px(800.0))).unwrap();
    app.wait_for("id:data-chart-range").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(!open(&app));
}
