use std::{rc::Rc, sync::Arc};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    time::unix_ms,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    panel::{alert_id, alert_items, alert_label},
    session::{
        Frame, MAX_SHOWN, Print, Reader, Rule, Status, Tape, notice, notional, price_text, rule_of,
        streams, value_text,
    },
    settings::{ALERTS, MINIMUMS, Watched, WhaleTapeSettings, alerts_above, level_label},
    view::{state_text, unsupported_text, waiting_text},
};
use crate::{
    data::{
        DataServices,
        ferris::{Capabilities, FerrisConfig, MarketSelection, MarketType, Side, Trade, TradeRow},
    },
    layout,
    link::LinkColor,
    notify::{Level, Notice, Notifications},
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings, common::books::testing::FERRIS, picker::Picker,
    },
};

/// The market a tape watches until told otherwise.
fn bybit() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

fn binance() -> MarketSelection {
    MarketSelection::binance_btc_usdt()
}

/// BTC/USDT's perpetual on `exchange`.
fn on(exchange: &str) -> MarketSelection {
    MarketSelection {
        exchange: exchange.into(),
        ..bybit()
    }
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

/// The markets `settings` watch, in order.
fn markets(settings: &WhaleTapeSettings) -> Vec<MarketSelection> {
    settings
        .watched()
        .into_iter()
        .map(Watched::into_market)
        .collect()
}

/// The minimum of its own each market `settings` watch has.
fn minimums(settings: &WhaleTapeSettings) -> Vec<Option<u32>> {
    settings.watched().iter().map(Watched::minimum).collect()
}

fn saved_market(market: &MarketSelection) -> Value {
    serde_json::to_value(market).unwrap()
}

#[test]
fn the_registry_lists_the_tape_as_a_linkable_order_flow_widget() {
    let kind = WidgetKind::from_id("whale-tape").expect("the tape is registered");
    assert_eq!(kind, WidgetKind::WhaleTape);
    assert_eq!(kind.id(), "whale-tape");
    assert_eq!(kind.title(), "Whale Tape");
    assert_eq!(kind.category(), Category::OrderFlow);
    assert!(!kind.description().is_empty());
    // The picker lists it after the Trade Stream.
    let place = |kind: WidgetKind| WidgetKind::ALL.iter().position(|listed| *listed == kind);
    assert!(place(kind) > place(WidgetKind::TradeStream));

    // A new one saves nothing, and is linked to the default color until
    // told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.to_value(), json!({}));
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // A market sent to its color is the one it watches, and what it saves
    // reads back.
    let sent = red.with_market(&binance()).unwrap();
    assert_eq!(sent.link(), Some(Some(LinkColor::Red)));
    let value = sent.to_value();
    assert_eq!(value["markets"][0]["exchange"], "binance");
    assert_eq!(value["markets"].as_array().map(Vec::len), Some(1));
    assert_eq!(WidgetSettings::read(kind, value), sent);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &WhaleTapeSettings| serde_json::to_value(settings).unwrap();
    // Bybit's BTC/USDT perpetual, 100K, no alert, the default color:
    // nothing saved.
    let defaults = WhaleTapeSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(markets(&defaults), [bybit()]);
    assert_eq!(minimums(&defaults), [None]);
    assert_eq!(
        (
            defaults.count(),
            defaults.minimum(),
            defaults.alert(),
            defaults.link()
        ),
        (1, 100_000, None, Some(LinkColor::DEFAULT))
    );
    // The defaults picked again save nothing.
    let again = defaults
        .clone()
        .with_minimum(100_000)
        .with_alert(None)
        .with_link(Some(LinkColor::DEFAULT))
        .with_market_minimum(&bybit().identity(), None)
        .replacing(&bybit().identity(), bybit());
    assert_eq!(saved(&again), json!({}));

    // A market is watched once, in the order it was added, and saved as
    // every widget saves one.
    let added = defaults.clone().adding(binance());
    assert_eq!(markets(&added), [bybit(), binance()]);
    assert_eq!(added.count(), 2);
    assert_eq!(added.clone().adding(binance()), added);
    let value = saved(&added);
    assert_eq!(value["markets"][1], saved_market(&binance()));
    assert_eq!(WhaleTapeSettings::from(value), added);

    // Another takes a market's place, or comes last when that one is not
    // watched; one already watched stays once, where it was.
    let replaced = added.clone().replacing(&bybit().identity(), on("okx"));
    assert_eq!(markets(&replaced), [on("okx"), binance()]);
    let appended = defaults.clone().replacing(&binance().identity(), on("okx"));
    assert_eq!(markets(&appended), [bybit(), on("okx")]);
    let taken = added.clone().replacing(&bybit().identity(), binance());
    assert_eq!(markets(&taken), [binance()]);

    // The last market can go: an empty list is a choice.
    let none = added
        .clone()
        .without(&binance().identity())
        .without(&bybit().identity());
    assert_eq!(none.count(), 0);
    assert_eq!(saved(&none), json!({ "markets": [] }));
    assert_eq!(WhaleTapeSettings::from(saved(&none)), none);

    // The tape's minimum is one of those offered: the next one under what
    // is asked for, and the lowest for less than that.
    for (asked, kept) in [
        (0, 1_000),
        (999, 1_000),
        (1_000, 1_000),
        (75_000, 50_000),
        (100_000, 100_000),
        (u32::MAX, 5_000_000),
    ] {
        assert_eq!(defaults.clone().with_minimum(asked).minimum(), kept);
    }
    for level in MINIMUMS {
        let kept = defaults.clone().with_minimum(level);
        assert_eq!(kept.minimum(), level);
        assert_eq!(WhaleTapeSettings::from(saved(&kept)), kept);
    }
    assert_eq!(
        saved(&defaults.clone().with_minimum(25_000)),
        json!({ "minNotional": 25_000 })
    );

    // A market can have a minimum of its own, saved beside its members; the
    // default market with one is saved for it.
    let own = added
        .clone()
        .with_market_minimum(&binance().identity(), Some(260_000));
    assert_eq!(minimums(&own), [None, Some(250_000)]);
    let value = saved(&own);
    assert_eq!(value["markets"][0].get("minNotional"), None);
    assert_eq!(value["markets"][1]["minNotional"], 250_000);
    assert_eq!(value["markets"][1]["requestSymbol"], "BTC/USDT:USDT");
    assert_eq!(WhaleTapeSettings::from(value), own);
    let first = defaults
        .clone()
        .with_market_minimum(&bybit().identity(), Some(1_000_000));
    assert_eq!(saved(&first)["markets"][0]["minNotional"], 1_000_000);
    assert_eq!(WhaleTapeSettings::from(saved(&first)), first);
    // Back to the tape's it saves nothing; a market that is not watched has
    // none; the market that takes one's place starts with none.
    assert_eq!(
        first.clone().with_market_minimum(&bybit().identity(), None),
        defaults
    );
    assert_eq!(
        defaults
            .clone()
            .with_market_minimum(&on("okx").identity(), Some(1_000)),
        defaults
    );
    let swapped = own.clone().replacing(&binance().identity(), on("okx"));
    assert_eq!(minimums(&swapped), [None, None]);

    // The alert is one of those offered, above the minimum: the next one
    // under what is asked for, or the first above the minimum.
    let alerted = defaults.clone().with_alert(Some(1_000_000));
    assert_eq!(alerted.alert(), Some(1_000_000));
    assert_eq!(saved(&alerted), json!({ "alertNotional": 1_000_000 }));
    assert_eq!(WhaleTapeSettings::from(saved(&alerted)), alerted);
    for (asked, kept) in [
        (1, 250_000),
        (100_000, 250_000),
        (300_000, 250_000),
        (2_600_000, 2_500_000),
        (u32::MAX, 10_000_000),
    ] {
        assert_eq!(defaults.clone().with_alert(Some(asked)).alert(), Some(kept));
    }
    assert_eq!(defaults.clone().with_alert(Some(0)).alert(), None);
    assert_eq!(alerted.clone().with_alert(None), defaults);
    // A minimum that reaches the alert moves it above; a lower one leaves
    // it.
    let raised = alerted.clone().with_minimum(1_000_000);
    assert_eq!(
        (raised.minimum(), raised.alert()),
        (1_000_000, Some(2_500_000))
    );
    assert_eq!(
        alerted.clone().with_minimum(5_000_000).alert(),
        Some(10_000_000)
    );
    assert_eq!(
        alerted.clone().with_minimum(10_000).alert(),
        Some(1_000_000)
    );
    assert_eq!(
        alerts_above(100_000).collect::<Vec<_>>(),
        [
            250_000, 500_000, 1_000_000, 2_500_000, 5_000_000, 10_000_000
        ]
    );
    assert_eq!(alerts_above(0).collect::<Vec<_>>(), ALERTS);
    assert!(
        MINIMUMS
            .into_iter()
            .all(|minimum| alerts_above(minimum).next().is_some())
    );

    // The link color: none is saved as nothing written, as the Chart's.
    let unlinked = defaults.clone().with_link(None);
    assert_eq!(saved(&unlinked), json!({ "linkColor": "" }));
    assert_eq!(WhaleTapeSettings::from(saved(&unlinked)), unlinked);
    let red = defaults.clone().with_link(Some(LinkColor::Red));
    assert_eq!(saved(&red), json!({ "linkColor": "red" }));
    assert_eq!(WhaleTapeSettings::from(saved(&red)), red);
    assert_eq!(
        WhaleTapeSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // A market sent to the tape's color takes the first market's place,
    // filtered as the tape says, and the others stay as they are.
    let sent = own.clone().with_linked_market(on("okx"));
    assert_eq!(markets(&sent), [on("okx"), binance()]);
    assert_eq!(minimums(&sent), [None, Some(250_000)]);
    assert_eq!(
        minimums(&first.clone().with_linked_market(on("okx"))),
        [None]
    );
    // One already watched changes nothing; a tape of one market follows
    // its color, there and back; one with none watches what it is sent.
    assert_eq!(own.clone().with_linked_market(binance()), own);
    let followed = defaults.clone().with_linked_market(on("okx"));
    assert_eq!(markets(&followed), [on("okx")]);
    assert_eq!(followed.with_linked_market(bybit()), defaults);
    assert_eq!(
        markets(&none.clone().with_linked_market(on("okx"))),
        [on("okx")]
    );

    // Everything at once reads back as it was saved.
    let full = own
        .clone()
        .with_minimum(25_000)
        .with_alert(Some(500_000))
        .with_link(Some(LinkColor::Green));
    let value = saved(&full);
    assert_eq!(
        (
            &value["minNotional"],
            &value["alertNotional"],
            &value["linkColor"]
        ),
        (&json!(25_000), &json!(500_000), &json!("green"))
    );
    assert_eq!(WhaleTapeSettings::from(value), full);

    // What cannot be read is its default; a list naming no readable market
    // is the default one, and a repeat is watched once, as it first was.
    let damaged = WhaleTapeSettings::from(json!({
        "markets": "all",
        "minNotional": "big",
        "alertNotional": true,
        "linkColor": 7,
    }));
    assert_eq!(damaged, defaults);
    let unreadable = WhaleTapeSettings::from(json!({ "markets": [null, 7] }));
    assert_eq!(unreadable, defaults);
    let with_minimum = |market: &MarketSelection, minimum: Value| {
        let mut value = saved_market(market);
        value["minNotional"] = minimum;
        value
    };
    let listed = WhaleTapeSettings::from(json!({
        "markets": [
            null,
            with_minimum(&bybit(), json!("lots")),
            with_minimum(&bybit(), json!(5_000)),
            with_minimum(&binance(), json!(30_000)),
        ],
        "minNotional": -5,
        "alertNotional": 60_000,
        "linkColor": "purple",
    }));
    assert_eq!(markets(&listed), [bybit(), binance()]);
    assert_eq!(minimums(&listed), [None, Some(25_000)]);
    assert_eq!(
        (listed.minimum(), listed.alert(), listed.link()),
        (100_000, Some(250_000), Some(LinkColor::DEFAULT))
    );
    assert_eq!(WhaleTapeSettings::from(json!("tape")), defaults);
}

/// When the prints of the tests below are read.
const NOW: f64 = 1_700_000_000_000.0;

/// A feed's print numbered `sequence`, printed `ago` milliseconds before
/// [`NOW`].
fn print(sequence: u64, ago: f64, side: Side, price: f64, amount: f64) -> Rc<TradeRow> {
    Rc::new(TradeRow {
        trade: Trade {
            id: sequence.to_string(),
            side,
            price: Some(price),
            amount,
            cost: None,
            timestamp: NOW - ago,
            forced: None,
        },
        sequence,
        live: true,
    })
}

fn rule(min: u32, alert: Option<u32>) -> Rule {
    Rule { min, alert }
}

/// The list `tape` shows when it is not paused.
fn list(tape: &mut Tape) -> Vec<Print> {
    tape.frame(false).rows.expect("a list that is not paused")
}

/// What each print `tape` shows is worth, newest first.
fn worth(tape: &mut Tape) -> Vec<f64> {
    list(tape).iter().map(Print::notional).collect()
}

fn keys(prints: &[Print]) -> Vec<(u64, u64)> {
    prints.iter().map(Print::key).collect()
}

/// The minimums of the markets in slots 0 and 1.
fn minimums_of(first: u32, second: u32) -> impl Fn(u64) -> Option<u32> {
    move |slot| match slot {
        0 => Some(first),
        1 => Some(second),
        _ => None,
    }
}

#[test]
fn prints_show_when_they_are_worth_their_markets_minimum() {
    let (btc, alt) = (Rc::new(bybit()), Rc::new(binance()));
    let mut tape = Tape::default();
    let mut reader = Reader::new(0);

    // A print is worth its price times its amount, and nothing when either
    // is no number.
    let prints = [
        print(0, 50_000.0, Side::Buy, 60_000.0, 0.5),
        print(1, 40_000.0, Side::Sell, 60_000.0, 2.0),
        print(2, 30_000.0, Side::Buy, 61_000.0, 10.0),
        print(3, 20_000.0, Side::Sell, 61_000.0, 1.0),
        print(4, 10_000.0, Side::Buy, f64::NAN, 1.0),
    ];
    let each: Vec<f64> = prints.iter().map(|row| notional(&row.trade)).collect();
    assert_eq!(each, [30_000.0, 120_000.0, 610_000.0, 61_000.0, 0.0]);

    // Of a feed's prints the ones worth the minimum are kept, the newest
    // first, each with its side and its market.
    assert!(
        tape.read(&mut reader, &btc, &prints, rule(100_000, None))
            .is_empty()
    );
    let shown = list(&mut tape);
    assert_eq!(keys(&shown), [(0, 2), (0, 1)]);
    assert_eq!(worth(&mut tape), [610_000.0, 120_000.0]);
    assert_eq!(
        shown.iter().map(Print::side).collect::<Vec<_>>(),
        [Side::Buy, Side::Sell]
    );
    assert_eq!(shown[0].at(), NOW - 30_000.0);
    assert!(Rc::ptr_eq(&shown[0].market, &btc));

    // What was read is not read again, whatever the minimum is by then; a
    // print that arrives late goes where it printed, and one worth exactly
    // the minimum shows.
    assert!(
        tape.read(&mut reader, &btc, &prints, rule(1_000, None))
            .is_empty()
    );
    assert_eq!(worth(&mut tape), [610_000.0, 120_000.0]);
    let late = [
        prints[2].clone(),
        print(5, 35_000.0, Side::Buy, 50_000.0, 2.0),
    ];
    tape.read(&mut reader, &btc, &late, rule(100_000, None));
    assert_eq!(worth(&mut tape), [610_000.0, 100_000.0, 120_000.0]);

    // Another market has its own minimum, and its prints are told apart by
    // its slot, whatever their numbers.
    let mut other = Reader::new(1);
    let small = [
        print(2, 5_000.0, Side::Sell, 2.0, 1_500.0),
        print(3, 4_000.0, Side::Buy, 2.0, 100.0),
    ];
    tape.read(&mut other, &alt, &small, rule(1_000, None));
    assert_eq!(worth(&mut tape), [3_000.0, 610_000.0, 100_000.0, 120_000.0]);
    let shown = list(&mut tape);
    assert_eq!((shown[0].key(), shown[1].key()), ((1, 2), (0, 2)));
    assert_ne!(shown[0], shown[1]);
    assert!(Rc::ptr_eq(&shown[0].market, &alt));

    // A higher minimum lets go of what is worth less, in its market alone.
    tape.refilter(minimums_of(500_000, 1_000));
    assert_eq!(worth(&mut tape), [3_000.0, 610_000.0]);
    // A lower one brings back what the feed still holds, with the prints
    // that were never worth enough before: each once, where it printed.
    let held = || prints.iter().chain(&late[1..]);
    tape.refilter(minimums_of(50_000, 1_000));
    tape.rescan(&reader, &btc, held(), 50_000);
    let all = [3_000.0, 61_000.0, 610_000.0, 100_000.0, 120_000.0];
    assert_eq!(worth(&mut tape), all);
    tape.rescan(&reader, &btc, held(), 50_000);
    assert_eq!(worth(&mut tape), all);
    // What the feed holds that was not read yet is left for its read.
    let unread = [print(9, 1_000.0, Side::Buy, 60_000.0, 5.0)];
    tape.rescan(&reader, &btc, &unread, 50_000);
    assert_eq!(worth(&mut tape), all);

    // A market no longer watched goes with its prints.
    tape.refilter(|slot| (slot == 1).then_some(1_000));
    assert_eq!(worth(&mut tape), [3_000.0]);

    // No more than the list's rows are kept, the oldest going first.
    let many: Vec<_> = (0..MAX_SHOWN as u64 + 10)
        .map(|at| print(at, 1_000_000.0 - at as f64, Side::Buy, 1_000.0, 1.0))
        .collect();
    let mut busy = Reader::new(2);
    tape.read(&mut busy, &btc, &many, rule(1_000, None));
    let shown = list(&mut tape);
    assert_eq!(shown.len(), MAX_SHOWN);
    assert_eq!(shown[0].key(), (1, 2));
    assert_eq!(shown[1].key(), (2, MAX_SHOWN as u64 + 9));
}

#[test]
fn an_alert_tells_of_the_live_prints_worth_its_level() {
    let btc = Rc::new(bybit());
    let mut tape = Tape::default();
    let mut reader = Reader::new(0);
    let alerting = rule(100_000, Some(500_000));
    let told = |loud: &[Print]| notice(loud, alerting);

    // The prints a feed starts with are no news, however large: the first
    // read that brings any tells of none, and keeps them.
    let nothing: [Rc<TradeRow>; 0] = [];
    assert!(tape.read(&mut reader, &btc, &nothing, alerting).is_empty());
    let snapshot = [
        print(0, 60_000.0, Side::Buy, 60_000.0, 20.0),
        print(1, 30_000.0, Side::Sell, 60_000.0, 10.0),
    ];
    assert!(tape.read(&mut reader, &btc, &snapshot, alerting).is_empty());
    assert_eq!(worth(&mut tape), [600_000.0, 1_200_000.0]);
    assert_eq!(told(&[]), None);

    // Then a live print worth the alert is told of, in words, from the
    // widget; one worth the minimum alone only shows.
    let live = [
        print(2, 20_000.0, Side::Buy, 60_000.0, 5.0),
        print(3, 19_000.0, Side::Sell, 61_000.0, 10.0),
    ];
    let loud = tape.read(&mut reader, &btc, &live, alerting);
    assert_eq!(keys(&loud), [(0, 3)]);
    assert_eq!(
        told(&loud),
        Some(
            Notice::new(Level::Warning, "BTC/USDT sell of 610.0K")
                .body("Bybit BTC/USDT PERP USDT-M: 10 sold at 61,000.0, worth 610.0K.")
                .origin("Whale Tape")
        )
    );
    assert_eq!(worth(&mut tape).len(), 4);
    // Once: what was read is not told again.
    assert!(tape.read(&mut reader, &btc, &live, alerting).is_empty());

    // A burst is one notification: the largest print, and how many came
    // with it. One worth exactly the alert counts.
    let burst = [
        print(4, 10_000.0, Side::Buy, 50_000.0, 10.0),
        print(5, 9_000.0, Side::Buy, 60_000.0, 50.0),
        print(6, 8_000.0, Side::Sell, 60_000.0, 9.0),
    ];
    let loud = tape.read(&mut reader, &btc, &burst, alerting);
    assert_eq!(loud.len(), 3);
    assert_eq!(
        told(&loud),
        Some(
            Notice::new(Level::Warning, "BTC/USDT buy of 3.000M")
                .body(
                    "Bybit BTC/USDT PERP USDT-M: 50 bought at 60,000.0, worth 3.000M. 2 more \
                     prints of 500K or more came with it."
                )
                .origin("Whale Tape")
        )
    );
    let pair = notice(&loud[..2], alerting).unwrap();
    assert!(
        pair.body
            .is_some_and(|body| body.ends_with("1 more print of 500K or more came with it."))
    );

    // A print that arrives a little out of order is live; one from well
    // before the newest read is the snapshot's (which can come after the
    // first live prints) and no news. Both show.
    let late = [
        print(7, 9_500.0, Side::Buy, 60_000.0, 10.0),
        print(8, 45_000.0, Side::Sell, 60_000.0, 100.0),
    ];
    let loud = tape.read(&mut reader, &btc, &late, alerting);
    assert_eq!(keys(&loud), [(0, 7)]);
    assert_eq!(worth(&mut tape).len(), 9);

    // Nor is one fetched to fill a cut in the stream, though it printed
    // after every print read so far: nobody knows how long ago that was.
    let fetched = Rc::new(TradeRow {
        live: false,
        trade: print(9, 1_000.0, Side::Buy, 60_000.0, 100.0).trade.clone(),
        sequence: 9,
    });
    assert!(
        tape.read(&mut reader, &btc, &[fetched], alerting)
            .is_empty()
    );
    assert_eq!(worth(&mut tape).len(), 10);

    // With no alert nothing is told.
    let huge = [print(9, 1_000.0, Side::Buy, 60_000.0, 100.0)];
    assert!(
        tape.read(&mut reader, &btc, &huge, rule(100_000, None))
            .is_empty()
    );

    // A feed that starts empty: its first prints are no news either, and
    // the ones after them are.
    let mut fresh = Reader::new(1);
    let first = [print(0, 500.0, Side::Buy, 60_000.0, 100.0)];
    let second = [print(1, 400.0, Side::Buy, 60_000.0, 100.0)];
    assert!(tape.read(&mut fresh, &btc, &first, alerting).is_empty());
    assert_eq!(tape.read(&mut fresh, &btc, &second, alerting).len(), 1);

    // The alert of a market is never under what shows its prints: with a
    // minimum of its own above the tape's alert, every print it shows is
    // told of.
    let settings = WhaleTapeSettings::default()
        .adding(binance())
        .with_market_minimum(&binance().identity(), Some(1_000_000))
        .with_alert(Some(250_000));
    let rules: Vec<Rule> = settings
        .watched()
        .iter()
        .map(|watched| rule_of(&settings, watched))
        .collect();
    assert_eq!(
        rules,
        [
            rule(100_000, Some(250_000)),
            rule(1_000_000, Some(1_000_000))
        ]
    );
    let quiet = WhaleTapeSettings::default();
    assert_eq!(rule_of(&quiet, &quiet.watched()[0]), rule(100_000, None));
}

#[test]
fn a_paused_list_stays_and_catches_up() {
    let btc = Rc::new(bybit());
    let mut tape = Tape::default();
    let mut reader = Reader::new(0);
    let every = rule(10_000, None);
    let large = |sequence: u64, ago: f64| print(sequence, ago, Side::Buy, 100.0, 500.0);

    let first = [large(0, 30_000.0), large(1, 20_000.0)];
    tape.read(&mut reader, &btc, &first, every);
    let frame = tape.frame(false);
    assert_eq!(frame.waiting, 0);
    assert_eq!(keys(&frame.rows.unwrap()), [(0, 1), (0, 0)]);

    // Paused, the list stays as it is: there is none to set, and nothing
    // waits yet.
    let held = |waiting: usize| Frame {
        rows: None,
        waiting,
    };
    assert_eq!(tape.frame(true), held(0));
    // The prints that arrive meanwhile are kept and counted, the ones worth
    // too little are not.
    let more = [
        large(2, 15_000.0),
        print(3, 14_000.0, Side::Sell, 100.0, 1.0),
        large(4, 13_000.0),
    ];
    tape.read(&mut reader, &btc, &more, every);
    assert_eq!(tape.frame(true), held(2));
    tape.read(&mut reader, &btc, &[large(5, 12_000.0)], every);
    assert_eq!(tape.frame(true), held(3));

    // Paused no more, it catches up: every print kept, newest first, and
    // nothing waits. Paused again, it starts from there.
    let frame = tape.frame(false);
    assert_eq!(frame.waiting, 0);
    assert_eq!(
        keys(&frame.rows.unwrap()),
        [(0, 5), (0, 4), (0, 2), (0, 1), (0, 0)]
    );
    assert_eq!(tape.frame(true), held(0));
    // A late print waits like any other.
    tape.read(&mut reader, &btc, &[large(6, 25_000.0)], every);
    assert_eq!(tape.frame(true), held(1));

    // No more wait than are kept, and what a change of the settings let go
    // of waits no more.
    let many: Vec<_> = (7..MAX_SHOWN as u64 + 20)
        .map(|at| large(at, 10_000.0 - at as f64))
        .collect();
    tape.read(&mut reader, &btc, &many, every);
    assert_eq!(tape.frame(true), held(MAX_SHOWN));
    tape.refilter(|_| None);
    assert_eq!(tape.frame(true), held(0));
    assert!(list(&mut tape).is_empty());
}

#[test]
fn figures_and_messages_read_as_the_tape_writes_them() {
    for (level, label) in [
        (1_000, "1K"),
        (25_000, "25K"),
        (500_000, "500K"),
        (1_000_000, "1M"),
        (2_500_000, "2.5M"),
        (10_000_000, "10M"),
        (1_500, "1500"),
    ] {
        assert_eq!(level_label(level), label);
    }
    for (value, text) in [
        (500.0, "500"),
        (30_500.0, "30.50K"),
        (122_000.0, "122.0K"),
        (1_240_000.0, "1.240M"),
    ] {
        assert_eq!(value_text(value), text);
    }
    assert_eq!(price_text(61_000.0), "61,000.0");
    assert_eq!(price_text(12.3456), "12.346");

    // The alert's select: off, then the levels above the minimum.
    assert_eq!(
        (alert_id(None).as_str(), alert_label(None).as_str()),
        ("off", "Off")
    );
    assert_eq!(
        (
            alert_id(Some(2_500_000)).as_str(),
            alert_label(Some(2_500_000)).as_str()
        ),
        ("2500000", "2.5M")
    );
    assert_eq!(alert_items(100_000).len(), 7);
    assert_eq!(alert_items(5_000_000).len(), 2);

    // The bar counts what shows, or what waits while the list is paused.
    for (paused, waiting, shown, text) in [
        (false, 0, 0, "no prints yet"),
        (false, 0, 1, "1 print"),
        (false, 0, 1_402, "1,402 prints"),
        (true, 0, 5, "nothing new yet"),
        (true, 1, 5, "1 new print waits"),
        (true, 12, 5, "12 new prints wait"),
    ] {
        assert_eq!(state_text(paused, waiting, shown), text);
    }

    // While no print shows the tape says why.
    let status = |loading: bool| Status {
        loading,
        ..Status::default()
    };
    assert_eq!(waiting_text(&status(true), 3, 100_000), None);
    assert_eq!(
        waiting_text(&status(true), 0, 100_000).as_deref(),
        Some("Connecting to the markets' trades…")
    );
    let none = waiting_text(&status(false), 0, 250_000).unwrap();
    assert!(none.starts_with("No print worth 250K or more yet."));

    // And which markets cannot stream, alone or beside others.
    let (quiet, other) = (Rc::new(on("quietdex")), Rc::new(on("mutedex")));
    assert_eq!(unsupported_text(&[], false), None);
    assert_eq!(
        unsupported_text(std::slice::from_ref(&quiet), false).as_deref(),
        Some(
            "quietdex BTC/USDT does not stream trades, so none of its prints can show. The \
             other markets keep streaming."
        )
    );
    assert_eq!(
        unsupported_text(&[quiet, other], true).as_deref(),
        Some(
            "quietdex BTC/USDT, mutedex BTC/USDT do not stream trades, so none of their prints \
             can show. Add a market whose exchange streams its trades."
        )
    );
}

/// What the stubbed Ferris says its exchanges support: Bybit streams
/// trades, `quietdex` does not, and `spotless` only its perpetuals'.
fn capabilities() -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    json!({ "exchanges": [
        {
            "exchange": "bybit",
            "features": { "fetchMarkets": every, "realtime": { "trades": every } },
        },
        {
            "exchange": "quietdex",
            "features": { "realtime": { "trades": { "state": "unsupported" } } },
        },
        {
            "exchange": "spotless",
            "features": { "realtime": {
                "trades": { "state": "partial", "supportedProducts": ["perp"] },
            } },
        },
    ] })
}

#[test]
fn an_exchange_that_does_not_stream_trades_is_told_from_the_others() {
    let capabilities: Capabilities = serde_json::from_value(capabilities()).unwrap();
    assert!(streams(&capabilities, &bybit()));
    assert!(!streams(&capabilities, &on("quietdex")));
    // By product, where an exchange streams some.
    assert!(streams(&capabilities, &on("spotless")));
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..on("spotless")
    };
    assert!(!streams(&capabilities, &spot));
    // An exchange the capabilities do not name is not denied: no metadata
    // is no proof.
    assert!(streams(&capabilities, &on("elsewhere")));
}

/// A workspace of one Whale Tape watching Bybit's BTC/USDT and `quietdex`'s
/// (whose trades do not stream), under the app's notification center and
/// data services as the shell provides them, with what the center was told
/// and a button that sends Bybit's ETH/USDT to the blue link color, as a
/// pick in the Everything Bar's search does.
#[component]
fn Harness() -> impl IntoElement {
    let center = Notifications::provide();
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::WhaleTape);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let watched = WhaleTapeSettings::default().adding(on("quietdex"));
    let settings = WidgetSettings::read(
        WidgetKind::WhaleTape,
        serde_json::to_value(&watched).expect("settings are JSON"),
    );
    assert!(layout::set_tab_settings(&mut workspace, widget, &settings));
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let told = text(move || format!("told {}", center.history().len()));
    let send = view()
        .px(px(8.0))
        .role(AccessibilityRole::Button)
        .label("send-ether")
        .test_id("send-ether")
        .on_press(move || {
            workspace.update(|state| {
                layout::link_market(state, LinkColor::Blue, &ether(), None);
            });
        })
        .child(text("send-ether"));
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .h(px(24.0))
                .flex_none()
                .flex_row()
                .child(told)
                .child(send),
        )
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

/// Answers `fetchTrades` with the last seconds' prints of a Bybit market:
/// a buy worth 30,500, a buy worth 122,000 and a sell worth 600,000.
fn stub_trades(request: HttpRequest, reply: StubReply) {
    let now = unix_ms();
    let trades = if body(&request)["exchange"] == "bybit" {
        json!([
            { "id": "1", "timestamp": now - 40_000.0, "price": 61_000.0, "amount": 0.5, "side": "buy" },
            { "id": "2", "timestamp": now - 30_000.0, "price": 61_000.0, "amount": 2.0, "side": "buy" },
            { "id": "3", "timestamp": now - 20_000.0, "price": 60_000.0, "amount": 10.0, "side": "sell" },
        ])
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&trades).expect("trades are JSON");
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

/// The settings saved in the tape's tab record, once its workspace is
/// saved: `null` while they are the defaults.
fn saved_settings(storage: &MemoryStorage) -> Option<Value> {
    fn of_tab(value: &Value) -> Option<Value> {
        match value {
            Value::Object(members) if members.get("kind") == Some(&json!("whale-tape")) => {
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
/// with its storage and its network.
fn start(width: f32) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/fetchTrades"),
            StubRoute::Handler(Arc::new(stub_trades)),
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

/// What `fetchTrades` was asked for, in order: each request's exchange and
/// the base of its symbol.
fn asked(network: &StubNetwork) -> Vec<String> {
    network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchTrades"))
        .map(|request| {
            let body = body(&request);
            let symbol = body["symbol"].as_str().unwrap_or_default();
            format!(
                "{} {}",
                body["exchange"].as_str().unwrap_or_default(),
                symbol.split('/').next().unwrap_or_default()
            )
        })
        .collect()
}

#[test]
fn a_tape_shows_large_prints_pauses_under_the_pointer_and_follows_its_settings() {
    let (mut app, storage, network) = start(1280.0);
    let saved = move || saved_settings(&storage);

    // The prints of the market's recent trades that are worth 100K, with
    // what each was worth, and not the smaller one. The market whose
    // exchange does not stream trades is never asked for.
    app.wait_for("600.0K").unwrap();
    app.wait_for("122.0K").unwrap();
    assert!(!app.shows("30.50K"));
    assert_eq!(asked(&network), ["bybit BTC"]);
    // Titles and tags are set in capitals.
    for shown in [
        "TIME", "MARKET", "SIDE", "NOTIONAL", "BUY", "SELL", "BTC/USDT", "LIVE", "2 prints",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(on_screen(&app, "label:Live: 2 prints"));
    // The tape says which market cannot stream, and nothing else while
    // prints show.
    assert!(app.shows(
        "quietdex BTC/USDT does not stream trades, so none of its prints can show. The other \
         markets keep streaming."
    ));
    assert!(!on_screen(&app, "id:whale-tape-waiting"));
    assert!(!on_screen(&app, "id:whale-tape-failed"));
    assert!(!on_screen(&app, "id:whale-tape-add"));
    // What a feed starts with is no news: nobody is told of it.
    assert!(app.shows("told 0"));

    // The bar across the top, 40 points with its line; the selects and the
    // columns a pane has room for.
    let [left, top, width, _] = bounds(&app, "whale-tape");
    assert_eq!(bounds(&app, "whale-tape-bar"), [left, top, width, 40.0]);
    for (shown, expected) in [
        ("Min", width > 420.0),
        ("Alert", width > 420.0),
        ("VENUE", width > 420.0),
        ("Bybit", width > 420.0),
        ("PRICE", width > 420.0),
        ("61,000.0", width > 420.0),
        ("SIZE", width > 560.0),
    ] {
        assert_eq!(app.shows(shown), expected, "{shown} at {width}");
    }

    // The pointer over the prints pauses the list, and the bar says so;
    // off them it runs again.
    app.hover("id:whale-tape-prints").unwrap();
    app.wait_for("PAUSED").unwrap();
    assert!(on_screen(&app, "label:Paused: nothing new yet"));
    assert!(app.shows("600.0K") && app.shows("122.0K"));
    app.hover("id:whale-tape-state").unwrap();
    app.wait_for("LIVE").unwrap();
    assert!(on_screen(&app, "label:Live: 2 prints"));

    // The settings panel lists the markets, and says what a link does.
    app.press("Widget settings").unwrap();
    app.wait_for("id:whale-tape-settings").unwrap();
    assert!(on_screen(&app, "label:Replace Bybit BTC/USDT PERP USDT-M"));
    assert!(on_screen(
        &app,
        "label:Replace quietdex BTC/USDT PERP USDT-M"
    ));
    assert!(app.shows(
        "A market sent to the tape's link color takes the first market's place; the others stay."
    ));
    assert!(app.shows("Link Color") && app.shows("Blue"));

    // A lower minimum shows what the feed still holds that is worth it.
    app.press("Minimum notional").unwrap();
    app.press("25K").unwrap();
    app.wait_until("the minimum saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["minNotional"] == 25_000)
    })
    .unwrap();
    app.wait_for("30.50K").unwrap();
    app.wait_for("label:Live: 3 prints").unwrap();

    // A market's own minimum hides what is worth less of it.
    app.press("id:whale-tape-settings-min-0").unwrap();
    app.press("250K").unwrap();
    app.wait_until("the market's minimum saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["markets"][0]["minNotional"] == 250_000)
    })
    .unwrap();
    app.wait_for_gone("122.0K", WAIT).unwrap();
    assert!(app.shows("600.0K") && !app.shows("30.50K"));

    // An alert is saved, and tells of nothing that already printed.
    app.press("Alert above").unwrap();
    app.press("500K").unwrap();
    app.wait_until("the alert saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["alertNotional"] == 500_000)
    })
    .unwrap();
    assert!(app.shows("told 0"));
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:whale-tape-settings", WAIT).unwrap();

    // A market sent to the tape's link color takes the first market's
    // place, with the tape's minimum: its prints show.
    app.press("id:send-ether").unwrap();
    app.wait_for("ETH/USDT").unwrap();
    app.wait_for("122.0K").unwrap();
    app.wait_for("30.50K").unwrap();
    assert_eq!(asked(&network), ["bybit BTC", "bybit ETH"]);
    assert!(app.shows("told 0"));

    // × stops watching a market. With none left whose trades stream, the
    // tape says so in place of its prints.
    app.press("Widget settings").unwrap();
    app.wait_for("id:whale-tape-settings").unwrap();
    app.press("label:Remove Bybit ETH/USDT PERP USDT-M")
        .unwrap();
    app.wait_for_gone("600.0K", WAIT).unwrap();
    app.wait_for(
        "quietdex BTC/USDT does not stream trades, so none of its prints can show. Add a market \
         whose exchange streams its trades.",
    )
    .unwrap();
    assert!(on_screen(&app, "id:whale-tape-no-market"));
    assert!(!on_screen(&app, "id:whale-tape-bar"));

    // With no market left the tape asks for one, and says what it shows.
    app.press("label:Remove quietdex BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_until("no market saved", WAIT, |_| {
        saved().is_some_and(|settings| settings["markets"] == json!([]))
    })
    .unwrap();
    app.wait_for(
        "The tape shows the large trades of the markets watched here, from when it starts \
         watching them.",
    )
    .unwrap();
    // One piece in the middle of the body, no wider than its most.
    let piece = bounds(&app, "whale-tape-no-market");
    assert!(piece[2] <= 360.0 && piece[0] - left >= 16.0, "{piece:?}");
    // "Add a market" opens the market picker, once the panel over it is
    // closed.
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:whale-tape-settings", WAIT).unwrap();
    app.press("id:whale-tape-add").unwrap();
    app.wait_for("Search for symbol").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone("Search for symbol", WAIT).unwrap();
}

#[test]
fn a_narrow_tape_keeps_what_matters_most() {
    let (mut app, ..) = start(360.0);
    app.wait_for("600.0K").unwrap();
    app.wait_for("122.0K").unwrap();
    let [left, top, width, _] = bounds(&app, "whale-tape");
    assert!(width <= 420.0, "{width}");

    // The bar's selects are gone, and how the list stands has the bar.
    assert_eq!(bounds(&app, "whale-tape-state"), [left, top, width, 39.0]);
    for hidden in ["Min", "Alert"] {
        assert!(!app.shows(hidden), "{hidden}");
    }
    assert!(app.shows("LIVE") && app.shows("2 prints"));

    // With several markets a print says when, on which market (its venue
    // as its logo), which side and what it was worth: no price, no size.
    for shown in ["TIME", "MARKET", "SIDE", "NOTIONAL", "BTC/USDT", "SELL"] {
        assert!(app.shows(shown), "{shown}");
    }
    for hidden in ["VENUE", "Bybit", "PRICE", "SIZE", "61,000.0", "60,000.0"] {
        assert!(!app.shows(hidden), "{hidden}");
    }

    // The settings panel has what the bar has no room for. One market: its
    // prints need no Market column, and have room for their venue's name.
    app.press("Widget settings").unwrap();
    app.wait_for("id:whale-tape-settings").unwrap();
    assert!(app.shows("Minimum notional") && app.shows("Alert above"));
    app.press("label:Remove quietdex BTC/USDT PERP USDT-M")
        .unwrap();
    app.wait_for("VENUE").unwrap();
    assert!(app.shows("Bybit") && !app.shows("MARKET") && !app.shows("PRICE"));
}
