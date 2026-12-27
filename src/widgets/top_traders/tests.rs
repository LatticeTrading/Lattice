//! The Top Traders' tests: what its settings save, how its cells read, and
//! the widget over a stubbed Ferris: both lists, the orders its titles ask
//! for, the search, the card a row opens, and a server without the lists.

use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_engine::HttpRequest;
use nsh_testing::{Headless, StubNetwork, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{UNAVAILABLE, age},
    settings::{Least, List, TopTradersSettings},
    view::{spelled, summary},
};
use crate::{
    data::{ferris::rankings::Head, portfolio::Period},
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::ferris_bench::{
            FERRIS, Routes, answer, asked, member, route_of, start, workspace_of,
        },
    },
};

const WHALE: &str = "0x87f9cd15f5050a9283b8896300f7c8cf69ece2cf";
const BOBBY: &str = "0x0123456789abcdef0123456789abcdef01234567";
const HLP: &str = "0xdfc24b077bc1425ad1dea75bcb6f8158e10df303";

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let read = |value: Value| TopTradersSettings::from(value);
    let saved = |settings: &TopTradersSettings| serde_json::to_value(settings).unwrap();
    let defaults = read(json!({}));
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        (defaults.list(), defaults.period(), defaults.least()),
        (List::Traders, Period::Month, Least::TenThousand)
    );
    let chosen = json!({
        "list": "vaults", "period": "allTime", "minValue": 0,
        "traders": { "sort": "roi" }, "vaults": { "sort": "age", "reversed": true },
    });
    assert_eq!(saved(&read(chosen.clone())), chosen);
    // What is no choice is the default; a figure between two is the lower.
    let odd = json!({
        "list": "whales", "period": 3, "minValue": -5,
        "traders": { "sort": "name" }, "vaults": 7,
    });
    assert_eq!(saved(&read(odd)), json!({}));
    assert_eq!(
        read(json!({ "minValue": 250_000 })).least(),
        Least::HundredThousand
    );
}

#[test]
fn names_ages_and_counts_read_as_they_are() {
    assert_eq!(spelled(BOBBY, None), BOBBY);
    assert!(spelled(BOBBY, Some("Bobby")).starts_with(BOBBY));

    let day = 86_400_000.0;
    assert_eq!(age(0.0, day * 0.5), "0d");
    assert_eq!(age(0.0, day * 364.0), "364d");
    assert_eq!(age(0.0, day * 850.0), "2y 120d");

    let of = |shown, total| {
        let head = Head {
            total,
            ..Head::default()
        };
        summary(shown, &head, ["trader", "traders"], ClockPrefs::default())
    };
    assert_eq!(of(500, 12_804), "500 of 12,804 traders");
    assert_eq!(
        (of(2, 2), of(1, 1)),
        ("2 traders".into(), "1 trader".into())
    );
    let left_out = Head {
        total: 47_671,
        holders_left_out: 1_204,
        ..Head::default()
    };
    assert_eq!(
        summary(500, &left_out, ["trader", "traders"], ClockPrefs::default()),
        "500 of 47,671 traders · 1,204 holders left out"
    );
}

fn trader(address: &str, name: Value, pnl: Value, roi: f64) -> Value {
    json!({ "address": address, "name": name, "accountValue": 99_100_000.0, "pnl": pnl,
            "roi": roi, "volume": 224_158_607.87 })
}

/// Ferris with two traders, the first of whom depends on the order, and one
/// vault.
fn ranked() -> Routes {
    let route = StubRoute::Handler(Arc::new(|request: HttpRequest, reply| {
        let (path, query) = route_of(&request);
        let asked = |name| member(&query, name).unwrap_or_default().to_owned();
        let head = |page: &str| {
            json!({ "source": "hyperliquid", "stale": false, "period": asked("period"),
                    "sourceUrl": format!("https://app.hyperliquid.xyz/{page}"),
                    "fetchedAt": 1_798_337_000_000_u64 })
        };
        let body = match path.as_str() {
            "/v1/hyperliquid/traders" => {
                let whale = trader(WHALE, Value::Null, json!(1_250_000.5), 0.0127);
                let bobby = trader(BOBBY, json!("Bobby"), Value::Null, 0.5);
                let mut rows = vec![whale, bobby];
                if asked("sort") == "roi" {
                    rows.reverse();
                }
                rows.retain(|row| !asked("search").eq("bob") || row["name"] == "Bobby");
                let mut body = head("leaderboard");
                body["total"] = json!(if rows.len() == 1 { 1 } else { 48_854 });
                body["traders"] = Value::Array(rows);
                body
            }
            "/v1/hyperliquid/vaults" => {
                let mut body = head("vaults");
                body["total"] = json!(1);
                body["vaults"] = json!([{
                    "address": HLP, "name": "Hyperliquidity Provider (HLP)", "leader": BOBBY,
                    "relationship": "parent", "tvl": 139_443_239.35, "apr": 0.078,
                    "pnl": -1_160_000.0, "createdAt": 1_683_849_600_000_u64, "closed": false,
                }]);
                body
            }
            _ => return answer(reply, 404, &json!({ "detail": "Not Found" })),
        };
        answer(reply, 200, &body);
    }));
    vec![(format!("{FERRIS}/*"), route)]
}

#[component]
fn Default() -> impl IntoElement {
    workspace_of(WidgetKind::TopTraders, None)
}

fn started(routes: Routes) -> (Headless, Arc<StubNetwork>) {
    start(nsh_testing::windowed_root::<Default>(), routes)
}

/// What was last asked of a list.
fn last(network: &StubNetwork) -> String {
    let mut asked = asked(network);
    asked.retain(|route| route.contains("?period="));
    asked.pop().unwrap_or_default()
}

#[test]
fn both_lists_show_and_a_title_asks_ferris_for_its_order() {
    let (mut app, network) = started(ranked());
    app.wait_for("text:Bobby").unwrap();
    assert_eq!(
        last(&network),
        "/v1/hyperliquid/traders?period=month&sort=pnl&order=desc&minAccountValue=10000&limit=500"
    );
    let screen = app.screen();
    assert!(screen.shows("$99.10M") && screen.shows("+$1.250M") && screen.shows("+1.27%"));
    // Bobby's PnL is missing, which is not zero.
    assert!(screen.shows("—"));
    assert!(screen.shows("Hyperliquid"));

    // The return's title asks for the list by it, largest first, then
    // smallest.
    app.press("label:Sort by ROI").unwrap();
    app.wait_until("sort=roi&order=desc", WAIT, |_| {
        last(&network).contains("sort=roi&order=desc")
    })
    .unwrap();
    app.press("label:Sort by ROI").unwrap();
    app.wait_until("sort=roi&order=asc", WAIT, |_| {
        last(&network).contains("sort=roi&order=asc")
    })
    .unwrap();

    app.press("label:List").unwrap();
    app.press("role:option[Vaults]").unwrap();
    app.wait_for("text:Hyperliquidity Provider (HLP)").unwrap();
    assert_eq!(
        last(&network),
        "/v1/hyperliquid/vaults?period=month&sort=tvl&order=desc&minTvl=10000&limit=500"
    );
    let screen = app.screen();
    assert!(screen.shows("$139.4M") && screen.shows("+7.80%") && screen.shows("-$1.160M"));
    // The oldest is the one made first.
    app.press("label:Sort by Age").unwrap();
    app.wait_until("sort=createdAt&order=asc", WAIT, |_| {
        last(&network).contains("sort=createdAt&order=asc")
    })
    .unwrap();
}

#[test]
fn a_search_asks_once_and_a_row_opens_its_card() {
    let (mut app, network) = started(ranked());
    app.wait_for("text:Bobby").unwrap();
    app.type_text("id:top-traders-search", "bob").unwrap();
    app.wait_for("id:top-traders-summary >> text:1 trader · as of Dec 27 02:03")
        .unwrap();
    let searches = asked(&network);
    let searches: Vec<_> = searches.iter().filter(|r| r.contains("search=")).collect();
    assert_eq!(searches.len(), 1, "{searches:?}");

    app.press("text:Bobby").unwrap();
    app.wait_for("id:wallet-card").unwrap();
    assert!(
        app.screen()
            .matches(&format!("id:wallet-card >> text:{BOBBY}"))
            .unwrap()
    );
    // Named there, it is called that in the ranking at once.
    app.type_text("id:wallet-card-name", "Rival").unwrap();
    app.wait_for("id:top-traders >> text:Rival").unwrap();
}

#[test]
fn a_server_without_the_lists_is_said_so() {
    let routes = vec![(
        format!("{FERRIS}/*"),
        StubRoute::Handler(Arc::new(|_, reply| {
            answer(reply, 404, &json!({ "detail": "Not Found" }));
        })),
    )];
    let (mut app, _) = started(routes);
    app.wait_for(&format!("text:{UNAVAILABLE}")).unwrap();
}
