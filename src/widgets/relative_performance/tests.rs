use std::sync::Arc;

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    performance::{self, Aligned, Close, MAX_POINTS},
    rotation::{self, Corner, Reach, TAIL},
    session::{
        self, APART, Chart, LABEL_HEIGHT, LOADING, Loaded, NO_BENCHMARK, NOTHING, Standing,
        TOO_FEW, Tint, Turned, Watched,
    },
    settings::{
        Compared, DAYS, MAX_MARKETS, MIN_MARKETS, Range, Refused, RelativePerformanceSettings,
    },
    view,
};
use crate::{
    data::{
        DataServices,
        ferris::{Candle, FerrisConfig, MarketSelection, MarketType, Timeframe},
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            plot::{self, Mode, Scene, Times},
            xy_plot::Layer,
        },
        picker::Picker,
    },
};

/// A day and an hour, in seconds.
const DAY: f64 = 86_400.0;
const HOUR: i64 = 3_600;

/// `exchange`'s linear USDT perpetual of `base`.
fn market(exchange: &str, base: &str) -> MarketSelection {
    MarketSelection {
        exchange: exchange.to_owned(),
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// The pairs of `settings`' markets.
fn pairs(settings: &RelativePerformanceSettings) -> Vec<String> {
    settings
        .markets()
        .iter()
        .map(|market| format!("{} {}", market.exchange, market.symbol))
        .collect()
}

/// The link colors of `settings`' markets, in their order.
fn tags(settings: &RelativePerformanceSettings) -> Vec<Option<LinkColor>> {
    settings.lines().into_iter().map(|(_, tag)| tag).collect()
}

/// Closes an hour apart: each the hour it opened at and its price.
fn hourly(closes: &[(i64, f64)]) -> Vec<Close> {
    closes
        .iter()
        .map(|(hour, close)| (hour * HOUR, *close))
        .collect()
}

/// Whether two figures are the same to within rounding.
fn near(left: f64, right: f64) -> bool {
    (left - right).abs() <= 1e-9 * right.abs().max(1.0)
}

/// Whether two lines are the same to within rounding, point by point.
fn same_line(line: &[Option<f64>], wanted: &[Option<f64>]) -> bool {
    line.len() == wanted.len()
        && line.iter().zip(wanted).all(|pair| match pair {
            (Some(left), Some(right)) => near(*left, *right),
            (left, right) => left == right,
        })
}

#[test]
fn a_range_is_made_of_the_finest_candles_that_keep_a_line_bounded() {
    let of = |days: f64| performance::timeframe_for(days * DAY);
    // The ranges offered: a day, a week, a month, three months.
    assert_eq!(of(1.0), Timeframe::M5);
    assert_eq!(of(7.0), Timeframe::H1);
    assert_eq!(of(30.0), Timeframe::H4);
    assert_eq!(of(90.0), Timeframe::D1);
    // Custom ones, either side of where an interval gives too many points.
    assert_eq!(of(2.0), Timeframe::M15);
    assert_eq!(of(12.0), Timeframe::H1);
    assert_eq!(of(14.0), Timeframe::H4);
    assert_eq!(of(300.0), Timeframe::D1);
    assert_eq!(of(365.0), Timeframe::W1);
    assert_eq!(performance::timeframe_for(5.0 * 3_600.0), Timeframe::M1);
    // Past every interval, and with no span at all, the coarsest.
    assert_eq!(of(100_000.0), Timeframe::W1);
    assert_eq!(performance::timeframe_for(f64::NAN), Timeframe::W1);

    // Whatever the days, a line is bounded, and a feed's first history
    // holds the whole range.
    for days in DAYS {
        let span = f64::from(days) * DAY;
        let timeframe = performance::timeframe_for(span);
        let points = span / timeframe.seconds();
        assert!(points <= MAX_POINTS, "{days} days in {timeframe:?}");
        assert!(points < f64::from(timeframe.lookback()), "{days} days");
    }

    // The settings ask for the interval of their range.
    let settings = RelativePerformanceSettings::default();
    for (range, days, timeframe) in [
        (Range::Day, 1, Timeframe::M5),
        (Range::Week, 7, Timeframe::H1),
        (Range::Month, 30, Timeframe::H4),
        (Range::Quarter, 90, Timeframe::D1),
        (Range::Custom, 14, Timeframe::H4),
    ] {
        let ranged = settings.clone().with_range(range);
        assert_eq!((ranged.span_days(), ranged.timeframe()), (days, timeframe));
        assert_eq!(ranged.span_seconds(), f64::from(days) * DAY);
    }
    let custom = settings.with_range(Range::Custom).with_days(3);
    assert_eq!(
        (custom.span_days(), custom.timeframe()),
        (3, Timeframe::M15)
    );

    // A range starts at the open of the bar it begins in.
    assert_eq!(
        performance::window(1_000_000.0, DAY, 300.0),
        (913_500.0, 1_000_000.0)
    );
    assert_eq!(performance::window(1_000.0, 400.0, 0.0), (600.0, 1_000.0));
}

/// A bar that opened at the `hour`th hour and closed at `close`.
fn bar(hour: i64, close: f64) -> Candle {
    Candle {
        time: (hour * HOUR) as f64,
        open: close,
        high: close,
        low: close,
        close,
        volume: None,
    }
}

#[test]
fn closes_are_read_inside_the_range_and_above_zero() {
    let candles = [
        bar(0, 10.0),
        bar(1, 11.0),
        bar(2, 0.0),
        bar(3, f64::NAN),
        bar(4, 12.0),
        bar(5, 13.0),
    ];
    let hours = |from: i64, until: i64| {
        performance::closes(&candles, (from * HOUR) as f64, (until * HOUR) as f64)
    };
    assert_eq!(hours(1, 4), hourly(&[(1, 11.0), (4, 12.0)]));
    assert_eq!(hours(-5, 100).len(), 4);
    assert!(hours(6, 9).is_empty());
    assert!(performance::closes(&[], 0.0, 1.0).is_empty());
}

#[test]
fn lines_are_changes_from_the_first_time_every_loaded_market_has() {
    // The first market starts an hour before the others; the third skips
    // an hour.
    let first = hourly(&[(0, 100.0), (1, 110.0), (2, 121.0), (3, 99.0)]);
    let second = hourly(&[(1, 50.0), (2, 55.0), (3, 60.0)]);
    let third = hourly(&[(1, 10.0), (3, 5.0)]);
    let series = [first.clone(), second.clone(), third];
    assert_eq!(performance::common_start(&series), Some(HOUR));
    let aligned = performance::normalised(&series);
    assert_eq!(aligned.start, Some(HOUR));
    assert_eq!(aligned.times, [HOUR, 2 * HOUR, 3 * HOUR]);
    // Each close over the close at the start, less one: every line starts
    // at nothing, and the hour before the start is no part of it.
    assert!(same_line(
        &aligned.lines[0],
        &[Some(0.0), Some(0.1), Some(-0.1)]
    ));
    assert!(same_line(
        &aligned.lines[1],
        &[Some(0.0), Some(0.1), Some(0.2)]
    ));
    assert!(same_line(&aligned.lines[2], &[Some(0.0), None, Some(-0.5)]));

    // A market with no closes (loading, or without candles) holds the
    // others up no longer, and has a line of no points.
    let waiting = [first.clone(), Vec::new(), second.clone()];
    let aligned = performance::normalised(&waiting);
    assert_eq!(aligned.start, Some(HOUR));
    assert_eq!(aligned.lines[1], [None, None, None]);
    assert!(same_line(
        &aligned.lines[2],
        &[Some(0.0), Some(0.1), Some(0.2)]
    ));
    // One market alone starts at its own first close.
    let alone = performance::normalised(std::slice::from_ref(&first));
    assert_eq!((alone.start, alone.times.len()), (Some(0), 4));

    // The start is the first time all have, not the latest first close: a
    // market that has the others' later hours only moves it there.
    let late = hourly(&[(3, 7.0)]);
    let aligned = performance::normalised(&[first.clone(), late]);
    assert_eq!((aligned.start, aligned.times.len()), (Some(3 * HOUR), 1));
    assert_eq!(aligned.lines, [[Some(0.0)], [Some(0.0)]]);

    // Markets that share no time have no start, and no line.
    let odd = hourly(&[(1, 1.0), (3, 1.0)]);
    let even = hourly(&[(0, 1.0), (2, 1.0)]);
    assert_eq!(
        performance::common_start(&[odd.clone(), even.clone()]),
        None
    );
    let apart = performance::normalised(&[odd, even]);
    assert_eq!(
        apart,
        Aligned {
            start: None,
            times: Vec::new(),
            lines: vec![Vec::new(), Vec::new()],
        }
    );
    // Nor have no markets, or markets with no closes.
    assert_eq!(performance::common_start(&[]), None);
    assert_eq!(performance::common_start(&[Vec::new(), Vec::new()]), None);
    assert_eq!(performance::normalised(&[]), Aligned::default());
}

#[test]
fn the_plot_is_framed_by_the_start_and_how_far_the_lines_go() {
    let series = [
        hourly(&[(0, 100.0), (1, 150.0), (2, 120.0)]),
        hourly(&[(0, 10.0), (1, 9.0), (2, 11.0)]),
        hourly(&[(0, 4.0), (2, 5.0)]),
    ];
    let aligned = performance::normalised(&series);
    let bars = performance::frame(&aligned);
    assert_eq!(bars.len(), 3);
    for (bar, (hour, low, high)) in bars
        .iter()
        .zip([(0, 0.0, 0.0), (1, -0.1, 0.5), (2, 0.0, 0.25)])
    {
        assert_eq!(bar.time, (hour * HOUR) as f64);
        // The plot's own line rests on the start's level.
        assert_eq!((bar.open, bar.close), (0.0, 0.0));
        assert!(near(bar.low, low) && near(bar.high, high), "{bar:?}");
    }
    assert!(performance::frame(&Aligned::default()).is_empty());

    // A line's newest value by a bar.
    let line = [None, Some(0.1), None, Some(0.3), None];
    assert_eq!(performance::value_by(&line, 0), None);
    assert_eq!(performance::value_by(&line, 2), Some(0.1));
    assert_eq!(performance::value_by(&line, 4), Some(0.3));
    assert_eq!(performance::value_by(&line, 99), Some(0.3));
    assert_eq!(performance::value_by(&[], 3), None);
}

#[test]
fn labels_are_moved_apart_in_order_and_kept_on_the_plot() {
    let spread = |wanted: &[f64]| performance::spread(wanted, 14.0, 0.0, 200.0);
    let same = |placed: &[f64], wanted: &[f64]| {
        placed.len() == wanted.len() && placed.iter().zip(wanted).all(|(a, b)| near(*a, *b))
    };
    assert!(spread(&[]).is_empty());
    // A label alone, and labels far apart, are where they are wanted.
    assert!(same(&spread(&[50.0]), &[50.0]));
    assert!(same(&spread(&[150.0, 20.0, 80.0]), &[150.0, 20.0, 80.0]));
    // One off the plot is held inside it, whole.
    assert!(same(&spread(&[-20.0, 500.0]), &[7.0, 193.0]));
    // Two that would overlap are a label's height apart, about the middle
    // of where they are wanted, the upper one still above, whichever is
    // listed first.
    assert!(same(&spread(&[100.0, 104.0]), &[95.0, 109.0]));
    assert!(same(&spread(&[104.0, 100.0]), &[109.0, 95.0]));
    assert!(same(&spread(&[100.0, 100.0, 100.0]), &[86.0, 100.0, 114.0]));
    // Labels just touching are left alone.
    assert!(same(&spread(&[100.0, 114.0]), &[100.0, 114.0]));
    // A stack that reaches a third label takes it in.
    let chain = spread(&[100.0, 110.0, 118.0]);
    assert!(near(chain[1] - chain[0], 14.0) && near(chain[2] - chain[1], 14.0));
    assert!(near(chain.iter().sum::<f64>(), 328.0), "{chain:?}");
    // A stack at an edge of the plot stays on it.
    assert!(same(&spread(&[195.0, 198.0]), &[179.0, 193.0]));
    assert!(same(&spread(&[3.0, 1.0]), &[21.0, 7.0]));
    // What has no place is put at the top.
    assert!(same(&spread(&[f64::NAN, 100.0]), &[7.0, 100.0]));

    // Ten labels over lines that end together: none overlaps, all are on
    // the plot, and they keep the order of their lines.
    let wanted: Vec<f64> = (0..10).map(|at| 90.0 + f64::from(at)).collect();
    let placed = spread(&wanted);
    for pair in placed.windows(2) {
        assert!(pair[1] - pair[0] >= 14.0 - 1e-9, "{placed:?}");
    }
    assert!(placed[0] >= 7.0 && placed[9] <= 193.0, "{placed:?}");
    // More labels than the plot has room for start at its top and run past
    // its bottom rather than overlap.
    let crowded = performance::spread(&[50.0; 10], 14.0, 0.0, 100.0);
    assert!(near(crowded[0], 7.0) && near(crowded[9], 7.0 + 9.0 * 14.0));
}

#[test]
fn a_market_keeps_its_color() {
    // A seed stays its text's.
    assert_eq!(performance::seed("bybit|BTC/USDT:USDT|perp"), {
        performance::seed("bybit|BTC/USDT:USDT|perp")
    });
    assert_ne!(performance::seed("a"), performance::seed("b"));
    // A market has the slot its seed names, or the next one free; what
    // comes after it in the list never moves it.
    assert_eq!(
        performance::palette_slots(&[3, 13, 23, 9, 19], 10),
        [3, 4, 5, 9, 0]
    );
    assert_eq!(performance::palette_slots(&[3, 13], 10), [3, 4]);
    assert_eq!(performance::palette_slots(&[3], 10), [3]);
    // No two share a slot until there are more markets than slots.
    let many: Vec<u64> = (0..12).map(|at| at * 10).collect();
    let slots = performance::palette_slots(&many, 10);
    let mut first = slots[..10].to_vec();
    first.sort_unstable();
    assert_eq!(first, (0..10).collect::<Vec<_>>());
    assert!(slots[10..].iter().all(|slot| *slot < 10));
    assert_eq!(performance::palette_slots(&[1, 2], 0), [0, 0]);

    // A market with a link color is drawn in it, one without in a palette
    // color no other market of the widget has.
    let settings = RelativePerformanceSettings::default();
    let plain = session::tints(&settings.lines());
    let eth = market("bybit", "ETH").identity();
    let linked = session::tints(
        &settings
            .clone()
            .with_line_link(&eth, Some(LinkColor::Green))
            .lines(),
    );
    assert_eq!(linked[1], Tint::Link(LinkColor::Green));
    assert_eq!(Tint::Link(LinkColor::Green).role(), LinkColor::Green.role());
    assert!(matches!(plain[1], Tint::Palette(_)));
    // The first market's is the same either way.
    assert_eq!(plain[0], linked[0]);
    let mut full = settings;
    for base in ["A", "B", "C", "D", "E", "F", "G"] {
        full = full.adding(market("bybit", base)).unwrap();
    }
    let tints = session::tints(&full.lines());
    assert_eq!(tints.len(), MAX_MARKETS);
    for (at, tint) in tints.iter().enumerate() {
        assert!(!tints[..at].contains(tint), "{tints:?}");
    }
    // No palette color is a link color's, and each is its own.
    for (at, role) in plot::PALETTE.iter().enumerate() {
        assert!(LinkColor::ALL.iter().all(|link| link.role() != *role));
        assert!(!plot::PALETTE[..at].contains(role));
        assert_eq!(Tint::Palette(at).role(), *role);
    }
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &RelativePerformanceSettings| serde_json::to_value(settings).unwrap();
    // Defaults save nothing, written out or not.
    let defaults = RelativePerformanceSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        pairs(&defaults),
        ["bybit BTC/USDT", "bybit ETH/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(defaults.markets()[0], MarketSelection::bybit_btc_usdt());
    assert_eq!(tags(&defaults), [None, None, None]);
    assert_eq!(
        (defaults.range(), defaults.days(), defaults.grid()),
        (Range::Week, 14, true)
    );
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));
    let written = json!({
        "markets": defaults.markets(),
        "lineLinks": ["", "", ""],
        "range": "1w",
        "days": 14,
        "showGrid": true,
        "linkColor": "blue",
    });
    assert_eq!(RelativePerformanceSettings::from(written), defaults);

    // What differs is saved under its name and read back.
    let (eth, sol) = (market("bybit", "ETH"), market("bybit", "SOL"));
    let settings = defaults
        .clone()
        .with_range(Range::Custom)
        .with_days(45)
        .with_grid(false)
        .with_link(None)
        .adding(market("binance", "BTC"))
        .unwrap()
        .with_line_link(&eth.identity(), Some(LinkColor::Green));
    let value = saved(&settings);
    assert_eq!(value["range"], "custom");
    assert_eq!(value["days"], 45);
    assert_eq!(value["showGrid"], false);
    assert_eq!(value["linkColor"], "");
    assert_eq!(value["markets"].as_array().map(Vec::len), Some(4));
    // The colors as far as the last market that has one.
    assert_eq!(value["lineLinks"], json!(["", "green"]));
    assert_eq!(RelativePerformanceSettings::from(value), settings);
    for range in Range::ALL {
        let ranged = defaults.clone().with_range(range);
        assert_eq!(Range::from_id(range.id()), Some(range));
        assert_eq!(RelativePerformanceSettings::from(saved(&ranged)), ranged);
    }
    // A color of a default market is saved without the markets.
    let tagged = defaults
        .clone()
        .with_line_link(&sol.identity(), Some(LinkColor::Red));
    assert_eq!(saved(&tagged), json!({ "lineLinks": ["", "", "red"] }));
    assert_eq!(RelativePerformanceSettings::from(saved(&tagged)), tagged);
    let other = defaults.clone().with_link(Some(LinkColor::Orange));
    assert_eq!(saved(&other), json!({ "linkColor": "orange" }));
    assert_eq!(RelativePerformanceSettings::from(saved(&other)), other);
    assert_eq!(
        RelativePerformanceSettings::from(json!({ "linkColor": null })).link(),
        None
    );

    // What cannot be read is its default, each member on its own.
    for damaged in [
        json!(null),
        json!("performance"),
        json!([1, 2]),
        json!({
            "markets": "BTC", "lineLinks": "green", "range": "2y", "days": "many",
            "showGrid": "yes", "linkColor": 7,
        }),
        json!({ "range": 3, "days": null, "lineLinks": [7, "mauve", null], "linkColor": "mauve" }),
    ] {
        assert_eq!(
            RelativePerformanceSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
    // Days are held to their range.
    let days = |days: Value| RelativePerformanceSettings::from(json!({ "days": days })).days();
    assert_eq!(days(json!(0)), 1);
    assert_eq!(days(json!(-3)), 1);
    assert_eq!(days(json!(2.6)), 3);
    assert_eq!(days(json!(100_000)), 365);
    assert_eq!(defaults.clone().with_days(9_999).days(), *DAYS.end());

    // A list keeps its readable markets, each once, up to the most
    // compared.
    let far = market("binance", "SOL");
    let read =
        RelativePerformanceSettings::from(json!({ "markets": [eth, null, far, "BTC", eth] }));
    assert_eq!(pairs(&read), ["bybit ETH/USDT", "binance SOL/USDT"]);
    let many: Vec<MarketSelection> = (0..14)
        .map(|at| market("bybit", &format!("C{at}")))
        .collect();
    let capped = RelativePerformanceSettings::from(json!({ "markets": many }));
    assert_eq!(capped.markets(), many[..MAX_MARKETS]);
    // One with fewer than can be compared is filled up from the default
    // markets, in their order.
    let one = RelativePerformanceSettings::from(json!({ "markets": [eth] }));
    assert_eq!(pairs(&one), ["bybit ETH/USDT", "bybit BTC/USDT"]);
    let none = RelativePerformanceSettings::from(json!({ "markets": [] }));
    assert_eq!(pairs(&none), ["bybit BTC/USDT", "bybit ETH/USDT"]);
    assert_eq!(none.markets().len(), MIN_MARKETS);
    assert_eq!(RelativePerformanceSettings::from(saved(&none)), none);
    // A color is read with the entry at its place in the saved list, and
    // is one market's.
    let colored = RelativePerformanceSettings::from(json!({
        "markets": [null, eth, sol, far],
        "lineLinks": ["red", "green", "green", "blue"],
    }));
    assert_eq!(
        pairs(&colored),
        ["bybit ETH/USDT", "bybit SOL/USDT", "binance SOL/USDT"]
    );
    assert_eq!(
        tags(&colored),
        [Some(LinkColor::Green), None, Some(LinkColor::Blue)]
    );
}

#[test]
fn markets_are_added_changed_and_removed_within_the_bounds() {
    let defaults = RelativePerformanceSettings::default();
    let (btc, eth, sol) = (
        market("bybit", "BTC"),
        market("bybit", "ETH"),
        market("bybit", "SOL"),
    );
    assert_eq!(
        defaults.clone().adding(eth.clone()),
        Err(Refused::Duplicate)
    );

    // Up to ten; the eleventh is refused, and a repeat is a repeat first.
    let mut full = defaults.clone();
    for base in ["A", "B", "C", "D", "E", "F", "G"] {
        full = full.adding(market("bybit", base)).unwrap();
    }
    assert_eq!(full.markets().len(), MAX_MARKETS);
    assert_eq!(
        full.clone().adding(market("bybit", "H")),
        Err(Refused::Full)
    );
    assert_eq!(full.clone().adding(btc.clone()), Err(Refused::Duplicate));
    assert!(Refused::Full.message().contains(&MAX_MARKETS.to_string()));
    assert!(Refused::Few.message().contains(&MIN_MARKETS.to_string()));

    // A market is changed in place and keeps its color: for itself, for
    // another, not for one already there, and not once it is gone.
    let doge = market("binance", "DOGE");
    let green = defaults
        .clone()
        .with_line_link(&eth.identity(), Some(LinkColor::Green));
    let changed = green
        .clone()
        .replacing(&eth.identity(), doge.clone())
        .unwrap();
    assert_eq!(
        pairs(&changed),
        ["bybit BTC/USDT", "binance DOGE/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(tags(&changed), [None, Some(LinkColor::Green), None]);
    assert_eq!(
        green.clone().replacing(&eth.identity(), eth.clone()),
        Ok(green.clone())
    );
    assert_eq!(
        green.clone().replacing(&eth.identity(), btc.clone()),
        Err(Refused::Duplicate)
    );
    assert_eq!(
        changed.clone().replacing(&eth.identity(), btc.clone()),
        Err(Refused::Gone)
    );
    // A full widget still changes a market.
    assert!(
        full.clone()
            .replacing(&btc.identity(), doge.clone())
            .is_ok()
    );

    // Taken out down to two, and no further; one that is not compared
    // changes nothing. The colors stay with their markets.
    let fewer = changed.clone().without(&btc.identity()).unwrap();
    assert_eq!(pairs(&fewer), ["binance DOGE/USDT", "bybit SOL/USDT"]);
    assert_eq!(tags(&fewer), [Some(LinkColor::Green), None]);
    assert_eq!(fewer.clone().without(&btc.identity()), Ok(fewer.clone()));
    assert_eq!(fewer.clone().without(&doge.identity()), Err(Refused::Few));
    // The defaults come back as such.
    let back = defaults
        .clone()
        .adding(doge.clone())
        .and_then(|settings| settings.without(&doge.identity()));
    assert_eq!(back, Ok(defaults.clone()));

    // A whole list is held to the same bounds: each market once, the
    // first ten, never fewer than two, and a market that stays keeps its
    // color.
    let listed =
        green
            .clone()
            .with_markets(vec![sol.clone(), eth.clone(), sol.clone(), eth.clone()]);
    assert_eq!(pairs(&listed), ["bybit SOL/USDT", "bybit ETH/USDT"]);
    assert_eq!(tags(&listed), [None, Some(LinkColor::Green)]);
    let many: Vec<MarketSelection> = (0..14)
        .map(|at| market("bybit", &format!("C{at}")))
        .collect();
    assert_eq!(
        defaults.clone().with_markets(many.clone()).markets(),
        many[..MAX_MARKETS]
    );
    assert_eq!(
        pairs(&defaults.clone().with_markets(vec![doge.clone()])),
        ["binance DOGE/USDT", "bybit BTC/USDT"]
    );
    assert_eq!(
        pairs(&defaults.clone().with_markets(Vec::new())),
        ["bybit BTC/USDT", "bybit ETH/USDT"]
    );
    assert_eq!(defaults.clone().with_markets(vec![btc, eth, sol]), defaults);
}

#[test]
fn a_linked_market_takes_the_place_of_its_colors_market() {
    let defaults = RelativePerformanceSettings::default();
    let (eth, sol) = (market("bybit", "ETH"), market("bybit", "SOL"));
    let (doge, xrp) = (market("bybit", "DOGE"), market("bybit", "XRP"));
    // Linked to blue with no market in blue: the first market gives way,
    // and the one sent is the blue one.
    let sent = defaults.clone().with_linked_market(doge.clone());
    assert_eq!(
        pairs(&sent),
        ["bybit DOGE/USDT", "bybit ETH/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(tags(&sent), [Some(LinkColor::Blue), None, None]);
    assert_eq!(sent.link(), Some(LinkColor::Blue));
    assert_eq!(sent.linked(LinkColor::Blue), Some(doge.clone()));
    assert_eq!(sent.line_link(&doge.identity()), Some(LinkColor::Blue));
    assert_eq!(sent.line_link(&xrp.identity()), None);

    // The next one sent takes the blue market's place, wherever it is.
    let moved = sent
        .clone()
        .with_line_link(&eth.identity(), Some(LinkColor::Blue));
    assert_eq!(tags(&moved), [None, Some(LinkColor::Blue), None]);
    let again = moved.with_linked_market(xrp.clone());
    assert_eq!(
        pairs(&again),
        ["bybit DOGE/USDT", "bybit XRP/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(tags(&again), [None, Some(LinkColor::Blue), None]);
    // One compared already keeps its place and is given the color.
    let given = again.clone().with_linked_market(sol.clone());
    assert_eq!(pairs(&given), pairs(&again));
    assert_eq!(tags(&given), [None, None, Some(LinkColor::Blue)]);
    assert_eq!(given.clone().with_linked_market(sol.clone()), given);

    // Another link color leaves the markets' colors as they are, and its
    // picks have a market of their own.
    let red = given.clone().with_link(Some(LinkColor::Red));
    assert_eq!(tags(&red), tags(&given));
    let both = red.with_linked_market(eth.clone());
    assert_eq!(
        pairs(&both),
        ["bybit ETH/USDT", "bybit XRP/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(
        tags(&both),
        [Some(LinkColor::Red), None, Some(LinkColor::Blue)]
    );

    // A widget linked to no color (one sent a market all the same) shows
    // it first, in no color.
    let unlinked = defaults.clone().with_link(None);
    let shown = unlinked.with_linked_market(doge.clone());
    assert_eq!(shown.markets()[0], doge);
    assert_eq!(tags(&shown), [None, None, None]);

    // A color is one market's.
    let green = defaults
        .clone()
        .with_line_link(&eth.identity(), Some(LinkColor::Green))
        .with_line_link(&sol.identity(), Some(LinkColor::Green));
    assert_eq!(tags(&green), [None, None, Some(LinkColor::Green)]);
    assert_eq!(green.linked(LinkColor::Green), Some(sol.clone()));
    assert_eq!(green.linked(LinkColor::Red), None);
    // Taken off again, and off a market that is not compared, nothing is
    // saved.
    let plain = green.with_line_link(&sol.identity(), None);
    assert_eq!(plain, defaults);
    assert_eq!(
        plain.with_line_link(&doge.identity(), Some(LinkColor::Red)),
        defaults
    );
}

#[test]
fn the_registry_lists_it_as_a_linkable_chart() {
    let kind = WidgetKind::from_id("relative-performance").expect("the widget is registered");
    assert_eq!(kind, WidgetKind::RelativePerformance);
    assert_eq!(kind.title(), "Relative Performance");
    assert_eq!(kind.category(), Category::Charts);
    assert!(!kind.description().is_empty());
    assert!(WidgetKind::ALL.contains(&kind));

    // Its defaults save nothing, and its settings read back as its own.
    let settings = WidgetSettings::new(kind);
    assert!(settings.is_default());
    assert_eq!(settings.to_value(), json!({}));
    let tuned = WidgetSettings::read(kind, json!({ "range": "3m", "days": 30 }));
    assert_eq!(tuned.kind(), kind);
    assert_eq!(tuned.to_value(), json!({ "range": "3m", "days": 30 }));

    // Linked to the default color until told otherwise, and to any other.
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let unlinked = settings.with_link(None).expect("it can be linked");
    assert_eq!(unlinked.link(), Some(None));
    let doge = market("bybit", "DOGE");
    let shown = settings.with_market(&doge).expect("it takes a market");
    assert_eq!(
        shown.to_value(),
        json!({
            "markets": [doge, market("bybit", "ETH"), market("bybit", "SOL")],
            "lineLinks": ["blue"],
        })
    );

    // The Everything Bar's pick reaches it in a workspace, by its color.
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, kind);
    assert_eq!(layout::link_counts(&workspace)[LinkColor::Blue.index()], 1);
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Red, &doge, None),
        0
    );
    assert_eq!(
        layout::link_market(&mut workspace, LinkColor::Blue, &doge, None),
        1
    );
    let code = layout::export_code(&workspace).unwrap();
    let imported = layout::import_code(&code).unwrap();
    assert_eq!(layout::export_code(&imported).unwrap(), code);
}

/// What a feed holds of a market whose history answered with `closes`.
fn answered(closes: &[(i64, f64)]) -> Loaded {
    Loaded {
        closes: hourly(closes),
        supported: true,
        loading: false,
    }
}

/// The chart of `markets` as `loaded` says, hourly, and its plot's bars.
fn chart_of(markets: &[MarketSelection], loaded: &[Loaded]) -> (Chart, Vec<Candle>) {
    let watched: Vec<Watched> = markets.iter().map(Watched::of).collect();
    let lines: Vec<_> = markets
        .iter()
        .map(|market| (market.clone(), None))
        .collect();
    Chart::of(&watched, &session::tints(&lines), loaded, Timeframe::H1)
}

#[test]
fn a_chart_says_how_each_markets_candles_stand() {
    let spot = MarketSelection {
        kind: MarketType::Spot,
        request_symbol: "ETH/USDT".into(),
        category: None,
        ..market("bybit", "ETH")
    };
    let markets = [
        market("bybit", "BTC"),
        market("bybit", "ETH"),
        spot,
        market("bybit", "SOL"),
        market("binance", "BTC"),
        market("bybit", "DOGE"),
    ];
    let unsupported = Loaded {
        closes: Vec::new(),
        supported: false,
        loading: false,
    };
    let loading = Loaded {
        closes: Vec::new(),
        supported: true,
        loading: true,
    };
    let loaded = [
        answered(&[(0, 100.0), (1, 110.0), (2, 125.0)]),
        answered(&[(0, 10.0), (1, 9.0), (2, 8.0)]),
        unsupported,
        answered(&[]),
        loading,
    ];
    // A market nothing is held for yet is loading.
    let (chart, bars) = chart_of(&markets, &loaded);
    let standing: Vec<Standing> = chart.lines.iter().map(|line| line.standing).collect();
    assert_eq!(
        standing,
        [
            Standing::Ready,
            Standing::Ready,
            Standing::Unsupported,
            Standing::Unavailable,
            Standing::Loading,
            Standing::Loading,
        ]
    );
    // A label names its market by its base while no other has it, by its
    // exchange too while that tells it apart, and by its tags otherwise.
    let names: Vec<&str> = chart.lines.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "BTC Bybit",
            "ETH Bybit PERP USDT-M",
            "ETH Bybit SPOT",
            "SOL",
            "BTC Binance",
            "DOGE"
        ]
    );
    assert_eq!((chart.start, bars.len()), (Some(0), 3));
    assert!(near(chart.lines[0].latest.unwrap(), 0.25));
    assert!(near(chart.lines[1].latest.unwrap(), -0.2));
    assert!(chart.lines[2..].iter().all(|line| line.latest.is_none()));
    assert_eq!(session::label_text("BTC", 0.25), "BTC +25.00%");
    assert_eq!(session::label_text("ETH Bybit", -0.2), "ETH Bybit -20.00%");
    assert_eq!(session::label_text("SOL", 0.0), "SOL 0.00%");

    // The plot says nothing while a line shows; the strips name the
    // markets that have none, and those still on their way.
    assert_eq!(chart.status(), "");
    assert_eq!(
        chart.notice().as_deref(),
        Some(
            "No candle history is published for Bybit ETH/USDT. No 1h candles for Bybit \
             SOL/USDT in this range."
        )
    );
    assert_eq!(
        chart.waiting().as_deref(),
        Some("Loading candles for Binance BTC/USDT, Bybit DOGE/USDT…")
    );

    // With no line the plot says why, and the loading strip leaves it to
    // it.
    let pair = &markets[..2];
    let (waiting, bars) = chart_of(pair, &[]);
    assert!(bars.is_empty());
    assert_eq!(waiting.status(), LOADING);
    assert_eq!((waiting.notice(), waiting.waiting()), (None, None));
    let (apart, _) = chart_of(
        pair,
        &[answered(&[(0, 1.0), (2, 1.0)]), answered(&[(1, 1.0)])],
    );
    assert!(
        apart
            .lines
            .iter()
            .all(|line| line.standing == Standing::Apart)
    );
    assert_eq!(apart.status(), APART);
    let (none, _) = chart_of(pair, &[answered(&[]), answered(&[])]);
    assert_eq!(none.status(), NOTHING);
    assert!(none.notice().is_some());
    // One market's candles are enough for a line.
    let (alone, _) = chart_of(pair, &[answered(&[(0, 5.0), (1, 6.0)]), answered(&[])]);
    assert_eq!(alone.status(), "");
    assert_eq!(alone.lines[0].standing, Standing::Ready);
    assert_eq!(alone.lines[1].standing, Standing::Unavailable);

    // Exchanges whose capabilities are not known are asked for candles.
    assert!(session::serves(None, &markets[0]));
}

#[test]
fn lines_and_labels_are_placed_on_the_plot_with_room_for_the_labels() {
    // Two markets that end a hundredth apart: their labels would overlap.
    let markets = [market("bybit", "BTC"), market("bybit", "ETH")];
    let loaded = [
        answered(&[(0, 100.0), (1, 110.0), (2, 120.0), (3, 130.0), (4, 140.0)]),
        answered(&[(0, 100.0), (1, 110.0), (3, 130.0), (4, 141.0)]),
    ];
    let (chart, bars) = chart_of(&markets, &loaded);
    assert_eq!(bars.len(), 5);

    // The plot shows every bar from its left edge, and leaves the labels'
    // room right of the newest: a quarter of 400 points here.
    let fit = session::fit_view(bars.len(), 400.0, 100.0);
    let (left, right) = fit.window(bars.len());
    assert!(near(left, 0.0) && near(right, 5.0 / 0.75), "{fit:?}");
    assert_eq!(fit.prices, None);
    // The room is at most two fifths of a narrow plot, and a plot of one
    // bar or none still looks somewhere.
    let narrow = session::fit_view(5, 100.0, 100.0);
    assert!(near(narrow.window(5).1, 5.0 / 0.6), "{narrow:?}");
    assert!(session::fit_view(0, 0.0, 100.0).visible >= 2.0);
    // The room is the widest label's: its name and a change.
    let room = session::label_room(&chart);
    assert!((60.0..100.0).contains(&room), "{room}");

    let scene = Scene::build(&bars, &fit, Mode::Line, 400.0, 200.0);
    // A line has a point over each bar it has a close at, and runs on
    // where it has none.
    let first = plot::polyline(&scene, scene.prices, &chart.lines[0].values);
    let second = plot::polyline(&scene, scene.prices, &chart.lines[1].values);
    assert_eq!((first.len(), second.len()), (5, 4));
    for (at, (x, y)) in first.iter().enumerate() {
        let value = chart.lines[0].values[at].unwrap();
        let over = scene.x_of(at as f64 + 0.5);
        assert!((f64::from(*x) - over).abs() < 1e-3, "{x} {over}");
        assert!((f64::from(*y) - scene.y_of(value)).abs() < 1e-3, "{y}");
    }
    // The newest point is left of the labels' room.
    assert!(first[4].0 <= 300.0 && second[3].0 == first[4].0);
    // Both start on the start's level, which the plot fits.
    assert_eq!(first[0].1, second[0].1);
    assert!((0.0..=200.0).contains(&first[4].1));
    assert!(plot::polyline(&scene, scene.prices, &[]).is_empty());

    // The labels say each market's name and what it made, each beside its
    // line's end, a label's height apart where the lines end together, the
    // higher line's above.
    let labels = session::labels_of(&chart, &scene);
    let texts: Vec<&str> = labels.iter().map(|label| label.text.as_str()).collect();
    assert_eq!(texts, ["BTC +40.00%", "ETH +41.00%"]);
    assert_eq!(labels[0].tint, chart.lines[0].tint);
    assert!(labels[1].middle < labels[0].middle);
    assert!(labels[0].middle - labels[1].middle >= LABEL_HEIGHT - 1e-3);
    let between = f64::from(labels[0].middle + labels[1].middle) / 2.0;
    let ends = (scene.y_of(0.4) + scene.y_of(0.41)) / 2.0;
    assert!((between - ends).abs() < 0.5, "{between} {ends}");
    // A market with no line has no label.
    let (partly, bars) = chart_of(&markets, &loaded[..1]);
    let scene = Scene::build(&bars, &fit, Mode::Line, 400.0, 200.0);
    assert_eq!(session::labels_of(&partly, &scene).len(), 1);

    // Bars a day or longer are named by their date.
    assert_eq!(view::times_of(Timeframe::H4), Times::DayTime);
    assert_eq!(view::times_of(Timeframe::D1), Times::Date);
    assert_eq!(view::times_of(Timeframe::W1), Times::Date);
}

/// `bars` hourly closes a day's rotation is asked of, each `close` of its
/// place.
fn closes(bars: usize, close: impl Fn(f64) -> f64) -> Vec<Close> {
    (0..bars)
        .map(|at| (at as i64 * HOUR, close(at as f64)))
        .collect()
}

const DAY_IN_HOURS: Reach = Reach { bars: 24, back: 6 };

#[test]
fn a_market_is_placed_by_its_strength_and_its_change() {
    let reach = DAY_IN_HOURS;
    let needed = reach.needed();
    assert_eq!(needed, 54);
    let benchmark = closes(needed, |at| 100.0 + at.sin());
    // Its price is the benchmark's times what it outperformed by.
    let of = |ratio: fn(f64) -> f64| {
        let market: Vec<Close> = benchmark
            .iter()
            .enumerate()
            .map(|(at, (time, close))| (*time, close * ratio(at as f64)))
            .collect();
        let tail = rotation::tail(&market, &benchmark, reach).expect("enough bars");
        assert_eq!(tail.len(), TAIL);
        tail[TAIL - 1]
    };
    // Outperforms ever faster; still ahead, by less and less; falls ever
    // faster; fell, and is catching up.
    let ahead = of(|at| 1.0 + 0.0001 * at * at);
    let fading = of(|at| 1.0 + 0.1 * (at / 34.0).min(1.0));
    assert_eq!(Corner::of(ahead), Corner::Leading);
    assert_eq!(Corner::of(fading), Corner::Weakening);
    assert_eq!(Corner::of(of(|at| 1.0 - 0.0001 * at * at)), Corner::Lagging);
    let behind = of(|at| 1.0 - 0.1 * (at / 34.0).min(1.0));
    assert_eq!(Corner::of(behind), Corner::Improving);
    // Twice the benchmark's price at every bar, but for a quotient's last digit.
    assert_eq!(Corner::of((-1e-16, -2e-16)), Corner::Leading);

    // The figures themselves: the last ratio over the mean of the last 24,
    // and that less the same 6 bars before.
    let strength = |last: usize| {
        let ratio = |at: usize| 1.0 + 0.0001 * (at * at) as f64;
        let mean = (last - 23..=last).map(ratio).sum::<f64>() / 24.0;
        ratio(last) / mean - 1.0
    };
    assert!(near(ahead.0, strength(53)));
    assert!(near(ahead.1, strength(53) - strength(47)));

    // The benchmark against itself is where the axes cross, all along.
    let itself = rotation::tail(&benchmark, &benchmark, reach).unwrap();
    assert!(
        itself
            .iter()
            .all(|(x, y)| near(*x + 1.0, 1.0) && near(*y + 1.0, 1.0))
    );
    // A tail starts a range ago.
    let market = closes(needed, |at| 100.0 + at * at);
    let tail = rotation::tail(&market, &closes(needed, |_| 100.0), reach).unwrap();
    let ratio = |at: usize| 1.0 + (at * at) as f64 / 100.0;
    let mean = (6..=29).map(ratio).sum::<f64>() / 24.0;
    assert!(near(tail[0].0, ratio(29) / mean - 1.0));

    // A bar one of the two has no close at counts for neither: with one
    // missing there are too few, with one more before them enough.
    let mut holed = market;
    holed.remove(20);
    assert_eq!(rotation::tail(&holed, &benchmark, reach), None);
    let longer = closes(needed + 1, |at| 100.0 + at.sin());
    let mut holed = closes(needed + 1, |at| 100.0 + at * at);
    holed.remove(20);
    assert!(rotation::tail(&holed, &longer, reach).is_some());
    assert_eq!(rotation::tail(&[], &benchmark, reach), None);
}

#[test]
fn a_feeds_first_history_holds_every_rotation() {
    let turned = RelativePerformanceSettings::default().with_view(Compared::Rotation);
    for (days, timeframe) in [
        (1, Timeframe::H1),
        (3, Timeframe::H1),
        (4, Timeframe::H4),
        (21, Timeframe::H4),
        (22, Timeframe::D1),
        (180, Timeframe::D1),
        (181, Timeframe::W1),
    ] {
        let custom = turned.clone().with_range(Range::Custom).with_days(days);
        assert_eq!(custom.timeframe(), timeframe, "{days} days");
    }
    for days in DAYS {
        let timeframe = rotation::timeframe_for(days);
        let reach = Reach::of(f64::from(days) * DAY, timeframe.seconds());
        assert!(
            reach.needed() < timeframe.lookback() as usize,
            "{days} days"
        );
    }
    assert_eq!(Reach::of(DAY, 3_600.0), DAY_IN_HOURS);
}

#[test]
fn a_rotation_says_which_market_it_cannot_place() {
    let markets = ["BTC", "ETH", "SOL", "DOGE"].map(|base| market("bybit", base));
    let watched: Vec<Watched> = markets.iter().map(Watched::of).collect();
    let tints: Vec<Tint> = (0..4).map(Tint::Palette).collect();
    let held = |closes: Vec<Close>| Loaded {
        closes,
        supported: true,
        loading: false,
    };
    let rotation = |loaded: &[Loaded]| {
        let turned = Turned {
            benchmark: 0,
            reach: DAY_IN_HOURS,
        };
        let since = (30 * HOUR) as f64;
        Chart::turned(&watched, &tints, loaded, Timeframe::H1, turned, since)
    };
    let flat = || held(closes(54, |_| 100.0));
    let ahead = || held(closes(54, |at| 100.0 + at * at));

    // The third began trading too late, the fourth has answered nothing.
    let young = held(closes(54, |at| 100.0 + at).split_off(20));
    let chart = rotation(&[flat(), ahead(), young.clone()]);
    let standing: Vec<Standing> = chart.lines.iter().map(|line| line.standing).collect();
    assert_eq!(
        standing,
        [
            Standing::Ready,
            Standing::Ready,
            Standing::Short,
            Standing::Loading
        ]
    );
    assert_eq!(chart.status(), "");
    assert_eq!(
        chart.notice().as_deref(),
        Some(
            "Rotation over this range takes 54 1h candles, more than there are for Bybit SOL/USDT."
        )
    );
    assert_eq!(
        chart.waiting().as_deref(),
        Some("Loading candles for Bybit DOGE/USDT…")
    );
    // The benchmark and the market that has a place are drawn, that one
    // with its tail.
    let figure = view::figure(&chart, true);
    let [Layer::Dots(dots)] = &figure.layers[..] else {
        panic!("one layer of dots");
    };
    let names: Vec<_> = dots.iter().map(|dot| dot.name.as_deref()).collect();
    assert_eq!(names, [Some("BTC"), Some("ETH")]);
    assert_eq!((dots[0].x, dots[0].y, dots[0].tail.len()), (0.0, 0.0, 0));
    assert_eq!(dots[1].tail.len(), TAIL - 1);

    // One whose last candle is from before the range is not placed as if
    // that were now.
    let stopped = held(closes(29, |_| 100.0));
    let chart = rotation(&[flat(), ahead(), stopped]);
    assert_eq!(chart.lines[2].standing, Standing::Unavailable);

    // The benchmark alone is no rotation, and without it there is none.
    let done = |benchmark: Loaded, others: Loaded| {
        let chart = rotation(&[benchmark, others.clone(), others.clone(), others]);
        let empty = matches!(&view::figure(&chart, true).layers[..], [Layer::Dots(dots)] if dots.is_empty());
        (chart.status(), empty)
    };
    assert_eq!(done(flat(), young.clone()), (TOO_FEW, true));
    assert_eq!(done(young, ahead()), (NO_BENCHMARK, true));
    let loading = Loaded {
        closes: Vec::new(),
        supported: true,
        loading: true,
    };
    assert_eq!(done(loading, ahead()), (LOADING, true));
}

#[test]
fn a_benchmark_is_one_of_the_markets_and_a_saved_tab_opens_on_lines() {
    let saved = |settings: &RelativePerformanceSettings| serde_json::to_value(settings).unwrap();
    // A tab saved before there was a rotation.
    let before = json!({ "range": "1m", "lineLinks": ["green"], "showGrid": false });
    let read = RelativePerformanceSettings::from(before.clone());
    assert_eq!(read.view(), Compared::Lines);
    assert_eq!(read.timeframe(), Timeframe::H4);
    assert_eq!(saved(&read), before);

    // The first BTC market, else the first.
    let (btc, eth, sol) = (
        market("bybit", "BTC"),
        market("bybit", "ETH"),
        market("bybit", "SOL"),
    );
    let of = |markets: &[&MarketSelection]| {
        let markets = markets.iter().map(|market| (*market).clone()).collect();
        RelativePerformanceSettings::default().with_markets(markets)
    };
    assert_eq!(of(&[&eth, &sol, &btc]).benchmark(), 2);
    assert_eq!(of(&[&eth, &sol]).benchmark(), 0);

    // Another is saved, and read back; the usual one is not.
    let turned = of(&[&btc, &eth, &sol])
        .with_view(Compared::Rotation)
        .with_benchmark(&sol.identity());
    assert_eq!(turned.benchmark(), 2);
    assert_eq!(
        saved(&turned),
        json!({ "view": "rotation", "benchmark": sol })
    );
    assert_eq!(RelativePerformanceSettings::from(saved(&turned)), turned);
    let usual = turned.clone().with_benchmark(&btc.identity());
    assert_eq!(saved(&usual), json!({ "view": "rotation" }));
    // Taken out, it is the usual one again, and stays that.
    let without = turned.clone().without(&sol.identity()).unwrap();
    assert_eq!(without.benchmark(), 0);
    assert_eq!(without.adding(sol).unwrap().benchmark(), 0);
    // One that is not compared is none, and so is what cannot be read.
    let doge = market("bybit", "DOGE");
    assert_eq!(turned.clone().with_benchmark(&doge.identity()), turned);
    for damaged in [json!(doge), json!("SOL"), json!(null)] {
        let read = RelativePerformanceSettings::from(json!({ "benchmark": damaged, "view": 3 }));
        assert_eq!(read, RelativePerformanceSettings::default());
    }
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Relative Performance of its default markets, with
/// its data services as the shell provides them.
#[component]
fn Harness() -> impl IntoElement {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::RelativePerformance);
    let workspace = signal(saved);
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

/// The price the stubbed BTC closes its `slot`th bar at: up and down, and
/// never flat.
fn stub_price(slot: i64) -> f64 {
    let at = slot as f64;
    1_000.0 + 100.0 * (at * 0.37).sin() + 37.0 * (at * 1.3).sin()
}

/// A request's JSON body.
fn body(request: &HttpRequest) -> Value {
    match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// Answers `fetchOHLCV` with the bars of the range and timeframe asked
/// for, at most a thousand from its start, as Ferris does for Bybit. ETH
/// is twice BTC's price, so it makes exactly what BTC makes, and SOL its
/// reciprocal.
fn stub_candles(request: HttpRequest, reply: StubReply) {
    let body = body(&request);
    let step = body["timeframe"]
        .as_str()
        .and_then(Timeframe::parse)
        .map_or(60_000, |timeframe| timeframe.seconds() as i64 * 1_000);
    let symbol = body["symbol"].as_str().unwrap_or_default();
    let ms = |name: &str| body[name].as_i64().unwrap_or(0);
    let first = (ms("since") + step - 1).div_euclid(step);
    let rows: Vec<Value> = (first..=ms("until").div_euclid(step))
        .take(1_000)
        .map(|slot| {
            let btc = stub_price(slot);
            let close = match symbol.split('/').next() {
                Some("ETH") => btc * 2.0,
                Some("SOL") => 1_000_000.0 / btc,
                _ => btc,
            };
            json!([slot * step, close, close, close, close, 1.0])
        })
        .collect();
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&rows).expect("rows are JSON");
    reply.send(response);
}

/// What the label of the line named `name` says its market made, if it
/// shows.
fn change(texts: &[&str], name: &str) -> Option<String> {
    texts
        .iter()
        .filter_map(|text| text.strip_prefix(name)?.strip_prefix(' '))
        .find(|change| change.ends_with('%'))
        .map(str::to_owned)
}

#[test]
fn the_widget_plots_its_markets_and_follows_its_range() {
    let network = Arc::new(StubNetwork::new([(
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(stub_candles)),
    )]));
    // The candles asked for, as their request bodies.
    let asked = {
        let network = network.clone();
        move |timeframe: &str| -> Vec<Value> {
            let requests = network.requests().into_iter();
            requests
                .filter(|request| request.url.ends_with("/v1/fetchOHLCV"))
                .map(|request| body(&request))
                .filter(|body| body["timeframe"] == timeframe)
                .collect()
        }
    };
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // A week of the three default markets, in hourly candles: each line
    // has its label, its market's name and what it made.
    let labelled =
        |texts: &[&str], names: &[&str]| names.iter().all(|name| change(texts, name).is_some());
    app.wait_until("the labels", WAIT, |screen| {
        labelled(&screen.texts(), &["BTC", "ETH", "SOL"])
    })
    .unwrap();
    assert!(app.shows("% change") && app.shows("1h candles"));
    assert!(!app.shows(LOADING));
    let hourly = asked("1h");
    for symbol in ["BTC/USDT:USDT", "ETH/USDT:USDT", "SOL/USDT:USDT"] {
        assert!(
            hourly.iter().any(|body| body["symbol"] == symbol),
            "{symbol}"
        );
    }
    assert!(asked("5m").is_empty());
    // ETH is BTC's price twice over: it made what BTC made, to the digit.
    let texts = app.screen().texts();
    assert_eq!(change(&texts, "BTC"), change(&texts, "ETH"));

    // Another range is other candles: a day's are five minutes long.
    app.press("label:Range 1D").unwrap();
    app.wait_for("5m candles").unwrap();
    app.wait_until("a day's candles", WAIT, |_| asked("5m").len() >= 3)
        .unwrap();
    app.wait_until("the labels again", WAIT, |screen| {
        labelled(&screen.texts(), &["BTC", "ETH", "SOL"])
    })
    .unwrap();

    // The settings panel lists the markets; × takes one out, down to two.
    app.press("Widget settings").unwrap();
    app.wait_for("id:relative-performance-settings").unwrap();
    assert!(app.shows("3 of 10"));
    app.press("label:Remove Bybit SOL/USDT PERP USDT-M")
        .unwrap();
    app.wait_for("2 of 10").unwrap();
    app.wait_until("two lines", WAIT, |screen| {
        let texts = screen.texts();
        labelled(&texts, &["BTC", "ETH"]) && change(&texts, "SOL").is_none()
    })
    .unwrap();

    // Turned by the badge, it asks for the candles of a rotation, twice the
    // range of them and more, and places the market against the benchmark.
    app.press("Widget settings").unwrap();
    app.press("id:relative-performance-view").unwrap();
    app.wait_for("id:relative-performance-view-menu").unwrap();
    app.press("id:relative-performance-view-rotation").unwrap();
    app.wait_until("the rotation", WAIT, |screen| {
        screen
            .matches("label:Rotation against BTC: ETH Leading")
            .unwrap()
    })
    .unwrap();
    assert!(app.shows("1h candles"));
    // The benchmark is where the axes cross, in the middle, and ETH, whose
    // ratio never moves, lies on it.
    app.hover("id:relative-performance-xy").unwrap();
    app.wait_for("BTC · Benchmark").unwrap();

    // The panel has the benchmark's row now, until lines show again.
    app.press("Widget settings").unwrap();
    app.wait_for("Benchmark").unwrap();
    app.press("id:relative-performance-view").unwrap();
    app.wait_for("id:relative-performance-view-menu").unwrap();
    app.press("id:relative-performance-view-lines").unwrap();
    app.wait_until("lines again", WAIT, |screen| {
        let texts = screen.texts();
        labelled(&texts, &["BTC", "ETH"]) && !texts.contains(&"Benchmark")
    })
    .unwrap();
}
