//! What the tests of the widgets that show Ethos Network's data share: the
//! routes of a stubbed Ferris ([`routes`], [`losing`], for
//! [`super::ferris_bench`]) that answer as the live one does (shapes read
//! off it on 2026-12-20), and the markets they list ([`listed`]).

use std::{sync::Arc, time::Duration};

use nsh_engine::HttpRequest;
use nsh_testing::{StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use super::ferris_bench::{FERRIS, Routes, answer, member, route_of};

/// When the stubbed Ferris got everything from Ethos.
const FETCHED_MS: u64 = 1_795_268_687_000;
/// The start of the latest bar and the latest score, a whole day.
const LATEST_MS: u64 = 1_795_219_200_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;
/// The bars the stubbed Ferris has of a market at an interval shorter
/// than a week, and of a week.
const BARS: u64 = 337;
const WEEKS: u64 = 10;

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
            "serpinxbt" => json!({ "positive": 1856, "neutral": 90, "negative": 68 }),
            "VitalikButerin" => json!({ "positive": 1159, "neutral": 15, "negative": 3 }),
            "HyperliquidX" => json!({ "positive": 60, "neutral": 2, "negative": 1 }),
            "chameleon_jeff" => json!({ "positive": 109, "neutral": 1, "negative": 0 }),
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
        person(
            "service:x.com:1",
            "Hyperliquid",
            "HyperliquidX",
            2096.0,
            "exemplary",
        ),
        person(
            "service:x.com:2",
            "jeff",
            "chameleon_jeff",
            1997.0,
            "reputable",
        ),
        person("service:x.com:3", "toly", "toly", 1250.0, "neutral"),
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

/// The accounts the stubbed Ferris knows of `coin`: Hyperliquid's project
/// and a founder of it, and Solana's, for whose project Ethos does not
/// answer.
fn token_reply(coin: &str) -> Option<Value> {
    let account = |role: &str, name: Value, handle: Option<&str>| {
        json!({
            "role": role, "roleName": name, "checkedOn": "2026-12-27", "marketId": null,
            "user": handle.and_then(|handle| known(&format!("x:{handle}"))),
        })
    };
    let accounts = match coin {
        "HYPE" => [
            account("project", Value::Null, Some("HyperliquidX")),
            account("founder", json!("Co-founder"), Some("chameleon_jeff")),
        ],
        "SOL" => [
            account("project", Value::Null, None),
            account("founder", json!("Co-founder"), Some("toly")),
        ],
        _ => return None,
    };
    Some(credited(
        "https://app.ethos.network",
        false,
        json!({ "symbol": coin, "geckoId": null, "accounts": accounts }),
    ))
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
        "trustSupply": 1000.0, "distrustSupply": 400.0,
        "backing": backing, "volume24h": day, "volumeTotal": ever,
        "priceChange24h": change,
        "createdAt": 1_792_254_913_000_u64,
        "creatorAddress": "0xDf7d51D8B3D7d96165A4eE5BeD5c573A5F1Cc3ed",
    })
}

/// The stubbed markets, the most traded over the day first, the one with
/// no day's volume last.
fn markets() -> Vec<Value> {
    let people = people();
    vec![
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
    ]
}

/// The stubbed market `id`, as the list has it.
pub(crate) fn listed(id: u64) -> Value {
    markets()
        .into_iter()
        .find(|market| market["id"] == id)
        .expect("the stubbed list has the market")
}

/// The stubbed list of every market.
fn markets_reply() -> Value {
    let markets = markets();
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
    let of = |name: &str, or: &'static str| member(query, name).unwrap_or(or).to_owned();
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

/// How many trades and holders the stubbed market 14 has; the others have
/// none.
const TRADES: u64 = 120;
const HOLDERS: u64 = 60;

/// The rows of a stubbed list that `query` asks for: `limit` of them from
/// the one at `start`, made by `row`.
fn page_of(
    query: &[(String, String)],
    start: u64,
    count: u64,
    row: impl Fn(u64) -> Value,
) -> (Vec<Value>, bool) {
    let limit = member(query, "limit").and_then(|limit| limit.parse().ok());
    let end = count.min(start + limit.unwrap_or(50));
    ((start..end).map(row).collect(), end < count)
}

fn cursor_of(query: &[(String, String)]) -> Option<u64> {
    member(query, "cursor")?.parse().ok()
}

/// A wallet the stubbed Ethos knows nobody by.
fn wallet(at: u64) -> String {
    format!("0x{at:040x}")
}

/// What the stubbed Ferris says of market `id`'s trades: an hour apart,
/// numbered down from [`TRADES`], the latest Brandon S buying trust, the
/// one before Ethos selling distrust, the rest a wallet's.
fn trades_reply(id: u64, query: &[(String, String)]) -> Value {
    let count = if id == 14 { TRADES } else { 0 };
    // The cursor is the number of the last trade before the page.
    let start = cursor_of(query).map_or(0, |last| count + 1 - last);
    let (trades, more) = page_of(query, start, count, |at| {
        let (trader, bought) = match at {
            0 => (people()[0].clone(), true),
            1 => (people()[1].clone(), false),
            _ => (Value::Null, true),
        };
        json!({
            "id": count - at, "timestamp": LATEST_MS - at * HOUR_MS,
            "type": if bought { "buy" } else { "sell" },
            "side": if bought { "trust" } else { "distrust" },
            "amount": 4.0, "shares": 8.0, "price": 0.5,
            "traderAddress": wallet(at), "trader": trader,
        })
    });
    let next = trades
        .last()
        .filter(|_| more)
        .map(|last| last["id"].clone());
    credited(
        "https://app.ethos.network/markets",
        false,
        json!({ "unit": "WHUF", "nextCursor": next, "trades": trades }),
    )
}

/// What the stubbed Ferris says of market `id`'s holders: Serpin Taxt with
/// 250 of its 1,000 trust shares, Brandon S with 100 of its 400 distrust
/// shares, then wallets with fewer and fewer of trust.
fn holders_reply(id: u64, query: &[(String, String)]) -> Value {
    let count = if id == 14 { HOLDERS } else { 0 };
    // The cursor is how many come before the page.
    let start = cursor_of(query).unwrap_or(0);
    let (holders, more) = page_of(query, start, count, |at| {
        let (trader, side, shares) = match at {
            0 => (people()[2].clone(), "trust", 250.0),
            1 => (people()[0].clone(), "distrust", 100.0),
            _ => (Value::Null, "trust", 10.0 - at as f64 * 0.1),
        };
        json!({
            "traderAddress": wallet(at), "trader": trader, "side": side, "shares": shares,
            "firstTradeAt": LATEST_MS - DAY_MS,
        })
    });
    let next = more.then(|| start + holders.len() as u64);
    credited(
        "https://app.ethos.network/markets",
        false,
        json!({ "nextCursor": next, "holders": holders }),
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
    let (path, query) = route_of(&request);
    let path = path.replace("%3A", ":");
    let of = |name: &str| member(&query, name);
    let missing = |message: &str| (404, json!({ "code": "NOT_FOUND", "message": message }));
    let route: Vec<&str> = path
        .strip_prefix("/v1/ethos/")
        .unwrap_or_default()
        .split('/')
        .collect();
    let (status, body) = match route.as_slice() {
        ["markets"] => (200, markets_reply()),
        ["markets", id, "candles"] => match id.parse() {
            Ok(id) => (200, candles_reply(id, &query)),
            Err(_) => (
                400,
                json!({ "code": "VALIDATION_ERROR",
                    "message": format!("`{id}` is not a market id") }),
            ),
        },
        ["markets", id, "trades"] => (200, trades_reply(id.parse().unwrap_or(0), &query)),
        ["markets", id, "holders"] => (200, holders_reply(id.parse().unwrap_or(0), &query)),
        ["tokens", coin] => match token_reply(coin) {
            Some(reply) => (200, reply),
            None => (
                404,
                json!({ "code": "TOKEN_NOT_MAPPED",
                    "message": format!("no account is mapped to {coin}") }),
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
    answer(reply, status, &body);
}

/// The stubbed Ferris's Ethos routes.
pub(crate) fn routes() -> Routes {
    vec![(
        format!("GET {FERRIS}/v1/ethos/*"),
        StubRoute::Handler(Arc::new(stub)),
    )]
}

/// [`routes`], with what `route` matches (a glob of a path and query under
/// `/v1/ethos/`) answered with a `404 NOT_FOUND` after `delay`: Ethos's,
/// passed on when it lost what it has.
pub(crate) fn losing(route: &str, delay: Duration) -> Routes {
    let mut lost = StubResponse::default();
    lost.status = 404;
    lost.body =
        serde_json::to_vec(&json!({ "code": "NOT_FOUND", "message": "not found on Ethos" }))
            .expect("the answer is JSON");
    lost.delay = delay;
    let mut answered = vec![(format!("GET {FERRIS}/v1/ethos/{route}"), lost.into())];
    answered.extend(routes());
    answered
}
