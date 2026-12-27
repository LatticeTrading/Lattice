use std::{cell::Cell, rc::Rc, sync::Arc};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    imbalance::{
        NONE, Reading, SideDepth, Unit, amount_text, imbalance, imbalance_text, side_depth,
        spread_bps, spread_text,
    },
    session::{Row, State, Watched, due_in, notice_text, rows_of, serves},
    settings::{Band, BookImbalanceSettings, DEPTHS, MAX_MARKETS, REFRESHES, refresh_label},
    view::{Column, Layout, Tier, band_text, columns},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            AmountUnit, BookTraits, Capabilities, FerrisConfig, Figures, MarketSelection,
            MarketType, OrderBook,
        },
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings, common::books::testing::FERRIS, picker::Picker,
    },
};

fn bybit() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

fn binance() -> MarketSelection {
    MarketSelection::binance_btc_usdt()
}

/// Bybit's ETH/USDT perpetual.
fn ether() -> MarketSelection {
    MarketSelection {
        symbol: "ETH/USDT".into(),
        base: "ETH".into(),
        request_symbol: "ETH/USDT:USDT".into(),
        exchange_symbol: "ETHUSDT".into(),
        ..bybit()
    }
}

/// `exchange`'s perpetual of a coin numbered `at` against USDT.
fn numbered(exchange: &str, at: usize) -> MarketSelection {
    MarketSelection {
        exchange: exchange.into(),
        symbol: format!("C{at}/USDT"),
        base: format!("C{at}"),
        request_symbol: format!("C{at}/USDT:USDT"),
        exchange_symbol: format!("C{at}USDT"),
        ..bybit()
    }
}

fn saved_market(market: &MarketSelection) -> Value {
    serde_json::to_value(market).unwrap()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &BookImbalanceSettings| serde_json::to_value(settings).unwrap();
    // Bybit's BTC/USDT perpetual, the bar in ±1%, 1000 levels, half a
    // second, linked to blue: nothing saved.
    let defaults = BookImbalanceSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.markets(), [bybit()]);
    assert_eq!(defaults.market_count(), 1);
    assert_eq!(
        (defaults.band(), defaults.depth(), defaults.refresh()),
        (Band::One, 1_000, 500)
    );
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    // The defaults picked again save nothing.
    let again = defaults
        .clone()
        .with_markets(vec![bybit()])
        .with_band(Band::One)
        .with_depth(1_000)
        .with_refresh(500)
        .with_link(Some(LinkColor::DEFAULT));
    assert_eq!(again, defaults);
    // What the widget wrote out for them reads as them.
    let written = json!({
        "markets": [saved_market(&bybit())],
        "band": "1",
        "depth": 1_000,
        "refreshMs": 500,
        "linkColor": "blue",
    });
    assert_eq!(BookImbalanceSettings::from(written), defaults);

    // A market is measured once, in the order it was added.
    let added = defaults.clone().adding(binance());
    assert_eq!(added.markets(), [bybit(), binance()]);
    assert_eq!(added.market_count(), 2);
    assert_eq!(added.clone().adding(binance()), added);
    assert_eq!(added.market(&binance().identity()), Some(binance()));
    assert_eq!(added.market(&ether().identity()), None);
    let value = saved(&added);
    assert_eq!(value["markets"][1]["exchange"], "binance");
    assert_eq!(BookImbalanceSettings::from(value), added);

    // Another takes a market's place, or comes last when that one is not
    // measured; one already measured stays once, where it was.
    let replaced = added.clone().replacing(&bybit().identity(), ether());
    assert_eq!(replaced.markets(), [ether(), binance()]);
    let appended = defaults.clone().replacing(&binance().identity(), ether());
    assert_eq!(appended.markets(), [bybit(), ether()]);
    let taken = added.clone().replacing(&bybit().identity(), binance());
    assert_eq!(taken.markets(), [binance()]);

    // The last market can go: an empty list is a choice.
    let none = added
        .clone()
        .without(&bybit().identity())
        .without(&binance().identity());
    assert!(none.markets().is_empty());
    assert_eq!(none.market_count(), 0);
    assert_eq!(saved(&none), json!({ "markets": [] }));
    assert_eq!(BookImbalanceSettings::from(saved(&none)), none);

    // No more than twelve are measured, however many are saved or added.
    let many: Vec<MarketSelection> = (0..MAX_MARKETS + 3)
        .map(|at| numbered("bybit", at))
        .collect();
    let capped = defaults.clone().with_markets(many.clone());
    assert_eq!(capped.markets(), many[..MAX_MARKETS]);
    assert_eq!(capped.clone().adding(ether()), capped);
    let read = BookImbalanceSettings::from(json!({ "markets": many }));
    assert_eq!(read.market_count(), MAX_MARKETS);

    // The band, the depth and the refresh, each under its name. A depth
    // or a refresh is one of those offered: the next one under it.
    let tuned = defaults
        .clone()
        .with_band(Band::Two)
        .with_depth(200)
        .with_refresh(2_000);
    assert_eq!(
        saved(&tuned),
        json!({ "band": "2", "depth": 200, "refreshMs": 2_000 })
    );
    assert_eq!(BookImbalanceSettings::from(saved(&tuned)), tuned);
    for band in Band::ALL {
        assert_eq!(Band::from_id(band.id()), Some(band));
        let kept = defaults.clone().with_band(band);
        assert_eq!(BookImbalanceSettings::from(saved(&kept)).band(), band);
    }
    assert_eq!(Band::ALL.map(Band::index), [0, 1, 2]);
    assert_eq!(Band::ALL.map(Band::fraction), [0.005, 0.01, 0.02]);
    for (asked, kept) in [
        (0, 50),
        (49, 50),
        (199, 50),
        (200, 200),
        (750, 500),
        (u16::MAX, 1_000),
    ] {
        assert_eq!(defaults.clone().with_depth(asked).depth(), kept);
    }
    for depth in DEPTHS {
        assert_eq!(defaults.clone().with_depth(depth).depth(), depth);
    }
    for (asked, kept) in [(0, 250), (300, 250), (999, 500), (60_000, 2_000)] {
        assert_eq!(defaults.clone().with_refresh(asked).refresh(), kept);
    }
    assert_eq!(
        REFRESHES.map(refresh_label),
        ["250 ms", "500 ms", "1 s", "2 s"]
    );
    // A band is read from its percentage too.
    let numeric = BookImbalanceSettings::from(json!({ "band": 0.5 }));
    assert_eq!(numeric.band(), Band::Half);
    assert_eq!(saved(&numeric), json!({ "band": "0.5" }));

    // The link, under the Chart's name: no color is the empty name.
    let red = defaults.clone().with_link(Some(LinkColor::Red));
    assert_eq!(saved(&red), json!({ "linkColor": "red" }));
    assert_eq!(BookImbalanceSettings::from(saved(&red)), red);
    let unlinked = defaults.clone().with_link(None);
    assert_eq!(saved(&unlinked), json!({ "linkColor": "" }));
    assert_eq!(BookImbalanceSettings::from(saved(&unlinked)).link(), None);
    assert_eq!(
        BookImbalanceSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // What cannot be read is its default, each member on its own; a list
    // naming no readable market is the default one, and a repeat is
    // measured once.
    for damaged in [
        json!(null),
        json!("book"),
        json!([1, 2]),
        json!({ "markets": "all", "band": "5", "depth": "deep", "refreshMs": [], "linkColor": 7 }),
        json!({ "markets": [null, 7], "band": 3, "linkColor": "mauve" }),
        json!({ "markets": { "exchange": "bybit" }, "band": null, "depth": null }),
    ] {
        assert_eq!(
            BookImbalanceSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
    let listed = BookImbalanceSettings::from(json!({
        "markets": [null, saved_market(&ether()), saved_market(&ether())],
        "band": 7,
        "depth": -5,
        "refreshMs": 1_500.7,
        "linkColor": "green",
    }));
    assert_eq!(listed.markets(), [ether()]);
    assert_eq!(
        (listed.band(), listed.depth(), listed.refresh()),
        (Band::One, 50, 1_000)
    );
    assert_eq!(listed.link(), Some(LinkColor::Green));
}

#[test]
fn linking_puts_a_market_in_the_first_row_and_keeps_the_link() {
    // A market sent to its color takes the first row; the rows under it
    // and the color stay.
    let red = BookImbalanceSettings::default()
        .adding(binance())
        .with_link(Some(LinkColor::Red));
    let sent = red.clone().with_linked_market(ether());
    assert_eq!(sent.markets(), [ether(), binance()]);
    assert_eq!(sent.link(), Some(LinkColor::Red));
    // One measured already changes nothing: it shows already.
    assert_eq!(sent.clone().with_linked_market(binance()), sent);
    assert_eq!(sent.clone().with_linked_market(ether()), sent);
    // The default market sent to a widget of it alone saves none again.
    let alone = BookImbalanceSettings::default().with_linked_market(ether());
    assert_eq!(alone.markets(), [ether()]);
    assert_eq!(
        alone.with_linked_market(bybit()),
        BookImbalanceSettings::default()
    );
    // A widget with no market takes the one sent as its only row.
    let none = BookImbalanceSettings::default().without(&bybit().identity());
    assert_eq!(none.with_linked_market(ether()).markets(), [ether()]);
}

#[test]
fn the_registry_lists_it_as_a_linkable_order_flow_widget() {
    let kind = WidgetKind::from_id("book-imbalance").expect("the widget is registered");
    assert_eq!(kind, WidgetKind::BookImbalance);
    assert_eq!(kind.title(), "Book Imbalance");
    assert_eq!(kind.category(), Category::OrderFlow);
    assert!(!kind.description().is_empty());
    assert!(WidgetKind::ALL.contains(&kind));

    // Its defaults save nothing, and its settings read back as its own.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.to_value(), json!({}));
    let tuned = WidgetSettings::read(kind, json!({ "band": "2", "depth": 200 }));
    assert_eq!(tuned.kind(), kind);
    assert_eq!(tuned.to_value(), json!({ "band": "2", "depth": 200 }));

    // Linked to the default color until told otherwise, and to any other.
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let unlinked = settings.with_link(None).expect("it can be linked");
    assert_eq!(unlinked.link(), Some(None));
    let shown = settings.with_market(&ether()).expect("it takes a market");
    assert_eq!(shown.to_value(), json!({ "markets": [ether()] }));

    // The Everything Bar's pick reaches it in a workspace, by its color.
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, kind);
    assert_eq!(layout::link_counts(&workspace)[LinkColor::Blue.index()], 1);
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Red, &ether(), None),
        0
    );
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &ether(), None),
        1
    );
    let code = layout::export_code(&workspace).unwrap();
    let imported = layout::import_code(&code).unwrap();
    assert_eq!(layout::export_code(&imported).unwrap(), code);
}

/// Whether two figures are the same to within rounding.
fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= 1e-9 * right.abs().max(1.0)
}

/// A book about 100: three levels a side inside ±1%, a fourth inside ±2%
/// and a fifth beyond it.
fn book() -> OrderBook {
    OrderBook::of(
        &[
            (99.9, 2.0),
            (99.6, 1.0),
            (99.2, 3.0),
            (98.5, 4.0),
            (97.0, 10.0),
        ],
        &[
            (100.1, 1.0),
            (100.4, 1.0),
            (100.8, 2.0),
            (101.5, 2.0),
            (103.0, 10.0),
        ],
        1.0,
    )
}

/// `book` with its amounts in `unit`, as Ferris says.
fn in_unit(book: OrderBook, unit: AmountUnit) -> OrderBook {
    OrderBook {
        traits: BookTraits {
            unit: Some(unit),
            ..BookTraits::default()
        },
        ..book
    }
}

#[test]
fn a_book_reads_as_its_spread_and_its_depth_in_every_band() {
    // The spread is the best ask less the best bid, in basis points of the
    // price halfway between them.
    assert!(close(spread_bps(99.9, 100.1).unwrap(), 20.0));
    assert!(close(spread_bps(100.0, 100.0).unwrap(), 0.0));
    assert!(close(spread_bps(0.999, 1.001).unwrap(), 20.0));
    // A crossed book's is below zero; without a price above zero there is
    // none.
    assert!(close(spread_bps(100.1, 99.9).unwrap(), -20.0));
    for (bid, ask) in [
        (0.0, 0.0),
        (-1.0, -2.0),
        (f64::NAN, 100.0),
        (100.0, f64::INFINITY),
    ] {
        assert_eq!(spread_bps(bid, ask), None, "{bid} {ask}");
    }

    // The imbalance is the bids less the asks over their sum.
    assert_eq!(imbalance(6.0, 4.0), Some(0.2));
    assert_eq!(imbalance(1.0, 3.0), Some(-0.5));
    assert_eq!(imbalance(5.0, 0.0), Some(1.0));
    assert_eq!(imbalance(0.0, 5.0), Some(-1.0));
    assert_eq!(imbalance(2.0, 2.0), Some(0.0));
    for (bid, ask) in [
        (0.0, 0.0),
        (-1.0, 3.0),
        (f64::NAN, 1.0),
        (f64::INFINITY, 1.0),
    ] {
        assert_eq!(imbalance(bid, ask), None, "{bid} {ask}");
    }

    // A book: its mid price, its spread, and each band's sides added up
    // from the best price to the band's edge.
    let reading = Reading::of(&book()).expect("a book with both sides");
    assert!(close(reading.mid, 100.0) && close(reading.spread_bps, 20.0));
    assert_eq!(reading.unit, Unit::Base);
    let expected = [
        // The band, its bids and asks, and both in the quote currency.
        (Band::Half, 3.0, 2.0, 299.4, 200.5),
        (Band::One, 6.0, 4.0, 597.0, 402.1),
        (Band::Two, 10.0, 6.0, 991.0, 605.1),
    ];
    for (band, bids, asks, bid_quote, ask_quote) in expected {
        let depth = reading.band(band);
        assert!(close(depth.bid.amount, bids), "{band:?} {depth:?}");
        assert!(close(depth.ask.amount, asks), "{band:?} {depth:?}");
        assert!(close(depth.bid.quote.unwrap(), bid_quote), "{band:?}");
        assert!(close(depth.ask.quote.unwrap(), ask_quote), "{band:?}");
        // The book goes past every band, so each figure is all there is.
        assert!(depth.reached(), "{band:?}");
        let ratio = (bids - asks) / (bids + asks);
        assert!(close(depth.imbalance().unwrap(), ratio), "{band:?}");
        assert!(close(depth.bid_share().unwrap(), bids / (bids + asks)));
    }

    // Without both sides, or without a price above zero, nothing is read.
    assert_eq!(Reading::of(&OrderBook::default()), None);
    assert_eq!(Reading::of(&OrderBook::of(&[(99.0, 1.0)], &[], 1.0)), None);
    assert_eq!(Reading::of(&OrderBook::of(&[], &[(101.0, 1.0)], 1.0)), None);
    let zero = OrderBook::of(&[(0.0, 1.0)], &[(0.0, 1.0)], 1.0);
    assert_eq!(Reading::of(&zero), None);
    // A crossed book is read as it is.
    let crossed = OrderBook::of(&[(100.1, 1.0)], &[(99.9, 3.0)], 1.0);
    let reading = Reading::of(&crossed).expect("both sides have a price");
    assert!(close(reading.spread_bps, -20.0));
    assert_eq!(reading.band(Band::Half).imbalance(), Some(-0.5));
}

#[test]
fn a_book_that_ends_before_a_band_gives_a_floor() {
    let levels = book();
    // The levels from the best price to the edge are counted, the edge
    // included; one beyond it says the side was loaded far enough.
    let within = side_depth(&levels.bids, 99.0, true, Unit::Base);
    assert!(close(within.amount, 6.0) && within.reached);
    let on_edge = side_depth(&levels.bids, 98.5, true, Unit::Base);
    assert!(close(on_edge.amount, 10.0) && on_edge.reached);
    let asks = side_depth(&levels.asks, 100.8, false, Unit::Base);
    assert!(close(asks.amount, 4.0) && asks.reached);
    // A side whose last level is still inside the band may have more
    // beyond what was loaded: what it has is a floor.
    let short = side_depth(&levels.bids, 90.0, true, Unit::Base);
    assert!(close(short.amount, 20.0) && !short.reached);
    let short = side_depth(&levels.asks[..2], 101.0, false, Unit::Base);
    assert!(close(short.amount, 2.0) && !short.reached);
    assert_eq!(
        side_depth(&[], 99.0, true, Unit::Base),
        SideDepth {
            amount: 0.0,
            quote: Some(0.0),
            reached: false,
            estimated: false,
        }
    );
    // A level with no price or no positive amount adds nothing.
    let mut damaged = levels.bids.clone();
    damaged[0].amount = f64::NAN;
    damaged[1].amount = -1.0;
    damaged[2].price = f64::NAN;
    let depth = side_depth(&damaged, 98.0, true, Unit::Base);
    assert!(close(depth.amount, 4.0) && depth.reached);

    // A book of two levels a side reaches no band: every figure is a
    // floor, and reads as one.
    let thin = OrderBook::of(&[(99.9, 2.0), (99.8, 1.0)], &[(100.1, 1.0)], 1.0);
    let reading = Reading::of(&thin).unwrap();
    for band in Band::ALL {
        let depth = reading.band(band);
        assert!(!depth.reached() && !depth.bid.reached && !depth.ask.reached);
        assert!(close(depth.bid.amount, 3.0) && close(depth.ask.amount, 1.0));
        assert_eq!(depth.bid.amount_text(), "3.000+");
        assert_eq!(depth.ask.amount_text(), "1.000+");
        assert_eq!(depth.bid.quote_text(), "299.6+");
        assert_eq!(depth.imbalance(), Some(0.5));
    }
    // One that reaches a band reads without the mark there.
    let reading = Reading::of(&book()).unwrap();
    let depth = reading.band(Band::One);
    assert_eq!(
        (depth.bid.amount_text(), depth.ask.amount_text()),
        ("6.000".to_owned(), "4.000".to_owned())
    );
    assert_eq!(
        (depth.bid.quote_text(), depth.ask.quote_text()),
        ("597.0".to_owned(), "402.1".to_owned())
    );

    // Amounts in the quote currency are their own depth in it; contracts
    // of a size that is not verified have none, and the imbalance reads
    // the same whatever the unit.
    let quoted = Reading::of(&in_unit(book(), AmountUnit::Quote)).unwrap();
    assert_eq!(quoted.unit, Unit::Quote);
    assert!(close(quoted.band(Band::One).bid.quote.unwrap(), 6.0));
    assert!(close(quoted.band(Band::One).ask.quote.unwrap(), 4.0));
    for unit in [AmountUnit::Contracts, AmountUnit::Unknown] {
        let reading = Reading::of(&in_unit(book(), unit)).unwrap();
        let depth = reading.band(Band::One);
        assert_eq!((depth.bid.quote, depth.ask.quote), (None, None));
        assert_eq!(depth.bid.quote_text(), NONE);
        assert!(close(depth.imbalance().unwrap(), 0.2));
    }
    assert_eq!(
        Reading::of(&in_unit(book(), AmountUnit::Contracts))
            .unwrap()
            .unit,
        Unit::Contracts
    );
    assert_eq!(
        Reading::of(&in_unit(book(), AmountUnit::Base)).unwrap(),
        Reading::of(&book()).unwrap()
    );
}

#[test]
fn figures_read_as_the_table_writes_them() {
    for (bps, text) in [
        (0.423_7, "0.42"),
        (2.0, "2.00"),
        (12.54, "12.5"),
        (148.2, "148"),
        (-20.0, "-20.0"),
        (-0.001, "0.00"),
        (0.0, "0.00"),
        (f64::NAN, NONE),
    ] {
        assert_eq!(spread_text(bps), text, "{bps}");
    }
    for (ratio, text) in [
        (0.184, "+18.4%"),
        (-0.03, "-3.0%"),
        (0.0, "0.0%"),
        (0.000_4, "0.0%"),
        (-0.000_4, "0.0%"),
        (1.0, "+100.0%"),
        (-1.0, "-100.0%"),
        (f64::NAN, NONE),
    ] {
        assert_eq!(imbalance_text(ratio), text, "{ratio}");
    }
    for (amount, text) in [
        (0.0, "0"),
        (0.000_04, "0.000040"),
        (0.452_1, "0.4521"),
        (6.0, "6.000"),
        (9.999_96, "10.00"),
        (12.4, "12.40"),
        (99.996, "100.0"),
        (596.4, "596.4"),
        (999.96, "1.000K"),
        (1_234.0, "1.234K"),
        (72_840_000.0, "72.84M"),
        (f64::INFINITY, NONE),
    ] {
        assert_eq!(amount_text(amount), text, "{amount}");
    }
}

/// The capabilities of a Ferris whose Bybit streams books for perpetuals
/// and spot, whose Binance streams none, and whose OKX streams spot's
/// only.
fn capabilities() -> Capabilities {
    let streams = |state: &str, products: &[&str]| json!({ "realtime": { "orderbook": { "state": state, "supportedProducts": products } } });
    serde_json::from_value(json!({
        "exchanges": [
            { "exchange": "bybit", "features": streams("supported", &["perp", "spot"]) },
            { "exchange": "binance", "features": streams("unsupported", &[]) },
            { "exchange": "okx", "features": streams("partial", &["spot"]) },
        ],
    }))
    .expect("capabilities read")
}

#[test]
fn rows_say_how_each_market_stands() {
    // Only an explicit denial stops a book being asked for.
    let capabilities = capabilities();
    let okx = numbered("okx", 1);
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..okx.clone()
    };
    for (market, served) in [
        (bybit(), true),
        (binance(), false),
        (okx, false),
        (spot, true),
        // An exchange the capabilities do not list is not denied.
        (numbered("hyperliquid", 1), true),
    ] {
        assert_eq!(serves(Some(&capabilities), &market), served, "{market:?}");
        assert!(serves(None, &market));
    }

    // A market's state, from whether its exchange streams books, the book
    // its feed holds, and whether its topic was refused.
    let full = book();
    let empty = OrderBook::default();
    let bids_only = OrderBook::of(&[(99.0, 1.0)], &[], 1.0);
    let reading = Reading::of(&full).unwrap();
    let ready = || State::Ready(Box::new(reading));
    for (supported, held, failed, state) in [
        (true, None, false, State::Waiting),
        (true, None, true, State::Unavailable),
        (true, Some(&empty), false, State::Waiting),
        (true, Some(&empty), true, State::Unavailable),
        (true, Some(&bids_only), false, State::NoMid),
        (true, Some(&bids_only), true, State::NoMid),
        (true, Some(&full), false, ready()),
        // A refused topic whose snapshot came all the same has its book.
        (true, Some(&full), true, ready()),
        (false, None, false, State::Unsupported),
        (false, Some(&full), false, State::Unsupported),
    ] {
        assert_eq!(State::of(supported, held, failed), state);
    }
    assert_eq!(ready().reading(), Some(&reading));
    assert_eq!(ready().word(), None);
    assert_eq!(State::Waiting.reading(), None);
    assert_eq!(
        [
            State::Waiting,
            State::Unsupported,
            State::Unavailable,
            State::NoMid
        ]
        .map(|state| state.word()),
        [
            Some("Waiting…"),
            Some("Unsupported"),
            Some("Unavailable"),
            Some("No mid price")
        ]
    );

    // A row per market, in the settings' order, each from its own feed. A
    // market with no feed (none is leased for an unsupported one) waits,
    // unless it is unsupported.
    let watched = [bybit(), binance(), ether(), numbered("bybit", 7)]
        .map(|market| Watched::of(market, 1_000));
    let feeds = [
        Some((Some(Rc::new(full.clone())), false)),
        None,
        Some((None, true)),
        None,
    ];
    let asked = Cell::new(0);
    let rows = rows_of(&watched, &[true, false, true, true], |_| {
        asked.set(asked.get() + 1);
        feeds[asked.get() - 1].clone()
    });
    assert_eq!(asked.get(), 4);
    let states: Vec<State> = rows.iter().map(|row| row.state.clone()).collect();
    assert_eq!(
        states,
        [
            ready(),
            State::Unsupported,
            State::Unavailable,
            State::Waiting
        ]
    );
    assert_eq!(rows[2].key, ether().identity());
    assert_eq!(*rows[2].market, ether());
    // Without a word on what streams, every market is taken to.
    let unknown = rows_of(&watched, &[], |_| None);
    assert!(unknown.iter().all(|row| row.state == State::Waiting));

    // Over the table: the markets that can show nothing, and why.
    assert_eq!(
        notice_text(&rows).as_deref(),
        Some(
            "No order book is streamed for Binance BTC/USDT: its exchange serves none for this \
             kind of market. The order book of Bybit ETH/USDT could not be streamed. The other \
             markets keep streaming."
        )
    );
    assert_eq!(notice_text(&rows[..1]), None);
    assert_eq!(notice_text(&rows[3..]), None);
    assert_eq!(notice_text(&[]), None);
    let both = [binance(), numbered("binance", 2)].map(|market| Watched::of(market, 200));
    let denied: Vec<Row> = rows_of(&both, &[false, false], |_| None);
    assert_eq!(
        notice_text(&denied).as_deref(),
        Some(
            "No order book is streamed for Binance BTC/USDT, Binance C2/USDT: their exchanges \
             serve none for this kind of market."
        )
    );

    // What a row says of a band: the whole reading, or why it has none.
    assert_eq!(
        band_text(&rows[0], Band::One),
        "Bybit BTC/USDT PERP USDT-M, within ±1% of the mid price 100.000: bids 6.000 BTC, asks \
         4.000 BTC, imbalance +20.0%. In USDT: bids 597.0, asks 402.1."
    );
    assert_eq!(
        band_text(&rows[1], Band::One),
        "Binance BTC/USDT PERP USDT-M: Unsupported"
    );
    // A floor says so, and names the side that is one.
    let thin = OrderBook::of(&[(99.9, 2.0), (97.0, 1.0)], &[(100.1, 1.0)], 1.0);
    let floor = rows_of(&watched[..1], &[true], |_| {
        Some((Some(Rc::new(thin.clone())), false))
    });
    let said = band_text(&floor[0], Band::Two);
    assert!(
        said.contains("bids 2.000 BTC, asks 1.000+ BTC, imbalance +33.3%."),
        "{said}"
    );
    assert!(
        said.ends_with(
            "The loaded book ends before the band's edge on the asks: a figure with + is at \
             least that much. A deeper Book depth in the settings loads more levels."
        ),
        "{said}"
    );
    // Contracts have no depth in the quote currency, and the row says so.
    let contracts = in_unit(book(), AmountUnit::Contracts);
    let counted = rows_of(&watched[..1], &[true], |_| {
        Some((Some(Rc::new(contracts.clone())), false))
    });
    let said = band_text(&counted[0], Band::One);
    assert!(
        said.contains("bids 6.000 contracts, asks 4.000 contracts"),
        "{said}"
    );
    assert!(said.contains("Its depth in USDT is not known"), "{said}");
}

#[test]
fn repaints_wait_out_the_refresh_interval() {
    // Nothing made yet, or the interval has passed: the next change shows
    // a frame later.
    assert_eq!(due_in(f64::NEG_INFINITY, 500.0, 1_000.0), 0.0);
    assert_eq!(due_in(1_000.0, 500.0, 1_500.0), 0.0);
    assert_eq!(due_in(1_000.0, 500.0, 9_000.0), 0.0);
    // Within it, a change waits for what is left of it.
    assert_eq!(due_in(1_000.0, 500.0, 1_000.0), 500.0);
    assert_eq!(due_in(1_000.0, 500.0, 1_120.0), 380.0);
    assert_eq!(due_in(1_000.0, 2_000.0, 2_999.0), 1.0);
    // A clock that went backwards waits no longer than the interval.
    assert_eq!(due_in(5_000.0, 500.0, 1_000.0), 500.0);
    assert_eq!(due_in(f64::NAN, 500.0, 1_000.0), 0.0);
}

#[test]
fn the_table_keeps_the_columns_it_has_room_for() {
    assert_eq!(
        [1_600.0, 961.0, 960.0, 711.0, 710.0, 300.0].map(Tier::of),
        [
            Tier::Wide,
            Tier::Wide,
            Tier::Medium,
            Tier::Medium,
            Tier::Compact,
            Tier::Compact
        ]
    );
    // Unmeasured counts as wide.
    assert_eq!(Tier::of(f32::INFINITY), Tier::Wide);
    let of = |tier, band| columns(Layout { tier, band });
    // Every band has its column while there is room, whatever the bar's.
    assert_eq!(
        of(Tier::Wide, Band::Two),
        [
            Column::Market,
            Column::Spread,
            Column::Depth(Band::Half),
            Column::Depth(Band::One),
            Column::Depth(Band::Two),
            Column::Imbalance,
            Column::Quote,
            Column::Remove,
        ]
    );
    // Then the bar's band alone, and last without the quote depth.
    assert_eq!(
        of(Tier::Medium, Band::Two),
        [
            Column::Market,
            Column::Spread,
            Column::Depth(Band::Two),
            Column::Imbalance,
            Column::Quote,
            Column::Remove,
        ]
    );
    assert_eq!(
        of(Tier::Compact, Band::Half),
        [
            Column::Market,
            Column::Spread,
            Column::Depth(Band::Half),
            Column::Imbalance,
            Column::Remove,
        ]
    );
}

/// A workspace of one Book Imbalance measuring Bybit's and Binance's
/// BTC/USDT, with its data services as the shell provides them.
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
    layout::spawn(&mut workspace, WidgetKind::BookImbalance);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let measured = BookImbalanceSettings::default().adding(binance());
    let settings = WidgetSettings::read(
        WidgetKind::BookImbalance,
        serde_json::to_value(&measured).expect("settings are JSON"),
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

/// A request's JSON body.
fn body(request: &HttpRequest) -> Value {
    match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// Answers `fetchOrderBook` with [`book`]'s levels.
fn stub_book(_: HttpRequest, reply: StubReply) {
    let levels = book();
    let side = |levels: &[crate::data::ferris::BookLevel]| -> Vec<[f64; 2]> {
        levels
            .iter()
            .map(|level| [level.price, level.amount])
            .collect()
    };
    let book = json!({
        "bids": side(&levels.bids),
        "asks": side(&levels.asks),
        "timestamp": 1_700_000_000_000_i64,
    });
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&book).expect("a book is JSON");
    reply.send(response);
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

/// The settings saved in the widget's tab record, once its workspace is
/// saved: `null` while they are the defaults.
fn saved_settings(storage: &MemoryStorage) -> Option<Value> {
    fn of_tab(value: &Value) -> Option<Value> {
        match value {
            Value::Object(members) if members.get("kind") == Some(&json!("book-imbalance")) => {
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

/// The harness in a window `width` points wide over the stubbed Ferris,
/// whose Bybit streams books and whose Binance streams none, with its
/// storage and its network.
fn start(width: f32) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&json!({
        "exchanges": [
            { "exchange": "bybit", "features": { "realtime": { "orderbook": {
                "state": "supported", "supportedProducts": ["perp", "spot"],
            } } } },
            { "exchange": "binance", "features": { "realtime": { "orderbook": {
                "state": "unsupported",
            } } } },
        ],
    }))
    .expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/fetchOrderBook"),
            StubRoute::Handler(Arc::new(stub_book)),
        ),
    ]));
    let storage = MemoryStorage::new([]);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(width), px(800.0));
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), storage, network)
}

#[test]
fn the_table_measures_its_markets_and_follows_its_settings() {
    // A window too narrow for every band's column: the table keeps the
    // bar's band, whatever its pane's share of the window.
    let (mut app, storage, network) = start(700.0);
    let saved = move || saved_settings(&storage);
    // The books asked for, as their request bodies.
    let asked = move || -> Vec<Value> {
        let requests = network.requests().into_iter();
        requests
            .filter(|request| request.url.ends_with("/v1/fetchOrderBook"))
            .map(|request| body(&request))
            .collect()
    };

    // Bybit's book is read: its spread, what rests within ±1% of its mid
    // price on each side, and the imbalance of the two.
    app.wait_for("+20.0%").unwrap();
    for shown in [
        "BTC/USDT",
        "20.0",
        "6.000",
        "4.000",
        "MARKET",
        "SPREAD BPS",
        "±1%",
        "IMBALANCE ±1%",
        "Add market",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(on_screen(
        &app,
        "label:Bybit BTC/USDT PERP USDT-M, within ±1% of the mid price 100.000: bids 6.000 BTC, \
         asks 4.000 BTC, imbalance +20.0%. In USDT: bids 597.0, asks 402.1."
    ));
    // Binance streams no order book, as the capabilities say: its row says
    // so, the widget says why, and no book is asked of it. Bybit's is
    // asked once, at the depth the settings ask.
    app.wait_for("Unsupported").unwrap();
    assert!(app.shows(
        "No order book is streamed for Binance BTC/USDT: its exchange serves none for this kind \
         of market. The other markets keep streaming."
    ));
    let books = asked();
    assert_eq!(books.len(), 1, "{books:?}");
    assert_eq!(
        (&books[0]["exchange"], &books[0]["limit"]),
        (&json!("bybit"), &json!(1_000))
    );
    // The table fills its pane, under the notice.
    let [left, _, width, _] = bounds(&app, "book-imbalance");
    let table = bounds(&app, "book-imbalance-table");
    assert!(width <= 710.0, "{width}");
    assert!((table[0] - left).abs() < 0.5 && table[2] >= width - 0.5);
    for hidden in ["±0.5%", "±2%", "QUOTE DEPTH ±1%"] {
        assert!(!app.shows(hidden), "{hidden}");
    }

    // The band is the bar's, and the one a narrow table keeps.
    app.press("Widget settings").unwrap();
    app.wait_for("id:book-imbalance-settings").unwrap();
    app.press("Band").unwrap();
    app.press("±2%").unwrap();
    app.wait_for("+25.0%").unwrap();
    assert_eq!(
        saved().map(|settings| settings["band"].clone()),
        Some(json!("2"))
    );
    for shown in ["IMBALANCE ±2%", "10.00", "6.000"] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(!app.shows("IMBALANCE ±1%") && !app.shows("4.000"));

    // Another depth asks for the book again; the refresh is saved.
    app.press("Book depth").unwrap();
    app.press("200 levels").unwrap();
    app.wait_until("the book asked at 200 levels", WAIT, |_| {
        asked().iter().any(|book| book["limit"] == 200)
    })
    .unwrap();
    assert_eq!(
        saved().map(|settings| settings["depth"].clone()),
        Some(json!(200))
    );
    app.wait_for("+25.0%").unwrap();
    app.press("Refresh").unwrap();
    app.press("2 s").unwrap();
    app.wait_until("the refresh saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["refreshMs"] == 2_000)
    })
    .unwrap();
    assert!(app.shows(
        "A book is loaded to a number of levels, not out to a price. Where it ends before a \
         band's edge, the depth shown is a floor and has + after it. More levels reach further, \
         and stream more. Hyperliquid's few levels go on in ones it groups by price."
    ));
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:book-imbalance-settings", WAIT)
        .unwrap();

    // × stops measuring a market: the notice goes with Binance's row.
    app.press("label:Remove Binance BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("Unsupported", WAIT).unwrap();
    assert!(!on_screen(&app, "id:book-imbalance-notice"));
    assert!(app.shows("+25.0%"));
    // A row's market opens the picker to change it; its Clear removes it.
    app.press("label:Change market: Bybit BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for("Search for symbol").unwrap();
    app.press("label:Remove market").unwrap();
    app.wait_for_gone("Search for symbol", WAIT).unwrap();

    // With no market left the widget asks for one, and says what it shows.
    app.wait_until("no market saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["markets"] == json!([]))
    })
    .unwrap();
    app.wait_for_gone("+25.0%", WAIT).unwrap();
    assert!(app.shows(
        "A row per market: its spread, and the bids and asks resting within 0.5%, 1% and 2% of \
         its mid price."
    ));
    assert!(!on_screen(&app, "id:book-imbalance-table"));
    app.press("id:book-imbalance-add-first").unwrap();
    app.wait_for("Search for symbol").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone("Search for symbol", WAIT).unwrap();
}

#[test]
fn a_roomy_table_has_every_band_and_the_quote_depth() {
    let (mut app, ..) = start(2_600.0);
    app.wait_for("+20.0%").unwrap();
    let [left, _, width, _] = bounds(&app, "book-imbalance");
    assert_eq!(Tier::of(width), Tier::Wide, "{width}");

    // Every band's bids and asks, the bar's band in the quote currency
    // too, and the markets' tags.
    for shown in [
        "±0.5%",
        "±1%",
        "±2%",
        "IMBALANCE ±1%",
        "QUOTE DEPTH ±1%",
        "3.000",
        "2.000",
        "6.000",
        "4.000",
        "10.00",
        "597.0",
        "402.1",
        "PERP USDT-M",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    // The columns fill the pane: nothing scrolls sideways.
    let table = bounds(&app, "book-imbalance-table");
    assert!((table[0] - left).abs() < 0.5 && (table[2] - width).abs() < 0.5);
}

/// Hyperliquid's BTC at 50,030 with a coin at every dollar: its bids and asks
/// in 20 groups of `step` a side, as a book of so many figures has them.
fn a_coin_a_dollar(step: f64) -> [Vec<(f64, f64)>; 2] {
    const MID: f64 = 50_030.0;
    let bid = |at: i32| {
        let price = ((MID - 1.0) / step).floor() * step - step * f64::from(at);
        (price, (MID - price).min(step))
    };
    let ask = |at: i32| {
        let price = ((MID + 1.0) / step).ceil() * step + step * f64::from(at);
        (price, (price - MID).min(step))
    };
    [(0..20).map(bid).collect(), (0..20).map(ask).collect()]
}

#[test]
fn a_band_past_the_finest_levels_is_estimated_from_groups() {
    let book = |step: f64| {
        let [bids, asks] = a_coin_a_dollar(step);
        OrderBook::of(&bids, &asks, 0.0)
    };
    let fine = book(1.0);
    // The 20 dollars it has, of 500 a side.
    let short = Reading::of(&fine).unwrap();
    assert_eq!(short.band(Band::One).bid.amount_text(), "20.00+");

    let reading = Reading::of(&fine.continued(&book(100.0), Figures::Three)).unwrap();
    assert_eq!(
        (reading.mid, reading.spread_bps),
        (short.mid, short.spread_bps)
    );
    let band = reading.band(Band::One);
    // The edge is 30 cents past 500 dollars away, within a group each side.
    assert!(close(band.bid.amount, 500.3) && close(band.ask.amount, 500.3));
    assert!(band.reached() && band.estimated());
    let row = Row {
        key: bybit().identity(),
        market: Rc::new(bybit()),
        state: State::Ready(Box::new(reading)),
    };
    let said = band_text(&row, Band::One);
    assert!(said.contains("The band's edge is estimated"), "{said}");
    assert!(
        !said.contains('+') && !said.contains("ends before"),
        "{said}"
    );
    // One that ends within the finest levels is no estimate.
    let near = side_depth(&fine.bids, 50_020.0, true, Unit::Base);
    assert!(near.reached && !near.estimated);
}

/// Answers `fetchOrderBook` with that book in the groups asked for.
fn stub_grouped(request: HttpRequest, reply: StubReply) {
    let step = match body(&request)["params"]["nSigFigs"].as_u64() {
        None => 1.0,
        Some(4) => 10.0,
        Some(3) => 100.0,
        other => panic!("no such grouping: {other:?}"),
    };
    let [bids, asks] = a_coin_a_dollar(step);
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&json!({
        "bids": bids, "asks": asks, "timestamp": 1_700_000_000_000_i64, "amountUnit": "base",
    }))
    .unwrap();
    reply.send(response);
}

/// A Book Imbalance of Hyperliquid's BTC alone.
#[component]
fn OfHyperliquid() -> impl IntoElement {
    let market = MarketSelection {
        exchange: "hyperliquid".to_owned(),
        symbol: "BTC/USDC".to_owned(),
        quote: "USDC".to_owned(),
        request_symbol: "BTC/USDC:USDC".to_owned(),
        exchange_symbol: "BTC".to_owned(),
        category: None,
        ..MarketSelection::bybit_btc_usdt()
    };
    crate::widgets::common::ferris_bench::workspace_of(
        crate::widgets::WidgetKind::BookImbalance,
        Some(json!({ "markets": [market] })),
    )
}

#[test]
fn a_book_of_few_levels_reaches_a_band_by_its_groups() {
    let (mut app, network) = crate::widgets::common::ferris_bench::start(
        nsh_testing::windowed_root::<OfHyperliquid>(),
        vec![(
            format!("POST {FERRIS}/v1/fetchOrderBook"),
            StubRoute::Handler(Arc::new(stub_grouped)),
        )],
    );
    app.wait_for("500.3").unwrap();
    assert!(!app.shows("20.00+"));
    // The fine book, and the one grouping the band on screen takes.
    let mut asked: Vec<Value> = network
        .requests()
        .iter()
        .filter(|request| request.url.ends_with("/v1/fetchOrderBook"))
        .map(|request| body(request)["params"]["nSigFigs"].clone())
        .collect();
    asked.dedup();
    assert_eq!(asked, [Value::Null, json!(3)]);
}
