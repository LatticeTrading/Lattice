//! What the tests of the widgets that show Ethos Network's data share: a
//! stubbed Ferris that answers its Ethos routes as the live one does
//! (shapes read off it on 2026-12-20), and a workspace of one widget over
//! it.

use std::{sync::Arc, time::Duration};

use nsh_core::{
    element::Root,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use crate::{
    data::{DataServices, ferris::FerrisConfig},
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{WidgetKind, WidgetSettings, picker::Picker},
};

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";
/// When the stubbed Ferris got everything from Ethos.
const FETCHED_MS: u64 = 1_795_268_687_000;
/// The start of the latest bar and the latest score, a whole day.
const LATEST_MS: u64 = 1_795_219_200_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;
/// The bars the stubbed Ferris has of a market at an interval shorter
/// than a week, and of a week.
pub(crate) const BARS: u64 = 337;
pub(crate) const WEEKS: u64 = 10;

/// A person as the stubbed Ethos knows them.
fn person(userkey: &str, name: &str, handle: &str, score: f64, level: &str) -> Value {
    json!({
        "userkey": userkey,
        "profileId": userkey.strip_prefix("profileId:").and_then(|id| id.parse::<u64>().ok()),
        "displayName": name, "username": handle,
        "avatarUrl": format!("https://pbs.twimg.com/profile_images/{handle}.jpg"),
        "score": score, "level": level, "humanVerified": true,
        "profileUrl": format!("https://app.ethos.network/profile/x/{handle}"),
        "reviews": match handle {
            "TrenchmadeB" => json!({ "positive": 15, "neutral": 1, "negative": 3 }),
            "ethos_network" => json!({ "positive": 1204, "neutral": 31, "negative": 12 }),
            _ => json!({ "positive": 0, "neutral": 0, "negative": 0 }),
        },
    })
}

/// The people the stubbed Ethos knows, by userkey.
fn people() -> Vec<Value> {
    vec![
        person(
            "profileId:21086",
            "Brandon S",
            "TrenchmadeB",
            1406.0,
            "known",
        ),
        person(
            "profileId:1",
            "Ethos",
            "ethos_network",
            2386.0,
            "distinguished",
        ),
        person(
            "profileId:8",
            "Serpin Taxt",
            "serpinxbt",
            2000.0,
            "exemplary",
        ),
        person(
            "service:x.com:295218901",
            "vitalik.eth",
            "VitalikButerin",
            2623.0,
            "renowned",
        ),
        person(
            "profileId:51799",
            "vitalik",
            "vitalik51010383",
            1230.0,
            "neutral",
        ),
        person(UNPROFILED, "Ada Okafor", "adaokafor", 1500.0, "known"),
    ]
}

/// The person whose profile the stubbed Ferris fails to get from Ethos,
/// though it has their score history.
pub(crate) const UNPROFILED: &str = "profileId:77";

/// The person under `userkey`, also by the handle it may name them with.
fn known(userkey: &str) -> Option<Value> {
    people().into_iter().find(|person| {
        person["userkey"] == userkey
            || userkey
                .strip_prefix("x:")
                .is_some_and(|handle| person["username"] == handle)
    })
}

/// What every reply of the stubbed Ferris carries.
fn credited(page: &str, stale: bool, mut reply: Value) -> Value {
    let members = reply.as_object_mut().expect("a reply is an object");
    members.insert("source".to_owned(), json!("ethos"));
    members.insert("sourceUrl".to_owned(), json!(page));
    members.insert("fetchedAt".to_owned(), json!(FETCHED_MS));
    members.insert("stale".to_owned(), json!(stale));
    reply
}

/// A market of the stubbed list.
fn market(
    id: u64,
    subject: Value,
    trust: f64,
    change: Value,
    day: Value,
    ever: f64,
    backing: f64,
) -> Value {
    json!({
        "id": id, "subject": subject,
        "trustPrice": trust, "distrustPrice": 1.0 - trust,
        "trustSupply": 114.6, "distrustSupply": 158.6,
        "backing": backing, "volume24h": day, "volumeTotal": ever,
        "priceChange24h": change,
        "createdAt": 1_792_254_913_000_u64,
        "creatorAddress": "0xDf7d51D8B3D7d96165A4eE5BeD5c573A5F1Cc3ed",
    })
}

/// The stubbed list of every market, the most traded over the day first,
/// the one with no day's volume last.
fn markets_reply() -> Value {
    let people = people();
    let markets = vec![
        market(
            20,
            people[0].clone(),
            0.41449915801499737,
            json!(-14.836170159889262),
            json!(28.990352557441973),
            7081.040208629957,
            48.56468005517073,
        ),
        market(
            14,
            people[1].clone(),
            0.912,
            json!(1.25),
            json!(12.5),
            3100.0,
            1200.0,
        ),
        market(
            5,
            people[2].clone(),
            0.792,
            json!(0.0),
            json!(0.0),
            950.5,
            310.25,
        ),
        market(31, Value::Null, 0.5, Value::Null, Value::Null, 0.0, 0.0),
    ];
    credited(
        "https://app.ethos.network/markets",
        false,
        json!({
            "whufUsd": 0.5,
            "summary": { "markets": markets.len(), "backing": 4512.34, "volume24h": 66.34,
                "volumeTotal": 20365.04 },
            "total": markets.len(),
            "markets": markets,
        }),
    )
}

/// The trust price the stubbed market `id` began its bars at, and has now;
/// `None` for a market with no bars.
pub(crate) fn trust_range(id: u64) -> Option<(f64, f64)> {
    match id {
        14 => Some((0.8, 0.912)),
        20 => Some((0.5, 0.4145)),
        _ => None,
    }
}

/// What the stubbed Ferris says of market `id`'s bars for `query`
/// (`interval` and `side`, as the live route reads them): a price that
/// moves evenly from where it began to where it is, each bar opening at
/// the last one's close; nothing for a market with no bars.
fn candles_reply(id: u64, query: &[(String, String)]) -> Value {
    let of = |name: &str, or: &'static str| {
        query
            .iter()
            .find(|(member, _)| member == name)
            .map_or(or, |(_, value)| value.as_str())
            .to_owned()
    };
    let (interval, side) = (of("interval", "1h"), of("side", "trust"));
    let (count, step) = match interval.as_str() {
        "1w" => (WEEKS, 7 * DAY_MS),
        "1d" => (BARS, DAY_MS),
        _ => (BARS, HOUR_MS),
    };
    let priced = |price: f64| {
        if side == "distrust" {
            1.0 - price
        } else {
            price
        }
    };
    let candles: Vec<Value> = match trust_range(id) {
        Some((first, last)) => (0..count)
            .map(|at| {
                let at_price =
                    |at: u64| priced(first + (last - first) * at as f64 / (count - 1) as f64);
                let (open, close) = (at_price(at.saturating_sub(1)), at_price(at));
                let time = LATEST_MS - (count - 1 - at) * step;
                json!([time, open, open.max(close), open.min(close), close, null])
            })
            .collect(),
        None => Vec::new(),
    };
    credited(
        "https://app.ethos.network/markets",
        false,
        json!({
            "marketId": id, "interval": interval, "side": side, "unit": "WHUF",
            "candles": candles,
        }),
    )
}

/// The score the stubbed Ethos had `person` at when the stretch `duration`
/// names began; they are at their own now.
pub(crate) fn score_began(duration: &str) -> f64 {
    match duration {
        "30d" => 2400.0,
        "90d" => 2350.0,
        "1y" => 2232.0,
        _ => 1200.0,
    }
}

/// What the stubbed Ferris says of `person`'s score over `duration`: a
/// point a day for the short stretches and a week for the long, from
/// where it began ([`score_began`]) to what it is; Serpin Taxt's as its
/// last good copy, and vitalik's with no point.
fn score_reply(person: &Value, duration: &str) -> Value {
    let now = person["score"]
        .as_f64()
        .expect("a stubbed person has a score");
    let handle = person["username"].as_str().unwrap_or_default();
    let (count, step) = match duration {
        "30d" => (31, DAY_MS),
        "90d" => (91, DAY_MS),
        "1y" => (53, 7 * DAY_MS),
        _ => (98, 7 * DAY_MS),
    };
    let began = score_began(duration);
    let points: Vec<Value> = match handle {
        "vitalik51010383" => Vec::new(),
        _ => (0..count)
            .map(|at| {
                let score = if at + 1 == count { now } else { began };
                json!([LATEST_MS - (count - 1 - at) * step, score])
            })
            .collect(),
    };
    credited(
        &format!("https://app.ethos.network/profile/x/{handle}/score"),
        handle == "serpinxbt",
        json!({
            "userkey": person["userkey"], "duration": duration,
            "score": now, "level": person["level"], "points": points,
        }),
    )
}

/// What the stubbed Ferris finds for a search of `text`.
fn search_reply(text: &str) -> Value {
    let text = text.to_lowercase();
    let users: Vec<Value> = people()
        .into_iter()
        .filter(|person| {
            ["displayName", "username"].iter().any(|member| {
                person[member]
                    .as_str()
                    .is_some_and(|told| told.to_lowercase().contains(&text))
            })
        })
        .map(|mut person| {
            person["marketId"] = Value::Null;
            person
        })
        .collect();
    credited(
        "https://app.ethos.network",
        false,
        json!({ "total": users.len(), "users": users }),
    )
}

/// Answers the stubbed Ferris's Ethos routes.
fn stub(request: HttpRequest, reply: StubReply) {
    let url = url::Url::parse(&request.url).ok();
    let path = url
        .as_ref()
        .map(|url| url.path().replace("%3A", ":"))
        .unwrap_or_default();
    let query: Vec<(String, String)> = url
        .as_ref()
        .map(|url| url.query_pairs().into_owned().collect())
        .unwrap_or_default();
    let of = |name: &str| {
        query
            .iter()
            .find(|(member, _)| member == name)
            .map(|(_, value)| value.as_str())
    };
    let missing = |message: &str| (404, json!({ "code": "NOT_FOUND", "message": message }));
    let route: Vec<&str> = path
        .strip_prefix("/v1/ethos/")
        .unwrap_or_default()
        .split('/')
        .collect();
    let (status, answer) = match route.as_slice() {
        ["markets"] => (200, markets_reply()),
        ["markets", id, "candles"] => match id.parse() {
            Ok(id) => (200, candles_reply(id, &query)),
            Err(_) => (
                400,
                json!({ "code": "VALIDATION_ERROR",
                    "message": format!("`{id}` is not a market id") }),
            ),
        },
        ["users"] => match of("search") {
            Some(text) if text.chars().count() >= 2 => (200, search_reply(text)),
            _ => (
                400,
                json!({ "code": "VALIDATION_ERROR",
                    "message": "search must be 2 to 100 characters" }),
            ),
        },
        ["users", userkey] if *userkey == UNPROFILED => (
            502,
            json!({ "code": "UPSTREAM_ERROR", "message": "Ethos did not answer" }),
        ),
        ["users", userkey] => match known(userkey) {
            Some(person) => {
                let page = person["profileUrl"].as_str().unwrap_or_default().to_owned();
                (
                    200,
                    credited(
                        &page,
                        false,
                        json!({ "whufUsd": 0.5, "user": person, "market": null }),
                    ),
                )
            }
            None => missing("User not found"),
        },
        ["users", userkey, "score-history"] => match known(userkey) {
            Some(person) => (200, score_reply(&person, of("duration").unwrap_or("90d"))),
            None => missing("User not found"),
        },
        _ => missing("no such route"),
    };
    let mut response = StubResponse::default();
    response.status = status;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// A workspace of one `kind` widget with `saved` as its settings (none:
/// its defaults), with its data services as the shell provides them, over
/// the stubbed Ferris. What a test's root component returns.
pub(crate) fn workspace_of(kind: WidgetKind, saved: Option<Value>) -> impl IntoElement {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, kind);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    if let Some(saved) = saved {
        let settings = WidgetSettings::read(kind, saved);
        assert!(layout::set_tab_settings(&mut workspace, widget, &settings));
    }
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

/// The app rooted at `root` over the stubbed Ferris, and the stub network,
/// which keeps the requests made.
pub(crate) fn start(root: Root) -> (Headless, Arc<StubNetwork>) {
    start_on(root, Vec::new())
}

/// [`start`], with the stubbed Ferris answering what `route` matches (a
/// glob of a path and query under `/v1/ethos/`) with a `404 NOT_FOUND`
/// after `delay`: Ethos's, passed on when it lost what it has.
pub(crate) fn start_losing(
    root: Root,
    route: &str,
    delay: Duration,
) -> (Headless, Arc<StubNetwork>) {
    let mut lost = StubResponse::default();
    lost.status = 404;
    lost.body =
        serde_json::to_vec(&json!({ "code": "NOT_FOUND", "message": "not found on Ethos" }))
            .expect("the answer is JSON");
    lost.delay = delay;
    start_on(
        root,
        vec![(format!("GET {FERRIS}/v1/ethos/{route}"), lost.into())],
    )
}

/// The app rooted at `root` over the stubbed Ferris, which answers with
/// `first` before its routes.
fn start_on(root: Root, mut first: Vec<(String, StubRoute)>) -> (Headless, Arc<StubNetwork>) {
    first.push((
        format!("GET {FERRIS}/v1/ethos/*"),
        StubRoute::Handler(Arc::new(stub)),
    ));
    let network = Arc::new(StubNetwork::new(first));
    (started(root, network.clone()), network)
}

/// The app rooted at `root` over a Ferris that answers nothing: every
/// request fails.
pub(crate) fn start_unanswered(root: Root) -> Headless {
    started(root, Arc::new(StubNetwork::new::<StubRoute>([])))
}

/// The app rooted at `root` over `network`.
fn started(root: Root, network: Arc<StubNetwork>) -> Headless {
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network);
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    Headless::start(config).expect("the app starts")
}

/// What was asked of the stubbed Ferris's Ethos routes so far: each
/// request's path and query, in order.
pub(crate) fn asked(network: &StubNetwork) -> Vec<String> {
    network
        .requests()
        .into_iter()
        .filter_map(|request| {
            request
                .url
                .strip_prefix(FERRIS)
                .filter(|path| path.starts_with("/v1/ethos/"))
                .map(str::to_owned)
        })
        .collect()
}
