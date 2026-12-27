use std::{
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{self, Basis, Row},
    settings::{BasisMonitorSettings, MAX_MARKETS, Refused, Toggle},
    view::gaps,
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, MarketSelection, MarketType, Product, StatsFieldName,
            StatsSnapshot,
            market_stats::{Funding, NextPayment, scheduled_payment},
            stats_scopes,
            universe::FeedSnap,
        },
        net::ApiError,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{Category, WidgetKind, WidgetSettings, funding_rates::session::Sign, picker::Picker},
};

/// A catalog's row for a market, and the id its statistics share.
fn catalog_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
    let perp = kind == "perp";
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{base}{quote}"),
        "exchangeMarketId": format!("{base}{quote}"),
        "category": if exchange == "bybit" && perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A market as the market picker hands it over.
fn market(exchange: &str, base: &str, quote: &str, kind: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, quote, kind), exchange)
        .expect("a catalog row with a symbol")
}

fn perp(exchange: &str, base: &str, quote: &str) -> MarketSelection {
    market(exchange, base, quote, "perp")
}

#[test]
fn the_registry_lists_the_basis_monitor_as_a_linkable_market_widget() {
    let kind = WidgetKind::from_id("basis-monitor").expect("the Basis Monitor is registered");
    assert_eq!(kind, WidgetKind::BasisMonitor);
    assert_eq!(kind.title(), "Basis Monitor");
    assert_eq!(kind.category(), Category::Market);
    // Linked to the default color until told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // A market sent to its color is watched first, and the link is kept.
    let sol = perp("bybit", "SOL", "USDT");
    let sent = red.with_market(&sol).unwrap();
    assert_eq!(sent.link(), Some(Some(LinkColor::Red)));
    let WidgetSettings::BasisMonitor(sent) = sent else {
        panic!("a Basis Monitor's settings");
    };
    assert_eq!(sent.markets().len(), 3);
    assert_eq!(sent.markets()[0], sol);
    // Its saved form reads back as it was.
    let saved = WidgetSettings::BasisMonitor(sent.clone()).to_value();
    assert_eq!(
        WidgetSettings::read(kind, saved),
        WidgetSettings::BasisMonitor(sent)
    );
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing, however they are written out: an eight-hour
    // venue's perpetual and an hourly one's, linked to blue, every column.
    let defaults = BasisMonitorSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    let markets = defaults.markets();
    let named: Vec<(&str, &str, MarketType)> = markets
        .iter()
        .map(|market| {
            (
                market.exchange.as_str(),
                market.symbol.as_str(),
                market.kind,
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            ("bybit", "BTC/USDT", MarketType::Perp),
            ("hyperliquid", "BTC/USDC", MarketType::Perp),
        ]
    );
    let written = json!({
        "markets": markets, "linkColor": "blue",
        "showLastPrice": true, "showSettledFunding": true, "showInterval": true,
    });
    assert_eq!(BasisMonitorSettings::from(written), defaults);
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    assert!(Toggle::ALL.into_iter().all(|toggle| defaults.shows(toggle)));

    // Damage reads as the defaults: no object, members of the wrong type, a
    // list naming no readable market, a color Lattice does not know.
    for damaged in [
        json!(null),
        json!("basis"),
        json!({ "markets": "BTC", "showLastPrice": "no", "linkColor": 7 }),
        json!({ "markets": [null, "BTC", { "exchange": "bybit" }], "linkColor": "teal" }),
    ] {
        assert_eq!(BasisMonitorSettings::from(damaged), defaults);
    }

    // What differs is saved, and reads back: the switches, the link (none
    // is `""`), and the markets, each once, the unreadable ones dropped.
    let (btc, eth) = (
        perp("bybit", "BTC", "USDT"),
        perp("hyperliquid", "ETH", "USDC"),
    );
    let settings = BasisMonitorSettings::from(json!({
        "markets": [btc, null, eth, btc, "ETH"],
        "linkColor": "",
        "showSettledFunding": false,
        "showInterval": "off",
    }));
    assert_eq!(settings.markets(), [btc.clone(), eth.clone()]);
    assert_eq!(settings.link(), None);
    assert!(!settings.shows(Toggle::Settled));
    assert!(settings.shows(Toggle::Interval) && settings.shows(Toggle::Last));
    let saved = serde_json::to_value(&settings).unwrap();
    assert_eq!(
        saved,
        json!({ "markets": [btc, eth], "linkColor": "", "showSettledFunding": false })
    );
    assert_eq!(BasisMonitorSettings::from(saved), settings);
    assert_eq!(
        serde_json::to_value(settings.clone().with_link(Some(LinkColor::Green))).unwrap()["linkColor"],
        json!("green")
    );
    // A switch put back to its default is saved no more.
    let back = settings.clone().with_toggle(Toggle::Settled, true);
    assert_eq!(
        serde_json::to_value(&back)
            .unwrap()
            .get("showSettledFunding"),
        None
    );

    // An explicit empty list is a choice, and is kept.
    let none = BasisMonitorSettings::from(json!({ "markets": [] }));
    assert!(none.markets().is_empty());
    assert_eq!(
        serde_json::to_value(&none).unwrap(),
        json!({ "markets": [] })
    );

    // Changes: a market is added once, replaced in place and removed; what
    // cannot be done says why.
    let sol = perp("bybit", "SOL", "USDT");
    assert_eq!(
        settings.clone().adding(btc.clone()),
        Err(Refused::Duplicate)
    );
    let added = settings.clone().adding(sol.clone()).unwrap();
    assert_eq!(added.markets(), [btc.clone(), eth.clone(), sol.clone()]);
    let doge = perp("bybit", "DOGE", "USDT");
    let replaced = added
        .clone()
        .replacing(&btc.identity(), doge.clone())
        .unwrap();
    assert_eq!(replaced.markets(), [doge.clone(), eth.clone(), sol.clone()]);
    assert_eq!(
        added.clone().replacing(&btc.identity(), eth.clone()),
        Err(Refused::Duplicate)
    );
    // Replacing a market with itself changes nothing, and one that is gone
    // adds.
    assert_eq!(
        added.clone().replacing(&btc.identity(), btc.clone()),
        Ok(added.clone())
    );
    assert_eq!(
        replaced
            .clone()
            .replacing(&btc.identity(), btc.clone())
            .unwrap()
            .markets()
            .len(),
        4
    );
    let removed = added.clone().without(&eth.identity());
    assert_eq!(removed.markets(), [btc.clone(), sol.clone()]);
    assert_eq!(removed.clone().without(&eth.identity()), removed);
    assert_eq!(added.market(&sol.identity()), Some(sol.clone()));
    assert_eq!(removed.market(&eth.identity()), None);
    // Removing down to the defaults saves no markets again.
    let restored = BasisMonitorSettings::default()
        .adding(sol.clone())
        .unwrap()
        .without(&sol.identity());
    assert_eq!(restored, BasisMonitorSettings::default());

    // A linked market is watched first: added there, or moved there. A spot
    // market is taken too (its row says it has no basis).
    let linked = added.clone().with_linked_market(doge.clone());
    assert_eq!(
        linked.markets(),
        [doge, btc.clone(), eth.clone(), sol.clone()]
    );
    let moved = added.clone().with_linked_market(sol.clone());
    assert_eq!(moved.markets(), [sol, btc.clone(), eth]);
    let spot = market("bybit", "BTC", "USDT", "spot");
    assert_eq!(added.with_linked_market(spot.clone()).markets()[0], spot);

    // The table holds so many markets: one more is refused, a linked one
    // takes the last one's place, and a longer saved list is cut.
    let many: Vec<MarketSelection> = (0..MAX_MARKETS + 3)
        .map(|at| perp("bybit", &format!("C{at}"), "USDT"))
        .collect();
    let full = BasisMonitorSettings::from(json!({ "markets": many }));
    assert_eq!(full.markets().len(), MAX_MARKETS);
    assert_eq!(full.clone().adding(btc.clone()), Err(Refused::Full));
    let pushed = full.with_linked_market(btc.clone()).markets();
    assert_eq!(pushed.len(), MAX_MARKETS);
    assert_eq!(pushed[0], btc);
    assert_eq!(pushed[MAX_MARKETS - 1], many[MAX_MARKETS - 2]);
}

#[test]
fn the_basis_is_the_marks_distance_from_the_index_in_basis_points() {
    let close = |bps: Option<f64>, wanted: f64| {
        let bps = bps.expect("a basis");
        assert!((bps - wanted).abs() < 1e-6, "{bps} for {wanted}");
    };
    close(session::basis_bps(101.0, 100.0), 100.0);
    close(session::basis_bps(67_067.0, 67_000.0), 10.0);
    close(session::basis_bps(3_498.25, 3_500.0), -5.0);
    close(session::basis_bps(100.0, 100.0), 0.0);
    // No basis without a positive index.
    assert_eq!(session::basis_bps(100.0, 0.0), None);
    assert_eq!(session::basis_bps(100.0, -1.0), None);
    assert_eq!(session::basis_bps(f64::NAN, 100.0), None);

    // Two decimals, signed, and no sign for what rounds to zero.
    let shown = |bps: f64| {
        let basis = Basis::of(bps);
        (basis.text, basis.sign)
    };
    assert_eq!(shown(10.0), ("+10.00".to_owned(), Sign::Positive));
    assert_eq!(shown(-5.004), ("-5.00".to_owned(), Sign::Negative));
    assert_eq!(shown(0.004), ("0.00".to_owned(), Sign::Zero));
    assert_eq!(shown(-0.004), ("0.00".to_owned(), Sign::Zero));
}

#[test]
fn the_countdown_runs_to_the_next_multiple_of_the_interval_from_midnight_utc() {
    const HOUR: f64 = 3_600_000.0;
    // 2023-11-14T22:13:20Z.
    const AT: f64 = 1_700_000_000_000.0;
    // Eight hours pay at 00:00, 08:00 and 16:00: next at midnight.
    let eight = scheduled_payment(8.0 * HOUR, AT).unwrap();
    assert_eq!(eight, 1_700_006_400_000.0);
    assert_eq!(crate::format::countdown(eight - AT), "01:46:40");
    // An hour pays at the top of the hour: next at 23:00.
    let hour = scheduled_payment(HOUR, AT).unwrap();
    assert_eq!(hour, 1_700_002_800_000.0);
    assert_eq!(crate::format::countdown(hour - AT), "00:46:40");
    // Four hours: 00:00 again. At a payment's moment, the one after it.
    assert_eq!(scheduled_payment(4.0 * HOUR, AT), Some(eight));
    assert_eq!(scheduled_payment(HOUR, hour), Some(hour + HOUR));
    // An interval that does not divide a day has no known schedule.
    assert_eq!(scheduled_payment(7.0 * HOUR, AT), None);
    assert_eq!(scheduled_payment(0.0, AT), None);
    assert_eq!(scheduled_payment(f64::NAN, AT), None);

    // To the second above, never negative.
    assert_eq!(crate::format::countdown(8.0 * HOUR), "08:00:00");
    assert_eq!(crate::format::countdown(59_001.0), "00:01:00");
    assert_eq!(crate::format::countdown(400.0), "00:00:01");
    assert_eq!(crate::format::countdown(-5.0), "00:00:00");
}

/// What a stubbed exchange supports: catalogs, and statistics of its
/// perpetuals' prices and fundings.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let supported = json!({ "state": "supported" });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": {
                "markPrice": supported, "indexPrice": supported, "lastPrice": supported,
                "funding": supported, "lastSettledFunding": supported,
            } },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// A funding as the API restates it: a rate per `hours`, and the same rate
/// per year whatever the interval.
fn funding(rate: &str, hours: f64, annualized: &str) -> Value {
    json!({
        "rate": rate,
        "equivalents": { "annualizedPercent": annualized },
        "paymentIntervalMs": hours * 3_600_000.0,
    })
}

fn price(amount: &str, base: &str, quote: &str) -> Value {
    json!({ "amount": amount, "baseAsset": base, "quoteAsset": quote })
}

/// A market's statistics, every field received at `received`.
fn stub_stats(market: Value, prices: [&str; 3], fundings: [Value; 2], received: f64) -> Value {
    let (base, quote) = (
        market["base"].as_str().unwrap_or_default().to_owned(),
        market["quote"].as_str().unwrap_or_default().to_owned(),
    );
    let field = |value: Value| json!({ "state": "available", "value": value, "receivedTimestamp": received });
    let [mark, index, last] = prices.map(|amount| field(price(amount, &base, &quote)));
    let [current, settled] = fundings.map(field);
    let mut market = market;
    market["fields"] = json!({
        "markPrice": mark, "indexPrice": index, "lastPrice": last,
        "funding": current, "lastSettledFunding": settled,
    });
    market
}

/// The stubbed statistics of `exchange`, received at `received`: Bybit's
/// BTC/USDT, paid every eight hours and ten basis points over its index,
/// and Hyperliquid's ETH/USDC, paid hourly and five under. Their funding
/// rates differ eightfold and come to the same rate per year.
fn stub_snapshot(exchange: &str, received: f64) -> Value {
    let markets = match exchange {
        "bybit" => vec![stub_stats(
            catalog_row("bybit", "BTC", "USDT", "perp"),
            ["67067", "67000", "67070.5"],
            [
                funding("0.0001", 8.0, "10.95"),
                funding("0.00005", 8.0, "5.475"),
            ],
            received,
        )],
        "hyperliquid" => vec![stub_stats(
            catalog_row("hyperliquid", "ETH", "USDC", "perp"),
            ["3498.25", "3500", "3498"],
            [
                funding("0.0000125", 1.0, "10.95"),
                funding("-0.0000025", 1.0, "-2.19"),
            ],
            received,
        )],
        _ => Vec::new(),
    };
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

/// The scopes of the stubbed exchanges' perpetuals, each with what
/// `snapshot` makes of its exchange and `error` from its latest refresh.
fn snaps_with(
    snapshot: impl Fn(&str) -> Option<Value>,
    error: impl Fn(&str) -> Option<ApiError>,
) -> Vec<FeedSnap> {
    let capabilities: Capabilities = serde_json::from_value(
        json!({ "exchanges": [stub_exchange("bybit"), stub_exchange("hyperliquid")] }),
    )
    .unwrap();
    let fields = [
        StatsFieldName::MarkPrice,
        StatsFieldName::IndexPrice,
        StatsFieldName::LastPrice,
        StatsFieldName::Funding,
        StatsFieldName::LastSettledFunding,
    ];
    let scopes = stats_scopes(&capabilities, &[Product::Perp, Product::Future], &fields);
    assert!(scopes.iter().all(|scope| scope.fields.len() == 5));
    scopes
        .into_iter()
        .map(|scope| {
            let snapshot: Option<Rc<StatsSnapshot>> = snapshot(&scope.exchange)
                .map(|snapshot| Rc::new(serde_json::from_value(snapshot).unwrap()));
            let error = error(&scope.exchange);
            FeedSnap::new(Rc::new(scope), snapshot, error)
        })
        .collect()
}

/// The stubbed exchanges' feeds, their statistics received at `received`.
fn snaps(received: f64) -> Vec<FeedSnap> {
    snaps_with(|exchange| Some(stub_snapshot(exchange, received)), |_| None)
}

fn rows(markets: &[MarketSelection], snaps: &[FeedSnap], now: f64) -> Vec<Row> {
    session::rows_of(&session::watched_of(markets), snaps, true, now)
}

fn rate(rate: Option<&crate::widgets::funding_rates::session::Rate>) -> Option<(&str, Sign)> {
    rate.map(|rate| (rate.text.as_str(), rate.sign))
}

#[test]
fn rows_show_the_basis_and_funding_per_year_for_an_hourly_and_an_eight_hour_venue() {
    // 2023-11-14T22:13:20Z.
    const AT: f64 = 1_700_000_000_000.0;
    let markets = [
        perp("bybit", "BTC", "USDT"),
        perp("hyperliquid", "ETH", "USDC"),
    ];
    let fresh = rows(&markets, &snaps(AT), AT + 5_000.0);
    assert_eq!(fresh.len(), 2);

    // Bybit, in the order watched: its prices, its mark ten basis points
    // over its index, and its eight-hour rate per year.
    let btc = &fresh[0];
    assert_eq!(btc.market.exchange, "bybit");
    assert_eq!(
        (btc.mark.as_str(), btc.index.as_str(), btc.last.as_str()),
        ("67,067.0", "67,000.0", "67,070.5")
    );
    let basis = btc.basis.as_ref().expect("a basis");
    assert!((basis.bps - 10.0).abs() < 1e-6);
    assert_eq!(
        (basis.text.as_str(), basis.sign),
        ("+10.00", Sign::Positive)
    );
    assert_eq!(rate(btc.funding.as_ref()), Some(("10.95%", Sign::Positive)));
    assert_eq!(rate(btc.settled.as_ref()), Some(("5.475%", Sign::Positive)));
    assert_eq!(btc.interval, "8h");
    // Next paid at midnight UTC.
    assert_eq!(btc.countdown, "01:46:35");
    assert!(!btc.stale && btc.note.is_none());

    // Hyperliquid pays an eighth of the rate eight times as often: the
    // same rate per year, an hourly interval, and the top of the hour next.
    let eth = &fresh[1];
    assert_eq!(
        (eth.mark.as_str(), eth.index.as_str(), eth.last.as_str()),
        ("3,498.25", "3,500.00", "3,498.00")
    );
    let basis = eth.basis.as_ref().expect("a basis");
    assert!((basis.bps + 5.0).abs() < 1e-6);
    assert_eq!((basis.text.as_str(), basis.sign), ("-5.00", Sign::Negative));
    assert_eq!(rate(eth.funding.as_ref()), rate(btc.funding.as_ref()));
    assert_eq!(rate(eth.settled.as_ref()), Some(("-2.19%", Sign::Negative)));
    assert_eq!(eth.interval, "1h");
    assert_eq!(eth.countdown, "00:46:35");

    // The funding per year is the API's own equivalent, as the Funding
    // Rates reads it: with none restated there is none to show, and the
    // interval and the countdown stay.
    let bare = snaps_with(
        |exchange| {
            let mut snapshot = stub_snapshot(exchange, AT);
            snapshot["markets"][0]["fields"]["funding"]["value"]
                .as_object_mut()
                .unwrap()
                .remove("equivalents");
            Some(snapshot)
        },
        |_| None,
    );
    let bare = rows(&markets, &bare, AT + 5_000.0);
    assert_eq!(bare[0].funding, None);
    assert_eq!(
        rate(bare[0].settled.as_ref()),
        Some(("5.475%", Sign::Positive))
    );
    assert_eq!(
        (bare[0].interval.as_str(), bare[0].countdown.as_str()),
        ("8h", "01:46:35")
    );

    // Past its exchange's freshness window a figure is stale and still
    // shows; so it is after a refresh failed.
    let old = rows(&markets, &snaps(AT), AT + 120_000.0);
    assert!(old[0].stale && old[1].stale);
    assert_eq!(old[0].mark, "67,067.0");
    assert_eq!(old[0].countdown, "01:44:40");
    let failed = snaps_with(
        |exchange| Some(stub_snapshot(exchange, AT)),
        |exchange| (exchange == "bybit").then(|| ApiError::network("offline")),
    );
    let failed = rows(&markets, &failed, AT);
    assert!(failed[0].stale && !failed[1].stale);
    assert!(failed[0].basis.is_some() && failed[0].note.is_none());

    // A field the API marks unavailable shows nothing, and takes what is
    // worked out from it with it: no index, no basis; no funding at all, no
    // interval and no countdown.
    let partial = snaps_with(
        |exchange| {
            let mut snapshot = stub_snapshot(exchange, AT);
            let fields = &mut snapshot["markets"][0]["fields"];
            fields["indexPrice"]["state"] = json!("unavailable");
            fields["funding"]["state"] = json!("unsupported");
            fields["lastSettledFunding"] = Value::Null;
            Some(snapshot)
        },
        |_| None,
    );
    let partial = rows(&markets, &partial, AT);
    let btc = &partial[0];
    assert_eq!((btc.mark.as_str(), btc.index.as_str()), ("67,067.0", "—"));
    assert_eq!(btc.basis, None);
    assert_eq!((btc.funding.as_ref(), btc.settled.as_ref()), (None, None));
    assert_eq!((btc.interval.as_str(), btc.countdown.as_str()), ("—", "—"));
    // The settled funding says the interval when the current one is gone.
    let settled_only = snaps_with(
        |exchange| {
            let mut snapshot = stub_snapshot(exchange, AT);
            snapshot["markets"][0]["fields"]["funding"]["state"] = json!("unavailable");
            Some(snapshot)
        },
        |_| None,
    );
    let settled_only = rows(&markets, &settled_only, AT);
    assert_eq!(settled_only[1].funding, None);
    assert_eq!(
        (
            settled_only[1].interval.as_str(),
            settled_only[1].countdown.as_str()
        ),
        ("1h", "00:46:40")
    );
}

#[test]
fn a_market_with_nothing_to_show_says_why() {
    const AT: f64 = 1_700_000_000_000.0;
    let blank = |row: &Row| {
        row.basis.is_none()
            && row.funding.is_none()
            && [
                &row.mark,
                &row.index,
                &row.last,
                &row.interval,
                &row.countdown,
            ]
            .into_iter()
            .all(|cell| cell == "—")
    };
    let note = |row: &Row| row.note.clone().unwrap_or_default();
    let markets = [
        perp("bybit", "BTC", "USDT"),
        market("bybit", "BTC", "USDT", "spot"),
        perp("nowhere", "BTC", "USDT"),
        market("bybit", "BTC", "USDT", "future"),
        perp("bybit", "SOL", "USDT"),
    ];
    let shown = rows(&markets, &snaps(AT), AT);
    assert!(shown[0].note.is_none() && !blank(&shown[0]));
    assert!(shown[1..].iter().all(blank));
    // A spot market has no basis; an exchange may report no such
    // statistics, for any product or for this one; a market may be missing
    // from them.
    assert_eq!(
        note(&shown[1]),
        "Bybit BTC/USDT is a spot market: it has no index to hold a mark price against, and no \
         funding."
    );
    assert_eq!(
        note(&shown[2]),
        "nowhere BTC/USDT: nowhere reports no mark or index prices for its perpetuals."
    );
    assert_eq!(
        note(&shown[3]),
        "Bybit BTC/USDT: Bybit reports no mark or index prices for its futures."
    );
    assert_eq!(
        note(&shown[4]),
        "Bybit SOL/USDT is not in Bybit's statistics."
    );
    // The strip above the table says each, a line each.
    let said = gaps(&shown).expect("the rows' reasons");
    assert_eq!(said.lines().count(), 4);
    assert!(said.starts_with("Bybit BTC/USDT is a spot market"));
    assert_eq!(gaps(&shown[..1]), None);

    // Until the capabilities are read nothing is known to be missing, but a
    // spot market is one whatever they say.
    let unknown = session::rows_of(&session::watched_of(&markets), &[], false, AT);
    assert!(unknown.iter().all(blank));
    let noted: Vec<bool> = unknown.iter().map(|row| row.note.is_some()).collect();
    assert_eq!(noted, [false, true, false, false, false]);

    // While a scope's statistics are on their way its rows wait; once its
    // request fails they say what the server said.
    let waiting = snaps_with(|_| None, |_| None);
    assert!(rows(&markets[..1], &waiting, AT)[0].note.is_none());
    let failed = snaps_with(|_| None, |_| Some(ApiError::network("offline")));
    let failed = rows(&markets[..1], &failed, AT);
    assert!(blank(&failed[0]));
    assert_eq!(note(&failed[0]), "Bybit BTC/USDT: offline");

    // A market the catalog issued no id (the default ones) is found by its
    // product, base and quote.
    let defaults = BasisMonitorSettings::default().markets();
    assert!(defaults.iter().all(|market| market.market_id.is_none()));
    let found = rows(&defaults, &snaps(AT), AT);
    assert_eq!(found[0].mark, "67,067.0");
    // Hyperliquid's stubbed statistics list ETH, not BTC.
    assert_eq!(
        note(&found[1]),
        "Hyperliquid BTC/USDC is not in Hyperliquid's statistics."
    );
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Basis Monitor watching Bybit's BTC/USDT perpetual,
/// Hyperliquid's ETH/USDC one and Bybit's BTC/USDT spot market, with its
/// data services as the shell provides them.
#[component]
fn Harness() -> impl IntoElement {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::BasisMonitor);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let markets = [
        perp("bybit", "BTC", "USDT"),
        perp("hyperliquid", "ETH", "USDC"),
        market("bybit", "BTC", "USDT", "spot"),
    ];
    let settings = WidgetSettings::read(WidgetKind::BasisMonitor, json!({ "markets": markets }));
    assert!(layout::set_tab_settings(&mut workspace, widget, &settings));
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

/// Answers the stubbed Ferris's `POST`s: catalogs, and statistics received
/// five seconds ago.
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let exchange = body["exchange"].as_str().unwrap_or_default();
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        match exchange {
            "bybit" => json!([
                catalog_row("bybit", "BTC", "USDT", "perp"),
                catalog_row("bybit", "ETH", "USDT", "perp"),
                catalog_row("bybit", "BTC", "USDT", "spot"),
            ]),
            "hyperliquid" => json!([catalog_row("hyperliquid", "ETH", "USDC", "perp")]),
            _ => json!([]),
        }
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        stub_snapshot(exchange, now - 5_000.0)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

#[test]
fn the_table_shows_the_watched_markets_and_edits_them() {
    let capabilities =
        json!({ "exchanges": [stub_exchange("bybit"), stub_exchange("hyperliquid")] });
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // Both perpetuals' figures arrive, in the order watched: the prices,
    // the basis, the fundings per year and how often they are paid.
    app.wait_for("+10.00").unwrap();
    app.wait_for("-5.00").unwrap();
    for shown in [
        "BTC/USDT", "ETH/USDC", "67,067.0", "67,000.0", "67,070.5", "3,498.25", "5.475%", "-2.19%",
        "8h", "1h",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    for title in [
        "Market",
        "Mark",
        "Index",
        "Last",
        "Basis bps",
        "Funding 1Y",
        "Settled 1Y",
        "Next funding",
        "Interval",
    ] {
        assert!(app.shows(title), "{title}");
    }
    // Both venues' funding comes to the same rate per year.
    let same = app.screen().texts();
    assert_eq!(same.iter().filter(|text| **text == "10.95%").count(), 2);
    // Each perpetual counts down to its next funding; the spot market has
    // none, and the widget says why it shows nothing.
    let counting = |screen: &nsh_testing::Screen| {
        let texts = screen.texts();
        texts
            .iter()
            .filter(|text| {
                let parts: Vec<&str> = text.split(':').collect();
                parts.len() == 3
                    && parts
                        .iter()
                        .all(|part| part.len() == 2 && part.parse::<u32>().is_ok())
            })
            .count()
    };
    assert_eq!(counting(app.screen()), 2);
    let spot = "Bybit BTC/USDT is a spot market: it has no index to hold a mark price against, \
                and no funding.";
    app.wait_for(spot).unwrap();
    // Only the exchanges watched are polled, for the five fields.
    let polled: Vec<Value> = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchMarketStats"))
        .filter_map(|request| match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
            _ => None,
        })
        .collect();
    assert!(!polled.is_empty());
    assert!(polled.iter().all(|body| {
        let fields = body["fields"].as_array().map_or(0, Vec::len);
        fields == 5 && matches!(body["exchange"].as_str(), Some("bybit" | "hyperliquid"))
    }));

    // The switches: each hides its column.
    app.press("Widget settings").unwrap();
    app.wait_for("id:basis-monitor-settings").unwrap();
    app.press("label:Show Last Price").unwrap();
    app.wait_for_gone("id:basis-monitor-title-last", WAIT)
        .unwrap();
    assert!(!app.shows("67,070.5") && app.shows("67,067.0"));
    app.press("label:Show Settled Funding").unwrap();
    app.wait_for_gone("5.475%", WAIT).unwrap();
    app.press("label:Show Interval").unwrap();
    app.wait_for_gone("8h", WAIT).unwrap();
    assert!(app.shows("Next funding") && app.shows("+10.00"));
    app.press("label:Close Basis Monitor settings").unwrap();
    app.wait_for_gone("id:basis-monitor-settings", WAIT)
        .unwrap();

    // "Add market" offers the perpetuals of the exchanges that report a
    // mark price; one already watched is refused, and the widget says so.
    app.press("id:basis-monitor-add").unwrap();
    app.wait_for("id:market-picker").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    assert_eq!(app.screen().count("role:option").unwrap(), 3);
    app.press("Bybit BTC/USDT PERP USDT-M").unwrap();
    app.wait_for_gone("id:market-picker", WAIT).unwrap();
    assert!(app.shows("Market already added."));
    app.press("id:basis-monitor-add").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    assert!(!app.shows("Market already added."));
    app.press("Bybit ETH/USDT PERP USDT-M").unwrap();
    app.wait_for("label:Change market: Bybit ETH/USDT PERP USDT-M")
        .unwrap();

    // A market's cell changes it (its Clear removes it), and × removes one.
    app.press("label:Change market: Hyperliquid ETH/USDC PERP USDC-M")
        .unwrap();
    app.wait_for("label:Remove market").unwrap();
    app.press("label:Remove market").unwrap();
    app.wait_for_gone(
        "label:Change market: Hyperliquid ETH/USDC PERP USDC-M",
        WAIT,
    )
    .unwrap();
    app.press("label:Remove market: Bybit ETH/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("label:Change market: Bybit ETH/USDT PERP USDT-M", WAIT)
        .unwrap();
    assert!(app.shows("+10.00") && !app.shows("-5.00"));
    // With the spot market gone nothing is left to explain.
    app.press("label:Remove market: Bybit BTC/USDT SPOT")
        .unwrap();
    app.wait_for_gone(spot, WAIT).unwrap();
    assert!(app.shows("+10.00"));

    // With no market left the titles go, and the widget asks for one.
    app.press("label:Remove market: Bybit BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("Mark", WAIT).unwrap();
    assert!(app.shows("Add market"));
    assert!(
        app.shows(
            "No market is watched. Add a perpetual or a future to see its basis and funding."
        )
    );
}

#[test]
fn the_countdown_runs_to_the_exchanges_own_time_while_that_is_ahead() {
    const HOUR: f64 = 3_600_000.0;
    // 2023-11-14T22:13:20Z: eight hours next pay at midnight.
    const AT: f64 = 1_700_000_000_000.0;
    const MIDNIGHT: f64 = 1_700_006_400_000.0;
    let read = |next: Value| -> Funding {
        serde_json::from_value(json!({
            "rate": "0.0001",
            "paymentIntervalMs": 8.0 * HOUR,
            "nextPaymentTimestamp": next,
        }))
        .expect("a funding reads whatever its next payment is")
    };
    // The venue's own time, wherever its schedule puts it.
    let own = AT + 0.5 * HOUR;
    assert_eq!(
        read(json!(own)).next_payment(AT),
        Some(NextPayment::Published(own))
    );
    assert_eq!(
        read(json!(own.to_string())).next_payment(AT),
        Some(NextPayment::Published(own))
    );
    // One already past, at this very moment or before, is not counted
    // down to; nor is none (Hyperliquid, Extended) or what is no time.
    for next in [
        json!(AT),
        json!(AT - HOUR),
        Value::Null,
        json!("soon"),
        json!(-1),
        json!({ "at": own }),
    ] {
        assert_eq!(
            read(next.clone()).next_payment(AT),
            Some(NextPayment::Scheduled(MIDNIGHT)),
            "{next}"
        );
    }
    // A venue that says neither a time nor an interval has no countdown.
    let silent: Funding = serde_json::from_value(json!({ "rate": "0.0001" })).unwrap();
    assert_eq!(silent.next_payment(AT), None);

    // The rows count down to it: Bybit's own time ten minutes on, then,
    // once it has passed with no new figure, the schedule's midnight.
    let markets = [perp("bybit", "BTC", "USDT")];
    let published = snaps_with(
        |exchange| {
            let mut snapshot = stub_snapshot(exchange, AT);
            if exchange == "bybit" {
                snapshot["markets"][0]["fields"]["funding"]["value"]["nextPaymentTimestamp"] =
                    json!(AT + 600_000.0);
            }
            Some(snapshot)
        },
        |_| None,
    );
    assert_eq!(
        rows(&markets, &published, AT + 5_000.0)[0].countdown,
        "00:09:55"
    );
    assert_eq!(
        rows(&markets, &published, AT + 601_000.0)[0].countdown,
        "01:36:39"
    );
}
