//! What accounts have on others' exchanges, over a stubbed Hyperliquid with
//! two of them: how often open orders are asked for of many accounts, what
//! is asked when all exchanges at once is refused, and which positions are
//! whose report.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{prelude::*, storage::Storage, time::Clock};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use super::*;
use crate::data::{
    DataConfig, DataServices, ferris::FerrisConfig, hyperliquid::HyperliquidConfig,
    net::ScriptedSocket, portfolio::Account,
};

const HYPERLIQUID: &str = "https://hyperliquid.test";
/// The storage key a test says under how many accounts are watched.
const ACCOUNTS: &str = "lattice.test.accounts";

/// How many accounts are watched as if somebody were alerted about them.
const ALERTED: usize = 50;

/// What was asked, with how many seconds in.
type Asked = Arc<Mutex<Vec<(f64, Value)>>>;

/// The accounts watched, each with a line that says its open orders and one
/// that says its positions, on Hyperliquid's own exchange and on others'.
#[component]
fn Desk() -> impl IntoElement {
    let services = DataServices::provide_with(DataConfig {
        ferris: FerrisConfig {
            http_base: "https://ferris.test".to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        },
        hyperliquid: HyperliquidConfig {
            http_base: HYPERLIQUID.to_owned(),
            transport: Some(ScriptedSocket::new(|_| Vec::new()).transport()),
            ..HyperliquidConfig::production()
        },
        ..DataConfig::default()
    });
    let accounts: usize = Storage::get_item(ACCOUNTS).unwrap().parse().unwrap();
    // The most there may be: their positions too, as often as somebody who is
    // alerted about them asks.
    let alerted = accounts == ALERTED;
    let lines = (0..accounts).map(|number| {
        let account = Account {
            venue: "hyperliquid".to_owned(),
            address: format!("0x{number:040x}"),
        };
        let portfolio = &services.portfolio;
        let orders = portfolio.watch_open_orders(&account).unwrap();
        let orders = orders.release_on_cleanup();
        if alerted {
            let every = portfolio.alert_every("hyperliquid", accounts);
            let own = portfolio.watch_margin_every(&account, every).unwrap();
            own.release_on_cleanup();
            let beyond = portfolio.watch_builder_margin(&account).unwrap();
            beyond.release_on_cleanup();
        }
        // Many accounts are about their orders alone.
        let margins = (accounts == 1).then(|| {
            [
                portfolio.watch_margin(&account).unwrap(),
                portfolio.watch_builder_margin(&account).unwrap(),
            ]
            .map(crate::data::net::Watch::release_on_cleanup)
        });
        let names = |names: Vec<&str>| names.join(" ");
        let orders = text(move || {
            orders.with(|state| match (&state.data, &state.error) {
                (Some(orders), _) => {
                    let listed = orders.0.iter().map(|order| order.instrument.as_str());
                    format!("orders: {}", names(listed.collect()))
                }
                (None, Some(error)) => format!("refused: {}", error.message),
                (None, None) => "loading".to_owned(),
            })
        });
        let margins = margins.into_iter().flatten().zip(["own", "builders"]);
        let positions = margins.map(|(state, whose)| {
            text(move || {
                state.with(|state| {
                    let held = state.data.iter().flat_map(|margin| &margin.positions);
                    let held = held.map(|position| position.instrument.as_str());
                    format!("{whose}: {}", names(held.collect()))
                })
            })
        });
        let positions: Vec<_> = positions.collect();
        view().child(orders).children(positions)
    });
    view().flex_col().children(lines.collect::<Vec<_>>())
}

/// The app watching `accounts` accounts, over a Hyperliquid that takes
/// [`ALL_DEXS`] or `refuses` it as a dex it does not know; and what is asked.
fn start(accounts: usize, refuses: bool) -> (Headless, Asked) {
    let clock = Clock::manual(SystemTime::now());
    let (asked, from) = (Asked::default(), clock.unix_ms());
    let (kept, now) = (asked.clone(), clock.clone());
    let answer = move |request: HttpRequest, reply: StubReply| {
        let body: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap(),
            _ => Value::Null,
        };
        let at = (now.unix_ms() - from) / 1000.0;
        kept.lock().unwrap().push((at, body.clone()));
        let order = |coin: &str, oid: u64| json!({ "coin": coin, "side": "B", "oid": oid });
        let state = |coin: &str| {
            json!({ "assetPositions": [{ "position": { "coin": coin, "szi": "1.0" } }],
                    "marginSummary": { "accountValue": "5.0" } })
        };
        let dex = body["dex"].as_str();
        let answer = match (body["type"].as_str().unwrap(), dex) {
            ("perpDexs", _) => json!([null, { "name": "xyz" }, { "name": "flx" }]),
            ("frontendOpenOrders", Some(ALL_DEXS)) if refuses => Value::Null,
            ("frontendOpenOrders", Some(ALL_DEXS)) => {
                json!([order("BTC", 1), order("xyz:SILVER", 2)])
            }
            ("frontendOpenOrders", None) => json!([order("BTC", 1)]),
            ("frontendOpenOrders", Some("xyz")) => json!([order("xyz:SILVER", 2)]),
            ("frontendOpenOrders", Some("flx")) => json!([]),
            ("clearinghouseState", None) => state("ETH"),
            ("clearinghouseState", Some("xyz")) => state("xyz:GOLD"),
            ("clearinghouseState", Some("flx")) => state("flx:TSLA"),
            other => panic!("{other:?}"),
        };
        let mut response = StubResponse::default();
        response.status = if answer.is_null() { 500 } else { 200 };
        response.body = serde_json::to_vec(&answer).unwrap();
        reply.send(response);
    };
    let network = StubNetwork::new([(
        format!("POST {HYPERLIQUID}/info"),
        StubRoute::Handler(Arc::new(answer)),
    )]);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Desk>());
    config.storage = Some(MemoryStorage::new([(
        ACCOUNTS.to_owned(),
        accounts.to_string(),
    )]));
    config.network = Some(Arc::new(network.with_clock(clock.clone())));
    config.clock = clock;
    (Headless::start(config).expect("the app starts"), asked)
}

/// The requests of `kind` so far: when each was made, and its body.
fn of(asked: &Asked, kind: &str) -> Vec<(f64, Value)> {
    let asked = asked.lock().unwrap();
    let those = asked.iter().filter(|(_, body)| body["type"] == kind);
    those.cloned().collect()
}

#[test]
fn an_account_is_asked_about_everywhere_at_once_and_its_positions_apart() {
    let (mut app, asked) = start(1, false);
    app.wait_for("text:orders: BTC xyz:SILVER").unwrap();
    app.wait_for("text:own: ETH").unwrap();
    app.wait_for("text:builders: xyz:GOLD flx:TSLA").unwrap();
    let orders = of(&asked, "frontendOpenOrders");
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].1["dex"], ALL_DEXS);

    // One account's orders every two minutes; the exchanges once an hour.
    app.run_for(Duration::from_secs(10 * 60 + 5)).unwrap();
    assert_eq!(of(&asked, "frontendOpenOrders").len(), 6);
    assert_eq!(of(&asked, "perpDexs").len(), 1);
}

#[test]
fn each_exchange_is_asked_when_all_at_once_is_refused() {
    let (mut app, asked) = start(1, true);
    app.wait_for("text:orders: BTC xyz:SILVER").unwrap();
    let dexes: Vec<Value> = of(&asked, "frontendOpenOrders")
        .into_iter()
        .map(|(_, body)| body["dex"].clone())
        .collect();
    assert_eq!(
        dexes,
        [json!(ALL_DEXS), Value::Null, json!("xyz"), json!("flx")]
    );
}

#[test]
fn many_accounts_orders_are_asked_again_six_seconds_an_account() {
    const ACCOUNTS: usize = 30;
    let (mut app, asked) = start(ACCOUNTS, false);
    app.run_for(Duration::from_secs(20 * 60)).unwrap();
    let asked = of(&asked, "frontendOpenOrders");
    // The first time none waits for the others' turns.
    assert!(asked[..ACCOUNTS].iter().all(|(at, _)| *at < 5.0));
    // From then on ten in any minute at most: a third of what polls may
    // spend.
    let again = &asked[ACCOUNTS..];
    for (at, (from, _)) in again.iter().enumerate() {
        let within = again[at..].iter().take_while(|(to, _)| to - from < 59.5);
        let within = within.count();
        assert!(within <= 10, "{within} from {from}");
    }
    // And each account in its turn, about every three minutes.
    for number in 0..ACCOUNTS {
        let user = format!("0x{number:040x}");
        let times: Vec<f64> = asked
            .iter()
            .filter(|(_, body)| body["user"] == user)
            .map(|(at, _)| *at)
            .collect();
        assert!(times.len() >= 6, "{user}: {times:?}");
        let gaps = times.windows(2).map(|pair| pair[1] - pair[0]);
        assert!(
            gaps.clone().all(|gap| (119.0..=300.0).contains(&gap)),
            "{times:?}"
        );
    }
}

#[test]
fn fifty_accounts_alerted_about_leave_a_third_of_the_polls_to_the_rest() {
    let (mut app, asked) = start(ALERTED, false);
    app.run_for(Duration::from_secs(30 * 60)).unwrap();
    let asked = asked.lock().unwrap();
    // Once everything has been asked for the first time.
    let steady = |at: f64| at >= 10.0 * 60.0;
    let weight = |body: &Value| match body["type"].as_str() {
        Some("clearinghouseState") => 2,
        _ => 20,
    };
    let spent: u32 = asked
        .iter()
        .filter(|(at, _)| steady(*at))
        .map(|(_, body)| weight(body))
        .sum();
    // The orders 200, the positions 100 and those on others' two exchanges
    // 20 (ten of them would be 100): 400 of the 600 polls may spend.
    assert!((290..=340).contains(&(spent / 20)), "{spent} in 20 minutes");
    // Each account's positions once a minute.
    let user = format!("0x{:040x}", 7);
    let own = asked.iter().filter(|(at, body)| {
        steady(*at)
            && body["user"] == user
            && body["type"] == "clearinghouseState"
            && body["dex"].is_null()
    });
    assert!((18..=21).contains(&own.count()));
}

#[test]
fn a_markets_exchange_is_in_its_name() {
    assert!(is_builders("xyz:SILVER"));
    for own in ["BTC", "kPEPE", "@107", "PURR/USDC"] {
        assert!(!is_builders(own), "{own}");
    }
    let listed: PerpDexs =
        serde_json::from_value(json!([null, { "name": "xyz", "fullName": "XYZ" }])).unwrap();
    assert_eq!(listed.names(), ["xyz"]);
}
