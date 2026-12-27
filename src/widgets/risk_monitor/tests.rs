use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant},
};

use nsh_core::{platform::Lifecycle, prelude::*, time::Clock};
use nsh_testing::{Headless, WAIT};
use serde_json::{Value, json};

use super::{
    panel,
    risk::{Band, Health, REARM, Thresholds, Tracker, distance, health},
    session::{self, Part, board_of, notice},
    settings::{
        DEFAULT_DANGER, DEFAULT_WARN, LEVELS, MAX_LEVEL, MIN_LEVEL, RiskMonitorSettings,
        level_label,
    },
};
use crate::{
    data::{
        Portfolio,
        ferris::{MarketSelection, MarketType},
        markets::holds,
        portfolio::{Account, Direction, Leverage, MarginAccount, MarginMode, Position},
    },
    layout,
    link::LinkColor,
    notify::{Level, Notifications},
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            accounts::{
                AccountSettings, Mark, NONE,
                testing::{
                    CROWD, IDLE, LIMITED, SOLANA, TRADER, USER, account, accounts, asked, count,
                    on, start, start_on_desktop, workspace_of,
                },
            },
            trade_bench::{self, ACCOUNT, Bench, Exchange, start_on},
        },
    },
};

/// The thresholds until the settings say otherwise.
const LIMITS: Thresholds = Thresholds {
    warn: 15.0,
    danger: 7.5,
};

fn saved(settings: &RiskMonitorSettings) -> Value {
    serde_json::to_value(settings).unwrap()
}

/// A perpetual of `exchange`, as a pick in the Everything Bar's search
/// sends it.
fn perp(exchange: &str, base: &str, quote: &str) -> MarketSelection {
    MarketSelection {
        exchange: exchange.to_owned(),
        symbol: format!("{base}/{quote}"),
        base: base.to_owned(),
        quote: quote.to_owned(),
        request_symbol: format!("{base}/{quote}:{quote}"),
        exchange_symbol: format!("{base}{quote}"),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// A position of `size` in `instrument` marked at `mark`, held on a tenth
/// of what it is worth, with nothing made or lost.
fn position(
    instrument: &str,
    direction: Direction,
    size: f64,
    mark: f64,
    liquidation: Option<f64>,
) -> Position {
    Position {
        instrument: instrument.to_owned(),
        direction,
        size,
        entry_price: Some(mark),
        mark_price: Some(mark),
        value: Some(size * mark),
        unrealized_pnl: Some(0.0),
        return_on_equity: None,
        liquidation_price: liquidation,
        margin_used: Some(size * mark / 10.0),
        leverage: Some(Leverage {
            value: 10.0,
            mode: MarginMode::Cross,
        }),
    }
}

fn near(left: Option<f64>, right: f64) -> bool {
    left.is_some_and(|left| (left - right).abs() < 1e-9)
}

#[test]
fn the_registry_lists_the_monitor_as_a_linkable_portfolio_widget() {
    let kind = WidgetKind::from_id("risk-monitor").expect("the monitor is registered");
    assert_eq!(kind, WidgetKind::RiskMonitor);
    assert_eq!(kind.title(), "Risk Monitor");
    assert_eq!(kind.category(), Category::Portfolio);
    assert!(!kind.description().is_empty());
    assert!(WidgetKind::ALL.contains(&kind));
    // Linked to the default color until told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.to_value(), json!({}));
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // A market sent to its color is its linked market; one that holds no
    // positions changes nothing.
    let ether = perp("hyperliquid", "ETH", "USDC");
    let sent = red.with_market(&ether).expect("it takes a market");
    assert_eq!(
        sent.to_value(),
        json!({ "linkedMarket": ether, "linkColor": "red" })
    );
    assert_eq!(
        WidgetSettings::read(kind, sent.to_value()),
        sent,
        "what it saves reads back"
    );
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..ether.clone()
    };
    assert_eq!(red.with_market(&spot), Some(red));

    // The Everything Bar's pick reaches it in a workspace, by its color.
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, kind);
    assert_eq!(layout::link_counts(&workspace)[LinkColor::Blue.index()], 1);
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Red, &ether, None),
        0
    );
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &ether, None),
        1
    );
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: no account, a warning at 15%, danger at 7.5%,
    // no notifications, no linked market, linked to blue.
    let defaults = RiskMonitorSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert!(defaults.accounts().is_empty());
    assert_eq!(
        (defaults.warn_at(), defaults.danger_at()),
        (DEFAULT_WARN, DEFAULT_DANGER)
    );
    assert_eq!(defaults.thresholds(), LIMITS);
    assert!(!defaults.notifies());
    assert_eq!(defaults.linked(), None);
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    // And so do the defaults written out.
    let written = json!({
        "warnAt": 15, "dangerAt": 7.5, "notify": false, "linkColor": "blue",
    });
    assert_eq!(RiskMonitorSettings::from(written), defaults);

    // The accounts, as every account widget saves them.
    let watched = Account {
        venue: "hyperliquid".to_owned(),
        address: USER.to_owned(),
    };
    let one = defaults.clone().with_accounts([watched.clone()]);
    assert_eq!(saved(&one), account(USER));
    assert_eq!(RiskMonitorSettings::from(account(USER)), one);
    assert_eq!(one.accounts(), std::slice::from_ref(&watched));
    let both = accounts(&[on("hyperliquid", USER), on("lighterxyz", TRADER)]);
    let several = RiskMonitorSettings::from(both.clone());
    assert_eq!(several.accounts().len(), 2);
    assert_eq!(saved(&several), both);
    assert_eq!(one.clone().with_accounts([]), defaults);

    // What differs is saved beside them, and reads back: the thresholds in
    // percent, a whole number of them as one.
    let ether = perp("hyperliquid", "ETH", "USDC");
    let settings = one
        .clone()
        .with_warn(2_000)
        .with_danger(1_250)
        .with_notify(true)
        .with_link(Some(LinkColor::Green))
        .with_linked_market(ether.clone());
    let mut expected = account(USER);
    expected["warnAt"] = json!(20);
    expected["dangerAt"] = json!(12.5);
    expected["notify"] = json!(true);
    expected["linkColor"] = json!("green");
    expected["linkedMarket"] = json!(ether);
    assert_eq!(saved(&settings), expected);
    assert_eq!(RiskMonitorSettings::from(expected), settings);
    assert_eq!(
        settings.thresholds(),
        Thresholds {
            warn: 20.0,
            danger: 12.5
        }
    );
    assert_eq!(settings.linked(), Some(&ether));
    // Back at its default, each saves nothing again.
    let back = settings
        .with_warn(DEFAULT_WARN)
        .with_danger(DEFAULT_DANGER)
        .with_notify(false)
        .with_link(Some(LinkColor::DEFAULT))
        .without_linked_market();
    assert_eq!(back, one);
    // Linked to no color is a choice, saved as an empty id.
    let unlinked = defaults.clone().with_link(None);
    assert_eq!(saved(&unlinked), json!({ "linkColor": "" }));
    assert_eq!(RiskMonitorSettings::from(saved(&unlinked)), unlinked);
    assert_eq!(
        RiskMonitorSettings::from(json!({ "linkColor": null })),
        unlinked
    );

    // Danger is never above the warning: either brings the other along.
    let lowered = defaults.clone().with_warn(500);
    assert_eq!((lowered.warn_at(), lowered.danger_at()), (500, 500));
    assert_eq!(saved(&lowered), json!({ "warnAt": 5, "dangerAt": 5 }));
    assert_eq!(RiskMonitorSettings::from(saved(&lowered)), lowered);
    let raised = defaults.clone().with_danger(2_500);
    assert_eq!((raised.warn_at(), raised.danger_at()), (2_500, 2_500));
    // A threshold stays within its range.
    let wide = defaults.clone().with_warn(u32::MAX).with_danger(0);
    assert_eq!((wide.warn_at(), wide.danger_at()), (MAX_LEVEL, MIN_LEVEL));

    // Read leniently: a danger threshold above the warning one is the
    // warning one, one out of range is brought into it, and what is no
    // number above zero is the default.
    let crossed = RiskMonitorSettings::from(json!({ "warnAt": 10, "dangerAt": 30 }));
    assert_eq!((crossed.warn_at(), crossed.danger_at()), (1_000, 1_000));
    let below = RiskMonitorSettings::from(json!({ "warnAt": 5 }));
    assert_eq!((below.warn_at(), below.danger_at()), (500, 500));
    let huge = RiskMonitorSettings::from(json!({ "warnAt": 1e12, "dangerAt": 0.000_01 }));
    assert_eq!((huge.warn_at(), huge.danger_at()), (MAX_LEVEL, MIN_LEVEL));
    for damaged in [
        json!(null),
        json!([]),
        json!("risk"),
        json!({ "warnAt": "15", "dangerAt": null }),
        json!({ "warnAt": 0, "dangerAt": -3 }),
        json!({ "notify": "yes", "linkColor": 7 }),
        json!({ "linkColor": "teal" }),
        json!({ "linkedMarket": "ETH" }),
        json!({ "linkedMarket": { "exchange": "hyperliquid" } }),
        json!({ "account": USER }),
    ] {
        assert_eq!(
            RiskMonitorSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
    // A market that holds no positions is no linked market.
    let spot = MarketSelection {
        kind: MarketType::Spot,
        ..ether.clone()
    };
    assert_eq!(
        RiskMonitorSettings::from(json!({ "linkedMarket": spot })),
        defaults
    );
    assert_eq!(defaults.clone().with_linked_market(spot), defaults);

    // The panel offers its thresholds, and one saved by hand among them.
    assert!(LEVELS.contains(&DEFAULT_WARN) && LEVELS.contains(&DEFAULT_DANGER));
    assert_eq!(panel::levels(DEFAULT_WARN), LEVELS);
    assert!(
        panel::levels(1_234)
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
    assert_eq!(panel::levels(1_234).len(), LEVELS.len() + 1);
    assert_eq!(level_label(DEFAULT_WARN), "15%");
    assert_eq!(level_label(DEFAULT_DANGER), "7.5%");
}

#[test]
fn the_distance_to_liquidation_counts_which_way_a_position_faces() {
    // A long is liquidated below its mark, a short above it: each is as
    // far as its mark has to move against it, in percent of the mark.
    assert!(near(
        distance(Direction::Long, Some(100.0), Some(90.0)),
        10.0
    ));
    assert!(near(
        distance(Direction::Short, Some(100.0), Some(115.0)),
        15.0
    ));
    assert!(near(
        distance(Direction::Long, Some(2_985.9), Some(2_866.269_365_29)),
        4.006_518_460_430_69
    ));
    // A short's may be several times its mark.
    assert!(near(
        distance(Direction::Short, Some(62_000.0), Some(300_000.0)),
        238_000.0 / 620.0
    ));
    // A mark at or past the liquidation price is at it.
    assert_eq!(
        distance(Direction::Long, Some(100.0), Some(100.0)),
        Some(0.0)
    );
    assert_eq!(
        distance(Direction::Long, Some(100.0), Some(120.0)),
        Some(0.0)
    );
    assert_eq!(
        distance(Direction::Short, Some(100.0), Some(80.0)),
        Some(0.0)
    );
    // Without a liquidation price, or a mark, above zero there is none.
    for (mark, liquidation) in [
        (Some(100.0), None),
        (None, Some(90.0)),
        (None, None),
        (Some(100.0), Some(0.0)),
        (Some(100.0), Some(-5.0)),
        (Some(0.0), Some(90.0)),
        (Some(f64::NAN), Some(90.0)),
        (Some(100.0), Some(f64::INFINITY)),
    ] {
        for direction in [Direction::Long, Direction::Short] {
            assert_eq!(
                distance(direction, mark, liquidation),
                None,
                "{mark:?} {liquidation:?}"
            );
        }
    }
}

#[test]
fn a_band_starts_at_its_threshold() {
    assert!(Band::Safe < Band::Warn && Band::Warn < Band::Danger);
    for (distance, band) in [
        (400.0, Band::Safe),
        (15.01, Band::Safe),
        (15.0, Band::Warn),
        (7.51, Band::Warn),
        (7.5, Band::Danger),
        (0.0, Band::Danger),
    ] {
        assert_eq!(LIMITS.band(distance), band, "{distance}");
    }
    // Other thresholds, other bands; equal ones leave no warning band.
    let tight = Thresholds {
        warn: 5.0,
        danger: 5.0,
    };
    assert_eq!(tight.band(7.0), Band::Safe);
    assert_eq!(tight.band(5.0), Band::Danger);
    assert_eq!(
        (Band::Safe.label(), Band::Warn.label(), Band::Danger.label()),
        ("", "Warn", "Danger")
    );
}

#[test]
fn a_crossing_is_told_once_and_again_only_after_moving_back_out() {
    let mut tracker = Tracker::<&str>::default();
    let mut read = |distance: f64| tracker.read(LIMITS, [("eth", Some(distance))]);
    let told = |band: Band| vec![("eth", band)];

    // Where a position stands when it is first seen is no crossing.
    assert!(read(12.0).is_empty());
    // Nor is staying in its band, tick after tick.
    assert!(read(12.5).is_empty());
    assert!(read(9.0).is_empty());
    // Into the danger band: told, once.
    assert_eq!(read(7.0), told(Band::Danger));
    assert!(read(6.0).is_empty());
    assert!(read(7.4).is_empty());
    // A price that hovers at the threshold has not moved back out, so
    // falling under it again tells nothing.
    assert!(read(7.8).is_empty());
    assert!(read(LIMITS.danger * REARM).is_empty());
    assert!(read(7.2).is_empty());
    // Clear of the threshold it is back in the warning band, which is no
    // tighter: nothing is told, and it is armed again.
    assert!(read(9.0).is_empty());
    assert_eq!(read(7.5), told(Band::Danger));
    // All the way out, then straight into danger: one crossing, into the
    // band it is in.
    assert!(read(30.0).is_empty());
    assert_eq!(read(3.0), told(Band::Danger));
    // Out, and into the warning band alone.
    assert!(read(40.0).is_empty());
    assert_eq!(read(14.0), told(Band::Warn));
    assert!(read(15.5).is_empty());
    assert!(read(14.0).is_empty());
    assert!(read(16.0).is_empty());
    assert_eq!(read(15.0), told(Band::Warn));
    // And on into danger from there.
    assert_eq!(read(5.0), told(Band::Danger));

    // Each position is told for itself, by what tells it apart.
    let mut tracker = Tracker::<&str>::default();
    let safe = [("eth", Some(40.0)), ("btc", Some(40.0)), ("sol", None)];
    assert!(tracker.read(LIMITS, safe).is_empty());
    assert_eq!(
        tracker.read(
            LIMITS,
            [("eth", Some(40.0)), ("btc", Some(10.0)), ("sol", None)]
        ),
        [("btc", Band::Warn)]
    );
    // One that is gone, or has no liquidation price any more, is forgotten:
    // where it stands when it is back is where it starts from.
    assert!(tracker.read(LIMITS, [("eth", Some(40.0))]).is_empty());
    assert!(
        tracker
            .read(LIMITS, [("eth", None), ("btc", Some(3.0))])
            .is_empty()
    );
    assert!(tracker.read(LIMITS, [("eth", Some(3.0))]).is_empty());

    // Other thresholds move the bands, not the positions: nothing crossed.
    let mut tracker = Tracker::<&str>::default();
    assert!(tracker.read(LIMITS, [("eth", Some(20.0))]).is_empty());
    let wider = Thresholds {
        warn: 25.0,
        danger: 7.5,
    };
    assert!(tracker.read(wider, [("eth", Some(20.0))]).is_empty());
    assert_eq!(
        tracker.read(wider, [("eth", Some(5.0))]),
        [("eth", Band::Danger)]
    );
    // Cleared (the notifications were turned off), it starts over.
    tracker.clear();
    assert!(tracker.read(wider, [("eth", Some(5.0))]).is_empty());
}

#[test]
fn an_account_stands_by_its_margin_its_leverage_and_its_free_collateral() {
    let held = vec![
        Position {
            unrealized_pnl: Some(50.0),
            margin_used: Some(150.0),
            ..position("ETH", Direction::Long, 1.0, 2_000.0, Some(1_500.0))
        },
        Position {
            margin_used: Some(50.0),
            ..position("SOL", Direction::Short, 5.0, 100.0, None)
        },
    ];
    let margin = MarginAccount {
        equity: Some(1_000.0),
        margin_used: Some(200.0),
        // What the positions say they are worth is what counts.
        position_value: Some(999.0),
        withdrawable: Some(750.0),
        positions: held.clone(),
        ..MarginAccount::default()
    };
    // As reported: the positions' worth over the equity.
    let stands = health(&margin, &margin.positions);
    assert_eq!(
        stands,
        Health {
            equity: Some(1_000.0),
            margin_used: Some(200.0),
            margin_share: Some(0.2),
            notional: Some(2_500.0),
            leverage: Some(2.5),
            free: Some(750.0),
        }
    );
    assert!(stands.reported());

    // At a price heard since the report: the positions' worth moves, and
    // the equity by what they lost.
    let priced = vec![held[0].priced_at(1_900.0), held[1].clone()];
    let moved = health(&margin, &priced);
    assert_eq!(moved.notional, Some(2_400.0));
    assert_eq!(moved.equity, Some(900.0));
    assert!(near(moved.leverage, 2_400.0 / 900.0));
    assert!(near(moved.margin_share, 200.0 / 900.0));
    assert_eq!(moved.free, Some(750.0));

    // Without what can be taken out, the free collateral is the equity
    // less the margin used, never below zero.
    let unsaid = MarginAccount {
        withdrawable: None,
        ..margin.clone()
    };
    assert_eq!(health(&unsaid, &held).free, Some(800.0));
    let stretched = MarginAccount {
        margin_used: Some(1_400.0),
        ..unsaid.clone()
    };
    assert_eq!(health(&stretched, &held).free, Some(0.0));
    // Without a margin of its own, what the positions say they hold, when
    // each says.
    let summed = MarginAccount {
        margin_used: None,
        ..margin.clone()
    };
    assert_eq!(health(&summed, &held).margin_used, Some(200.0));
    let partly = vec![
        held[0].clone(),
        Position {
            margin_used: None,
            ..held[1].clone()
        },
    ];
    assert_eq!(health(&summed, &partly).margin_used, None);
    // A position that says no worth is its size at its mark; one that says
    // neither leaves the report's own total.
    let unvalued = vec![
        Position {
            value: None,
            ..held[0].clone()
        },
        held[1].clone(),
    ];
    assert_eq!(health(&margin, &unvalued).notional, Some(2_500.0));
    let unmarked = vec![
        Position {
            value: None,
            mark_price: None,
            ..held[0].clone()
        },
        held[1].clone(),
    ];
    assert_eq!(health(&margin, &unmarked).notional, Some(999.0));

    // No equity to measure against: no leverage, and no share.
    for equity in [None, Some(0.0), Some(-25.0)] {
        let broke = MarginAccount {
            equity,
            withdrawable: None,
            ..margin.clone()
        };
        let stands = health(&broke, &held);
        assert_eq!((stands.leverage, stands.margin_share), (None, None));
        assert_eq!(stands.notional, Some(2_500.0));
    }
    // Nothing open is no leverage at all, not an unknown one.
    let idle = MarginAccount {
        equity: Some(500.0),
        margin_used: Some(0.0),
        withdrawable: Some(500.0),
        ..MarginAccount::default()
    };
    let stands = health(&idle, &[]);
    assert_eq!((stands.notional, stands.leverage), (Some(0.0), Some(0.0)));
    // An exchange that says nothing of an account's margin.
    let silent = health(&MarginAccount::default(), &[]);
    assert!(!silent.reported());
    assert_eq!(
        (
            silent.equity,
            silent.margin_used,
            silent.free,
            silent.leverage
        ),
        (None, None, None, None)
    );
}

fn mark_of(venue: &str) -> Rc<Mark> {
    Mark::of(
        &Portfolio::new([]),
        &Account {
            venue: venue.to_owned(),
            address: USER.to_owned(),
        },
    )
}

#[test]
fn the_board_lists_the_position_nearest_its_liquidation_first() {
    let (first, second) = (mark_of("hyperliquid"), mark_of("lighterxyz"));
    let hyperliquid = MarginAccount {
        equity: Some(10_000.0),
        margin_used: Some(1_300.0),
        withdrawable: Some(8_000.0),
        positions: vec![
            position("BTC", Direction::Short, 0.1, 60_000.0, None),
            position("ETH", Direction::Long, 2.0, 3_000.0, Some(2_700.0)),
            position("SOL", Direction::Short, 10.0, 100.0, Some(104.0)),
        ],
        ..MarginAccount::default()
    };
    // An address's two accounts on one exchange may hold a market twice;
    // and this exchange says nothing of their margin.
    let lighter = MarginAccount {
        positions: vec![
            position("BTC", Direction::Long, 0.5, 60_000.0, Some(30_000.0)),
            position("BTC", Direction::Long, 0.01, 60_000.0, Some(53_400.0)),
        ],
        ..MarginAccount::default()
    };
    // What Hyperliquid marks ETH at, once it is heard.
    let heard = HashMap::from([("ETH".to_owned(), 2_790.0)]);
    let parts = |priced: bool| {
        [
            Part {
                whose: first.unnamed().to_owned(),
                mark: first.clone(),
                margin: &hyperliquid,
                prices: priced.then_some(&heard),
            },
            Part {
                whose: second.unnamed().to_owned(),
                mark: second.clone(),
                margin: &lighter,
                prices: None,
            },
        ]
    };
    let board = board_of(&parts(false), true, LIMITS, None);

    // The nearest its liquidation first, whichever account each is of; one
    // with no liquidation price last.
    let listed: Vec<(&str, &str, &str, Option<Band>)> = board
        .rows
        .iter()
        .map(|row| {
            (
                row.whose.as_str(),
                row.instrument.as_str(),
                row.away.as_str(),
                row.band,
            )
        })
        .collect();
    let (hl, lt) = ("Hyperliquid 0x0123…4567", "Lighter 0x0123…4567");
    assert_eq!(
        listed,
        [
            (hl, "SOL", "4.00%", Some(Band::Danger)),
            (hl, "ETH", "10.00%", Some(Band::Warn)),
            (lt, "BTC", "11.00%", Some(Band::Warn)),
            (lt, "BTC", "50.00%", Some(Band::Safe)),
            (hl, "BTC", NONE, None),
        ]
    );
    // Every row is told apart, and says whose it is among several.
    for (at, row) in board.rows.iter().enumerate() {
        assert!(
            board.rows[at + 1..]
                .iter()
                .all(|other| other.key != row.key)
        );
        assert!(row.marked && !row.linked);
    }
    let sol = &board.rows[0];
    assert_eq!(sol.direction, Direction::Short);
    assert_eq!(
        [
            &sol.size,
            &sol.value,
            &sol.mark,
            &sol.liquidation,
            &sol.margin
        ]
        .map(String::as_str),
        ["10", "$1,000.00", "100.000", "104.000", "$100.00"]
    );
    assert_eq!(sol.leverage, "10x Cross");
    assert!(near(sol.distance, 4.0));
    let unmeasured = &board.rows[4];
    assert_eq!(
        (unmeasured.liquidation.as_str(), unmeasured.distance),
        (NONE, None)
    );

    // A line per account, in the settings' order: its margin with its share
    // of the equity, its leverage, its free collateral, and its nearest
    // position's distance and band.
    let [one, other] = &board.accounts[..] else {
        panic!("a line per account");
    };
    assert_eq!(one.whose, hl);
    assert_eq!(
        [
            &one.equity,
            &one.margin,
            &one.leverage,
            &one.free,
            &one.nearest
        ]
        .map(String::as_str),
        [
            "$10,000.00",
            "$1,300.00 (13.00%)",
            "1.30x",
            "$8,000.00",
            "4.00%"
        ]
    );
    assert_eq!(one.band, Some(Band::Danger));
    // What an exchange does not say is a dash: here all but the margin its
    // positions say they hold, and how near they are.
    assert_eq!(other.whose, lt);
    assert_eq!(
        [
            &other.equity,
            &other.margin,
            &other.leverage,
            &other.free,
            &other.nearest
        ]
        .map(String::as_str),
        [NONE, "$3,060.00", NONE, NONE, "11.00%"]
    );
    assert_eq!(other.band, Some(Band::Warn));
    assert_ne!(one.key, other.key);
    // And what is missing is said in words.
    assert_eq!(
        board.notes,
        [
            "No liquidation price is reported for 1 of 5 open positions: the exchange gives \
          none, or the account's margin covers them at any price."
        ]
    );

    // A price heard since the report moves the distance, the worth and the
    // account's leverage: ETH at 2,790 is 3.23% from 2,700, a loss of 420.
    let moved = board_of(&parts(true), true, LIMITS, None);
    let eth = &moved.rows[0];
    assert_eq!(
        (eth.instrument.as_str(), eth.away.as_str(), eth.band),
        ("ETH", "3.23%", Some(Band::Danger))
    );
    assert_eq!(
        (eth.mark.as_str(), eth.value.as_str()),
        ("2790.00", "$5,580.00")
    );
    let account = &moved.accounts[0];
    assert_eq!(
        (account.equity.as_str(), account.nearest.as_str()),
        ("$9,580.00", "3.23%")
    );
    // (6,000 + 5,580 + 1,000) / 9,580.
    assert_eq!(account.leverage, "1.31x");

    // Other thresholds, other bands.
    let loose = Thresholds {
        warn: 60.0,
        danger: 12.0,
    };
    let bands: Vec<Option<Band>> = board_of(&parts(false), true, loose, None)
        .rows
        .iter()
        .map(|row| row.band)
        .collect();
    assert_eq!(
        bands,
        [
            Some(Band::Danger),
            Some(Band::Danger),
            Some(Band::Danger),
            Some(Band::Warn),
            None
        ]
    );

    // The linked market's positions come first, on its exchange alone.
    let linked = perp("lighterxyz", "BTC", "USDC");
    let focused = board_of(&parts(false), true, LIMITS, Some(&linked));
    let first_rows: Vec<(&str, &str, bool)> = focused
        .rows
        .iter()
        .map(|row| (row.whose.as_str(), row.away.as_str(), row.linked))
        .collect();
    assert_eq!(
        first_rows,
        [
            (lt, "11.00%", true),
            (lt, "50.00%", true),
            (hl, "4.00%", false),
            (hl, "10.00%", false),
            (hl, NONE, false),
        ]
    );

    // One account's rows say nothing of whose they are; an account with
    // nothing open has its line and no row; no account, nothing at all.
    let alone = board_of(&parts(false)[..1], false, LIMITS, None);
    assert!(alone.rows.iter().all(|row| !row.marked));
    let idle = MarginAccount {
        equity: Some(500.0),
        ..MarginAccount::default()
    };
    let nothing_open = board_of(
        &[Part {
            whose: first.unnamed().to_owned(),
            mark: first.clone(),
            margin: &idle,
            prices: None,
        }],
        false,
        LIMITS,
        None,
    );
    assert!(nothing_open.rows.is_empty() && nothing_open.notes.is_empty());
    assert_eq!(nothing_open.accounts[0].leverage, "0.00x");
    assert_eq!(
        (
            nothing_open.accounts[0].nearest.as_str(),
            nothing_open.accounts[0].band
        ),
        (NONE, None)
    );
    // An exchange that says nothing of an account's margin is named.
    let silent = MarginAccount::default();
    let unreported = board_of(
        &[Part {
            whose: second.unnamed().to_owned(),
            mark: second.clone(),
            margin: &silent,
            prices: None,
        }],
        false,
        LIMITS,
        None,
    );
    assert_eq!(
        unreported.notes,
        ["Lighter 0x0123…4567 reports no margin summary."]
    );
    assert_eq!(
        board_of(&[], false, LIMITS, None),
        session::Board::default()
    );
}

#[test]
fn a_linked_market_is_matched_to_positions_as_their_exchange_names_them() {
    // By its coin, as Hyperliquid and Lighter name a perpetual.
    let ether = perp("hyperliquid", "ETH", "USDC");
    assert!(holds(&ether, "hyperliquid", "ETH"));
    assert!(holds(&ether, "Hyperliquid", "eth"));
    assert!(!holds(&ether, "hyperliquid", "BTC"));
    // On its own exchange alone.
    assert!(!holds(&ether, "lighterxyz", "ETH"));
    // By its pair, as TxFlow does, or by the exchange's own symbol.
    let flowing = perp("txflow", "BTC", "USDC");
    assert!(holds(&flowing, "txflow", "BTC-USDC"));
    assert!(holds(&flowing, "txflow", "BTCUSDC"));
    assert!(!holds(&flowing, "txflow", "BTC-USDT"));
    // A market of a builder's exchange is named after it.
    let built = MarketSelection {
        dex: Some("xyz".to_owned()),
        exchange_symbol: "xyz:XYZ100".to_owned(),
        ..perp("hyperliquid", "XYZ100", "USD")
    };
    assert!(holds(&built, "hyperliquid", "xyz:XYZ100"));
    assert!(!holds(&built, "hyperliquid", "XYZ100"));
}

#[test]
fn a_crossing_is_told_in_words_by_its_band() {
    let part = MarginAccount {
        positions: vec![position(
            "ETH",
            Direction::Long,
            2.0,
            3_000.0,
            Some(2_790.0),
        )],
        ..MarginAccount::default()
    };
    let board = board_of(
        &[Part {
            whose: mark_of("hyperliquid").unnamed().to_owned(),
            mark: mark_of("hyperliquid"),
            margin: &part,
            prices: None,
        }],
        false,
        LIMITS,
        None,
    );
    let row = &board.rows[0];
    let danger = notice(row, Band::Danger, LIMITS);
    assert_eq!(danger.level, Level::Danger);
    assert_eq!(danger.title, "ETH long is 7.00% from liquidation");
    assert_eq!(
        danger.body.as_deref(),
        Some(
            "Hyperliquid 0x0123…4567: mark 3000.00, liquidation 2790.00. Inside the danger \
             band (7.5%)."
        )
    );
    assert_eq!(danger.origin.as_deref(), Some("Risk Monitor"));
    let warning = notice(row, Band::Warn, LIMITS);
    assert_eq!(warning.level, Level::Warning);
    assert!(
        warning
            .body
            .as_deref()
            .is_some_and(|body| body.ends_with("Inside the warning band (15%)."))
    );
}

/// A workspace of one Risk Monitor watching no account.
#[component]
fn Unset() -> impl IntoElement {
    workspace_of(WidgetKind::RiskMonitor, None)
}

/// One watching the account Hyperliquid refuses.
#[component]
fn Refused() -> impl IntoElement {
    workspace_of(WidgetKind::RiskMonitor, Some(account(LIMITED)))
}

/// One watching an account on Hyperliquid, an address on Lighter and one
/// on TxFlow.
#[component]
fn Everywhere() -> impl IntoElement {
    let saved = accounts(&[
        on("hyperliquid", USER),
        on("lighterxyz", TRADER),
        on("txflow", USER),
    ]);
    workspace_of(WidgetKind::RiskMonitor, Some(saved))
}

/// Whether the view `id` shows `text`.
fn says(app: &Headless, id: &str, text: &str) -> bool {
    let selector = format!("id:{id} >> text:{text}");
    app.screen().matches(&selector).unwrap()
}

/// Waits for some text on screen to start with `start`.
fn wait_for_start(app: &mut Headless, start: &str) {
    app.wait_until(start, WAIT, |screen| {
        screen.texts().iter().any(|shown| shown.starts_with(start))
    })
    .unwrap();
}

#[test]
fn it_asks_for_an_account_and_says_when_one_has_nothing_open_or_cannot_be_read() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Unset>());
    // No account: the widget asks for one, and asks Hyperliquid nothing.
    app.wait_for("id:risk-monitor-no-account").unwrap();
    assert!(!app.shows("No open positions"));
    assert!(asked(&network).is_empty());

    // An account that never traded: its line, and that nothing is open.
    app.type_text("id:risk-monitor-address", &format!("{IDLE}\n"))
        .unwrap();
    app.wait_for("No open positions").unwrap();
    assert!(!app.screen().matches("id:risk-monitor-no-account").unwrap());
    assert!(says(
        &app,
        "risk-monitor-accounts",
        "Hyperliquid 0x0000…00aa"
    ));
    for title in ["ACCOUNT", "MARGIN USED", "LEVERAGE", "FREE COLLATERAL"] {
        assert!(says(&app, "risk-monitor-accounts", title), "{title}");
    }
    // Its margin report alone is asked for: the one the Positions shares.
    let requests = asked(&network);
    assert!(count(&requests, "clearinghouseState", IDLE) >= 1);
    assert_eq!(count(&requests, "clearinghouseState", IDLE), requests.len());

    // A request the exchange refuses is said, not shown as an empty
    // account.
    let (mut app, _network) = start(nsh_testing::windowed_root::<Refused>());
    wait_for_start(&mut app, "Could not load positions and margin: ");
    assert!(!app.shows("No open positions"));
}

#[test]
fn accounts_on_three_exchanges_show_their_margin_and_how_near_liquidation_they_are() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Everywhere>());
    // Each exchange's positions, measured from its own report.
    for distance in ["4.01%", "12.39%", "51.61%", "85.00%", "383.87%"] {
        app.wait_for(&format!("id:risk-monitor-table >> text:{distance}"))
            .unwrap();
    }
    // The nearest its liquidation first, whichever account it is of; the
    // cross short Hyperliquid gives no liquidation price for is last, a
    // dash. (Each is found by its liquidation price, which only its row
    // shows.)
    let texts = app.screen().texts();
    let at = |text: &str| {
        texts
            .iter()
            .position(|shown| *shown == text)
            .unwrap_or_else(|| panic!("{text} shows"))
    };
    let order = ["2866.27", "54321.0", "30000.5", "120.250", "300000.0"];
    for pair in order.windows(2) {
        assert!(at(pair[0]) < at(pair[1]), "{pair:?}");
    }
    assert!(at("300000.0") < at("61000.0"));
    // In its band: Hyperliquid's isolated ETH long is in danger, TxFlow's
    // BTC long warns, and nothing else does. (Tags are drawn in capitals.)
    assert_eq!(
        app.screen()
            .count("id:risk-monitor-table >> text:DANGER")
            .unwrap(),
        1
    );
    assert_eq!(
        app.screen()
            .count("id:risk-monitor-table >> text:WARN")
            .unwrap(),
        1
    );
    for title in ["MARKET", "LIQ. PRICE", "LIQ. DISTANCE", "MARGIN"] {
        assert!(says(&app, "risk-monitor-table", title), "{title}");
    }
    // Each row says whose it is.
    for (named, rows) in [
        ("Hyperliquid 0x0123…4567", 2),
        ("Lighter 0xe117…b9a8", 3),
        ("TxFlow 0x0123…4567", 1),
    ] {
        let selector = format!("id:risk-monitor-table >> label:{named}");
        // And its account's line, which scrolls over them.
        assert_eq!(app.screen().count(&selector).unwrap(), rows + 1, "{named}");
        assert!(says(&app, "risk-monitor-accounts", named), "{named}");
    }

    // Each account's line. Hyperliquid's: worth 13,109.48 with 1,224.97 of
    // margin used; positions worth 6,200.03, 0.47 times that; 11,884.51
    // free; and its nearest position.
    for shown in [
        "$13,109.48",
        "$1,224.97 (9.34%)",
        "0.47x",
        "$11,884.51",
        "4.01%",
    ] {
        assert!(says(&app, "risk-monitor-accounts", shown), "{shown}");
    }
    // TxFlow's: 31,000 of positions on 20,000 of equity.
    for shown in ["$20,000.00", "$3,100.00 (15.50%)", "1.55x", "$16,900.00"] {
        assert!(says(&app, "risk-monitor-accounts", shown), "{shown}");
    }
    // Lighter's two accounts as one: 38,120 of positions on 23,900.
    for shown in ["$23,900.00", "1.59x", "51.61%"] {
        assert!(says(&app, "risk-monitor-accounts", shown), "{shown}");
    }
    // What has no liquidation price is said under the tables.
    assert!(app.screen().texts().iter().any(|shown| {
        shown.starts_with("No liquidation price is reported for 1 of 6 open positions")
    }));
    assert!(!app.shows("No open positions"));

    // The strip opens the settings: the accounts' rows, then its own.
    app.press("id:risk-monitor-account").unwrap();
    app.wait_for("id:risk-monitor-settings").unwrap();
    for row in ["Warn at", "Danger at", "Notify on a crossing", "Link Color"] {
        assert!(says(&app, "risk-monitor-settings", row), "{row}");
    }
    // A wider danger band takes TxFlow's long in, 12.39% away: the rows
    // follow the thresholds at once.
    app.press("id:risk-monitor-settings >> label:Danger at")
        .unwrap();
    app.press("role:option[15%]").unwrap();
    app.wait_until("both being in danger", WAIT, |screen| {
        screen.count("id:risk-monitor-table >> text:DANGER").ok() == Some(2)
            && screen.count("id:risk-monitor-table >> text:WARN").ok() == Some(0)
    })
    .unwrap();
}

/// A workspace of one Risk Monitor that notifies, watching the stand-in
/// wallet's account over the stubbed Hyperliquid that says its marks, under
/// the app's notification center as the shell provides it, and what the
/// center was last told.
#[component]
fn Alarmed() -> impl IntoElement {
    let center = Notifications::provide();
    let mut saved = account(ACCOUNT);
    saved["notify"] = json!(true);
    let told = text(move || {
        let history = center.history();
        match history.first() {
            Some(posted) => format!(
                "told {}: {} | {} | {}",
                history.len(),
                posted.notice.title,
                posted.notice.body.as_deref().unwrap_or_default(),
                posted.notice.origin.as_deref().unwrap_or_default()
            ),
            None => "told 0".to_owned(),
        }
    });
    view()
        .size_full()
        .flex_col()
        .child(told)
        .child(trade_bench::workspace(WidgetKind::RiskMonitor, Some(saved)))
}

/// Waits for `done`, which is about something that shows nowhere on screen
/// (what the app sent its exchange): the app runs on, on its own thread,
/// while the test looks again.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_position_that_crosses_into_a_tighter_band_is_told_once() {
    let exchange = Exchange::new();
    // A BTC long of 0.01 marked at 61,000, liquidated at 50,000: 18.03%
    // away.
    exchange.book.lock().unwrap().position = Some(json!({ "type": "oneWay", "position": {
        "coin": "BTC", "szi": "0.01", "leverage": { "type": "isolated", "value": 5 },
        "entryPx": "60000.0", "positionValue": "610.0", "unrealizedPnl": "10.0",
        "returnOnEquity": "0.0833", "liquidationPx": "50000.0", "marginUsed": "122.0",
        "cumFunding": { "sinceOpen": "0.0" },
    } }));
    let Bench {
        mut app, exchange, ..
    } = start_on(
        nsh_testing::windowed_root::<Alarmed>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::system(),
    );
    const DISTANCE: &str = "id:risk-monitor-table >> text:";
    let away = |app: &mut Headless, distance: &str| {
        app.wait_for(&format!("{DISTANCE}{distance}")).unwrap();
    };
    away(&mut app, "18.03%");
    assert!(app.shows("told 0"));
    assert!(says(&app, "risk-monitor-accounts", "0.49x"));
    // Its mark is followed, and nothing else of its market.
    let context = json!({ "type": "activeAssetCtx", "coin": "BTC" });
    eventually("the mark being followed", || {
        exchange.subscribed().contains(&context)
    });
    assert_eq!(exchange.subscribed(), [context]);
    assert!(
        app.shows("told 0"),
        "where it stands at first is no crossing"
    );

    // The mark falls into the warning band: the row follows it, with its
    // account's leverage, and the crossing is told.
    exchange.mark("BTC", "57000.0");
    away(&mut app, "12.28%");
    app.wait_for(
        "told 1: BTC long is 12.28% from liquidation | Hyperliquid 0x1479…9325: mark 57000.0, \
         liquidation 50000.0. Inside the warning band (15%). | Risk Monitor",
    )
    .unwrap();
    assert!(says(&app, "risk-monitor-table", "WARN"));
    assert!(says(&app, "risk-monitor-accounts", "0.48x"));
    // Further into the same band: nothing more to tell.
    exchange.mark("BTC", "56000.0");
    away(&mut app, "10.71%");
    wait_for_start(&mut app, "told 1: ");
    // Into the danger band: told again, as an error.
    exchange.mark("BTC", "53000.0");
    away(&mut app, "5.66%");
    wait_for_start(
        &mut app,
        "told 2: BTC long is 5.66% from liquidation | Hyperliquid 0x1479…9325: mark 53000.0, \
         liquidation 50000.0. Inside the danger band (7.5%).",
    );
    assert!(says(&app, "risk-monitor-table", "DANGER"));
    // The window is minimized from here on: what is told does not depend on
    // anybody looking.
    app.set_environment("the window is minimized", |env| {
        env.lifecycle = Lifecycle::Background;
    })
    .unwrap();
    app.wait(Duration::from_secs(3)).unwrap();
    // Back out to the warning band is no crossing into a tighter one.
    exchange.mark("BTC", "55000.0");
    away(&mut app, "9.09%");
    assert!(says(&app, "risk-monitor-table", "WARN"));
    wait_for_start(&mut app, "told 2: ");
    // And in again: it had moved back out, so it is told again.
    exchange.mark("BTC", "53500.0");
    away(&mut app, "6.54%");
    wait_for_start(&mut app, "told 3: BTC long is 6.54% from liquidation");
}

/// One watching an account with more positions than its pane shows.
#[component]
fn Crowded() -> impl IntoElement {
    workspace_of(WidgetKind::RiskMonitor, Some(account(CROWD)))
}

#[test]
fn a_long_table_shows_on_a_desktop_and_scrolls_to_its_end() {
    let mut app = start_on_desktop(nsh_testing::windowed_root::<Crowded>());
    app.wait_for("C0").unwrap();
    assert!(app.shows("MARKET") && !app.shows("C59"));
    app.wheel("id:risk-monitor-table", point(px(0.0), px(1.0e6)))
        .unwrap();
    app.wait_for("C59").unwrap();
    assert!(!app.shows("C0"));
}

/// One watching an address on GMX and a wallet on Phoenix.
#[component]
fn Onchain() -> impl IntoElement {
    let saved = accounts(&[on("gmx", USER), on("phoenix", SOLANA)]);
    workspace_of(WidgetKind::RiskMonitor, Some(saved))
}

#[test]
fn positions_on_gmx_and_phoenix_show_how_near_liquidation_they_are() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Onchain>());
    // 48,163 from 49,730; 82.389 from 69.26; 9,782.75 from 1,593.90.
    for distance in ["3.15%", "18.96%", "513.76%"] {
        app.wait_for(&format!("id:risk-monitor-table >> text:{distance}"))
            .unwrap_or_else(|_| panic!("{distance}: {:?}", app.screen().texts()));
    }
    for shown in [
        "GMX 0x0123…4567",
        "$737,274.49 (33.48%)",
        "0.58x",
        "Phoenix stnkwF…aAKr",
    ] {
        assert!(says(&app, "risk-monitor-accounts", shown), "{shown}");
    }
}
