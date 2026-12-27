use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use nsh_core::{prelude::*, time::unix_ms};
use nsh_engine::HttpRequest;
use nsh_testing::{StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Funding, Listing, Row, UNAVAILABLE, cell_of, coin_of, listing_of, sum_hint},
    settings::{Column, Show, YieldsSettings},
};
use crate::{
    data::ferris::{MarketSelection, MarketType, market_stats::Decimal, yields::YieldList},
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            ferris_bench::{FERRIS, Routes, answer, asked_times, services, start, workspace_of},
            figures::NONE,
            table::{Rows, TableSettings, order_of},
        },
        funding_rates::session::Rate,
        picker::Picker,
    },
};

/// Rates on the coins and on dollars, as the contract answers them.
fn rates() -> Value {
    let rate = |id: &str, asset: &str, kind: &str, symbol: &str, apr: Value, borrow: Value| {
        json!({
            "id": id, "asset": asset, "kind": kind, "project": id, "chain": "Ethereum",
            "symbol": symbol, "apy": apr, "apyReward": null, "apr": apr, "apyMean30d": 4.1,
            "borrowApy": borrow, "borrowApr": borrow, "sizeUsd": 15_173_893_553_u64,
        })
    };
    json!({
        "source": "defillama", "sourceUrl": "https://defillama.com/yields",
        "fetchedAt": 1_798_344_000_000_u64, "stale": false,
        "yields": [
            rate("lido", "ETH", "staking", "STETH", json!(5.0), Value::Null),
            rate("aave-v3", "ETH", "lending", "WETH", json!(1.6), json!(1.94)),
            rate("jito", "SOL", "staking", "JITOSOL", json!(6.2), Value::Null),
            rate("maple", "USD", "savings", "USDC", json!(4.77), Value::Null),
            rate("aave-v3", "USD", "lending", "USDC", json!(3.5), json!(4.5)),
        ],
    })
}

fn list() -> YieldList {
    YieldList::read(&rates()).expect("the rates")
}

fn market(base: &str, kind: MarketType) -> MarketSelection {
    MarketSelection {
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        kind,
        ..MarketSelection::bybit_btc_usdt()
    }
}

fn paying(apr: f64) -> Result<Funding, String> {
    Ok(Funding {
        apr,
        written: Rate::of(&Decimal(apr.to_string())),
        interval: "8h".to_owned(),
        stale: false,
    })
}

/// The names shown and their sums with the perpetual.
fn sums(listing: &Listing) -> Vec<(String, String)> {
    let read = |row: &Row| (row.name.clone(), cell_of(row, Column::WithShort).0);
    listing.rows.iter().map(read).collect()
}

#[test]
fn a_rate_on_the_coin_adds_up_with_what_a_short_receives() {
    let ether = market("ETH", MarketType::Perp);
    let of =
        |funding: &Result<Funding, String>| listing_of(&list(), &ether, Show::Both, Some(funding));
    let sum = |name: &str, sum: &str| (name.to_owned(), sum.to_owned());
    let listing = of(&paying(8.0));
    assert_eq!(
        sums(&listing),
        [
            sum("Lido", "+13.00%"),
            sum("Aave V3", "+9.60%"),
            sum("Maple", NONE),
            sum("Aave V3", NONE),
        ]
    );
    let staked = &listing.rows[0];
    assert_eq!(
        sum_hint(staked, Some(&paying(8.0))),
        "5.00% supplied, and +8.00% funding, which a short receives. Before costs, at today's \
         rates"
    );
    assert!(sum_hint(&listing.rows[2], Some(&paying(8.0))).contains("on dollars"));
    // Negative funding is a short's cost.
    assert_eq!(
        cell_of(&of(&paying(-7.0)).rows[0], Column::WithShort).0,
        "-2.00%"
    );

    // Without funding there is no sum, and the rates stay.
    let missing = of(&Err("Bybit does not say.".to_owned()));
    assert!(sums(&missing).iter().all(|(_, sum)| sum == NONE));
    assert_eq!(cell_of(&missing.rows[0], Column::Supply).0, "5.00%");
    assert_eq!(sum_hint(&missing.rows[0], None), "Bybit does not say.");
    let spot = listing_of(&list(), &market("ETH", MarketType::Spot), Show::Both, None);
    assert!(sums(&spot).iter().all(|(_, sum)| sum == NONE));
    assert!(sum_hint(&spot.rows[0], None).contains("Pick the coin's perpetual"));
}

#[test]
fn the_rates_are_of_the_coin_the_dollar_or_both() {
    let names = |base: &str, show: Show| {
        let listing = listing_of(&list(), &market(base, MarketType::Perp), show, None);
        let assets = listing.rows.iter().map(|row| row.rate.asset.clone());
        (assets.collect::<Vec<_>>().join(" "), listing.without)
    };
    let none = |base: &str| Some(base.to_owned());
    assert_eq!(
        names("ETH", Show::Both),
        ("ETH USD USD ETH".to_owned(), None)
    );
    assert_eq!(names("ETH", Show::Coin), ("ETH ETH".to_owned(), None));
    assert_eq!(names("ETH", Show::Dollars), ("USD USD".to_owned(), None));
    // Nothing is listed of it: the dollar's, whichever is picked.
    assert_eq!(
        names("PEPE", Show::Both),
        ("USD USD".to_owned(), none("PEPE"))
    );
    assert_eq!(
        names("PEPE", Show::Coin),
        ("USD USD".to_owned(), none("PEPE"))
    );
    assert_eq!(names("PEPE", Show::Dollars), ("USD USD".to_owned(), None));
    // A market of a dollar has the dollar's for its own.
    assert_eq!(coin_of(&market("USDC", MarketType::Spot)), "USD");
    assert_eq!(names("USDC", Show::Coin), ("USD USD".to_owned(), None));
}

#[test]
fn rows_order_by_what_shows_and_those_without_come_last() {
    let funding = paying(8.0);
    let ether = market("ETH", MarketType::Perp);
    let listing = listing_of(&list(), &ether, Show::Both, Some(&funding));
    let order = |column, descending| {
        let order = order_of(&listing, column, descending, |_| true);
        let rows = order.iter().map(|at| listing.rows()[*at].rate.apr.unwrap());
        rows.collect::<Vec<_>>()
    };
    assert_eq!(order(Column::Supply, true), [5.0, 4.77, 3.5, 1.6]);
    assert_eq!(order(Column::Supply, false), [1.6, 3.5, 4.77, 5.0]);
    assert_eq!(order(Column::WithShort, true), [5.0, 1.6, 4.77, 3.5]);
    assert_eq!(order(Column::Borrow, false), [1.6, 3.5, 5.0, 4.77]);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let defaults = YieldsSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(defaults.market(), MarketSelection::bybit_btc_usdt());
    assert_eq!(
        (defaults.show(), defaults.link()),
        (Show::Both, Some(LinkColor::Blue))
    );
    assert_eq!(
        (defaults.sort(), defaults.descending()),
        (Column::WithShort, true)
    );

    let changed = defaults
        .clone()
        .with_linked_market(market("ETH", MarketType::Perp))
        .with_show(Show::Coin)
        .with_link(None)
        .sorted_by(Column::Borrow)
        .toggled(Column::Chain)
        .expect("it can be hidden");
    let saved = serde_json::to_value(&changed).unwrap();
    assert_eq!(saved["market"]["base"], json!("ETH"));
    assert_eq!(
        (&saved["show"], &saved["linkColor"]),
        (&json!("coin"), &json!(""))
    );
    assert_eq!(saved["sort"], json!("borrow"));
    assert_eq!(YieldsSettings::from(saved), changed);
    // Rows are not left in the order of a column that went.
    let hidden = changed.toggled(Column::Borrow).unwrap();
    assert_eq!(hidden.sort(), Column::WithShort);
    // Nothing is in the order of sums where there are none, or none show.
    assert_eq!(hidden.clone().with_rates_alone(true).sort(), Column::Supply);
    let hidden = hidden.toggled(Column::WithShort).unwrap();
    assert_eq!((hidden.sort(), hidden.descending()), (Column::Supply, true));
    // The supply rate picked is kept, on whichever market.
    let picked = defaults
        .clone()
        .with_rates_alone(true)
        .sorted_by(Column::Supply);
    let picked = serde_json::to_value(picked.sorted_by(Column::Supply)).unwrap();
    assert_eq!(picked, json!({ "sort": "supply" }));

    let damaged = json!({ "market": 7, "show": "euros", "sort": "luck", "columns": ["gone"] });
    assert_eq!(YieldsSettings::from(damaged), defaults);
    assert_eq!(YieldsSettings::from(json!("yields")), defaults);
}

#[test]
fn the_registry_lists_it_as_a_linkable_market_widget() {
    let kind = WidgetKind::from_id("yields").expect("it is registered");
    assert_eq!(
        (kind.title(), kind.category()),
        ("Yields", Category::Market)
    );
    let settings = WidgetSettings::new(kind);
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    assert!(
        settings
            .with_market(&market("ETH", MarketType::Perp))
            .is_some()
    );
}

/// Bybit's statistics: ether's perpetual pays 8% a year, bitcoin's does not
/// say what.
fn statistics() -> Value {
    let now = unix_ms();
    let perpetual = |base: &str, yearly: Value| {
        json!({
            "exchange": "bybit", "symbol": format!("{base}/USDT"), "base": base,
            "quote": "USDT", "type": "perp", "active": true, "category": "linear",
            "settle": "USDT", "marketId": format!("bybit:{base}"),
            "exchangeMarketId": format!("{base}USDT"),
            "fields": { "funding": {
                "state": "available", "receivedTimestamp": now,
                "value": {
                    "rate": "0.0001", "paymentIntervalMs": 28_800_000,
                    "equivalents": { "annualizedPercent": yearly },
                },
            } },
        })
    };
    json!({
        "timestamp": now,
        "coverage": { "returnedMarkets": 2, "enumerationComplete": true },
        "markets": [perpetual("BTC", Value::Null), perpetual("ETH", json!("8"))],
    })
}

/// Ferris's answers, the rates only while `served`.
fn routes(served: &Arc<AtomicBool>) -> Routes {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot"] });
    let supported = json!({ "state": "supported" });
    let capabilities = json!({ "exchanges": [{
        "exchange": "bybit", "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported", "scope": { "exchange": "bybit", "params": {} },
            "fields": { "perp": { "funding": supported }, "spot": { "volume24h": supported } },
            "pollIntervalMs": 5000, "staleAfterMs": 60_000,
        },
    }] });
    let handler = |of: Box<dyn Fn() -> (u16, Value) + Send + Sync>| {
        StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
            let (status, body) = of();
            answer(reply, status, &body);
        }))
    };
    let served = served.clone();
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            handler(Box::new(move || (200, capabilities.clone()))),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            handler(Box::new(|| (200, json!([])))),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarketStats"),
            handler(Box::new(|| (200, statistics()))),
        ),
        (
            format!("GET {FERRIS}/v1/defillama/yields"),
            handler(Box::new(move || {
                if served.load(Ordering::Relaxed) {
                    (200, rates())
                } else {
                    (404, Value::Null)
                }
            })),
        ),
    ]
}

/// The Yields, with buttons that send a market to blue.
#[component]
fn Linked() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::Yields);
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let button = |name: &'static str, base: &'static str, kind: MarketType| {
        view()
            .px(px(8.0))
            .role(AccessibilityRole::Button)
            .label(name)
            .on_press(move || {
                workspace.update(|state| {
                    layout::link_market(state, LinkColor::Blue, &market(base, kind), None);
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
                .child(button("send ether", "ETH", MarketType::Perp))
                .child(button("send spot", "ETH", MarketType::Spot))
                .child(button("send pepe", "PEPE", MarketType::Perp)),
        )
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

#[test]
fn a_market_sent_to_its_color_has_its_funding_beside_the_rates() {
    let served = Arc::new(AtomicBool::new(true));
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), routes(&served));
    // Bitcoin, which no rate is of and whose funding is not said.
    app.wait_for("No rates for BTC").unwrap();
    app.wait_for("Bybit does not say what this market pays a year.")
        .unwrap();
    assert!(app.shows("4.77%") && !app.shows("5.00%"));
    app.wait_for("Supply APR ▾").unwrap();

    app.press("label:send ether").unwrap();
    app.wait_for("+13.00%").unwrap();
    assert!(app.shows("8%") && app.shows("a year · shorts receive it · every 8h"));
    assert!(!app.shows("No rates for BTC"));
    // The sums order the rows until told otherwise.
    app.wait_for("With short perp ▾").unwrap();
    assert!(!app.shows("Supply APR ▾"));
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.starts_with("4 rates · as of"))
    );

    // Spot has no funding, so neither a row of it nor a sum.
    app.press("label:send spot").unwrap();
    app.wait_until("no sum", WAIT, |screen| !screen.shows("+13.00%"))
        .unwrap();
    assert!(app.shows("5.00%") && !app.shows("Funding"));

    app.press("label:send pepe").unwrap();
    app.wait_for("No rates for PEPE").unwrap();
    app.wait_for("Bybit's statistics do not list this market.")
        .unwrap();
    assert!(app.shows("3.50%"));
    assert_eq!(asked_times(&network, "/v1/defillama/yields"), 1);
}

#[component]
fn Alone() -> impl IntoElement {
    let ether = serde_json::to_value(market("ETH", MarketType::Perp)).expect("it saves");
    workspace_of(WidgetKind::Yields, Some(json!({ "market": ether })))
}

#[test]
fn the_controls_pick_the_rates_and_hide_columns() {
    let served = Arc::new(AtomicBool::new(true));
    let (mut app, _network) = start(nsh_testing::windowed_root::<Alone>(), routes(&served));
    app.wait_for("+13.00%").unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:yields-settings").unwrap();
    app.press("id:yields-settings >> label:With short perp")
        .unwrap();
    app.wait_for_gone("id:yields-title-withShort", WAIT)
        .unwrap();
    app.press("id:yields-settings >> label:Show").unwrap();
    app.press("role:option[Coin]").unwrap();
    app.wait_until("dollars go", WAIT, |screen| !screen.shows("4.77%"))
        .unwrap();
    assert!(app.shows("5.00%"));
}

#[test]
fn a_server_without_the_rates_is_said_plainly() {
    let served = Arc::new(AtomicBool::new(false));
    let (mut app, _network) = start(nsh_testing::windowed_root::<Alone>(), routes(&served));
    app.wait_for(UNAVAILABLE).unwrap();
    // What the perpetual pays is known all the same.
    app.wait_for("8%").unwrap();
    assert!(!app.shows("Loading rates…") && !app.shows("No rates."));
}
