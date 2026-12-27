use std::sync::{Arc, Mutex};

use nsh_testing::{Headless, StubNetwork, StubRoute};
use serde_json::json;

use super::*;
use crate::widgets::common::ferris_bench::{self, FERRIS, answer, asked, member, route_of};

const MARKET: &str = r#"["bybit","perp","linear",null,"BTCUSDT"]"#;
const HOUR: f64 = 3_600.0;

fn point(time: f64, value: f64) -> HistoryPoint {
    HistoryPoint {
        time,
        values: [value, f64::NAN, f64::NAN, f64::NAN],
    }
}

/// A page of the points at `hours`, each its hour's number, and where the
/// one before it ends.
fn page(hours: std::ops::Range<i32>, older: Option<i32>) -> Page {
    let points = hours.map(|hour| point(f64::from(hour) * HOUR, f64::from(hour)));
    Page {
        points: points.collect(),
        older: older.map(|hour| f64::from(hour) * HOUR * 1_000.0),
        begins: None,
        method: None,
        note: None,
        partial: false,
        stale: false,
    }
}

fn hourly() -> State {
    State {
        history: Rc::new(History {
            interval: Some(HistoryInterval::H1),
            ..History::default()
        }),
        ..State::default()
    }
}

fn hours(state: &State) -> Vec<f64> {
    let points = state.history.points.iter();
    points.map(|point| point.time / HOUR).collect()
}

#[test]
fn a_reply_is_read_by_its_columns_names() {
    // The example of the contract, its columns in another order and one more
    // than this client knows.
    let reply = json!({
        "source": "bybit", "stale": false, "metric": "openInterest", "interval": "1h",
        "method": null, "availableFrom": 1_600_128_000_000_i64, "partial": false, "note": null,
        "columns": ["mood", "value", "time", "amount"],
        "points": [[1, null, 1_798_336_800_000_i64, 35602.4], [2, 5.0, 1_798_340_400_000_i64, null],
                   [3, 5.0, null, 1.0]],
        "older": 1_798_336_800_000_i64,
    });
    let page = read(Metric::OpenInterest, &reply).unwrap();
    assert_eq!(page.points.len(), 2, "one without a time is no point");
    assert_eq!(page.points[0].time, 1_798_336_800.0);
    assert_eq!(page.points[0].values[0], 35602.4);
    // Null is no number, never nothing.
    assert!(page.points[0].values[1].is_nan() && page.points[1].values[0].is_nan());
    assert_eq!(page.points[1].values[1], 5.0);
    assert_eq!(page.older, Some(1_798_336_800_000.0));
    assert_eq!(page.begins, Some(1_600_128_000.0));
    for broken in [json!({}), json!({ "columns": ["value"], "points": [] })] {
        assert!(read(Metric::OpenInterest, &broken).is_err());
    }
}

#[test]
fn the_interval_is_the_longest_that_divides_a_bar() {
    let listed = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    let every = listed(&["5m", "15m", "1h", "4h", "1d"]);
    let beside = |step| HistoryInterval::beside(&every, step);
    assert_eq!(beside(Some(60.0)), Some(HistoryInterval::M5));
    assert_eq!(beside(Some(900.0)), Some(HistoryInterval::M15));
    assert_eq!(beside(Some(2.0 * HOUR)), Some(HistoryInterval::H1));
    assert_eq!(beside(Some(7.0 * 86_400.0)), Some(HistoryInterval::D1));
    assert_eq!(beside(None), Some(HistoryInterval::M5));
    let some = listed(&["1h", "2d", "1d"]);
    assert_eq!(
        HistoryInterval::beside(&some, Some(300.0)),
        Some(HistoryInterval::H1)
    );
    assert_eq!(HistoryInterval::beside(&listed(&["2d"]), None), None);
}

#[test]
fn the_capabilities_say_what_there_is_and_why_not() {
    let offer = |products: &[&str], intervals: &[&str]| json!({ "state": "supported", "reason": null, "products": products, "intervals": intervals });
    let document: Capabilities = serde_json::from_value(json!({ "exchanges": [
        { "exchange": "bybit", "history": {
            "funding": offer(&["perp"], &[]),
            "openInterest": offer(&["perp", "future"], &["5m", "1h"]),
            "longShortAccounts": offer(&["perp"], &["5m"]),
            "longShortTopAccounts": { "state": "unsupported", "reason": "no such thing" },
            "liquidations": { "state": "unsupported" },
        } },
        { "exchange": "bitfinex", "history": { "marginPositions": offer(&["spot"], &["1h"]) } },
        { "exchange": "hyperliquid", "history": {
            "longShortAccounts": { "state": "unsupported",
                                   "reason": "Hyperliquid publishes no long/short ratio" },
        } },
        { "exchange": "old" },
    ] }))
    .unwrap();
    let history =
        |exchange: &str, metric, product| document.history(exchange, metric, product, Some(HOUR));
    let no = |why: &str| Err(why.to_owned());
    let hour = Ok(Some(HistoryInterval::H1));
    use Metric::{
        Funding, Liquidations, LongShortAccounts, LongShortTopAccounts, MarginPositions,
        OpenInterest,
    };
    use Product::{Future, Perp, Spot};
    assert_eq!(history("bybit", Funding, Perp), Ok(None));
    assert_eq!(history("bybit", OpenInterest, Perp), hour);
    assert_eq!(
        history("bybit", Funding, Spot),
        no("A spot market has none")
    );
    assert_eq!(
        history("bybit", Funding, Future),
        no("A dated future has none")
    );
    assert_eq!(
        history("bybit", LongShortTopAccounts, Perp),
        no("Bybit publishes all accounts only")
    );
    assert_eq!(
        history("bybit", Liquidations, Perp),
        no("This exchange publishes none")
    );
    assert_eq!(history("bitfinex", MarginPositions, Spot), hour);
    assert_eq!(
        history("bitfinex", MarginPositions, Perp),
        no("Spot markets only")
    );
    assert_eq!(
        history("hyperliquid", LongShortAccounts, Perp),
        no("Hyperliquid publishes no long/short ratio")
    );
    // A server without the lists is an older one.
    for exchange in ["old", "nowhere"] {
        assert_eq!(
            history(exchange, Funding, Perp),
            no("History isn't available")
        );
    }
}

#[test]
fn pages_join_and_a_hole_starts_over() {
    let at = now();
    let mut state = hourly();
    state.land(Ask::Newest, page(100..110, Some(100)), at, 0.0);
    state.land(Ask::Older(3.6e8), page(90..100, Some(90)), at, 0.0);
    // Where it begins is not known while there is more.
    assert_eq!(
        (state.history.points.len(), state.history.start),
        (20, None)
    );
    // A refreshed page is right about all it covers, and leaves the rest.
    let mut fresh = page(108..112, Some(108));
    fresh.points[0].values[0] = -1.0;
    state.land(Ask::Newest, fresh, at, 0.0);
    assert_eq!(hours(&state), (90..112).map(f64::from).collect::<Vec<_>>());
    assert_eq!(state.history.points[18].values[0], -1.0);
    assert_eq!(state.older, Some(90.0 * HOUR * 1_000.0));
    // The last page back says where it begins.
    state.land(Ask::Older(3.24e8), page(88..90, None), at, 0.0);
    assert_eq!(state.history.start, Some(88.0 * HOUR));
    // Long after, the newest page does not reach what is kept.
    state.land(Ask::Newest, page(200..210, Some(200)), at, 0.0);
    assert_eq!(hours(&state)[0], 200.0);
    assert_eq!(state.history.start, None);

    // A recorder that has only begun has no points and says since when.
    let mut state = hourly();
    let mut begun = page(0..0, None);
    begun.begins = Some(5.0 * HOUR);
    state.land(Ask::Newest, begun, at, 0.0);
    assert_eq!(state.history.start, Some(5.0 * HOUR));
    // A reply that goes nowhere is the last.
    state.older = Some(1_000.0);
    state.land(Ask::Older(1_000.0), page(0..0, Some(1)), at, 0.0);
    assert_eq!(state.older, None);
}

#[test]
fn a_feed_asks_for_what_is_wanted_and_waits_after_a_failure() {
    let at = now();
    let none = f64::INFINITY;
    let mut state = hourly();
    assert_eq!(state.next(none, false, at), Next::Ask(Ask::Newest));
    let down = ApiError::network("down");
    state.fail(Ask::Newest, &down, at);
    assert_eq!(state.past(), Past::Failed);
    let Next::Wait(retry) = state.next(none, true, at) else {
        panic!("it waits after a failure");
    };
    assert!(retry > at);
    assert_eq!(state.next(none, false, retry), Next::Ask(Ask::Newest));

    // Half an hour into its step: the newest is due after the other half,
    // for whoever follows.
    state.land(Ask::Newest, page(100..110, Some(100)), at, 1_800.0);
    let due = at + Duration::from_secs(1_800) + SETTLES;
    assert_eq!(state.next(none, false, due), Next::Rest);
    assert_eq!(state.next(none, true, at), Next::Wait(due));
    assert_eq!(state.next(none, true, due), Next::Ask(Ask::Newest));
    // Older points as far as they are wanted and not past it.
    let older = Ask::Older(100.0 * HOUR * 1_000.0);
    assert_eq!(state.next(50.0 * HOUR, true, at), Next::Ask(older));
    assert_eq!(state.next(100.0 * HOUR, false, at), Next::Rest);
    assert_eq!(state.points(older, 50.0 * HOUR), PAGE);
    assert_eq!(state.points(older, -900.0 * HOUR), 1_000.0);
    assert_eq!(state.points(older, -9_000.0 * HOUR), MOST_A_PAGE);

    // What it has stays when the newest does not come, and is said to end
    // too early; a refusal then is a failure like any other.
    let refused = ApiError::api(Some(501), "UNSUPPORTED_FEATURE", "None here");
    state.fail(Ask::Newest, &refused, due);
    let Past::Here(history) = state.past() else {
        panic!("it keeps what it has");
    };
    assert!(history.stale && history.points.len() == 10);
    let mut state = hourly();
    state.fail(Ask::Newest, &refused, at);
    assert_eq!(state.past(), Past::Refused("None here".into()));
    assert_eq!(state.next(0.0, true, at), Next::Rest);
}

/// Two leases on one history, the second made by a press, that say how many
/// points there are and are told what they want by presses.
#[component]
fn Leases() -> impl IntoElement {
    let ferris = ferris_bench::services().ferris;
    let changes = signal(0_u32);
    let lease = move || {
        let told = move || changes.update(|changes| *changes += 1);
        let interval = Some(HistoryInterval::M5);
        Rc::new(ferris.market_history("bybit", MARKET, Metric::OpenInterest, interval, told))
    };
    let (first, second) = (lease(), lease());
    let press = |label: &'static str, on: Box<dyn Fn()>| {
        view()
            .role(AccessibilityRole::Button)
            .label(label)
            .size(px(20.0))
            .on_press(on)
    };
    let older = {
        let first = first.clone();
        // A thousand steps, two pages of five hundred.
        move || first.want_older(unix_ms() / 1_000.0 - 999.0 * 300.0)
    };
    let (follow, leave) = (first.clone(), first);
    view()
        .child(text(move || {
            changes.get();
            match second.past() {
                Past::Here(history) => format!("{} points", history.points.len()),
                Past::Refused(why) => format!("None: {why}"),
                past => format!("{past:?}"),
            }
        }))
        .child(press("Older", Box::new(older)))
        .child(press("Follow", Box::new(move || follow.follow(true))))
        .child(press("Leave", Box::new(move || leave.follow(false))))
}

/// The app over a Ferris that has open interest without a beginning, or
/// that `refuses`.
fn started(refuses: bool) -> (Headless, Arc<StubNetwork>, Arc<Mutex<Vec<String>>>) {
    let untils = Arc::new(Mutex::new(Vec::new()));
    let asked = untils.clone();
    let answers = move |request: nsh_engine::HttpRequest, reply| {
        if refuses {
            let refusal = json!({ "code": "UNSUPPORTED_FEATURE", "message": "never" });
            answer(reply, 501, &refusal);
            return;
        }
        let (_, query) = route_of(&request);
        assert_eq!(member(&query, "marketId"), Some(MARKET));
        assert_eq!(member(&query, "metric"), Some("openInterest"));
        assert_eq!(member(&query, "interval"), Some("5m"));
        let until = member(&query, "until").map(str::to_owned);
        asked
            .lock()
            .unwrap()
            .push(until.clone().unwrap_or_default());
        let now = unix_ms();
        let until = until.map_or(now, |until| until.parse().unwrap());
        let limit: f64 = member(&query, "limit").unwrap().parse().unwrap();
        let newest = (until / 3e5).ceil() - 1.0;
        let points: Vec<_> = (0..limit as i64)
            .rev()
            .map(|back| json!([(newest - back as f64) * 3e5, 1.0, null]))
            .collect();
        let older = points[0][0].clone();
        let body = json!({
            "columns": ["time", "amount", "value"], "points": points, "older": older,
        });
        answer(reply, 200, &body);
    };
    let routes = vec![(
        format!("GET {FERRIS}/v1/market-history*"),
        StubRoute::Handler(Arc::new(answers)),
    )];
    // A minute into a step of five.
    let start = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_060);
    let root = nsh_testing::windowed_root::<Leases>();
    let (app, network) = ferris_bench::start_manual_at(root, routes, start);
    (app, network, untils)
}

#[test]
fn leases_share_one_history_and_only_a_followed_one_goes_on() {
    let (mut app, network, untils) = started(false);
    app.wait_for("500 points").unwrap();
    assert_eq!(asked(&network).len(), 1);
    // Older points are asked for from where the first page began.
    app.press("Older").unwrap();
    app.wait_for("1000 points").unwrap();
    assert_eq!(untils.lock().unwrap().len(), 2);
    assert!(!untils.lock().unwrap()[1].is_empty());
    // Nobody follows: steps go by with nothing asked.
    app.run_for(Duration::from_secs(10 * 60)).unwrap();
    assert_eq!(asked(&network).len(), 2);
    // Followed, what is overdue at once, and then once a step.
    app.press("Follow").unwrap();
    app.run_for(Duration::from_secs(1)).unwrap();
    assert_eq!(asked(&network).len(), 3);
    app.wait_for("1002 points").unwrap();
    app.run_for(Duration::from_secs(10 * 60)).unwrap();
    assert_eq!(asked(&network).len(), 5);
    app.press("Leave").unwrap();
    app.run_for(Duration::from_secs(6 * 60)).unwrap();
    assert_eq!(asked(&network).len(), 5);
}

#[test]
fn what_is_refused_is_not_asked_again() {
    let (mut app, network, _) = started(true);
    app.wait_for("None: never").unwrap();
    app.press("Follow").unwrap();
    app.press("Older").unwrap();
    app.run_for(Duration::from_secs(6 * 60)).unwrap();
    assert_eq!(asked(&network).len(), 1);
}
