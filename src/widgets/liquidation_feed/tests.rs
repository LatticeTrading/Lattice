use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    storage::Storage,
    time::{Clock as Ticks, unix_ms},
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    recorded::{Known, Scopes},
    session::{
        Closed, Counted, Event, Filter, Kept, LeaseKey, MAX_KEPT, MAX_SHOWN, MAX_TOPICS, Named,
        Status, Sum, Totals, plan, recalled, scopes,
    },
    settings::{LiquidationFeedSettings, MIN_SIZES, Window, size_label},
    view::{
        WHAT_SHOWS, left_out_text, price_text, recorded_text, side_text, size_text, sources_text,
        total_text, value_text, waiting_text, warnings, what_shows,
    },
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, Forced, Liquidation, LiquidationRow, MarketSelection, Side,
        },
        markets::MarketId,
        net::ScriptedSocket,
    },
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        WidgetKind, WidgetSettings,
        common::{books::testing::FERRIS, ferris_bench},
        picker::Picker,
    },
};

fn bybit() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

fn binance() -> MarketSelection {
    MarketSelection::binance_btc_usdt()
}

/// The market a feed watches until told otherwise.
fn hyperliquid() -> MarketSelection {
    LiquidationFeedSettings::default().markets().remove(0)
}

#[test]
fn settings_save_what_differs_and_read_leniently() {
    let saved = |settings: &LiquidationFeedSettings| serde_json::to_value(settings).unwrap();
    // Hyperliquid's BTC/USDC perpetual, every size, an hour: nothing saved.
    let defaults = LiquidationFeedSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    let market = hyperliquid();
    assert_eq!(
        (
            market.exchange.as_str(),
            market.symbol.as_str(),
            market.tags()
        ),
        ("hyperliquid", "BTC/USDC", "PERP USDC-M".to_owned())
    );
    assert_eq!((defaults.min_size(), defaults.window()), (0, Window::Hour));
    // The defaults picked again save nothing.
    let again = defaults
        .clone()
        .with_markets(vec![market.clone()])
        .with_min_size(0)
        .with_window(Window::Hour);
    assert_eq!(saved(&again), json!({}));

    // A market is watched once, in the order it was added.
    let added = defaults.clone().adding(bybit());
    assert_eq!(added.markets(), [market.clone(), bybit()]);
    assert_eq!(added.clone().adding(bybit()), added);
    let value = saved(&added);
    assert_eq!(value["markets"][1]["exchange"], "bybit");
    assert_eq!(LiquidationFeedSettings::from(value), added);

    // Another takes a market's place, or comes last when that one is not
    // watched; one already watched stays once, where it was.
    let replaced = added.clone().replacing(&market.identity(), binance());
    assert_eq!(replaced.markets(), [binance(), bybit()]);
    let appended = defaults.clone().replacing(&bybit().identity(), binance());
    assert_eq!(appended.markets(), [market.clone(), binance()]);
    let taken = added.clone().replacing(&market.identity(), bybit());
    assert_eq!(taken.markets(), [bybit()]);

    // The last market can go: an empty list is a choice.
    let none = added
        .clone()
        .without(&bybit().identity())
        .without(&market.identity());
    assert!(none.markets().is_empty());
    assert_eq!(saved(&none), json!({ "markets": [] }));
    assert_eq!(LiquidationFeedSettings::from(saved(&none)), none);

    // A minimum size is one of those offered: the next one under it.
    for (asked, kept) in [
        (0, 0),
        (999, 0),
        (1_000, 1_000),
        (75_000, 50_000),
        (u32::MAX, 1_000_000),
    ] {
        assert_eq!(defaults.clone().with_min_size(asked).min_size(), kept);
    }
    for size in MIN_SIZES {
        assert_eq!(defaults.clone().with_min_size(size).min_size(), size);
    }
    let filtered = defaults
        .clone()
        .with_min_size(100_000)
        .with_window(Window::FourHours);
    assert_eq!(
        saved(&filtered),
        json!({ "minSize": 100_000, "window": "4h" })
    );
    assert_eq!(LiquidationFeedSettings::from(saved(&filtered)), filtered);
    for window in Window::ALL {
        assert_eq!(Window::from_id(window.id()), Some(window));
        let kept = defaults.clone().with_window(window);
        assert_eq!(LiquidationFeedSettings::from(saved(&kept)).window(), window);
    }
    assert!(
        Window::ALL
            .iter()
            .all(|window| window.millis() <= Window::LONGEST.millis())
    );

    // What cannot be read is its default; a list naming no readable market
    // is the default one, and a repeat is watched once.
    let damaged = LiquidationFeedSettings::from(json!({
        "markets": "all",
        "minSize": "big",
        "window": "1w",
    }));
    assert_eq!(damaged, defaults);
    let unreadable = LiquidationFeedSettings::from(json!({ "markets": [null, 7] }));
    assert_eq!(unreadable, defaults);
    let listed = LiquidationFeedSettings::from(json!({
        "markets": [null, saved_market(&bybit()), saved_market(&bybit())],
        "minSize": -5,
        "window": 60,
    }));
    assert_eq!(listed.markets(), [bybit()]);
    assert_eq!((listed.min_size(), listed.window()), (0, Window::Hour));
    assert_eq!(LiquidationFeedSettings::from(json!("feed")), defaults);

    // Binance is watched whole until told otherwise; a save from before
    // there was such a member has none, and reads as that.
    assert_eq!(defaults.exchanges(), ["binance"]);
    assert_eq!(listed.exchanges(), ["binance"]);
    let unwatched = defaults.clone().watching("Binance", false);
    assert!(unwatched.exchanges().is_empty());
    assert_eq!(saved(&unwatched), json!({ "exchanges": [] }));
    assert_eq!(LiquidationFeedSettings::from(saved(&unwatched)), unwatched);
    assert_eq!(unwatched.clone().watching("binance", true), defaults);
    // An exchange is watched once, by its id.
    let two = defaults.clone().with_exchanges(vec![
        " Binance ".into(),
        "okx".into(),
        "BINANCE".into(),
        " ".into(),
    ]);
    assert_eq!(two.exchanges(), ["binance", "okx"]);
    assert_eq!(saved(&two), json!({ "exchanges": ["binance", "okx"] }));
    assert_eq!(LiquidationFeedSettings::from(saved(&two)), two);
    // What cannot be read is the default; what is no id is dropped.
    for damaged in [json!("all"), json!([7, null]), json!({ "binance": true })] {
        let read = LiquidationFeedSettings::from(json!({ "exchanges": damaged }));
        assert_eq!(read, defaults);
    }
    let mixed = LiquidationFeedSettings::from(json!({ "exchanges": [7, "okx"] }));
    assert_eq!(mixed.exchanges(), ["okx"]);
}

fn saved_market(market: &MarketSelection) -> Value {
    serde_json::to_value(market).unwrap()
}

/// When the liquidations of the tests below are read.
const NOW: f64 = 1_700_000_000_000.0;
const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;

/// What production's capabilities said of each source on 2026-12-10.
const BINANCE_NOTE: &str = "One all-market stream for USD-M contracts; omit `symbol` and filter \
                            rows by `marketId`. COIN-M is not qualified. The venue publishes at \
                            most the latest liquidation order per symbol per second, so rows and \
                            totals undercount. `price` is the order's average fill price, \
                            `amount` its filled quantity. A new subscriber first receives up to \
                            100 rows the shared topic still retains; there is no durable history.";
const BYBIT_NOTE: &str = "One upstream topic per subscribed market on the category's shared \
                          public connection; the venue has no all-market stream. Rows arrive in \
                          500 ms batches. `price` is the bankruptcy price of the liquidated \
                          position, not an execution price. A new subscriber first receives up \
                          to 100 rows the shared topic still retains; there is no durable history.";
const FLAGGED_NOTE: &str = "Venue-flagged prints (`liquidation`, `deleverage`) of the market's \
                            shared trades stream; subscribing adds no upstream stream when \
                            trades are already running. A new subscriber first receives up to \
                            100 rows the shared topic still retains; there is no durable history.";
const HYPERLIQUID_NOTE: &str = "Hyperliquid publishes no public liquidation stream and does not \
                                flag liquidation prints; counterparty addresses are not used to \
                                infer one";
const PHOENIX_NOTE: &str = "the Phoenix trades stream carries no instruction type; only REST \
                            fills (instructionType LiquidateViaMarketOrder) identify liquidations";

/// The capabilities as production sent them on 2026-12-10, of what the
/// feed reads: Binance one stream of every market's (partial), Bybit,
/// Extended and Lighter a topic per market, Hyperliquid and Phoenix none,
/// and KuCoin without a word of the channel.
fn capabilities_json() -> Value {
    let channel = |state: &str, reason: Value, scope: &str, products: Value, message: &str| {
        json!({
            "state": state, "reason": reason, "message": message,
            "supportedProducts": products, "marketScope": scope, "mode": "websocket",
        })
    };
    let exchange = |id: &str, liquidations: Option<Value>| {
        let mut realtime = json!({ "trades": {
            "state": "supported", "supportedProducts": ["perp", "spot", "future"],
            "marketScope": "marketSpecific", "mode": "websocket",
        } });
        if let Some(liquidations) = liquidations {
            realtime["liquidations"] = liquidations;
        }
        json!({ "exchange": id, "features": { "realtime": realtime } })
    };
    let (contracts, perps, none) = (json!(["future", "perp"]), json!(["perp"]), json!([]));
    let per_market = "marketSpecific";
    let supported = |products: &Value, message: &str| {
        channel(
            "supported",
            Value::Null,
            per_market,
            products.clone(),
            message,
        )
    };
    let denied = |message: &str| {
        let reason = json!("venue_data_unavailable");
        channel("unsupported", reason, per_market, none.clone(), message)
    };
    let partial = json!("partial_support");
    let binance = channel(
        "partial",
        partial,
        "allMarkets",
        contracts.clone(),
        BINANCE_NOTE,
    );
    json!({ "exchanges": [
        exchange("binance", Some(binance)),
        exchange("bybit", Some(supported(&contracts, BYBIT_NOTE))),
        exchange("extended", Some(supported(&perps, FLAGGED_NOTE))),
        exchange("lighterxyz", Some(supported(&perps, FLAGGED_NOTE))),
        exchange("hyperliquid", Some(denied(HYPERLIQUID_NOTE))),
        exchange("phoenix", Some(denied(PHOENIX_NOTE))),
        exchange("kucoin", None),
    ] })
}

fn capabilities() -> Capabilities {
    serde_json::from_value(capabilities_json()).expect("capabilities")
}

/// Bybit's BTC/USDT perpetual as `exchange` lists one.
fn on(exchange: &str) -> MarketSelection {
    MarketSelection {
        exchange: exchange.into(),
        ..bybit()
    }
}

#[test]
fn each_exchange_has_one_source_as_its_capabilities_say() {
    let capabilities = capabilities();
    let markets = [
        hyperliquid(),
        bybit(),
        binance(),
        on("extended"),
        on("lighterxyz"),
        on("phoenix"),
        on("kucoin"),
    ];
    // Binance twice, and Bybit, which has no stream of every market's.
    let whole = [
        "binance".to_owned(),
        "bybit".to_owned(),
        "Binance".to_owned(),
    ];
    let planned = plan(&capabilities, &markets, &whole);
    let stream = LeaseKey::Exchange("binance".into());
    let lease = |at: usize| planned.lines[at].lease.clone();

    // The exchange watched whole comes first, once; then the markets.
    assert_eq!(planned.lines.len(), 8);
    assert_eq!(planned.lines[0].watched.name(), "Binance (all markets)");
    assert_eq!(
        (lease(0), &planned.lines[0].filter),
        (Some(stream.clone()), &Filter::All)
    );
    // Hyperliquid publishes none: nothing is leased for it.
    assert_eq!(lease(1), None);
    // Bybit: the market's own topic.
    assert_eq!(lease(2), Some(LeaseKey::Channel(bybit().identity())));
    // A market of Binance is read from the exchange's one stream, by the
    // venue's id of it (this selection has no catalog id).
    assert_eq!(lease(3), Some(stream.clone()));
    let own = Filter::Market {
        id: None,
        native: "BTCUSDT".into(),
    };
    assert_eq!(planned.lines[3].filter, own);
    // Extended and Lighter mark the same prints among their trades: the
    // channel alone is read, never both.
    assert_eq!(lease(4), Some(LeaseKey::Channel(on("extended").identity())));
    assert_eq!(
        lease(5),
        Some(LeaseKey::Channel(on("lighterxyz").identity()))
    );
    // Phoenix marks them in its REST history alone: not available.
    assert_eq!(lease(6), None);
    // An exchange the capabilities say nothing of: nothing is leased for
    // it either, and its trades are not read for marked prints.
    assert_eq!(lease(7), None);
    // Each lease once: Binance's stream serves two lines.
    assert_eq!(planned.leases.len(), 4);
    let streams = planned.leases.iter().filter(|(key, _)| *key == stream);
    assert_eq!(streams.count(), 1);
    assert_eq!((planned.topics, planned.unwatched), (3, 0));

    // What is said of each exchange, once: its source's limits as the
    // capabilities state them, or that it publishes none and why.
    let note = |name: &str| {
        let found = planned.notes.iter().find(|note| note.exchange == name);
        found.unwrap_or_else(|| panic!("no note of {name}"))
    };
    assert_eq!(planned.notes.len(), 7);
    let streamed = note("Binance");
    assert!(streamed.partial && !streamed.silent);
    assert_eq!(streamed.text, BINANCE_NOTE);
    assert!(!note("Bybit").partial && !note("Bybit").silent);
    assert!(note("Hyperliquid").silent && note("Phoenix").silent && note("KuCoin").silent);
    assert_eq!(note("Hyperliquid").text, HYPERLIQUID_NOTE);
    let said = warnings(&planned);
    assert_eq!(
        said,
        [
            format!("No liquidations from Hyperliquid: {HYPERLIQUID_NOTE}."),
            format!("No liquidations from Phoenix: {PHOENIX_NOTE}."),
            "KuCoin publishes no liquidations.".to_owned(),
        ]
    );
    // The limits, the exchanges that share a source named together; not
    // the ones that publish none.
    let limits = sources_text(&planned.notes);
    assert_eq!(limits.len(), 3, "{limits:?}");
    assert_eq!(limits[0], format!("Binance: {BINANCE_NOTE}"));
    assert_eq!(limits[1], format!("Bybit: {BYBIT_NOTE}"));
    assert_eq!(limits[2], format!("Extended, Lighter: {FLAGGED_NOTE}"));

    // Capabilities that say nothing of the channel: no exchange is watched
    // whole and nothing is leased, and the feed says so of each.
    let bare = plan(&Capabilities::default(), &[hyperliquid(), bybit()], &whole);
    assert_eq!(bare.lines.len(), 2);
    assert!(bare.lines.iter().all(|line| line.lease.is_none()));
    assert!(bare.leases.is_empty());
    assert_eq!(
        warnings(&bare),
        [
            "Hyperliquid publishes no liquidations.",
            "Bybit publishes no liquidations."
        ]
    );

    // The markets that take a subscription each are held to the most a
    // feed watches, the first in the settings; a market of Binance takes
    // none, and is watched however many there are.
    let coin = |at: usize| MarketSelection {
        symbol: format!("C{at}/USDT"),
        base: format!("C{at}"),
        request_symbol: format!("C{at}/USDT:USDT"),
        exchange_symbol: format!("C{at}USDT"),
        ..bybit()
    };
    let many: Vec<MarketSelection> = (0..MAX_TOPICS + 5).map(coin).chain([binance()]).collect();
    let capped = plan(&capabilities, &many, &[]);
    assert_eq!((capped.topics, capped.unwatched), (MAX_TOPICS + 5, 5));
    assert_eq!(capped.leases.len(), MAX_TOPICS + 1);
    assert!(capped.lines[MAX_TOPICS - 1].lease.is_some());
    assert!(capped.lines[MAX_TOPICS].lease.is_none());
    assert_eq!(capped.lines[MAX_TOPICS + 5].lease, Some(stream));
    let said = warnings(&capped);
    assert_eq!(said.len(), 1);
    assert!(
        said[0].starts_with(
            "5 of the 30 markets that need a stream of their own are not watched: a feed \
             watches at most 25 of them"
        ),
        "{said:?}"
    );
}

/// A row of the channel, numbered `sequence`.
fn row(sequence: u64, liquidation: Value) -> LiquidationRow {
    LiquidationRow {
        liquidation: Liquidation::from_value(&liquidation, NOW).expect("a row"),
        sequence,
    }
}

/// A Bybit row as production sent one on 2026-12-09, with `changed`.
fn bybit_row(changed: Value) -> Value {
    let mut row = json!({
        "exchange": "bybit",
        "marketId": "[\"bybit\",\"perp\",\"linear\",null,\"HYPEUSDT\"]",
        "exchangeMarketId": "HYPEUSDT",
        "symbol": "HYPE/USDT",
        "kind": "liquidation",
        "side": "buy",
        "positionSide": "short",
        "price": 64.488,
        "priceType": "bankruptcy",
        "amount": 1.0,
        "amountUnit": "base",
        "amountCurrency": "HYPE",
        "notional": 64.488,
        "notionalCurrency": "USDT",
        "timestamp": NOW,
        "id": null,
    });
    for (name, value) in changed.as_object().into_iter().flatten() {
        row[name] = value.clone();
    }
    row
}

#[test]
fn a_liquidation_shows_what_its_exchange_gave_and_nothing_worked_out() {
    let (bybit_id, binance_id): (Rc<str>, Rc<str>) = ("bybit".into(), "binance".into());
    let named = Named::of(&Rc::new(bybit()));

    // A market's own topic: the row is the market's, its price a
    // bankruptcy price, its worth the row's own.
    let own = Event::of_row(3, &bybit_id, Some(&named), &row(7, bybit_row(json!({}))));
    assert_eq!(own.key(), (3, 7));
    assert_eq!(
        (&*own.pair, &*own.name),
        ("BTC/USDT", "Bybit BTC/USDT PERP USDT-M")
    );
    assert_eq!(
        (own.kind, own.closed),
        (Forced::Liquidation, Some(Closed::Short))
    );
    assert_eq!((own.price, own.bankruptcy), (Some(64.488), true));
    assert_eq!((own.value, own.at()), (Some(64.488), NOW));
    assert_eq!((side_text(&own), size_text(&own).as_str()), ("Short", "1"));

    // No worth on the row (Bybit's inverse contracts): none here either,
    // though it has a price and an amount, which counts contracts.
    let inverse = bybit_row(json!({ "amountUnit": "contracts", "notional": null, "amount": 120 }));
    let inverse = Event::of_row(3, &bybit_id, Some(&named), &row(8, inverse));
    assert_eq!((inverse.price, inverse.value), (Some(64.488), None));
    assert_eq!(size_text(&inverse), "120 cts");

    // An exchange's one stream: each row names its market, and an
    // average fill is no bankruptcy price.
    let all = bybit_row(json!({
        "marketId": "[\"binance\",\"perp\",null,null,\"EDENUSDT\"]",
        "exchangeMarketId": "EDENUSDT", "symbol": "EDEN/USDT",
        "side": "sell", "positionSide": "long", "priceType": "averageFill",
    }));
    let all = Event::of_row(0, &binance_id, None, &row(1, all));
    assert_eq!((&*all.pair, &*all.name), ("EDEN/USDT", "Binance EDEN/USDT"));
    assert_eq!((&*all.native, all.closed), ("EDENUSDT", Some(Closed::Long)));
    assert!(!all.bankruptcy);
    // A market the backend's catalog does not hold yet goes by its
    // venue's id, its amount in no unit known.
    let unlisted = bybit_row(json!({
        "marketId": null, "symbol": null, "exchangeMarketId": "NEWUSDT",
        "amountUnit": "unknown", "amount": 724, "notional": null,
    }));
    let unlisted = Event::of_row(0, &binance_id, None, &row(2, unlisted));
    assert_eq!(
        (&*unlisted.pair, unlisted.market_id.clone()),
        ("NEWUSDT", None)
    );
    assert_eq!(
        (size_text(&unlisted).as_str(), unlisted.value),
        ("724 ?", None)
    );

    // A deleverage closes no one side, and Lighter's has no price: its
    // worth is the venue's own.
    let deleverage = bybit_row(json!({
        "kind": "deleverage", "positionSide": null, "price": null, "priceType": "fill",
        "notional": 1250.5,
    }));
    let deleverage = Event::of_row(1, &bybit_id, Some(&named), &row(0, deleverage));
    assert_eq!(
        (deleverage.kind, deleverage.closed),
        (Forced::Deleverage, None)
    );
    assert_eq!((deleverage.price, deleverage.value), (None, Some(1250.5)));
    assert_eq!(side_text(&deleverage), "ADL");
}

/// A liquidation of the market its venue calls `native`, the `sequence`th
/// of the lease in `slot`, that happened `ago` milliseconds before
/// [`NOW`]: of the position `closed` (none: a deleverage), worth `value`.
fn event(
    slot: u64,
    sequence: u64,
    ago: f64,
    native: &str,
    closed: Option<Closed>,
    value: Option<f64>,
) -> Event {
    Event {
        slot,
        sequence,
        exchange: "binance".into(),
        pair: native.into(),
        name: native.into(),
        market_id: None,
        native: native.into(),
        market: None,
        kind: if closed.is_some() {
            Forced::Liquidation
        } else {
            Forced::Deleverage
        },
        side: if closed == Some(Closed::Short) {
            Side::Buy
        } else {
            Side::Sell
        },
        closed,
        price: Some(1.0),
        bankruptcy: false,
        amount: 1.0,
        unit: None,
        value,
        at: NOW - ago,
    }
}

#[test]
fn liquidations_are_kept_filtered_and_added_up() {
    // Binance whole (the lease in slot 0), its BTC/USDT read from the same
    // stream, and Bybit's BTC/USDT (slot 1).
    let planned = plan(
        &capabilities(),
        &[binance(), bybit()],
        &["binance".to_owned()],
    );
    let lines: Vec<Counted> = [Some(0), Some(0), Some(1)]
        .into_iter()
        .zip(planned.lines.iter().cloned())
        .collect();
    let keys = |events: Vec<Event>| -> Vec<(u64, u64)> { events.iter().map(Event::key).collect() };
    let sum = |value: f64, count: u32| Sum { value, count };
    let (long, short) = (Some(Closed::Long), Some(Closed::Short));

    // Kept in the order they happened, whatever order they came in; not
    // one from before the longest window.
    let mut kept = Kept::default();
    for event in [
        event(0, 0, 3.0 * HOUR, "BTCUSDT", long, Some(30_000.0)),
        event(0, 1, 2.0 * MINUTE, "BTCUSDT", short, Some(122_000.0)),
        event(0, 2, 30_000.0, "ETHUSDT", long, Some(500.0)),
        event(1, 0, 10_000.0, "BTCUSDT", long, Some(4_000.0)),
        event(0, 3, 25.0 * HOUR, "BTCUSDT", long, Some(59_000.0)),
        // No worth published, and a deleverage.
        event(0, 4, 90_000.0, "BTCUSDT", long, None),
        event(1, 1, 20_000.0, "BTCUSDT", None, Some(900.0)),
    ] {
        kept.insert(event, NOW);
    }
    assert_eq!(kept.count(), 6);
    // The newest first; two leases' rows are told apart by their slots.
    assert_eq!(
        keys(kept.shown(0.0)),
        [(1, 0), (1, 1), (0, 2), (0, 4), (0, 1), (0, 0)]
    );
    // The minimum size hides what is worth less, and what has no worth
    // published: it is not known to be worth as much.
    assert_eq!(keys(kept.shown(1_000.0)), [(1, 0), (0, 1), (0, 0)]);
    assert_eq!(keys(kept.shown(122_000.0)), [(0, 1)]);
    assert!(kept.shown(1_000_000.0).is_empty());

    // The totals over the hour: each line's, and everything watched once,
    // though the exchange's line and its market's both count a
    // liquidation of that market.
    let hour = kept.totals(&lines, 0.0, NOW - Window::Hour.millis());
    assert_eq!(
        (hour.longs, hour.shorts),
        (sum(4_500.0, 2), sum(122_000.0, 1))
    );
    assert_eq!(
        (hour.of(Closed::Long), hour.of(Closed::Short)),
        (hour.longs, hour.shorts)
    );
    assert_eq!(hour.lines.len(), 3);
    assert_eq!(hour.lines[0].watched.name(), "Binance (all markets)");
    assert_eq!(
        (hour.lines[0].longs, hour.lines[0].shorts),
        (sum(500.0, 1), sum(122_000.0, 1))
    );
    assert_eq!(
        (hour.lines[1].longs, hour.lines[1].shorts),
        (Sum::default(), sum(122_000.0, 1))
    );
    assert_eq!(
        (hour.lines[2].longs, hour.lines[2].shorts),
        (sum(4_000.0, 1), Sum::default())
    );
    // The one with no worth published is in no total, and the deleverage
    // in neither side's: each is counted apart, and said.
    assert_eq!((hour.unvalued, hour.deleverages), (1, 1));
    assert_eq!(
        left_out_text(&hour).as_deref(),
        Some(
            "1 liquidation has no worth published and is not in the totals. 1 deleverage \
             closed no one side and is in neither total."
        )
    );
    // Four hours reach the liquidation three hours back.
    let longer = kept.totals(&lines, 0.0, NOW - Window::FourHours.millis());
    assert_eq!(longer.longs, sum(34_500.0, 3));
    assert_eq!(longer.lines[1].longs, sum(30_000.0, 1));
    // A minute reaches three of them.
    let minute = kept.totals(&lines, 0.0, NOW - MINUTE);
    assert_eq!(
        (minute.longs, minute.shorts),
        (sum(4_500.0, 2), Sum::default())
    );
    assert_eq!((minute.unvalued, minute.deleverages), (0, 1));
    // Of a minimum size: what is worth less, or not known to be worth as
    // much, is neither counted nor said to be left out.
    let large = kept.totals(&lines, 1_000.0, NOW - Window::Day.millis());
    assert_eq!(
        (large.longs, large.shorts),
        (sum(34_000.0, 2), sum(122_000.0, 1))
    );
    assert_eq!((large.unvalued, large.deleverages), (0, 0));
    assert_eq!(left_out_text(&large), None);
    assert_eq!(
        left_out_text(&Totals {
            unvalued: 1_200,
            deleverages: 2,
            ..Totals::default()
        })
        .as_deref(),
        Some(
            "1,200 liquidations have no worth published and are not in the totals. 2 \
             deleverages closed no one side and are in neither total."
        )
    );

    // What leaves the longest window is let go.
    kept.prune(NOW + 22.0 * HOUR);
    assert_eq!(kept.count(), 5);
    // The exchange no longer watched whole: what only its line counted
    // goes, and its market's stay.
    kept.keep_counted(&lines[1..]);
    assert_eq!(keys(kept.shown(0.0)), [(1, 0), (1, 1), (0, 4), (0, 1)]);
    // A lease let go takes its liquidations with it.
    kept.keep_counted(&lines[2..]);
    assert_eq!(keys(kept.shown(0.0)), [(1, 0), (1, 1)]);
    kept.prune(NOW + 25.0 * HOUR);
    assert_eq!(kept.count(), 0);

    // No more than the cap are kept, the oldest going first, and no more
    // than the list's rows show.
    for at in 0..MAX_KEPT as u64 + 10 {
        kept.insert(
            event(0, at, HOUR - at as f64, "BTCUSDT", short, Some(1.0)),
            NOW,
        );
    }
    assert_eq!(kept.count(), MAX_KEPT);
    let shown = kept.shown(0.0);
    assert_eq!(shown.len(), MAX_SHOWN);
    assert_eq!(shown[0].key(), (0, MAX_KEPT as u64 + 9));
    let all = kept.totals(&lines, 0.0, NOW - Window::Day.millis());
    assert_eq!(all.shorts, sum(MAX_KEPT as f64, MAX_KEPT as u32));
    assert_eq!(all.lines[1].shorts, all.shorts);
}

#[test]
fn figures_and_messages_read_as_the_feed_writes_them() {
    for (value, text) in [
        (0.0, "0"),
        (500.0, "500"),
        (4_000.0, "4.000K"),
        (30_000.0, "30.00K"),
        (122_000.0, "122.0K"),
        (1_240_000.0, "1.240M"),
        (7_151_000_000.0, "7.151B"),
        (f64::NAN, "--"),
    ] {
        assert_eq!(value_text(value), text);
    }
    for (price, text) in [
        (104_235.5, "104,235.5"),
        (60_000.0, "60,000.0"),
        (1_234.5, "1,234.50"),
        (12.3456, "12.346"),
        (0.012_345_6, "0.01235"),
    ] {
        assert_eq!(price_text(price), text);
    }
    for (size, label) in [
        (0, "Any"),
        (1_000, "1K"),
        (50_000, "50K"),
        (500_000, "500K"),
        (1_000_000, "1M"),
        (1_500, "1500"),
    ] {
        assert_eq!(size_label(size), label);
    }

    let sum = |value: f64, count: u32| Sum { value, count };
    assert_eq!(
        total_text(Closed::Long, sum(30_000.0, 1), Window::Hour),
        "Longs liquidated in the last 1h: 30.00K in 1 liquidation"
    );
    assert_eq!(
        total_text(Closed::Short, sum(1_240_000.0, 1_402), Window::Day),
        "Shorts liquidated in the last 24h: 1.240M in 1,402 liquidations"
    );

    // While no liquidation shows the feed says why, and what it can see:
    // each source's limits as the capabilities state them.
    let status = |loading: bool, kept: usize| Status {
        loading,
        kept,
        ..Status::default()
    };
    let planned = plan(
        &capabilities(),
        &[hyperliquid(), bybit()],
        &["binance".to_owned()],
    );
    let notes = &planned.notes;
    assert_eq!(
        waiting_text(&status(true, 3), 1, 0, notes, WHAT_SHOWS),
        None
    );
    assert_eq!(
        waiting_text(&status(true, 0), 0, 0, notes, WHAT_SHOWS).as_deref(),
        Some("Connecting to the liquidation streams…")
    );
    let none = waiting_text(&status(false, 0), 0, 50_000, notes, WHAT_SHOWS).unwrap();
    assert_eq!(
        none,
        format!("No liquidations yet. {WHAT_SHOWS} Binance: {BINANCE_NOTE} Bybit: {BYBIT_NOTE}")
    );
    assert!(none.contains("at most the latest liquidation order per symbol per second"));
    assert_eq!(
        waiting_text(&status(false, 0), 0, 0, &[], WHAT_SHOWS),
        Some(format!("No liquidations yet. {WHAT_SHOWS}"))
    );
    assert_eq!(
        waiting_text(&status(false, 3), 0, 50_000, notes, WHAT_SHOWS).as_deref(),
        Some("None worth 50K or more yet: 3 others are hidden.")
    );
    assert_eq!(
        waiting_text(&status(true, 1), 0, 1_000_000, notes, WHAT_SHOWS).as_deref(),
        Some("None worth 1M or more yet: 1 other is hidden.")
    );
}

/// A workspace of one Liquidation Feed watching Hyperliquid's BTC/USDC and
/// Bybit's BTC/USDT, with its data services as the shell provides them.
#[component]
fn Harness() -> impl IntoElement {
    let ferris = FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    };
    feed_over(ferris, LiquidationFeedSettings::default().adding(bybit()))
}

/// A workspace of one Liquidation Feed of what `watched` says, with its data
/// services over `ferris`.
fn feed_over(ferris: FerrisConfig, watched: LiquidationFeedSettings) -> impl IntoElement {
    let services = DataServices::provide_with(ferris);
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::LiquidationFeed);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let settings = WidgetSettings::read(
        WidgetKind::LiquidationFeed,
        serde_json::to_value(&watched).expect("settings are JSON"),
    );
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

/// Whether a view on screen matches `selector`.
fn on_screen(app: &Headless, selector: &str) -> bool {
    app.screen().matches(selector).unwrap()
}

/// Where a view with a test id is laid out: its left, top, width and
/// height.
fn bounds(app: &Headless, test_id: &str) -> [f32; 4] {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    let bounds = node.bounds;
    [
        bounds.origin.x.0,
        bounds.origin.y.0,
        bounds.size.width.0,
        bounds.size.height.0,
    ]
}

/// The settings saved in the feed's tab record, once its workspace is
/// saved: `null` while they are the defaults.
fn saved_settings(storage: &MemoryStorage) -> Option<Value> {
    fn of_tab(value: &Value) -> Option<Value> {
        match value {
            Value::Object(members) if members.get("kind") == Some(&json!("liquidation-feed")) => {
                Some(members.get("settings").cloned().unwrap_or_default())
            }
            Value::Object(members) => members.values().find_map(of_tab),
            Value::Array(list) => list.iter().find_map(of_tab),
            _ => None,
        }
    }
    let entries = storage.entries();
    let workspace: Value = serde_json::from_str(entries.get("lattice.workspace.v1")?).ok()?;
    of_tab(&workspace)
}

/// The harness in a window `width` points wide over a stubbed Ferris
/// whose capabilities are [`capabilities_json`], with its storage and its
/// network. Its socket connects nowhere, so no liquidation arrives.
fn start(width: f32) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities_json()).expect("capabilities are JSON");
    let network = Arc::new(StubNetwork::new([(
        format!("GET {FERRIS}/v1/capabilities"),
        StubRoute::Response(discovered),
    )]));
    let storage = MemoryStorage::new([]);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(width), px(800.0));
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), storage, network)
}

/// What the harness watches, as the totals' lines name each.
const BINANCE: &str = "Binance (all markets)";
const HYPERLIQUID: &str = "Hyperliquid BTC/USDC PERP USDC-M";
const BYBIT: &str = "Bybit BTC/USDT PERP USDT-M";

/// The selector of `name`'s line of the totals with nothing in it.
fn empty_line(name: &str) -> String {
    format!("label:{name}: longs 0 in 0 liquidations, shorts 0 in 0 liquidations")
}

/// The selector of a side's total in the bar, by what it says.
fn total(closed: &str, window: &str, sum: &str) -> String {
    format!("label:{closed} liquidated in the last {window}: {sum}")
}

#[test]
fn a_feed_lays_out_its_blocks_and_follows_its_settings() {
    let (mut app, storage, _) = start(1280.0);
    let saved = move || saved_settings(&storage);

    // Binance whole and the two markets have a line each, and the bar adds
    // each side up over the hour: nothing yet.
    app.wait_for(&empty_line(BINANCE)).unwrap();
    for watched in [HYPERLIQUID, BYBIT] {
        assert!(on_screen(&app, &empty_line(watched)), "{watched}");
    }
    for side in ["Longs", "Shorts"] {
        let sum = total(side, "1h", "0 in 0 liquidations");
        assert!(on_screen(&app, &sum), "{sum}");
    }
    // No stream has failed, and no market is asked for.
    assert!(!on_screen(&app, "id:liquidation-feed-failed"));
    assert!(!on_screen(&app, "id:liquidation-feed-add"));

    // The blocks meet edge to edge: the bar across the top, 40 points with
    // its line, its two totals side by side from its left edge and as
    // high as it is.
    let [left, top, width, _] = bounds(&app, "liquidation-feed");
    let bar = bounds(&app, "liquidation-feed-bar");
    assert_eq!(bar, [left, top, width, 40.0]);
    let (longs, shorts) = (
        bounds(&app, "liquidation-feed-longs"),
        bounds(&app, "liquidation-feed-shorts"),
    );
    assert_eq!((longs[0], longs[1], longs[3]), (left, top, 39.0));
    assert_eq!(
        (shorts[0], shorts[1], shorts[3]),
        (longs[0] + longs[2], top, 39.0)
    );
    // The selects have the rest of a pane with room for them, and the
    // liquidations every column one wide enough has.
    let roomy = width > 500.0;
    let selects = if roomy { 200.0 } else { 0.0 };
    assert_eq!(shorts[0] + shorts[2] + selects, left + width, "{width}");
    for (shown, expected) in [
        ("Min size", roomy),
        ("Window", roomy),
        ("(0)", roomy),
        // Titles and tags are set in capitals.
        ("LONGS 1H", !roomy),
        ("TIME", true),
        ("MARKET", true),
        ("SIDE", true),
        ("VALUE", true),
        ("PRICE", width > 400.0),
        ("SIZE", width > 520.0),
    ] {
        assert_eq!(app.shows(shown), expected, "{shown} at {width}");
    }
    assert!((longs[2] - shorts[2]).abs() <= 1.0, "{longs:?} {shorts:?}");
    // Under what the feed says, the lines' titles and a line each.
    let notes = bounds(&app, "liquidation-feed-notes");
    let markets = bounds(&app, "liquidation-feed-markets");
    assert_eq!(
        (markets[0], markets[2], markets[3]),
        (left, width, 29.0 + 3.0 * 28.0)
    );
    assert!(markets[1] >= notes[1] + notes[3], "{markets:?} {notes:?}");

    // The settings panel lists the markets, and says what the list means.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-feed-settings").unwrap();
    for market in [HYPERLIQUID, BYBIT] {
        assert!(on_screen(&app, &format!("label:Replace {market}")));
    }
    assert!(app.shows(WHAT_SHOWS));

    // The minimum size and the totals' window are saved, and the bar
    // names the window.
    app.press("Minimum size").unwrap();
    app.press("50K").unwrap();
    app.wait_until("the minimum size saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["minSize"] == 50_000)
    })
    .unwrap();
    app.press("Totals window").unwrap();
    app.press("5m").unwrap();
    app.wait_for(&total("Shorts", "5m", "0 in 0 liquidations"))
        .unwrap();
    app.wait_until("the window saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["window"] == "5m")
    })
    .unwrap();

    // Unchecked, Binance is no longer watched whole, and × stops watching
    // a market: with one thing left to watch, the lines go.
    app.press("id:liquidation-feed-settings-whole-binance")
        .unwrap();
    app.wait_for_gone(&empty_line(BINANCE), WAIT).unwrap();
    assert!(on_screen(&app, &empty_line(BYBIT)));
    app.press(&format!("label:Remove {BYBIT}")).unwrap();
    app.wait_for_gone(&empty_line(BYBIT), WAIT).unwrap();
    assert!(!on_screen(&app, "id:liquidation-feed-markets"));

    // With nothing left the feed asks for a market, and says what it
    // follows.
    app.press(&format!("label:Remove {HYPERLIQUID}")).unwrap();
    app.wait_until("nothing saved to watch", WAIT, |_| {
        saved().is_some_and(|settings| {
            settings["markets"] == json!([]) && settings["exchanges"] == json!([])
        })
    })
    .unwrap();
    app.wait_for("id:liquidation-feed-no-market").unwrap();
    assert!(app.shows(WHAT_SHOWS));
    // One piece in the middle of the body, no wider than its most and
    // with room around it.
    let piece = bounds(&app, "liquidation-feed-no-market");
    assert!(piece[2] <= 360.0 && piece[0] - left >= 16.0, "{piece:?}");
    assert!(
        (piece[0] - left - (left + width - piece[0] - piece[2])).abs() <= 1.0,
        "{piece:?}"
    );
    assert!(!on_screen(&app, "id:liquidation-feed-bar"));
    // "Add a market" opens the market picker, once the panel over it is
    // closed.
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:liquidation-feed-settings", WAIT)
        .unwrap();
    app.press("id:liquidation-feed-add").unwrap();
    app.wait_for("Search for symbol").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone("Search for symbol", WAIT).unwrap();
}

#[test]
fn a_narrow_feed_keeps_what_matters_most() {
    let (mut app, ..) = start(360.0);
    app.wait_for(&empty_line(BINANCE)).unwrap();
    let [left, top, width, _] = bounds(&app, "liquidation-feed");
    assert!(width <= 400.0, "{width}");

    // The bar's selects and counts are gone, the totals name the window
    // and share the whole bar.
    let (longs, shorts) = (
        bounds(&app, "liquidation-feed-longs"),
        bounds(&app, "liquidation-feed-shorts"),
    );
    assert_eq!((longs[0], longs[1], longs[3]), (left, top, 39.0));
    assert_eq!(shorts[0], longs[0] + longs[2]);
    assert_eq!(shorts[0] + shorts[2], left + width);
    for hidden in ["Min size", "Window", "(0)"] {
        assert!(!app.shows(hidden), "{hidden}");
    }
    assert!(app.shows("LONGS 1H") && app.shows("SHORTS 1H"));

    // With several things watched the liquidations say when, where, which
    // side and what they were worth: no price and no size.
    for shown in ["TIME", "MARKET", "SIDE", "VALUE"] {
        assert!(app.shows(shown), "{shown}");
    }
    for hidden in ["PRICE", "SIZE"] {
        assert!(!app.shows(hidden), "{hidden}");
    }

    // The settings panel has what the bar has no room for.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-feed-settings").unwrap();
    assert!(app.shows("Minimum size") && app.shows("Totals window"));
    // One market: its liquidations need no Market column, and have room
    // for their prices.
    app.press("id:liquidation-feed-settings-whole-binance")
        .unwrap();
    app.wait_for_gone(&empty_line(BINANCE), WAIT).unwrap();
    app.press(&format!("label:Remove {BYBIT}")).unwrap();
    app.wait_for("PRICE").unwrap();
    assert!(!app.shows("MARKET") && !app.shows("SIZE"));
    assert!(!on_screen(&app, "id:liquidation-feed-markets"));
}

#[test]
fn a_feed_reads_each_exchange_as_its_capabilities_say() {
    let (mut app, storage, network) = start(1280.0);
    let saved = move || saved_settings(&storage);
    let line = empty_line;

    // Binance is watched whole, beside the two markets: a line each, and
    // the liquidations name their markets.
    app.wait_for(&line("Binance (all markets)")).unwrap();
    for watched in [
        "Hyperliquid BTC/USDC PERP USDC-M",
        "Bybit BTC/USDT PERP USDT-M",
    ] {
        assert!(on_screen(&app, &line(watched)), "{watched}");
    }
    assert!(app.shows("MARKET") && app.shows("ALL MARKETS"));
    let [left, top, width, _] = bounds(&app, "liquidation-feed");
    // Hyperliquid publishes none, and the feed says so, with why.
    let silent = format!("No liquidations from Hyperliquid: {HYPERLIQUID_NOTE}.");
    app.wait_for(&silent).unwrap();
    let notes = bounds(&app, "liquidation-feed-notes");
    assert_eq!((notes[0], notes[1], notes[2]), (left, top + 40.0, width));
    // The channel is the one source: no market's trades are asked for,
    // Bybit's included.
    app.wait_for("Connecting to the liquidation streams…")
        .unwrap();
    let asked = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchTrades"))
        .count();
    assert_eq!(asked, 0);

    // The settings panel says what each source is and what its limits
    // are, as the capabilities state them, and offers Binance whole.
    app.press("Widget settings").unwrap();
    app.wait_for("id:liquidation-feed-settings").unwrap();
    for said in [
        WHAT_SHOWS.to_owned(),
        format!("Binance: {BINANCE_NOTE}"),
        format!("Bybit: {BYBIT_NOTE}"),
    ] {
        assert!(app.shows(&said), "{said}");
    }
    assert!(on_screen(
        &app,
        "id:liquidation-feed-settings >> label:Watch every market of Binance"
    ));
    assert!(!on_screen(&app, "label:Watch every market of Bybit"));

    // Unchecked, the exchange is no longer watched whole: its line and
    // its limits go, and the choice is saved.
    app.press("id:liquidation-feed-settings-whole-binance")
        .unwrap();
    app.wait_until("no exchange saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["exchanges"] == json!([]))
    })
    .unwrap();
    app.wait_for_gone(&line("Binance (all markets)"), WAIT)
        .unwrap();
    app.wait_for_gone(&format!("Binance: {BINANCE_NOTE}"), WAIT)
        .unwrap();
    assert!(on_screen(&app, &line("Bybit BTC/USDT PERP USDT-M")));
    // Checked again, it is the default again: nothing is saved of it.
    app.press("id:liquidation-feed-settings-whole-binance")
        .unwrap();
    app.wait_for(&line("Binance (all markets)")).unwrap();
    assert!(saved().is_some_and(|settings| settings.get("exchanges").is_none()));
}

/// What the feed would send of three liquidations of Binance's one stream:
/// one the catalog knows, one its venue's id alone names, and one of a
/// market the directory does not list.
#[component]
fn Streamed() -> impl IntoElement {
    let finder = ferris_bench::services().markets.finder();
    let named = |native: &str, id: Option<&str>| Event {
        market_id: id.map(Rc::from),
        ..event(0, 0, 0.0, native, Some(Closed::Long), None)
    };
    let events = [
        named("BTCUSDT", Some("perp:BTC")),
        named("ETHUSDT", None),
        named("NEWUSDT", Some("perp:NEW")),
    ];
    text(move || {
        let sent = events.iter().map(|event| {
            let market = event.sent(&finder);
            market.map_or_else(|| "none".to_owned(), |market| market.symbol.clone())
        });
        sent.collect::<Vec<_>>().join(", ")
    })
}

#[test]
fn a_liquidation_of_an_exchanges_stream_is_found_in_the_directory() {
    let row = |base: &str, kind: &str| {
        json!({
            "symbol": format!("{base}/USDT"), "base": base, "quote": "USDT", "type": kind,
            "active": true, "marketId": format!("{kind}:{base}"),
            "exchangeMarketId": format!("{base}USDT"),
        })
    };
    // Its venue's id names a spot pair too, which nobody liquidates.
    let catalog = json!([row("BTC", "perp"), row("ETH", "perp"), row("ETH", "spot")]);
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot"] });
    let capabilities = json!({ "exchanges": [
        { "exchange": "binance", "features": { "fetchMarkets": every } },
    ] });
    let answers = |body: Value| {
        StubRoute::Handler(Arc::new(move |_, reply| {
            ferris_bench::answer(reply, 200, &body);
        }))
    };
    let (mut app, _) = ferris_bench::start(
        nsh_testing::windowed_root::<Streamed>(),
        vec![
            (
                format!("GET {FERRIS}/v1/capabilities"),
                answers(capabilities),
            ),
            (format!("POST {FERRIS}/v1/fetchMarkets"), answers(catalog)),
        ],
    );
    app.wait_for("BTC/USDT, ETH/USDT, none").unwrap();
}

#[test]
fn recorded_and_live_rows_are_joined_with_none_twice_and_none_lost() {
    let long = Some(Closed::Long);
    let live = |sequence: u64, ago: f64, native: &str| {
        event(0, sequence, ago, native, long, Some(1_000.0))
    };
    let recorded = |number: u64, ago: f64, native: &str| live(Kept::RECORDED + number, ago, native);
    let keys = |kept: &Kept| -> Vec<u64> {
        let shown = kept.shown(0.0).into_iter().rev();
        shown.map(|event| event.key().1).collect()
    };

    let mut kept = Kept::default();
    kept.insert(live(0, 50.0, "BTCUSDT"), NOW);
    kept.insert(live(1, 10.0, "BTCUSDT"), NOW);
    // The page has the first of them, two alike that both count, one of
    // another market at the same time, and one too old.
    let page = [
        recorded(0, 25.0 * HOUR, "BTCUSDT"),
        recorded(1, 90.0, "BTCUSDT"),
        recorded(2, 90.0, "BTCUSDT"),
        recorded(3, 50.0, "BTCUSDT"),
        recorded(4, 50.0, "ETHUSDT"),
    ];
    kept.take(page.into_iter(), NOW);
    let two = |at: u64| Kept::RECORDED + at;
    assert_eq!(keys(&kept), [two(1), two(2), 0, two(4), 1]);
    // The page before it begins with the same two, and goes on back.
    let before = [
        recorded(5, 200.0, "BTCUSDT"),
        recorded(6, 90.0, "BTCUSDT"),
        recorded(7, 90.0, "BTCUSDT"),
    ];
    kept.take(before.into_iter(), NOW);
    assert_eq!(keys(&kept), [two(5), two(1), two(2), 0, two(4), 1]);
    // A live row the recording told of first takes its place, once each: a
    // third alike is one more.
    for sequence in [2, 3] {
        kept.insert(live(sequence, 90.0, "BTCUSDT"), NOW);
    }
    assert_eq!(keys(&kept), [two(5), 2, 3, 0, two(4), 1]);
    kept.insert(live(4, 90.0, "BTCUSDT"), NOW);
    assert_eq!(kept.count(), 7);
    // Another lease's, side, price or amount is another liquidation.
    let mut other = live(5, 200.0, "BTCUSDT");
    other.amount = 2.0;
    kept.insert(other, NOW);
    kept.insert(event(1, 6, 200.0, "BTCUSDT", long, None), NOW);
    kept.insert(
        event(0, 7, 200.0, "BTCUSDT", Some(Closed::Short), None),
        NOW,
    );
    assert_eq!(kept.count(), 10);

    // Beyond the most, the oldest of all go, and since when it is whole is
    // known.
    assert_eq!(kept.cut(), 0.0);
    let day = (0..MAX_KEPT as u64).map(|at| recorded(100 + at, HOUR - at as f64, "SOLUSDT"));
    kept.take(day, NOW);
    assert_eq!((kept.count(), kept.cut()), (MAX_KEPT, NOW - HOUR + 9.0));
}

#[test]
fn a_lease_asks_for_what_its_lines_count() {
    let mut document = capabilities_json();
    let given = |state: &str| json!({ "liquidations": { "state": state, "products": ["perp"] } });
    document["exchanges"][0]["history"] = given("partial");
    document["exchanges"][1]["history"] = given("supported");
    document["exchanges"][2]["history"] = given("unsupported");
    let capabilities: Capabilities = serde_json::from_value(document).unwrap();
    let with_id = |market: MarketSelection, id: &str| MarketSelection {
        market_id: Some(id.to_owned()),
        ..market
    };
    let asked = |markets: &[MarketSelection], whole: &[String], id: MarketId| -> Vec<Scopes> {
        let planned = plan(&capabilities, markets, whole);
        assert!(planned.records);
        let leases = planned.leases.iter().map(|(key, lease)| {
            let lines = planned.lines.iter();
            let lines = lines.filter(|line| line.lease.as_ref() == Some(key));
            let filters: Vec<Filter> = lines.map(|line| line.filter.clone()).collect();
            scopes(lease, &filters, |_| id.clone())
        });
        leases.collect()
    };
    let of = |ids: &[Option<&str>]| Scopes::Of(ids.iter().map(|id| id.map(Rc::from)).collect());
    let whole = ["binance".to_owned()];
    let perp = with_id(binance(), "a perp");
    // An exchange watched whole is asked for once, whatever else is.
    let markets = [perp.clone(), on("extended")];
    assert_eq!(
        asked(&markets, &whole, MarketId::Awaited),
        [of(&[None]), Scopes::None]
    );
    // Only some of its markets: each by its id.
    let two = [
        perp,
        with_id(
            MarketSelection {
                request_symbol: "ETH/USDT:USDT".into(),
                ..binance()
            },
            "another",
        ),
    ];
    assert_eq!(
        asked(&two, &[], MarketId::Awaited),
        [of(&[Some("a perp"), Some("another")])]
    );
    // A market with no id has its catalog's, once that is there.
    let known = MarketId::Known("found".to_owned());
    assert_eq!(asked(&[bybit()], &[], known), [of(&[Some("found")])]);
    assert_eq!(asked(&[bybit()], &[], MarketId::Awaited), [Scopes::Awaited]);
    // Today's server records nothing.
    assert!(!plan(&self::capabilities(), &[bybit()], &whole).records);
}

#[test]
fn a_feed_says_since_when_its_totals_are() {
    let known = |from: f64| Known {
        from,
        since: Some(from),
        ..Known::default()
    };
    let time = |at: f64| format!("t{at}");
    let said = |status: &Status| -> Vec<String> {
        recorded_text(status, time)
            .into_iter()
            .map(|(said, _)| said)
            .collect()
    };
    // Whole over the window: nothing to say.
    let whole = recalled([("binance", known(5.0))].into_iter(), 10.0);
    assert!(said(&whole).is_empty() && !whole.recalling);
    // Two of Bybit's markets: since the later of them.
    let short = [
        ("binance", known(20.0)),
        ("bybit", known(30.0)),
        ("bybit", known(40.0)),
    ];
    let mut status = recalled(short.into_iter(), 10.0);
    assert_eq!(
        said(&status),
        ["The totals are since t20 for Binance, t40 for Bybit."]
    );
    status.cut = Some(50.0);
    assert_eq!(
        said(&status),
        ["The totals are since t50: a feed keeps the newest 20,000 liquidations."]
    );
    let trouble = Known {
        loading: true,
        failed: true,
        stale: true,
        ..Known::default()
    };
    let status = recalled([("bybit", trouble)].into_iter(), 10.0);
    assert_eq!(
        said(&status),
        [
            "The last 24 hours of Bybit did not load: trying again.",
            "The recording of Bybit was interrupted: some liquidations may be missing.",
        ]
    );
    let loading = Known {
        loading: true,
        ..Known::default()
    };
    let status = recalled([("bybit", loading)].into_iter(), 10.0);
    assert_eq!(
        waiting_text(&status, 0, 0, &[], WHAT_SHOWS).as_deref(),
        Some("Loading the last 24 hours…")
    );

    assert_eq!(what_shows(false, &[], time), WHAT_SHOWS);
    let recorded = [
        ("Binance".to_owned(), Some(7.0)),
        ("Bybit".to_owned(), None),
    ];
    assert_eq!(
        what_shows(true, &recorded, time),
        "Liquidations show for the markets and exchanges watched here, with those of the last \
         24 hours where they are recorded: Binance since t7."
    );
}

/// The sockets of the tests below, each found by the id the test puts in its
/// app's storage: the two run on different threads.
static SOCKETS: Mutex<Vec<(String, ScriptedSocket)>> = Mutex::new(Vec::new());
const SOCKET: &str = "lattice.test.liquidations";

/// A feed of all of Binance over a day, over its test's socket.
#[component]
fn Recorded() -> impl IntoElement {
    let id = Storage::get_item(SOCKET).expect("the test names its socket");
    let socket = {
        let sockets = SOCKETS.lock().unwrap();
        let found = sockets.iter().find(|(held, _)| *held == id);
        found.expect("the test's socket is listed").1.clone()
    };
    let ferris = FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "wss://ferris.test/v1/ws".to_owned(),
        transport: Some(socket.transport()),
        ..FerrisConfig::production()
    };
    let watched = LiquidationFeedSettings::default()
        .with_markets(Vec::new())
        .with_window(Window::Day);
    feed_over(ferris, watched)
}

/// A liquidation of Binance's BTC/USDT at `at`, of `amount`: a long, worth a
/// thousand each.
fn recorded_row(at: f64, amount: f64) -> Value {
    bybit_row(json!({
        "exchange": "binance", "marketId": "a perp", "exchangeMarketId": "BTCUSDT",
        "symbol": "BTC/USDT", "side": "sell", "positionSide": "long",
        "price": 1_000.0, "priceType": "averageFill", "amount": amount,
        "notional": 1_000.0 * amount, "timestamp": at,
    }))
}

/// The frame of `rows` of Binance's stream.
fn frame(snapshot: bool, rows: &[Value]) -> String {
    let mut frame = json!({
        "type": "liquidations", "data": rows,
        "topic": { "exchange": "binance", "symbol": "*", "params": {} },
    });
    if snapshot {
        frame["mode"] = json!("snapshot");
    }
    frame.to_string()
}

/// The app rooted at [`Recorded`] whose Ferris records Binance and answers
/// `/v1/liquidations` with `pages`, and `404` where `pages` has none.
fn start_recorded(
    id: &str,
    snapshot: Vec<Value>,
    pages: impl Fn(&[(String, String)]) -> Option<Value> + Send + Sync + 'static,
) -> (Headless, ScriptedSocket, Arc<StubNetwork>) {
    let socket = ScriptedSocket::new(move |sent| {
        let sent: Value = serde_json::from_str(sent).unwrap_or_default();
        match sent["op"].as_str() {
            Some("ping") => vec![json!({ "type": "pong" }).to_string()],
            Some("subscribe") => vec![frame(true, &snapshot)],
            _ => Vec::new(),
        }
    });
    SOCKETS
        .lock()
        .unwrap()
        .push((id.to_owned(), socket.clone()));
    let mut document = capabilities_json();
    document["exchanges"][0]["history"] = json!({ "liquidations": {
        "state": "partial", "products": ["perp"], "intervals": ["1h"],
    } });
    let clock = Ticks::manual(SystemTime::now());
    let network = StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_, reply| {
                ferris_bench::answer(reply, 200, &document);
            })),
        ),
        (
            format!("GET {FERRIS}/v1/liquidations*"),
            StubRoute::Handler(Arc::new(move |request, reply| {
                let (_, query) = ferris_bench::route_of(&request);
                match pages(&query) {
                    Some(page) => ferris_bench::answer(reply, 200, &page),
                    None => {
                        let refusal = json!({ "code": "UNSUPPORTED_FEATURE", "message": "none" });
                        ferris_bench::answer(reply, 501, &refusal);
                    }
                }
            })),
        ),
    ])
    .with_clock(clock.clone());
    let network = Arc::new(network);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Recorded>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([(SOCKET.to_owned(), id.to_owned())]));
    config.network = Some(network.clone());
    config.clock = clock;
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), socket, network)
}

/// What was asked of the recording: whether each asked for older ones, and
/// its `since`.
fn recorded_asked(network: &StubNetwork) -> Vec<(bool, f64)> {
    let asked = network.requests().into_iter();
    asked
        .filter(|request| request.url.contains("/v1/liquidations"))
        .map(|request| {
            let (_, query) = ferris_bench::route_of(&request);
            assert_eq!(ferris_bench::member(&query, "exchange"), Some("binance"));
            assert_eq!(ferris_bench::member(&query, "marketId"), None);
            let since = ferris_bench::member(&query, "since").unwrap();
            let older = ferris_bench::member(&query, "until").is_some();
            (older, since.parse().unwrap())
        })
        .collect()
}

#[test]
fn a_feed_opens_with_the_last_day_and_fills_what_a_cut_left_out() {
    let start = unix_ms();
    let at = move |ago: f64| start - ago;
    let hour = 60.0 * MINUTE;
    // The one live row is in the first page too. The second page repeats the
    // first's oldest, and has one from twenty hours ago. What is asked for
    // after the cut has the one that was missed.
    let pages = move |query: &[(String, String)]| {
        let number = |name: &str| {
            let value = ferris_bench::member(query, name);
            value.and_then(|value| value.parse::<f64>().ok())
        };
        let (rows, more) = if number("since").unwrap() > at(hour) {
            (vec![recorded_row(at(-90_000.0), 32.0)], false)
        } else if let Some(until) = number("until") {
            assert_eq!(until, at(2.0 * hour).round() + 1.0);
            (
                vec![
                    recorded_row(at(20.0 * hour).round(), 4.0),
                    recorded_row(at(2.0 * hour).round(), 1.0),
                ],
                false,
            )
        } else {
            (
                vec![
                    recorded_row(at(2.0 * hour).round(), 1.0),
                    recorded_row(at(hour).round(), 2.0),
                    recorded_row(at(hour).round(), 2.0),
                    recorded_row(at(5_000.0).round(), 8.0),
                ],
                true,
            )
        };
        Some(json!({
            "rows": rows, "more": more, "stale": false, "recordedSince": at(300.0 * hour),
        }))
    };
    let snapshot = vec![recorded_row(at(5_000.0).round(), 8.0)];
    let (mut app, socket, network) = start_recorded("joined", snapshot, pages);
    // The day is there at once: 4 + 1 + 2 + 2 + 8.
    app.wait_for(&total("Longs", "24h", "17.00K in 5 liquidations"))
        .unwrap();
    assert_eq!(
        recorded_asked(&network)
            .iter()
            .map(|(older, _)| *older)
            .collect::<Vec<_>>(),
        [false, true]
    );
    assert!(texts_with(&app, "The totals are since").is_empty());

    // A new live row counts; one the recording told of already does not.
    socket.push(frame(
        false,
        &[
            recorded_row(at(hour).round(), 2.0),
            recorded_row(at(0.0).round(), 16.0),
        ],
    ));
    app.wait_for(&total("Longs", "24h", "33.00K in 6 liquidations"))
        .unwrap();

    // Two minutes on the socket is cut. Once it streams again, what may have
    // been missed since it was last heard is asked for, and not the day.
    app.run_for(Duration::from_secs(120)).unwrap();
    socket.sever();
    app.run_for(Duration::from_secs(10)).unwrap();
    app.wait_for(&total("Longs", "24h", "65.00K in 7 liquidations"))
        .unwrap();
    let asked = recorded_asked(&network);
    assert_eq!(asked.len(), 3);
    assert!(!asked[2].0 && asked[2].1 >= at(2.0 * MINUTE), "{asked:?}");
}

/// The texts on screen that have `part` in them.
fn texts_with(app: &Headless, part: &str) -> Vec<String> {
    let texts = app.screen().texts().into_iter();
    let texts = texts.filter(|text| text.contains(part));
    texts.map(str::to_owned).collect()
}

#[test]
fn a_recording_that_has_only_begun_says_since_when_and_a_refusal_is_final() {
    let begun = unix_ms() - 3.0 * HOUR;
    let (mut app, ..) = start_recorded("begun", Vec::new(), move |_| {
        Some(json!({
            "rows": [recorded_row(begun + MINUTE, 1.0)], "more": false, "recordedSince": begun,
        }))
    });
    app.wait_for(&total("Longs", "24h", "1.000K in 1 liquidation"))
        .unwrap();
    app.wait_until("since when", WAIT, |screen| {
        let mut texts = screen.texts().into_iter();
        texts.any(|text| text.starts_with("The totals are since "))
    })
    .unwrap();

    let (mut app, _, network) = start_recorded("refused", Vec::new(), |_| None);
    app.wait_until("nothing to show", WAIT, |screen| {
        let mut texts = screen.texts().into_iter();
        texts.any(|text| text.starts_with("No liquidations yet."))
    })
    .unwrap();
    app.run_for(Duration::from_secs(60)).unwrap();
    assert_eq!(recorded_asked(&network).len(), 1);
}
