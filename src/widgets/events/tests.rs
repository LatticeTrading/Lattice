use std::{
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

use nsh_core::prelude::*;
use nsh_engine::HttpRequest;
use nsh_testing::{Headless, StubNetwork, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    board::{
        Board, ago_text, ahead_text, countdown, figures_text, left_text, likeliest_text, odds_text,
        said_text,
    },
    session::{STATUS_UNAVAILABLE, UNAVAILABLE, ends_text, stale_text},
    settings::{Before, EventsSettings, List},
    status::{halted_text, ordered, state_color, state_text},
    tell::Teller,
};
use crate::{
    data::ferris::{
        MarketSelection,
        events::{DAY_MS, Event, Events, Kind},
        exchange_status::{ExchangeStatuses, Trading},
    },
    link::LinkColor,
    notify::Notifications,
    shell::clock::ClockPrefs,
    theme,
    widgets::{
        WidgetKind,
        common::ferris_bench::{
            self, FERRIS, Routes, answer, asked, asked_times, reads, start_manual_at, workspace_of,
        },
    },
};

const MINUTE: f64 = 60_000.0;
/// 13 January 2027, 13:30 UTC: when the CPI is out.
const CPI: f64 = 1_799_847_000_000.0;
/// Fifteen and a half minutes before it.
const NOW: f64 = CPI - 15.5 * MINUTE;

/// An event of `kind` at `at`, with `more` of its members.
fn event(id: &str, kind: &str, at: impl Into<Value>, more: Value) -> Value {
    let mut event = json!({
        "id": id, "source": "bls", "kind": kind, "topic": null, "importance": "low",
        "title": id, "detail": null, "at": at.into(), "until": null, "precision": "minute",
        "tentative": false, "publishedAt": null, "seenAt": null, "updatedAt": null,
        "exchange": null, "assets": [], "url": null, "values": null, "odds": null,
    });
    let members = event.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    event
}

/// The contract's example and what it leaves out: a day's event, an open vote
/// and a notice that states no time.
fn reply() -> Value {
    json!({
        "timestamp": NOW, "total": 6,
        "sources": [
            { "id": "bls", "name": "U.S. Bureau of Labor Statistics", "stale": false,
              "fetchedAt": NOW, "coversUntil": CPI + 300.0 * DAY_MS },
            { "id": "federal-reserve", "name": "Federal Reserve Board", "stale": true,
              "fetchedAt": NOW, "coversUntil": CPI + 20.0 * DAY_MS },
            { "id": "lighter", "name": "Lighter", "stale": false, "coversUntil": null },
        ],
        "events": [
            event("Delisting", "notice", Value::Null, json!({
                "exchange": "kucoin", "assets": ["CRO"], "publishedAt": NOW - 3.0 * DAY_MS,
            })),
            event("Aave vote", "vote", NOW - DAY_MS + MINUTE, json!({ "until": NOW + 200.0 * MINUTE })),
            event("Network Upgrade", "notice", CPI + 60.0 * MINUTE, json!({
                "importance": "medium", "exchange": "lighterxyz",
                "publishedAt": NOW - DAY_MS, "url": "https://lighter.xyz",
            })),
            event("US CPI, December", "release", CPI, json!({
                "importance": "high", "url": "https://www.bls.gov/news.release/cpi.nr0.htm",
                "values": [{ "name": "CPI, month on month", "unit": "percent", "actual": null,
                    "previous": -0.08, "revised": false }],
            })),
            event("Glamsterdam", "upgrade", 1_800_921_600_000_u64, json!({
                "precision": "day", "tentative": true, "importance": "high",
            })),
            event("Fed decision", "fed", 1_801_076_400_000_u64, json!({
                "importance": "high", "source": "federal-reserve", "tentative": true,
            })),
        ],
    })
}

fn events() -> Events {
    Events::read(&reply()).unwrap()
}

fn titles(events: &[std::rc::Rc<Event>]) -> Vec<&str> {
    events.iter().map(|event| event.title.as_str()).collect()
}

fn settings(saved: Value) -> EventsSettings {
    EventsSettings::from(saved)
}

fn saved(settings: &EventsSettings) -> Value {
    serde_json::to_value(settings).unwrap()
}

#[test]
fn settings_save_only_what_was_changed_and_read_leniently() {
    let usual = EventsSettings::default();
    assert_eq!(saved(&usual), json!({}));
    let damaged = json!({
        "view": "yesterday", "kinds": "all", "importance": 3, "venues": [], "notifyBefore": 7,
        "notifyNew": "yes", "linkColor": "teal", "market": 5,
    });
    assert_eq!(settings(damaged), usual);
    assert_eq!(usual.link(), None);

    let all = json!({
        "view": "latest", "kinds": ["release", "vote"], "importance": "medium",
        "venues": ["bybit"], "notifyBefore": "15", "notifyNew": true, "linkColor": "red",
        "market": MarketSelection::bybit_btc_usdt(),
    });
    let read = settings(all.clone());
    assert_eq!(saved(&read), all);
    assert_eq!(
        (read.list(), read.before()),
        (List::Latest, Before::Quarter)
    );
    assert_eq!(read.coin().as_deref(), Some("BTC"));
    // Without a color there is no market it follows.
    let alone = read.with_link(None);
    assert_eq!(alone.market(), None);
    let linked = usual
        .clone()
        .with_link(Some(LinkColor::Blue))
        .with_linked_market(MarketSelection::bybit_btc_usdt());
    assert_eq!(saved(&linked)["linkColor"], "blue");
    assert_eq!(
        saved(&linked.without_market()),
        json!({ "linkColor": "blue" })
    );

    // The quiet kinds are left out until they are asked for, and a choice
    // that comes back to the usual one is not kept.
    let quiet: Vec<Kind> = Kind::ALL
        .into_iter()
        .filter(|&kind| !usual.shows_kind(kind))
        .collect();
    assert_eq!(
        quiet,
        [Kind::Speech, Kind::Transfer, Kind::Vote, Kind::Stablecoin]
    );
    let votes = usual.clone().toggled_kind(Kind::Vote);
    assert!(votes.shows_kind(Kind::Vote) && votes.shows_kind(Kind::Fed));
    assert_eq!(votes.toggled_kind(Kind::Vote), usual);

    // The last exchange stays, and all of them is no choice.
    let offered = ["bybit", "kucoin"];
    let one = usual.toggled_venue("bybit", &offered).unwrap();
    assert!(!one.shows_venue("bybit") && one.shows_venue("kucoin"));
    assert_eq!(one.toggled_venue("kucoin", &offered), None);
    assert_eq!(one.toggled_venue("bybit", &offered), Some(usual));
}

#[test]
fn an_announced_event_is_ahead_and_already_known() {
    let every = settings(json!({ "kinds": ["release", "fed", "notice", "upgrade", "vote"] }));
    let board = Board::of(&events(), &every, NOW);
    // An open vote stands by its end; what states no time is not ahead.
    assert_eq!(
        titles(&board.upcoming),
        [
            "US CPI, December",
            "Network Upgrade",
            "Aave vote",
            "Glamsterdam",
            "Fed decision"
        ]
    );
    assert_eq!(
        titles(&board.latest),
        ["Aave vote", "Network Upgrade", "Delisting"]
    );
    assert_eq!(board.next.unwrap().title, "US CPI, December");
    assert_eq!(board.changes_at, CPI);

    // As it is out it goes from one to the other, and the next one of high
    // importance is counted down to.
    let board = Board::of(&events(), &every, CPI);
    assert!(!titles(&board.upcoming).contains(&"US CPI, December"));
    assert_eq!(titles(&board.latest)[0], "US CPI, December");
    assert_eq!(board.next.unwrap().title, "Glamsterdam");

    let shows = |saved: Value| {
        let board = Board::of(&events(), &settings(saved), NOW);
        titles(&board.upcoming).join(", ")
    };
    // Votes are left out until asked for. What is of no exchange stays when
    // some are left out.
    assert_eq!(
        shows(json!({ "importance": "high" })),
        "US CPI, December, Glamsterdam, Fed decision"
    );
    assert_eq!(
        shows(json!({ "venues": ["kucoin"] })),
        "US CPI, December, Glamsterdam, Fed decision"
    );
}

#[test]
fn a_day_only_event_has_one_date_on_every_clock() {
    let events = events();
    let day = events
        .events
        .iter()
        .find(|event| event.title == "Glamsterdam");
    let day = day.unwrap();
    let minute = events
        .events
        .iter()
        .find(|event| event.kind == Kind::Release)
        .unwrap();
    let mut minutes = Vec::new();
    for hours in -12..=14 {
        let prefs = ClockPrefs {
            offset: hours * 60,
            ..ClockPrefs::default()
        };
        assert_eq!(ahead_text(day, NOW, prefs), "Jan 26", "{hours}");
        assert_eq!(countdown(day, NOW), "Jan 26");
        minutes.push(ahead_text(minute, NOW, prefs));
    }
    // One known to the minute follows the clock.
    assert_eq!(minutes[12], "Jan 13 13:30");
    assert_eq!(minutes[26], "Jan 14 03:30");

    // It goes on through its date.
    let at = day.at.unwrap();
    let usual = EventsSettings::default();
    let utc = ClockPrefs::default();
    for (now, says, ahead) in [
        (at - 1.0, "tomorrow", true),
        (at + 1.0, "today", true),
        (at + DAY_MS, "", false),
    ] {
        assert_eq!(left_text(day, now, utc), says);
        let board = Board::of(&events, &usual, now);
        assert_eq!(titles(&board.upcoming).contains(&"Glamsterdam"), ahead);
    }
}

#[test]
fn times_and_figures_read_as_they_are_known() {
    let events = events();
    let named = |name: &str| {
        let found = events.events.iter().find(|event| event.title == name);
        found.unwrap()
    };
    let utc = ClockPrefs::default();
    let vote = named("Aave vote");
    assert_eq!(left_text(vote, NOW, utc), "ends 3h 20m");
    assert_eq!(ahead_text(vote, NOW, utc), "Jan 13 16:34");
    assert_eq!(left_text(named("Fed decision"), NOW, utc), "14d 5h");
    assert_eq!(countdown(named("Fed decision"), NOW), "14d 5h");
    let notice = named("Network Upgrade");
    assert_eq!(said_text(notice, utc), "Jan 12 13:14");
    assert_eq!(ago_text(notice, NOW + 60.0 * MINUTE), "1d ago");
    assert_eq!(ago_text(notice, NOW - 1380.0 * MINUTE), "1h ago");

    // Before a figure is out there is only the one before; one that never
    // came is a dash, not zero.
    let cpi = named("US CPI, December");
    let before = figures_text(cpi, NOW).unwrap();
    assert!(before.starts_with("CPI, month on month previous ") && before.ends_with("0.08%"));
    let missing = figures_text(cpi, CPI).unwrap();
    assert!(
        missing.starts_with("CPI, month on month —, previous "),
        "{missing}"
    );

    // What is wrong with the sources, and which schedule ends soon.
    assert_eq!(
        stale_text(&events).unwrap(),
        "Not answering, so as it last was: Federal Reserve Board."
    );
    assert_eq!(
        ends_text(&events, NOW, |at| format!("{:.0}", (at - CPI) / DAY_MS)).unwrap(),
        "Dates known until: Federal Reserve Board 20."
    );
}

#[test]
fn only_what_ferris_saw_since_the_last_reply_is_new() {
    let read = |seen: &[(&str, Option<f64>)]| {
        let events: Vec<Value> = seen
            .iter()
            .map(|(id, seen)| event(id, "notice", Value::Null, json!({ "seenAt": seen })))
            .collect();
        Events::read(&json!({ "events": events })).unwrap()
    };
    let told = |teller: &mut Teller, events: &Events, on: bool| -> Vec<String> {
        let settings = settings(json!({ "notifyNew": on }));
        let told = teller.news(events, &settings, ClockPrefs::default());
        told.into_iter().map(|notice| notice.title).collect()
    };
    let mut teller = Teller::default();
    // The first reply is no news, whatever is in it.
    assert!(told(&mut teller, &read(&[("a", None)]), true).is_empty());
    // One of nothing seen counts as nought; what was always there never is new.
    let second = read(&[("a", None), ("b", Some(5.0)), ("c", None)]);
    assert_eq!(told(&mut teller, &second, true), ["b"]);
    assert!(told(&mut teller, &second, true).is_empty());
    // What came while it was off is not told of later.
    let third = read(&[("b", Some(5.0)), ("d", Some(6.0))]);
    assert!(told(&mut teller, &third, false).is_empty());
    let fourth = read(&[("d", Some(6.0)), ("f", Some(8.0)), ("e", Some(7.0))]);
    assert_eq!(told(&mut teller, &fourth, true), ["e", "f"]);
    // Another coin's events are not news for being others.
    teller.restart();
    assert!(told(&mut teller, &read(&[("g", Some(9.0))]), true).is_empty());
}

/// An Events that tells of what is near, and what the notification center was
/// told.
#[component]
fn Telling() -> impl IntoElement {
    let center = Notifications::provide();
    let told = text(move || {
        let history = center.history();
        let titles = history.iter().map(|posted| {
            let body = posted.notice.body.as_deref().unwrap_or_default();
            format!("{} ({body})", posted.notice.title)
        });
        format!(
            "told {}: {}",
            history.len(),
            titles.collect::<Vec<_>>().join("; ")
        )
    });
    let saved = json!({ "notifyBefore": "15", "notifyNew": true });
    view()
        .size_full()
        .flex_col()
        .child(told)
        .child(workspace_of(WidgetKind::Events, Some(saved)))
}

fn routes(status: u16, body: Arc<Mutex<Value>>) -> Routes {
    let said = move |_: HttpRequest, reply: StubReply| {
        answer(reply, status, &body.lock().unwrap());
    };
    vec![(
        format!("GET {FERRIS}/v1/events*"),
        StubRoute::Handler(Arc::new(said)),
    )]
}

fn open(root: nsh_core::element::Root, status: u16, body: Value) -> (Headless, Arc<StubNetwork>) {
    let now = UNIX_EPOCH + Duration::from_millis(NOW as u64);
    start_manual_at(root, routes(status, Arc::new(Mutex::new(body))), now)
}

#[test]
fn it_counts_down_tells_once_and_moves_what_is_out() {
    let now = UNIX_EPOCH + Duration::from_millis(NOW as u64);
    let body = Arc::new(Mutex::new(reply()));
    let root = nsh_testing::windowed_root::<Telling>();
    let (mut app, _) = start_manual_at(root, routes(200, body.clone()), now);
    app.wait_for("id:events-list >> text:US CPI, December")
        .unwrap();
    assert!(reads(&app, "events-next", "00:15:30"));
    assert!(reads(&app, "events-summary", "4 events ahead"));
    assert!(app.shows("told 0:"));

    app.run_for(Duration::from_secs(31)).unwrap();
    app.wait_for("told 1: US CPI, December in 15m (Jan 13 13:30)")
        .unwrap();
    assert!(reads(&app, "events-next", "00:14:59"));

    // Ferris sees a notice it had not: told of once, and nothing else is.
    let notice = event(
        "Maintenance",
        "notice",
        Value::Null,
        json!({ "exchange": "bybit", "publishedAt": NOW + 70_000.0, "seenAt": NOW + 80_000.0 }),
    );
    let listed = |body: &mut Value| {
        body["events"].as_array_mut().unwrap().push(notice.clone());
    };
    listed(&mut body.lock().unwrap());
    app.run_for(Duration::from_secs(150)).unwrap();
    app.wait_for("told 2: Maintenance (Bybit); US CPI, December in 15m (Jan 13 13:30)")
        .unwrap();

    // To its time: the row is no longer ahead, and the next one is counted
    // down to.
    app.run_for(Duration::from_millis((CPI - NOW) as u64 - 181_000 - 1_000))
        .unwrap();
    assert!(reads(&app, "events-next", "00:00:01"));
    assert!(reads(&app, "events-list", "US CPI, December"));
    app.run_for(Duration::from_secs(2)).unwrap();
    app.wait_until("the next one", WAIT, |screen| {
        screen.matches("id:events-next >> text:Jan 26").unwrap()
    })
    .unwrap();
    assert!(!reads(&app, "events-list", "US CPI, December"));

    app.press("id:events >> label:View").unwrap();
    app.press("role:option[Latest]").unwrap();
    app.wait_for("id:events-list >> text:US CPI, December")
        .unwrap();
    assert!(app.shows("0m ago"));
    assert!(app.shows("told 2: Maintenance (Bybit); US CPI, December in 15m (Jan 13 13:30)"));
}

/// An Events that follows blue, which a market was sent to.
#[component]
fn Following() -> impl IntoElement {
    let market = MarketSelection {
        market_id: Some("[\"bybit\",\"perp\"]".to_owned()),
        ..MarketSelection::bybit_btc_usdt()
    };
    let saved = json!({ "linkColor": "blue", "market": market });
    workspace_of(WidgetKind::Events, Some(saved))
}

#[test]
fn a_linked_market_leaves_its_coins_events_until_it_is_cleared() {
    let (mut app, network) = open(nsh_testing::windowed_root::<Following>(), 200, reply());
    app.wait_for("id:events-list >> text:US CPI, December")
        .unwrap();
    const LINKED: &str = "/v1/events?marketId=%5B%22bybit%22%2C%22perp%22%5D";
    let events = || -> Vec<String> {
        let asked = asked(&network).into_iter();
        asked
            .filter(|path| path.starts_with("/v1/events"))
            .collect()
    };
    assert_eq!(events(), [LINKED]);
    assert!(reads(&app, "events-coin", "BTC"));
    app.press("id:events-coin-clear").unwrap();
    app.wait_until("every coin's events", WAIT, |_| {
        events().last().is_some_and(|path| path == "/v1/events")
    })
    .unwrap();
    assert!(!reads(&app, "events-coin", "BTC"));
}

#[component]
fn Plain() -> impl IntoElement {
    workspace_of(WidgetKind::Events, None)
}

#[test]
fn a_server_without_events_is_said_to_have_none() {
    let old = json!({ "error": { "code": "NOT_FOUND", "message": "no such route" } });
    let off = json!({ "error": { "code": "EVENTS_OFF", "message": "off" } });
    for (status, body) in [(404, old), (503, off)] {
        let (mut app, _) = open(nsh_testing::windowed_root::<Plain>(), status, body);
        app.wait_for(&format!("text:{UNAVAILABLE}")).unwrap();
        assert!(!app.shows("Nothing ahead that shows here."));
    }
}

/// An Events of the exchanges themselves.
#[component]
fn Exchanges() -> impl IntoElement {
    workspace_of(WidgetKind::Events, Some(json!({ "view": "exchanges" })))
}

fn status_routes(status: u16, body: Value) -> Routes {
    let mut routes = routes(200, Arc::new(Mutex::new(reply())));
    routes.push((
        format!("GET {FERRIS}/v1/exchange-status"),
        StubRoute::Handler(Arc::new(move |_, reply| answer(reply, status, &body))),
    ));
    routes
}

#[test]
fn an_exchange_with_a_problem_comes_first_and_one_that_says_nothing_is_not_well() {
    let exchange = |id: &str, state: &str, reported: bool, halted: Value| {
        json!({
            "exchange": id, "state": state, "reported": reported, "message": null,
            "since": null, "checkedAt": NOW, "lastDataAt": NOW, "transfers": halted,
        })
    };
    let halted = json!({ "fetchedAt": NOW, "stale": false, "halted": [
        { "asset": "USDT", "network": "TON", "deposit": true, "withdraw": false },
    ] });
    let body = json!({ "timestamp": NOW, "exchanges": [
        exchange("binance", "normal", true, Value::Null),
        exchange("aster", "unknown", false, Value::Null),
        exchange("kucoin", "limited", true, halted),
        exchange("nado", "maintenance", true, Value::Null),
    ] });
    let statuses = ExchangeStatuses::read(&body).unwrap();
    let ordered = ordered(&statuses);
    let shown: Vec<(&str, &str)> = ordered
        .iter()
        .map(|status| (status.exchange.as_str(), state_text(status.trading)))
        .collect();
    assert_eq!(
        shown,
        [
            ("nado", "Maintenance"),
            ("kucoin", "Limited"),
            ("aster", "Not published"),
            ("binance", "Normal")
        ]
    );
    assert_ne!(state_color(Trading::Unpublished), theme::SUCCESS);
    assert_ne!(state_color(Trading::Unknown), theme::SUCCESS);
    // What an exchange does not say of its coins is not that all can be moved.
    assert_eq!(halted_text(&ordered[3]), "—");

    let (mut app, network) = ferris_bench::start_manual(
        nsh_testing::windowed_root::<Exchanges>(),
        status_routes(200, body),
    );
    app.wait_for("id:events-exchange-aster >> text:Not published")
        .unwrap();
    assert!(reads(
        &app,
        "events-summary",
        "4 exchanges · 2 with a problem · 1 publishes no status"
    ));
    let top = |id: &str| {
        let nodes = app.screen().layout_nodes();
        let node = nodes
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id));
        node.unwrap().bounds.origin.y.0
    };
    assert!(top("events-exchange-nado") < top("events-exchange-aster"));
    // A press shows the coins that cannot be moved, and hides them.
    assert!(!app.shows("No withdrawals"));
    app.press("id:events-exchange-kucoin").unwrap();
    app.wait_for("No withdrawals").unwrap();
    assert!(app.shows("USDT") && app.shows("TON"));
    app.press("id:events-exchange-kucoin").unwrap();
    app.wait_until("them hidden", WAIT, |screen| {
        !screen.texts().contains(&"No withdrawals")
    })
    .unwrap();

    // It is asked for only while that view shows.
    app.press("id:events >> label:View").unwrap();
    app.press("role:option[Upcoming]").unwrap();
    // Not for one of its events: the clock is the real one, and they pass.
    app.wait_until("another view", WAIT, |screen| {
        !screen.matches("id:events-exchange-aster").unwrap()
    })
    .unwrap();
    let so_far = asked_times(&network, "/v1/exchange-status");
    app.run_for(Duration::from_secs(70)).unwrap();
    assert_eq!(asked_times(&network, "/v1/exchange-status"), so_far);
}

#[test]
fn a_server_without_the_exchanges_status_still_has_its_events() {
    let none = json!({ "error": { "code": "NOT_FOUND", "message": "no such route" } });
    let (mut app, _) = ferris_bench::start_manual(
        nsh_testing::windowed_root::<Exchanges>(),
        status_routes(404, none),
    );
    app.wait_for(&format!("text:{STATUS_UNAVAILABLE}")).unwrap();
    app.press("id:events >> label:View").unwrap();
    app.press("role:option[Upcoming]").unwrap();
    app.wait_for("id:events-list").unwrap();
    assert!(!app.shows(STATUS_UNAVAILABLE));
}

/// The Fed's decision a day ahead with `odds`, and the one after it.
fn decisions(odds: Value) -> Value {
    let decision = |id: &str, days: f64, odds: Value| {
        let more = json!({ "importance": "high", "title": "Fed decision", "odds": odds });
        event(id, "fed", NOW + days * DAY_MS, more)
    };
    json!({ "events": [
        decision("next", 1.0, odds),
        decision("later", 43.0, Value::Null),
    ] })
}

#[test]
fn a_decision_has_its_odds_under_it_and_one_without_has_no_line() {
    let odds = |increase: f64, hold: Value, decrease: f64| json!({ "increase": increase, "hold": hold, "decrease": decrease, "source": "Hyperliquid" });
    let read = |odds: Value| Events::read(&decisions(odds)).unwrap();
    let priced = read(odds(0.891, json!(0.102), 0.007));
    let (next, later) = (&priced.events[0], &priced.events[1]);
    assert_eq!(
        odds_text(next, NOW).unwrap(),
        "Hike 89%  Hold 10%  Cut 1%  Hyperliquid"
    );
    assert_eq!(likeliest_text(next, NOW).unwrap(), "Hike 89%");
    assert_eq!(
        (odds_text(later, NOW), likeliest_text(later, NOW)),
        (None, None)
    );
    // Once it is out there is nothing to bet on, and a way without a price
    // leaves no odds of the others.
    assert_eq!(odds_text(next, NOW + DAY_MS), None);
    let unpriced = read(odds(0.9, Value::Null, 0.1));
    assert_eq!(odds_text(&unpriced.events[0], NOW), None);
    // What is not nothing is not said to be.
    let sure = read(odds(0.997, json!(0.003), 0.0));
    let sure = odds_text(&sure.events[0], NOW).unwrap();
    assert_eq!(sure, "Hike 100%  Hold <1%  Cut 0%  Hyperliquid");

    let shown = [
        (odds(0.891, json!(0.102), 0.007), true),
        (Value::Null, false),
    ];
    for (odds, has) in shown {
        let (mut app, _) = open(nsh_testing::windowed_root::<Plain>(), 200, decisions(odds));
        app.wait_for("id:events-list >> text:Fed decision").unwrap();
        // The bar has the likeliest beside the countdown.
        assert!(reads(&app, "events-next", "24:00:00"));
        assert_eq!(reads(&app, "events-next", "Hike 89%"), has);
        let line = "Hike 89%  Hold 10%  Cut 1%  Hyperliquid";
        assert_eq!(reads(&app, "events-odds", line), has);
    }
}
