//! What the kinds of indicator compute, held against values worked out
//! apart from Lattice, and what is theirs beside it: how they are saved,
//! drawn and said.

use std::rc::Rc;

use nsh_core::prelude::*;
use serde_json::json;

use super::{
    Computed, Expiry, Group, Hue, Implied, Indicator, Ink, Input, Interest, Kind, Line, Note,
    Outside, Over, Placement, Said, beside, cone, layer, paint, profile, said, scales, tags,
};
use crate::{
    data::ferris::{
        Candle, History, HistoryInterval, HistoryPoint, Metric, Past,
        oi_profile::{Profile, ProfileRow},
        options::OptionsChain,
    },
    link::LinkColor,
    widgets::{
        chart::{ChartSettings, implied},
        common::{
            books::testing::{Record, same},
            plot::{Mode, Pane, Scene, Viewport},
        },
    },
};

/// `bars` a minute long, as a chart of one market gives them.
pub(crate) fn minutes(bars: &[Candle]) -> Over<'_> {
    const OUTSIDE: &Outside = &Outside {
        pasts: Vec::new(),
        implied: None,
        interest: None,
        now: None,
    };
    Over {
        bars,
        step: Some(60.0),
        ticks: false,
        pair: false,
        outside: OUTSIDE,
    }
}

/// `indicators` over `bars` a minute long.
pub(crate) fn charted(indicators: &[Indicator], bars: &[Candle]) -> Computed {
    Computed::of(indicators, &minutes(bars))
}

/// `indicators` over a tick chart's points.
pub(crate) fn ticked(indicators: &[Indicator], ticks: &[Candle]) -> Computed {
    let over = Over {
        step: None,
        ticks: true,
        ..minutes(ticks)
    };
    Computed::of(indicators, &over)
}

impl Indicator {
    /// Its lines over `bars` a minute long.
    pub(crate) fn lines(&self, bars: &[Candle]) -> Vec<Line> {
        self.over(&minutes(bars)).lines
    }

    /// What it says about them.
    pub(crate) fn note(&self, bars: &[Candle]) -> Option<Note> {
        self.over(&minutes(bars)).note
    }
}

/// An hour, and a day, in seconds.
const HOUR: f64 = 3_600.0;
const DAY: f64 = 86_400.0;

/// Twelve bars that rise, fall, rise further and fall again: each one's
/// open, high, low and close, and what traded in it.
const BARS: [(f64, f64, f64, f64, f64); 12] = [
    (10.0, 12.0, 9.0, 11.0, 5.0),
    (11.0, 13.0, 10.0, 12.0, 7.0),
    (12.0, 14.0, 11.0, 13.0, 4.0),
    (13.0, 13.5, 10.0, 10.5, 9.0),
    (10.5, 11.0, 8.0, 8.5, 12.0),
    (8.5, 10.0, 8.0, 9.5, 6.0),
    (9.5, 12.0, 9.0, 11.5, 8.0),
    (11.5, 15.0, 11.0, 14.5, 15.0),
    (14.5, 16.0, 14.0, 14.5, 10.0),
    (14.5, 15.0, 12.0, 12.5, 11.0),
    (12.5, 13.0, 11.0, 11.5, 3.0),
    (11.5, 14.0, 11.5, 13.5, 9.0),
];

/// [`BARS`] an hour each, from time 0.
fn hours() -> Vec<Candle> {
    let bars = BARS.iter().enumerate();
    bars.map(|(at, &(open, high, low, close, volume))| Candle {
        time: at as f64 * HOUR,
        open,
        high,
        low,
        close,
        volume: Some(volume),
    })
    .collect()
}

/// `bars` an hour each.
fn hourly(bars: &[Candle]) -> Over<'_> {
    Over {
        step: Some(HOUR),
        ..minutes(bars)
    }
}

impl Said {
    /// All it says.
    pub(crate) fn text(&self) -> String {
        let texts: Vec<&str> = self.0.iter().map(|(text, _)| text.as_str()).collect();
        texts.join("  ")
    }

    /// The side its first value is on, where it is in a bar's color.
    pub(crate) fn rising(&self) -> Option<bool> {
        match self.0.first()?.1 {
            Hue::Rises(rising) => Some(rising),
            Hue::Of(_) | Hue::Muted => None,
        }
    }
}

/// A `kind` computed with `inputs`.
fn made(kind: Kind, inputs: &[f64]) -> Indicator {
    let inputs = inputs.iter().enumerate();
    inputs.fold(Indicator::new(kind, &[]), |indicator, (at, value)| {
        indicator.with_input(at, *value)
    })
}

/// Holds `line` against `values`, the first of them bar `first`'s, with no
/// value before it.
#[track_caller]
fn holds(line: &Line, first: usize, values: &[f64]) {
    assert!((0..first).all(|bar| line.at(bar).is_none()), "{line:?}");
    assert_eq!(line.end(), first + values.len());
    for (bar, value) in (first..).zip(values) {
        let got = line.at(bar).unwrap_or(f64::NAN);
        assert!((got - value).abs() < 1e-6, "bar {bar}: {got} for {value}");
    }
}

/// Holds the only line of a `kind` computed with `inputs` over [`BARS`]
/// against `values`, the first of them bar `first`'s.
#[track_caller]
fn computes(kind: Kind, inputs: &[f64], first: usize, values: &[f64]) {
    let bars = hours();
    let output = made(kind, inputs).over(&hourly(&bars));
    assert_eq!(output.lines.len(), 1);
    assert!(output.columns.is_none());
    holds(&output.lines[0], first, values);
}

// The values the kinds are held against come from a separate script that
// works each bar out from its formula's own definition (no running sums),
// but for the parabolic stop's and the pivots', which are worked out by
// hand.

#[test]
fn a_convergence_divergence_has_its_signal_and_columns() {
    let bars = hours();
    let macd = made(Kind::Macd, &[2.0, 4.0, 3.0]);
    let output = macd.over(&hourly(&bars));
    let [line, signal] = &output.lines[..] else {
        panic!("two lines: {output:?}");
    };
    holds(
        line,
        3,
        &[
            -0.458333333,
            -0.986111111,
            -0.562037037,
            0.205987654,
            1.104662551,
            0.98982085,
            0.16956695,
            -0.30636835,
            0.21347615,
        ],
    );
    holds(
        signal,
        5,
        &[
            -0.66882716,
            -0.231419753,
            0.436621399,
            0.713221125,
            0.441394037,
            0.067512844,
            0.140494497,
        ],
    );
    let columns = output.columns.expect("its columns");
    let apart = [
        0.106790123,
        0.437407407,
        0.668041152,
        0.276599726,
        -0.271827087,
        -0.373881194,
        0.072981653,
    ];
    assert!((0..5).all(|bar| columns.of(bar..bar + 1).is_none()));
    for (bar, value) in (5..).zip(apart) {
        let got = columns.of(bar..bar + 1).expect("a column");
        assert!((got - value).abs() < 1e-6, "bar {bar}: {got} for {value}");
    }
    // A fast average longer than the slow one is the same upside down.
    let over = made(Kind::Macd, &[4.0, 2.0, 3.0]).over(&hourly(&bars));
    assert_eq!(over.lines[0].at(4), line.at(4).map(|value| -value));
    // Too few bars have none.
    let few = macd.over(&hourly(&bars[..3]));
    assert!(few.lines.iter().all(|line| line.end() == 0));
}

#[test]
fn a_true_range_is_averaged_as_wilder_did() {
    let ranges = [
        3.0,
        3.166666667,
        3.111111111,
        2.740740741,
        2.827160494,
        3.218106996,
        2.812071331,
        2.87471422,
        2.583142814,
        2.555428542,
    ];
    computes(Kind::Atr, &[3.0], 2, &ranges);
}

#[test]
fn a_directional_index_has_both_directions() {
    let bars = hours();
    let lines = made(Kind::Adx, &[3.0]).over(&hourly(&bars)).lines;
    let [index, up, down] = &lines[..] else {
        panic!("three lines: {lines:?}");
    };
    holds(
        index,
        5,
        &[
            33.333333333,
            34.640522876,
            46.881899665,
            57.08280265,
            40.770457215,
            32.633971097,
            26.141911727,
        ],
    );
    holds(
        up,
        3,
        &[
            21.052631579,
            14.285714286,
            10.810810811,
            30.56768559,
            48.976982097,
            49.219512195,
            32.097979959,
            23.814019353,
            29.092318856,
        ],
    );
    holds(
        down,
        3,
        &[
            10.526315789,
            28.571428571,
            21.621621622,
            13.973799127,
            8.184143223,
            6.243902439,
            27.262605376,
            33.130752891,
            22.326709544,
        ],
    );
    assert_eq!(
        (up.rising_at(5), down.rising_at(5)),
        (Some(true), Some(false))
    );

    // Bars that never moved have no direction, and an index of nothing
    // that later bars are still averaged with.
    let mut still = vec![bars[0]; 8];
    for bar in &mut still {
        (bar.open, bar.high, bar.low, bar.close) = (5.0, 5.0, 5.0, 5.0);
    }
    let lines = made(Kind::Adx, &[3.0]).over(&hourly(&still)).lines;
    assert_eq!((lines[0].at(7), lines[1].at(7)), (Some(0.0), None));
    // Fewer bars than there are changes to average.
    assert!(
        made(Kind::Adx, &[3.0])
            .lines(&bars[..1])
            .iter()
            .all(|line| line.end() == 0)
    );
    assert!(
        made(Kind::Adx, &[3.0])
            .lines(&[])
            .iter()
            .all(|line| line.end() == 0)
    );
}

#[test]
fn stochastics_are_where_the_newest_is_in_its_range() {
    let bars = hours();
    let lines = made(Kind::Stoch, &[4.0, 2.0, 3.0])
        .over(&hourly(&bars))
        .lines;
    holds(
        &lines[0],
        4,
        &[
            19.166666667,
            16.666666667,
            44.318181818,
            78.246753247,
            87.053571429,
            65.625,
            30.0,
            30.0,
        ],
    );
    holds(
        &lines[1],
        6,
        &[
            26.717171717,
            46.410533911,
            69.872835498,
            76.975108225,
            60.892857143,
            41.875,
        ],
    );
    let lines = made(Kind::StochRsi, &[3.0, 3.0, 2.0, 2.0])
        .over(&hourly(&bars))
        .lines;
    holds(&lines[0], 6, &[97.596153846, 100.0, 100.0, 50.0, 0.0, 50.0]);
    holds(&lines[1], 7, &[98.798076923, 100.0, 75.0, 25.0, 25.0]);

    // Bars that never left a price are nowhere in a range: no value, and
    // not the bottom. The rounding of an index that stays where it is (the
    // closes stopped at bar 6) is no range either.
    let mut stopped = [bars.clone(), vec![bars[11]; 60]].concat();
    for bar in &mut stopped[7..] {
        (bar.open, bar.high, bar.low, bar.close) = (11.5, 11.5, 11.5, 11.5);
    }
    let stoch = made(Kind::Stoch, &[4.0]).lines(&stopped);
    assert!(stoch[0].at(9).is_some() && stoch[0].at(10).is_none());
    let index = made(Kind::StochRsi, &[3.0, 3.0, 1.0, 1.0]).lines(&stopped);
    assert!((9..stopped.len()).all(|bar| index[0].at(bar).is_none()));
}

#[test]
fn a_channel_index_is_the_distance_from_the_mean() {
    let readings = [
        -28.571428571,
        -133.333333333,
        -66.666666667,
        49.275362319,
        125.925925926,
        88.0,
        4.938271605,
        -120.0,
        -17.094017094,
    ];
    computes(Kind::Cci, &[4.0], 3, &readings);
    let still = vec![
        Candle {
            high: 0.1,
            low: 0.1,
            close: 0.1,
            ..hours()[0]
        };
        9
    ];
    assert!((0..9).all(|bar| made(Kind::Cci, &[7.0]).lines(&still)[0].at(bar).is_none()));
}

#[test]
fn a_rate_of_change_is_against_an_earlier_close() {
    let changes = [
        -4.545454545,
        -29.166666667,
        -26.923076923,
        9.523809524,
        70.588235294,
        52.631578947,
        8.695652174,
        -20.689655172,
        -6.896551724,
    ];
    computes(Kind::Roc, &[3.0], 3, &changes);
}

#[test]
fn money_flows_weigh_what_traded() {
    let index = [
        56.472261735,
        19.289340102,
        0.0,
        44.06779661,
        100.0,
        100.0,
        70.780094149,
        45.131845842,
        39.349775785,
    ];
    computes(Kind::Mfi, &[3.0], 3, &index);
    let flow = [
        0.333333333,
        -0.138095238,
        -0.523809524,
        -0.423280423,
        0.012820513,
        0.675287356,
        0.351010101,
        -0.030092593,
        -0.576388889,
        -0.149275362,
    ];
    computes(Kind::Cmf, &[3.0], 2, &flow);
    // A bar of one price counts nothing of its volume, which is still
    // among what traded.
    let mut bars = hours();
    (bars[1].high, bars[1].low) = (12.0, 12.0);
    let flow = made(Kind::Cmf, &[3.0]).lines(&bars);
    holds(&flow[0].clone().shifted(-2), 0, &{
        let mut values = vec![(1.0 / 3.0 * 5.0 + 1.0 / 3.0 * 4.0) / 16.0];
        values.push((1.0 / 3.0 * 4.0 - 2.5 / 3.5 * 9.0) / 20.0);
        values.extend((4..12).map(|bar| flow[0].at(bar).unwrap()));
        values
    });
}

#[test]
fn on_balance_volume_adds_up_from_the_oldest_bar() {
    let sums = [
        0.0, 7.0, 11.0, 2.0, -10.0, -4.0, 4.0, 19.0, 19.0, 8.0, 5.0, 14.0,
    ];
    computes(Kind::Obv, &[], 0, &sums);
    let bars = hours();
    assert_eq!(
        made(Kind::Obv, &[]).note(&bars[3..]),
        Some(Note::From(3.0 * HOUR))
    );
}

#[test]
fn a_realized_volatility_is_a_years_by_the_bars_length() {
    let volatility = [
        1605.777354711,
        1580.533692116,
        1749.033528781,
        1993.88005561,
        574.06040555,
        1158.299461251,
        1793.544786716,
        696.333512514,
        1523.450660808,
    ];
    computes(Kind::Rv, &[3.0], 3, &volatility);
    // The same bars a day long moved as much in a day as in an hour: a
    // year's is the square root of 24 less.
    let bars = hours();
    let days = Over {
        step: Some(DAY),
        ..hourly(&bars)
    };
    let daily = made(Kind::Rv, &[3.0]).over(&days).lines;
    let got = daily[0].at(11).unwrap();
    assert!((got - 1523.450660808 / 24f64.sqrt()).abs() < 1e-6);
    // Ticks are no length of time apart.
    let rv = made(Kind::Rv, &[3.0]);
    let computed = ticked(std::slice::from_ref(&rv), &bars);
    assert_eq!(
        computed.note_of(0, &rv),
        Some(Note::Says("No volatility on a tick chart"))
    );
    assert!(computed.is_blank());
}

#[test]
fn a_bandwidth_is_the_bands_over_their_basis() {
    let widths = [
        33.037186012,
        61.657545301,
        64.477533302,
        44.72135955,
        83.31955809,
        67.882250994,
        39.2162447,
        39.2162447,
        34.401045808,
    ];
    computes(Kind::Bbw, &[4.0, 2.0], 3, &widths);
}

#[test]
fn weighted_averages_weigh_by_age_and_by_volume() {
    let aged = [
        12.333333333,
        11.583333333,
        9.916666667,
        9.333333333,
        10.333333333,
        12.666666667,
        14.0,
        13.5,
        12.333333333,
        12.666666667,
    ];
    computes(Kind::Wma, &[3.0], 2, &aged);
    let traded = [
        11.9375,
        11.525,
        9.94,
        9.388888889,
        9.653846154,
        12.637931034,
        13.772727273,
        13.888888889,
        13.208333333,
        12.760869565,
    ];
    computes(Kind::Vwma, &[3.0], 2, &traded);
}

#[test]
fn a_parabolic_stop_follows_the_bars_and_turns() {
    // Rising from the first low, 9, with a tenth of the way to the highest
    // price a bar. Bar 4 reaches it: it goes to the highest, 14, and
    // follows down (bar 5 no lower than bar 3's high, 13.5); bar 7 reaches
    // it again, and so does bar 10.
    let stops = [
        9.0, 9.0, 10.0, 14.0, 13.5, 12.95, 8.0, 8.7, 10.16, 16.0, 15.5,
    ];
    computes(Kind::Psar, &[0.1, 0.1, 0.3], 1, &stops);
    let bars = hours();
    assert!(made(Kind::Psar, &[]).lines(&bars)[0].is_dotted());
    assert_eq!(made(Kind::Psar, &[]).lines(&bars[..1])[0].end(), 0);
}

/// Six-hour bars at `times`, all from 100 to 101 but for those `reached`
/// says, by their numbers: its high, low and close.
fn quarters(times: &[f64], reached: &[(usize, f64, f64, f64)]) -> Vec<Candle> {
    let bar = |(at, time): (usize, &f64)| {
        let (_, high, low, close) = reached
            .iter()
            .copied()
            .find(|(bar, ..)| *bar == at)
            .unwrap_or((at, 101.0, 100.0, 100.0));
        Candle {
            time: *time,
            open: 100.0,
            high,
            low,
            close,
            volume: None,
        }
    };
    times.iter().enumerate().map(bar).collect()
}

/// `bars` six hours each.
fn six_hourly(bars: &[Candle]) -> Over<'_> {
    Over {
        step: Some(6.0 * HOUR),
        ..minutes(bars)
    }
}

#[test]
fn pivots_are_the_last_full_periods_levels() {
    // Half of day 0, all of day 1 (from 90 to 120, closing at 105) and half
    // of day 2.
    let times: Vec<f64> = (2..10).map(|at| f64::from(at) * 6.0 * HOUR).collect();
    let bars = quarters(
        &times,
        &[
            (3, 120.0, 100.0, 110.0),
            (4, 110.0, 90.0, 95.0),
            (5, 106.0, 95.0, 105.0),
        ],
    );
    let levels = |method: f64| -> Vec<(&str, f64)> {
        let lines = made(Kind::Pivots, &[0.0, method])
            .over(&six_hourly(&bars))
            .lines;
        // None on day 1: the chart holds only half of the day before.
        assert!(
            lines
                .iter()
                .all(|line| (0..6).all(|bar| line.at(bar).is_none()))
        );
        assert!(
            lines
                .iter()
                .all(|line| line.at(6) == line.at(7) && line.restarts(5, 6))
        );
        let named = lines
            .iter()
            .map(|line| (line.name().unwrap(), line.at(7).unwrap()));
        named.collect()
    };
    let near = |got: Vec<(&str, f64)>, wanted: &[(&str, f64)]| {
        assert_eq!(got.len(), wanted.len());
        for (got, wanted) in got.iter().zip(wanted) {
            assert!(
                got.0 == wanted.0 && (got.1 - wanted.1).abs() < 1e-9,
                "{got:?} for {wanted:?}"
            );
        }
    };
    near(
        levels(0.0),
        &[
            ("P", 105.0),
            ("R1", 120.0),
            ("S1", 90.0),
            ("R2", 135.0),
            ("S2", 75.0),
            ("R3", 150.0),
            ("S3", 60.0),
        ],
    );
    near(
        levels(1.0),
        &[
            ("P", 105.0),
            ("R1", 116.46),
            ("S1", 93.54),
            ("R2", 123.54),
            ("S2", 86.46),
            ("R3", 135.0),
            ("S3", 75.0),
        ],
    );
    near(
        levels(2.0),
        &[
            ("P", 105.0),
            ("R1", 107.75),
            ("S1", 102.25),
            ("R2", 110.5),
            ("S2", 99.5),
            ("R3", 113.25),
            ("S3", 96.75),
            ("R4", 121.5),
            ("S4", 88.5),
        ],
    );

    // The bars' fitted prices make room for P alone.
    let pivots = made(Kind::Pivots, &[]);
    let computed = Computed::of(std::slice::from_ref(&pivots), &six_hourly(&bars));
    assert_eq!(computed.reach(0, 8), Some((105.0, 105.0)));
    assert_eq!((computed.note_of(0, &pivots), computed.wants()), (None, 0));
}

#[test]
fn pivots_say_what_they_lack_and_ask_for_it() {
    let day = made(Kind::Pivots, &[]);
    let quarter = 6.0 * HOUR;
    // Half of day 0 and a bar of day 1: the two bars before are asked for.
    let times = [2.0, 3.0, 4.0].map(|at| at * quarter);
    let bars = quarters(&times, &[]);
    let output = day.over(&six_hourly(&bars));
    let unloaded = Some(Note::Says("Last full day not loaded: scroll back"));
    assert_eq!((output.note, output.wants), (unloaded.clone(), 2));
    // From midnight on it is a full day.
    let times = [0.0, 1.0, 2.0, 3.0, 4.0].map(|at| at * quarter);
    let output = day.over(&six_hourly(&quarters(&times, &[])));
    assert!(output.note.is_none() && output.lines[0].at(4).is_some());
    // A day the chart has no bar of gives no levels to the next.
    let times = [0.0, 1.0, 2.0, 3.0, 8.0].map(|at| at * quarter);
    let output = day.over(&six_hourly(&quarters(&times, &[])));
    assert!(output.lines[0].at(4).is_none() && output.note == unloaded && output.wants == 0);

    // A week starts on a Monday (1970-01-05 was one), a month on its first.
    let daily = |from: i32, to: i32| -> Vec<Candle> {
        let times: Vec<f64> = (from..to).map(|day| f64::from(day) * DAY).collect();
        quarters(&times, &[])
    };
    let days = |bars: &[Candle], indicator: &Indicator| {
        let over = Over {
            step: Some(DAY),
            ..minutes(bars)
        };
        let output = indicator.over(&over);
        let first = output
            .lines
            .first()
            .and_then(|line| (0..bars.len()).find(|bar| line.at(*bar).is_some()));
        (first, output.note, output.wants)
    };
    let week = made(Kind::Pivots, &[1.0]);
    assert_eq!(days(&daily(4, 13), &week), (Some(7), None, 0));
    let unloaded = Some(Note::Says("Last full week not loaded: scroll back"));
    assert_eq!(days(&daily(5, 13), &week), (None, unloaded, 1));
    let month = made(Kind::Pivots, &[2.0]);
    assert_eq!(days(&daily(0, 40), &month), (Some(31), None, 0));
    // Asked for from the first of February on March 10th (day 68).
    let unloaded = Some(Note::Says("Last full month not loaded: scroll back"));
    assert_eq!(days(&daily(59, 69), &month), (None, unloaded.clone(), 28));

    // A month of minutes is not asked for.
    let minute = quarters(&[68.0 * DAY], &[]);
    let output = month.over(&minutes(&minute));
    assert_eq!((output.note, output.wants), (unloaded, 0));
    // Bars as long as the day, and ticks, have none.
    let (_, note, _) = days(&daily(0, 9), &day);
    assert_eq!(note, Some(Note::Says("Needs bars shorter than a day")));
    let computed = ticked(std::slice::from_ref(&day), &minute);
    assert_eq!(
        computed.note_of(0, &day),
        Some(Note::Says("No pivots on a tick chart"))
    );
}

#[test]
fn what_weighs_volume_says_where_there_is_none_and_counts_nothing_for_it() {
    let bars = hours();
    let mut silent = bars.clone();
    for bar in &mut silent {
        bar.volume = None;
    }
    let pair = Over {
        pair: true,
        ..hourly(&bars)
    };
    for kind in [Kind::Obv, Kind::Mfi, Kind::Cmf, Kind::Vwma] {
        let indicator = made(kind, &[]);
        let none = Some(Note::Says("This market reports no volume"));
        assert_eq!(indicator.note(&silent), none, "{kind:?}");
        assert!(indicator.lines(&silent).is_empty());
        assert_eq!(
            indicator.over(&pair).note,
            Some(Note::Says("Not on a ratio or spread"))
        );
        // Before any bar there is nothing to say yet.
        assert_eq!(indicator.note(&[]), None);
    }
    // One bar without: what it is in has no value, and what it is not in
    // has the one it had.
    let mut some = bars.clone();
    some[5].volume = None;
    for (kind, without) in [
        (Kind::Vwma, 5..8),
        (Kind::Cmf, 5..8),
        (Kind::Mfi, 5..8),
        (Kind::Obv, 5..6),
    ] {
        let indicator = made(kind, &[3.0]);
        let (whole, line) = (indicator.lines(&bars), indicator.lines(&some));
        for bar in 3..12 {
            let got = line[0].at(bar);
            if without.contains(&bar) {
                assert_eq!(got, None, "{kind:?} at {bar}");
            } else if kind != Kind::Obv {
                assert_eq!(got, whole[0].at(bar), "{kind:?} at {bar}");
            }
        }
    }
    // A run in which nothing traded has no average.
    let mut idle = bars.clone();
    for bar in &mut idle[4..8] {
        bar.volume = Some(0.0);
    }
    let line = &made(Kind::Vwma, &[3.0]).lines(&idle)[0];
    assert!(line.at(5).is_some() && line.at(6).is_none() && line.at(7).is_none());
    assert_eq!(line.at(8), Some(14.5));
}

#[test]
fn all_kinds_are_saved_and_load_again_unchanged() {
    // An input is saved beside the indicator's own members: one named as
    // one of them would take its place.
    let own = ["type", "color", "hidden", "placement", "height", "from"];
    for kind in Kind::ALL {
        let mut ids: Vec<&str> = kind.inputs().iter().map(|input| input.id).collect();
        assert!(ids.iter().all(|id| !own.contains(id)), "{kind:?}");
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), kind.inputs().len(), "{kind:?}");
    }
    let mut ids = Kind::ALL.map(Kind::id).to_vec();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 37);
    assert!(
        Group::ALL
            .iter()
            .all(|group| Kind::ALL.iter().any(|kind| kind.group() == *group))
    );

    let round = |listed: Vec<Indicator>| {
        let settings = ChartSettings::default().with_indicators(listed);
        let value = serde_json::to_value(&settings).unwrap();
        // As a file has it.
        let read = ChartSettings::from(
            serde_json::from_str::<serde_json::Value>(&value.to_string()).unwrap(),
        );
        assert_eq!(read, settings);
        assert_eq!(serde_json::to_value(&read).unwrap(), value);
        value["indicators"].clone()
    };
    // As they start...
    let mut listed: Vec<Indicator> = Vec::new();
    for kind in Kind::ALL {
        let next = Indicator::new(kind, &listed);
        listed.push(next);
    }
    let saved = round(listed.clone());
    assert_eq!(saved.as_array().map(Vec::len), Some(37));
    // ...and with every input, the color, the eye and the place changed.
    let changed = listed.into_iter().map(|indicator| {
        let inputs = indicator.kind().inputs().iter().enumerate();
        let other = |input: &Input| input.values().nth(1).unwrap();
        let indicator = inputs.fold(indicator, |indicator, (at, input)| {
            indicator.with_input(at, other(input))
        });
        let place = match indicator.placement() {
            Placement::Over => Placement::Below,
            Placement::Below => Placement::Over,
        };
        indicator
            .with_color(LinkColor::Red)
            .with_hidden(true)
            .with_placement(place)
            .with_share(0.333)
            .with_anchor(1_700_000_040.0)
    });
    round(changed.collect());
    // Every step of a stop's inputs reads back as it was written.
    for step in Input::START.values() {
        round(vec![made(Kind::Psar, &[step, step])]);
    }

    let alone = |kind| round(vec![Indicator::new(kind, &[])])[0].clone();
    assert_eq!(
        [
            Kind::Macd,
            Kind::StochRsi,
            Kind::Psar,
            Kind::Pivots,
            Kind::Obv,
            Kind::Funding,
            Kind::Interest,
            Kind::Premium,
            Kind::Ratio,
            Kind::Margin,
            Kind::Liquidations,
        ]
        .map(alone),
        [
            json!({ "type": "macd", "fast": 12, "slow": 26, "signal": 9, "color": "yellow" }),
            json!({
                "type": "stochrsi", "rsi": 14, "length": 14, "smooth": 3, "signal": 3,
                "color": "yellow",
            }),
            json!({ "type": "psar", "start": 0.02, "step": 0.02, "most": 0.2, "color": "yellow" }),
            json!({ "type": "pivots", "period": "day", "method": "classic", "color": "yellow" }),
            json!({ "type": "obv", "color": "yellow" }),
            json!({ "type": "funding", "color": "yellow" }),
            json!({ "type": "oi", "unit": "coins", "show": "level", "color": "yellow" }),
            json!({ "type": "premium", "color": "yellow" }),
            json!({ "type": "lsr", "of": "all accounts", "color": "yellow" }),
            json!({ "type": "margin", "side": "longs", "color": "yellow" }),
            json!({ "type": "liquidations", "color": "yellow" }),
        ]
    );
    let titles = [Kind::Macd, Kind::Stoch, Kind::Psar, Kind::Pivots]
        .map(|kind| Indicator::new(kind, &[]).title());
    assert_eq!(
        titles,
        [
            "MACD 12 26 9",
            "Stoch 14 1 3",
            "SAR 0.02 0.02 0.2",
            "Pivots Day Classic"
        ]
    );
}

/// The colors the layer paints in, each told apart.
fn ink() -> Ink {
    let shade = |hue: f32| hsla(hue, 1.0, 0.5, 1.0);
    Ink {
        plain: [0.0, 0.1, 0.2, 0.3, 0.4].map(shade),
        quiet: [0.5, 0.6, 0.7, 0.8, 0.9].map(shade),
        rising: shade(0.45),
        falling: shade(0.95),
        rose: shade(0.25),
        fell: shade(0.75),
        guide: shade(0.15),
        filled_rising: shade(0.35),
        filled_falling: shade(0.85),
    }
}

/// A plot of all of `bars`, 120 by 100 points, with a pane 50 points tall
/// for each of `computed`'s that is drawn below.
fn shown(bars: &[Candle], computed: &Computed) -> Scene {
    let view = Viewport::showing(bars.len() as f64);
    let scene = Scene::build(bars, &view, Mode::Candles, 120.0, 100.0);
    let scales = scales(computed, &scene);
    let mut top = scene.height;
    let panes = scales.into_iter().map(|scale| {
        let pane = Pane {
            top,
            height: 50.0,
            scale,
        };
        top += 50.0;
        pane
    });
    scene.with_panes(panes.collect())
}

#[test]
fn columns_stand_on_nothing_either_way() {
    let bars = hours();
    let macd = made(Kind::Macd, &[2.0, 4.0, 3.0]);
    let computed = charted(std::slice::from_ref(&macd), &bars);
    let scene = shown(&bars, &computed);
    let pane = &scene.panes[0];
    let ink = ink();
    let record = Record::of(&paint(&scene, &scene.whole(), &computed, &ink).finish());
    // Seven of the bars have one: over the line of nothing in the rising
    // bars' color, under it in the falling ones', whichever way the bar
    // itself went.
    assert_eq!(record.boxes.len(), 7);
    let nothing = pane.y_of(0.0).unwrap() as f32;
    for (at, ([_, top, _, tall], color)) in record.boxes.iter().enumerate() {
        let under = at == 4 || at == 5;
        assert!(
            same(*color, if under { ink.fell } else { ink.rose }),
            "{at}"
        );
        let edge = if under { *top } else { top + tall };
        assert!((edge - nothing).abs() < 1e-3, "{at}");
    }
    // Its scale holds everything that shows, and its axis names values of
    // it, not the level it is read against, which is dashed.
    let range = pane.values().unwrap();
    assert!(range.low < -0.986 && range.high > 1.105);
    assert!(!pane.labels().iter().any(|(_, text)| text == "0.000"));
    assert_eq!(layer::levels(&scene, &computed), [nothing.round() + 0.5]);
    // Its row names what is not the kind's own line, at the newest bar.
    let row = said(&computed, 0, &macd, &scene, None).unwrap();
    // Each value is in its line's color, or its column's.
    let hues = [
        ("0.213", Hue::Of(LinkColor::Yellow)),
        ("Signal 0.140", Hue::Of(LinkColor::Blue)),
        ("Hist 0.0730", Hue::Rises(true)),
    ];
    assert_eq!(row.0, hues.map(|(text, hue)| (text.to_owned(), hue)));
    let row = said(&computed, 0, &macd, &scene, Some(45.0)).unwrap();
    assert_eq!(row.text(), "-0.986  Signal --  Hist --");
    let adx = made(Kind::Adx, &[3.0]);
    let computed = charted(std::slice::from_ref(&adx), &bars);
    let row = said(&computed, 0, &adx, &shown(&bars, &computed), None).unwrap();
    let hues: Vec<Hue> = row.0.iter().map(|(_, hue)| *hue).collect();
    assert_eq!(
        hues,
        [
            Hue::Of(LinkColor::Yellow),
            Hue::Rises(true),
            Hue::Rises(false)
        ]
    );
    // Lines of one color are one text, as they were.
    let bands = made(Kind::Bands, &[4.0]);
    let computed = charted(std::slice::from_ref(&bands), &bars);
    let row = said(&computed, 0, &bands, &shown(&bars, &computed), None).unwrap();
    assert_eq!(row.0.len(), 1);
}

#[test]
fn a_bucket_of_bars_has_its_last_level_and_the_sum_of_its_amounts() {
    let bars = hours();
    let macd = made(Kind::Macd, &[2.0, 4.0, 3.0]).over(&hourly(&bars));
    let columns = macd.columns.unwrap();
    assert_eq!(columns.of(4..8), columns.of(7..8));
    assert_eq!(columns.of(2..5), None);
    let mut some = bars.clone();
    some[1].volume = None;
    let volume = made(Kind::Volume, &[]).over(&hourly(&some));
    let columns = volume.columns.unwrap();
    assert_eq!((columns.of(0..3), columns.of(1..2)), (Some(9.0), None));
    assert_eq!(columns.of(3..3), None);
}

#[test]
fn a_dotted_line_is_a_dot_a_bar() {
    let bars = hours();
    let sar = made(Kind::Psar, &[0.1, 0.1, 0.3]);
    let computed = charted(std::slice::from_ref(&sar), &bars);
    let scene = shown(&bars, &computed);
    let ink = ink();
    let record = Record::of(&paint(&scene, &scene.whole(), &computed, &ink).finish());
    assert!(record.lines.is_empty());
    // One on each bar's middle, at its stop, where the plot's prices put
    // it.
    assert_eq!(record.boxes.len(), 11);
    let ([left, top, wide, tall], color) = record.boxes[0];
    assert!((left + wide / 2.0 - 15.0).abs() < 1e-3 && wide == tall);
    assert!((top + tall / 2.0 - scene.y_of(9.0) as f32).abs() < 1e-3);
    assert!(same(color, ink.plain[LinkColor::Yellow.index()]));
}

#[test]
fn levels_off_the_pane_are_not_drawn_over_the_bars() {
    // A trend index that never comes near 25 has the level in its scale; a
    // kind with bounds names its guides on the axis, one without does not.
    let bars: Vec<Candle> = (0..60)
        .map(|at| {
            let price = 100.0 + f64::from(at * 7 % 5);
            Candle {
                time: f64::from(at) * 60.0,
                open: price,
                high: price + 1.0,
                low: price - 1.0,
                close: price,
                volume: Some(1.0),
            }
        })
        .collect();
    // What shows a market's past has nothing to show here.
    let computed_ones = Kind::ALL.into_iter();
    let computed_ones = computed_ones.filter(|kind| kind.group() != Group::History);
    for kind in computed_ones {
        let indicator = Indicator::new(kind, &[]).with_placement(Placement::Below);
        let computed = charted(std::slice::from_ref(&indicator), &bars);
        let scene = shown(&bars, &computed);
        let levels = layer::levels(&scene, &computed);
        assert_eq!(
            levels.len(),
            kind.guides().len() + kind.lines().len(),
            "{kind:?}"
        );
        assert!(
            levels.iter().all(|y| (100.0..=151.0).contains(y)),
            "{kind:?}"
        );
        assert!(
            kind.guides().is_empty() || kind.bounds().is_some(),
            "{kind:?}"
        );
    }
}

#[test]
fn pivots_are_named_at_the_plots_edge_where_they_are_on_it() {
    let quarter = 6.0 * HOUR;
    let times: Vec<f64> = (0..8).map(|at| f64::from(at) * quarter).collect();
    let bars = quarters(&times, &[(1, 104.0, 97.0, 100.0)]);
    let pivots = Indicator::new(Kind::Pivots, &[]);
    let computed = Computed::of(std::slice::from_ref(&pivots), &six_hourly(&bars));
    let scene = shown(&bars, &computed);
    let tagged = tags(&scene, &computed);
    // P is 100.33 and S1 96.67. R1, 103.67, is too near the plot's top for
    // a name over it, and the rest is off the plot, whose prices are the
    // bars'.
    let names: Vec<&str> = tagged.iter().map(|tag| tag.name).collect();
    assert_eq!(names, ["P", "S1"]);
    assert!((f64::from(tagged[0].y) - scene.y_of(301.0 / 3.0)).abs() < 1e-3);
    // Hidden, or before there are any, they have no names.
    let hidden = pivots.with_hidden(true);
    let computed = Computed::of(&[hidden], &six_hourly(&bars));
    assert!(tags(&scene, &computed).is_empty());
}

#[test]
fn values_are_written_as_their_kind_reads() {
    let text = |kind: Kind, value: f64| (Indicator::new(kind, &[]).text())(value);
    // A running sum may be under nothing.
    assert_eq!(text(Kind::Obv, -19_340.0), "-19.3k");
    assert_eq!(text(Kind::Obv, -1_250_000.0), "-1.25M");
    assert_eq!(text(Kind::Obv, 0.0), "0.0000");
    // Differences keep their figures however small the price.
    assert_eq!(text(Kind::Macd, -0.000_012_34), "-0.0000123");
    assert_eq!(text(Kind::Atr, 412.5), "412.500");
    assert_eq!(text(Kind::Roc, -0.001), "0.00%");
    assert_eq!(text(Kind::Rv, 48.126), "48.13%");
    assert_eq!(text(Kind::Cmf, -0.25), "-0.250");
}

/// The past of `metric` at `points` (its times in hours), as far apart as
/// `interval` says.
fn past(
    metric: Metric,
    interval: Option<HistoryInterval>,
    points: &[(f64, [f64; 4])],
) -> (Metric, History) {
    let points = points.iter().map(|&(hour, values)| HistoryPoint {
        time: hour * HOUR,
        values,
    });
    let history = History {
        points: points.collect(),
        interval,
        ..History::default()
    };
    (metric, history)
}

/// What the chart's session has of one past.
fn beside_bars((metric, history): (Metric, History)) -> Outside {
    Outside {
        pasts: vec![(metric, Past::Here(Rc::new(history)))],
        ..Outside::default()
    }
}

/// `count` bars `step` seconds long from time 0, all closing at 10.
fn flat(count: u32, step: f64) -> Vec<Candle> {
    let bar = |at| Candle {
        time: f64::from(at) * step,
        open: 10.0,
        high: 10.0,
        low: 10.0,
        close: 10.0,
        volume: None,
    };
    (0..count).map(bar).collect()
}

/// What `line` has at each of `bars` bars, a dash for none.
fn said_at(line: &Line, bars: usize) -> Vec<String> {
    let value = |bar| {
        line.at(bar)
            .map_or("-".to_owned(), |value| value.to_string())
    };
    (0..bars).map(value).collect()
}

/// `indicator` over `bars`, each `step` seconds long, beside `outside`.
fn over(indicator: &Indicator, bars: &[Candle], step: f64, outside: &Outside) -> super::Output {
    indicator.over(&Over {
        step: Some(step),
        outside,
        ..minutes(bars)
    })
}

const NO: f64 = f64::NAN;

#[test]
fn a_level_is_held_for_two_steps_and_then_not_known() {
    // Hourly points, one missing for hours, one not known.
    let one = |value: f64| [value, NO, NO, NO];
    let points = [
        (1.0, one(1.0)),
        (2.0, one(2.0)),
        (7.0, one(3.0)),
        (8.0, one(NO)),
        (9.0, one(4.0)),
    ];
    let outside = beside_bars(past(
        Metric::MarginPositions,
        Some(HistoryInterval::H1),
        &points,
    ));
    let margin = made(Kind::Margin, &[0.0]);
    // On hourly bars each its own; the hour after the last known has it
    // still, the ones after that nothing, never zero.
    let line = &over(&margin, &flat(10, HOUR), HOUR, &outside).lines[0];
    let hours = said_at(line, 10);
    assert_eq!(hours, ["-", "1", "2", "2", "-", "-", "-", "3", "-", "4"]);
    // On half hours the last one before a bar's end.
    let line = &over(&margin, &flat(8, HOUR / 2.0), HOUR / 2.0, &outside).lines[0];
    let halves = said_at(line, 8);
    assert_eq!(halves, ["-", "-", "1", "1", "2", "2", "2", "2"]);
    // On longer ones the last in the bar. The newest has not ended, and has
    // what was known as it opened.
    let line = &over(&margin, &flat(3, 4.0 * HOUR), 4.0 * HOUR, &outside).lines[0];
    assert_eq!(said_at(line, 3), ["2", "3", "4"]);
    // Bars longer than their step says (a month) still hold their last.
    let mut long = flat(3, 4.0 * HOUR);
    long[1].time = 5.0 * HOUR;
    long[2].time = 10.0 * HOUR;
    let line = &over(&margin, &long, 4.0 * HOUR, &outside).lines[0];
    assert_eq!(said_at(line, 3), ["2", "4", "4"]);
}

#[test]
fn funding_holds_until_the_next_and_is_averaged_over_long_bars() {
    let paid = |annual: f64| [0.01, 8.0 * HOUR * 1_000.0, annual, NO];
    let points = [
        (0.0, paid(10.0)),
        (8.0, paid(20.0)),
        (16.0, paid(NO)),
        (24.0, paid(30.0)),
        (48.0, paid(40.0)),
    ];
    let outside = beside_bars(past(Metric::Funding, None, &points));
    let funding = made(Kind::Funding, &[]);
    let line = &over(&funding, &flat(48, HOUR), HOUR, &outside).lines[0];
    let hours = said_at(line, 48);
    assert_eq!(
        [&hours[0], &hours[7], &hours[8], &hours[15]],
        ["10", "10", "20", "20"]
    );
    // One whose rate is not known breaks the line.
    assert!(hours[16..24].iter().all(|hour| hour == "-"));
    // The settlement at 32 is missing: the one before it is held for
    // another interval and no longer.
    assert_eq!([&hours[24], &hours[39], &hours[40]], ["30", "30", "-"]);
    // A day has the mean of what was settled in it.
    let line = &over(&funding, &flat(3, DAY), DAY, &outside).lines[0];
    assert_eq!(said_at(line, 3), ["15", "30", "40"]);
    // Its row says that it is a year's.
    let row = funding.values(
        &over(&funding, &flat(3, DAY), DAY, &outside),
        0,
        0..1,
        None,
        funding.text(),
    );
    assert_eq!(row.text(), "1Y 15.00%");
}

#[test]
fn open_interest_has_a_level_and_a_change_in_either_unit() {
    let amount = |amount: f64| [amount, NO, NO, NO];
    let points = [
        (0.0, amount(100.0)),
        (1.0, amount(110.0)),
        (2.0, amount(99.0)),
        (5.0, amount(120.0)),
        (6.0, amount(120.0)),
    ];
    let coins = past(Metric::OpenInterest, Some(HistoryInterval::H1), &points);
    let outside = beside_bars(coins);
    let hours = flat(7, HOUR);
    let level = made(Kind::Interest, &[0.0, 0.0]);
    let output = over(&level, &hours, HOUR, &outside);
    assert_eq!(
        output.note,
        Some(Note::Past {
            said: String::new(),
            from: None
        })
    );
    // How far it moved over the bar, and over a bucket of two.
    assert_eq!(
        level.values(&output, 1, 1..2, None, level.text()).text(),
        "110.00  +10.00%"
    );
    assert_eq!(
        level.values(&output, 2, 1..3, None, level.text()).text(),
        "99.00  -1.00%"
    );
    assert_eq!(
        level.values(&output, 0, 0..1, None, level.text()).text(),
        "100.00  --"
    );
    assert_eq!(
        level.values(&output, 4, 4..5, None, level.text()).text(),
        "--"
    );

    // Its change is columns about nothing, in their side's color; none
    // where one of the two is not known, and nothing where nothing came.
    let change = made(Kind::Interest, &[0.0, 1.0]);
    let columns = over(&change, &hours, HOUR, &outside).columns.unwrap();
    let each: Vec<_> = (0..7).map(|bar| columns.of(bar..bar + 1)).collect();
    assert_eq!(
        each,
        [None, Some(10.0), Some(-11.0), None, None, None, Some(0.0)]
    );
    assert_eq!(columns.of(0..3), Some(-1.0));
    assert_eq!(columns.rises(Some(-1.0), &hours[0]), Some(false));
    assert_eq!((change.levels(), level.levels()), (&[0.0][..], &[][..]));
    assert_eq!((change.text())(12_300.0), "+12.3k");
    // On shorter bars it changed in the one that has the new figure.
    let halves = flat(5, HOUR / 2.0);
    let columns = over(&change, &halves, HOUR / 2.0, &outside)
        .columns
        .unwrap();
    let each: Vec<_> = (0..5).map(|bar| columns.of(bar..bar + 1)).collect();
    assert_eq!(each, [None, None, Some(10.0), None, Some(-11.0)]);

    // An exchange that says only coins: their worth is at the bar's price,
    // and the row says so.
    let worth = over(&made(Kind::Interest, &[1.0, 0.0]), &hours, HOUR, &outside);
    assert_eq!(worth.lines[0].at(1), Some(1_100.0));
    let Some(Note::Past { said, .. }) = worth.note else {
        panic!("it says how it is worked out");
    };
    assert_eq!(said, "at this bar's price");
    // And the other way round.
    let dollars = past(
        Metric::OpenInterest,
        Some(HistoryInterval::H1),
        &[(0.0, [NO, 500.0, NO, NO])],
    );
    let coins = over(&level, &hours, HOUR, &beside_bars(dollars));
    assert_eq!(coins.lines[0].at(0), Some(50.0));
}

#[test]
fn liquidations_add_up_in_their_bars_shorts_up_and_longs_down() {
    let closed = |longs: f64, shorts: f64| [longs, shorts, longs + shorts, 1.0];
    let points = [
        (0.0, closed(5.0, 1.0)),
        (1.0, closed(2.0, NO)),
        (2.0, closed(NO, NO)),
        (3.0, closed(0.0, 7.0)),
    ];
    let outside = beside_bars(past(
        Metric::Liquidations,
        Some(HistoryInterval::H1),
        &points,
    ));
    let kind = made(Kind::Liquidations, &[]);
    let of = |bars: &[Candle], step: f64, outside: &Outside| {
        let columns = over(&kind, bars, step, outside).columns.unwrap();
        let each = (0..bars.len()).map(|bar| {
            let each: Vec<_> = columns.each(bar..bar + 1).map(|(_, value)| value).collect();
            each
        });
        each.collect::<Vec<_>>()
    };
    let two = 2.0 * HOUR;
    assert_eq!(
        of(&flat(3, two), two, &outside),
        [
            [Some(1.0), Some(-7.0)],
            [Some(7.0), Some(-0.0)],
            [None, None]
        ]
    );
    // An hour's are drawn once on half hours, on the one it ends in, and not
    // before that one is there.
    let half = HOUR / 2.0;
    assert_eq!(
        of(&flat(3, half), half, &outside),
        [[None, None], [Some(1.0), Some(-5.0)], [None, None]]
    );
    let bars = flat(3, two);
    let output = over(&kind, &bars, two, &outside);
    assert_eq!(
        kind.values(&output, 0, 0..1, None, kind.text()).text(),
        "Shorts 1.00  Longs 7.00"
    );

    // Both columns stand on nothing, in the color of their side, and the
    // scale holds both.
    let computed = Computed::of(
        std::slice::from_ref(&kind),
        &Over {
            step: Some(two),
            outside: &outside,
            ..minutes(&bars)
        },
    );
    let scene = shown(&bars, &computed);
    let ink = ink();
    let record = Record::of(&paint(&scene, &scene.whole(), &computed, &ink).finish());
    let colors: Vec<bool> = record
        .boxes
        .iter()
        .map(|(_, color)| same(*color, ink.rose))
        .collect();
    assert_eq!(colors, [true, false, true]);
    let range = scene.panes[0].values().unwrap();
    assert!(range.low < -7.0 && range.high > 7.0);
    // Each side of its row is in its color too, one of nothing as well.
    let row = said(&computed, 0, &kind, &scene, Some(60.0)).unwrap();
    let sides = [
        ("Shorts 7.00".to_owned(), Hue::Rises(true)),
        ("Longs 0".to_owned(), Hue::Rises(false)),
    ];
    assert_eq!(row.0, sides);

    // One that does not say all of it says so.
    let (metric, mut some) = past(Metric::Liquidations, Some(HistoryInterval::H1), &points);
    some.partial = true;
    let output = over(&kind, &bars, two, &beside_bars((metric, some)));
    let said = "undercounts".to_owned();
    assert_eq!(output.note, Some(Note::Past { said, from: None }));

    // An exchange that does not say the side has one column, of neither.
    let nado = past(
        Metric::Liquidations,
        Some(HistoryInterval::H1),
        &[(0.0, [NO, NO, 9.0, NO])],
    );
    let columns = over(&kind, &bars, two, &beside_bars(nado)).columns.unwrap();
    assert_eq!(columns.each(0..1).collect::<Vec<_>>(), [(None, Some(9.0))]);
    assert_eq!(columns.rises(Some(9.0), &bars[0]), None);
}

#[test]
fn a_ratio_and_a_premium_are_written_as_traders_read_them() {
    let ratio = made(Kind::Ratio, &[1.0]);
    assert_eq!(ratio.metric(), Some(Metric::LongShortTopAccounts));
    assert_eq!(ratio.title(), "L/S Top accounts");
    let hour = Some(HistoryInterval::H1);
    let bars = flat(1, HOUR);
    let points = [(0.0, [61.7, NO, NO, NO])];
    let outside = beside_bars(past(Metric::LongShortTopAccounts, hour, &points));
    let output = over(&ratio, &bars, HOUR, &outside);
    assert_eq!(
        ratio.values(&output, 0, 0..1, None, ratio.text()).text(),
        "61.7%  1.61"
    );
    assert_eq!(ratio.levels(), [50.0]);

    let premium = made(Kind::Premium, &[]);
    let (metric, mut history) = past(Metric::Premium, hour, &[(0.0, [0.055, NO, NO, NO])]);
    history.method = Some("impact".to_owned());
    history.start = Some(0.0);
    history.stale = true;
    let output = over(&premium, &bars, HOUR, &beside_bars((metric, history)));
    assert_eq!(
        premium
            .values(&output, 0, 0..1, None, premium.text())
            .text(),
        "+5.50 bps"
    );
    let said = "impact price, hourly · not up to date".to_owned();
    let from = Some(0.0);
    assert_eq!(output.note, Some(Note::Past { said, from }));
    assert_eq!((premium.text())(-3.081), "-3.08 bps");
    assert_eq!((premium.text())(0.001), "0.00 bps");
}

#[test]
fn a_past_that_is_not_there_says_why_and_draws_nothing() {
    let bars = flat(3, HOUR);
    let funding = made(Kind::Funding, &[]);
    let note = |past: Past| {
        let outside = Outside {
            pasts: vec![(Metric::Funding, past)],
            ..Outside::default()
        };
        let output = over(&funding, &bars, HOUR, &outside);
        assert!(output.lines.is_empty() && output.columns.is_none());
        output.note
    };
    let loading = Some(Note::Says("Loading history…"));
    assert_eq!(funding.note(&bars), loading, "before it is asked for");
    assert_eq!(note(Past::Loading), loading);
    assert_eq!(
        note(Past::Failed),
        Some(Note::Says("History did not load: trying again…"))
    );
    let refused = || "A spot market has none".into();
    assert_eq!(
        note(Past::Refused(refused())),
        Some(Note::Refused(refused()))
    );
    let empty = Past::Here(Rc::new(History::default()));
    assert_eq!(note(empty.clone()), Some(Note::Says("No history yet")));
    // A ratio of two markets has none of either's.
    let outside = Outside {
        pasts: vec![(Metric::Funding, empty)],
        ..Outside::default()
    };
    let of_two = funding.over(&Over {
        pair: true,
        outside: &outside,
        ..hourly(&bars)
    });
    assert_eq!(of_two.note, Some(Note::Says("Not on a ratio or spread")));
    let ticks = made(Kind::Liquidations, &[]).over(&Over {
        step: None,
        ticks: true,
        ..minutes(&bars)
    });
    assert_eq!(
        ticks.note,
        Some(Note::Says("No liquidations on a tick chart"))
    );
}

#[test]
fn an_indicator_changes_places_with_the_next_that_is_drawn_where_it_is() {
    let listed = [Kind::Rsi, Kind::Sma, Kind::Funding, Kind::Ema].map(|kind| made(kind, &[]));
    // The panes are the first and the third.
    assert_eq!(beside(&listed, 0, false), Some(2));
    assert_eq!(beside(&listed, 2, true), Some(0));
    assert_eq!(beside(&listed, 3, true), Some(1));
    assert_eq!(beside(&listed, 0, true), None);
    assert_eq!(beside(&listed, 2, false), None);
    assert_eq!(beside(&listed, 4, true), None);
}

/// The `expiries` (each in so many days, its forward, its variance) as seen
/// from the last of `bars`, which has just opened.
fn seen(bars: &[Candle], expiries: &[(f64, f64, f64)]) -> Outside {
    let now = bars.last().unwrap().time;
    let expiry = |&(days, forward, variance): &(f64, f64, f64)| Expiry {
        time: now + days * DAY,
        forward,
        variance,
    };
    Outside {
        implied: Some(Implied::Of(
            expiries.iter().map(expiry).collect(),
            String::new(),
        )),
        now: Some(now),
        ..Outside::default()
    }
}

fn expected_move() -> Indicator {
    Indicator::new(Kind::Move, &[])
}

#[test]
fn the_range_at_an_expiry_is_the_one_its_options_imply() {
    // The contract's example: 29 January 2027, 08:00 UTC, 33.16 days ahead.
    let reply = json!({
        "venue": "deribit", "coin": "BTC", "fetchedAt": 1_798_344_466_107_u64,
        "expiries": [
            { "expiry": 1_801_209_600_000_u64, "days": 33.16, "forward": 49_493.55,
              "atmIv": 58.81, "range1Sd": [41_453, 59_093] },
            { "expiry": 1_803_801_600_000_u64, "days": 63.16, "forward": 49_600.0, "atmIv": null },
        ],
    });
    let chain = OptionsChain::read(&reply).unwrap();
    let read = |units| -> Vec<Expiry> {
        let expiries = chain.expiries.iter();
        expiries
            .filter_map(|expiry| implied::read(expiry, units))
            .collect()
    };
    // The one without a volatility says nothing.
    assert_eq!(read(1.0).len(), 1);
    // Without the range Ferris worked out, it comes to the same.
    let mut bare = chain.expiries[0].clone();
    bare.range = None;
    let (given, own) = (read(1.0)[0], implied::read(&bare, 1.0).unwrap());
    assert!((given.forward / own.forward - 1.0).abs() < 1e-4);
    assert!((given.variance / own.variance - 1.0).abs() < 1e-3);
    let (now, expires) = (1_798_344_466.107, 1_801_209_600.0);
    let opened = (now / 3_600.0_f64).floor() * 3_600.0;
    for units in [1.0, 1_000.0] {
        let mut bars = flat(100, 3_600.0);
        for bar in &mut bars {
            bar.time += opened - 99.0 * 3_600.0;
            (bar.open, bar.high, bar.low, bar.close) = (
                49_400.0 * units,
                49_500.0 * units,
                49_300.0 * units,
                49_400.0 * units,
            );
        }
        let outside = Outside {
            implied: Some(Implied::Of(read(units), String::new())),
            now: Some(now),
            ..Outside::default()
        };
        let output = over(&expected_move(), &bars, 3_600.0, &outside);
        let cone = output.cone.expect("a range");
        let range = |time: f64| {
            let (middle, spread) = cone.at(time).unwrap();
            let (low, high) = cone::bounds(middle, spread, 1);
            ((low / units).round(), (high / units).round())
        };
        assert_eq!(range(expires), (41_453.0, 59_093.0));
        // It opens at the newest price, now, and is over at the expiry.
        assert_eq!(range(now), (49_400.0, 49_400.0));
        assert!(cone.at(now - 1.0).is_none() && cone.at(expires + 1.0).is_none());
        // The edge that is drawn there is that price, that far across.
        let computed = Computed::of(
            &[expected_move()],
            &Over {
                step: Some(3_600.0),
                outside: &outside,
                ..minutes(&bars)
            },
        );
        let view = Viewport {
            pan: -900.0,
            ..Viewport::showing(1_000.0)
        };
        let scene = Scene::build(&bars, &view, Mode::Candles, 2_000.0, 400.0);
        let drawn = cone::drawn(&scene, &computed);
        let slot = 99.0 + (expires - opened) / 3_600.0;
        let cone::Crossed { x, date, .. } = &drawn[0].expiries[0];
        assert!((x - scene.x_of(slot)).abs() < 1e-6);
        assert_eq!(
            date.as_ref().map(|(date, ..)| date.as_str()),
            Some("Jan 29")
        );
        let (low, high) = drawn[0].edges[0].last().unwrap();
        assert_eq!((scene.price_at(*low) / units).round(), 41_453.0);
        assert_eq!((scene.price_at(*high) / units).round(), 59_093.0);
    }
}

#[test]
fn variance_grows_evenly_to_each_expiry_up_to_a_month_away() {
    let bars = flat(50, 3_600.0);
    let expiries = [
        (0.02, 10.0, 0.0001),
        (4.0, 10.0, 0.04),
        (8.0, 20.0, 0.16),
        (30.0, 20.0, 0.36),
        (60.0, 20.0, 0.64),
    ];
    let outside = seen(&bars, &expiries);
    let cone = over(&expected_move(), &bars, 3_600.0, &outside)
        .cone
        .unwrap();
    // Neither the one that expires within the hour nor what is past a month.
    let kept: Vec<f64> = cone.expiries.iter().map(|one| one.variance).collect();
    assert_eq!(kept, [0.04, 0.16, 0.36]);
    let now = bars[49].time;
    let at = |days: f64| cone.at(now + days * DAY).unwrap();
    let near = |(middle, spread): (f64, f64), wanted: (f64, f64)| {
        assert!((middle - wanted.0).abs() < 1e-9, "{middle}");
        assert!((spread - wanted.1).abs() < 1e-9, "{spread}");
    };
    // A quarter of the way, a quarter of the variance: half the deviation.
    near(at(1.0), (10.0, 0.1));
    near(at(4.0), (10.0, 0.2));
    // Midway from 10 to 20 in logarithms.
    near(at(6.0), (200.0_f64.sqrt(), 0.1_f64.sqrt()));
    near(at(30.0), (20.0, 0.6));
    // With none that far, it ends at the last there is.
    let outside = seen(&bars, &expiries[..3]);
    let cone = over(&expected_move(), &bars, 3_600.0, &outside)
        .cone
        .unwrap();
    assert!(cone.at(now + 8.0 * DAY).is_some() && cone.at(now + 8.1 * DAY).is_none());
}

#[test]
fn a_range_that_cannot_be_says_why() {
    let bars = flat(50, 3_600.0);
    let good = seen(&bars, &[(10.0, 10.0, 0.04)]);
    let says = |over: Over| {
        let output = expected_move().over(&over);
        assert!(output.cone.is_none());
        output.note.expect("a reason")
    };
    let with = |outside| Over {
        step: Some(3_600.0),
        outside,
        ..minutes(&bars)
    };
    let ticks = Over {
        ticks: true,
        step: None,
        ..with(&good)
    };
    assert_eq!(says(ticks), Note::Says("Not on a tick chart"));
    let pair = Over {
        pair: true,
        ..with(&good)
    };
    assert_eq!(says(pair), Note::Says("Not on a ratio or spread"));
    let nothing = Outside::default();
    assert_eq!(says(with(&nothing)), Note::Says("Loading"));
    // Bars of the last run are not where the price is now.
    let old = Outside {
        now: None,
        ..seen(&bars, &[(10.0, 10.0, 0.04)])
    };
    assert_eq!(says(with(&old)), Note::Says("Loading"));
    let refused = Outside {
        implied: Some(Implied::Refused("No options on PEPE".into())),
        ..Outside::default()
    };
    assert_eq!(
        says(with(&refused)),
        Note::Refused("No options on PEPE".into())
    );
    let none = seen(&bars, &[]);
    assert_eq!(says(with(&none)), Note::Says("No expiry with a volatility"));
}

#[test]
fn a_range_takes_half_the_plots_prices_from_the_bars_at_most() {
    let bars = flat(50, 3_600.0);
    let room = |variance: f64, to: usize| {
        let outside = seen(&bars, &[(10.0, 10.0, variance)]);
        let computed = Computed::of(
            &[expected_move()],
            &Over {
                step: Some(3_600.0),
                outside: &outside,
                ..minutes(&bars)
            },
        );
        computed.room(50, 0, to, (9.0, 11.0))
    };
    // Off the plot it makes none.
    assert_eq!(room(4.0, 50), None);
    // Far wider than what shows: half its span either side.
    assert_eq!(room(4.0, 100), Some((8.0, 12.0)));
    // Narrower, and only as far as it shows.
    let (low, high) = room(0.0025, 50 + 240).unwrap();
    assert!(
        low == 9.0 && (high - 10.0 * 0.1_f64.exp()).abs() < 1e-3,
        "{low} {high}"
    );
}

#[test]
fn a_range_is_over_the_bars_and_saved_with_its_source() {
    let saved = |indicator: &Indicator| serde_json::to_value(indicator).unwrap();
    let new = expected_move();
    assert_eq!(new.title(), "Expected Move \u{b7} Deribit");
    let written =
        json!({ "type": "move", "source": "deribit", "deviations": 2, "color": "yellow" });
    assert_eq!(saved(&new), written);
    let bybit = new.with_input(0, 1.0).with_input(1, 1.0);
    assert_eq!(bybit.options_source(), Some(1));
    let back = Indicator::read_all(Some(&json!([saved(&bybit)])));
    assert_eq!(back, std::slice::from_ref(&bybit));
    // No pane for it, whatever is saved.
    assert_eq!(
        bybit.with_placement(Placement::Below).placement(),
        Placement::Over
    );
    let below = json!([{ "type": "move", "placement": "pane" }]);
    assert_eq!(
        Indicator::read_all(Some(&below))[0].placement(),
        Placement::Over
    );
}

/// `rows` (low, high, added, removed) of open interest by price since time 0,
/// as the session has them.
fn traded(rows: &[(f64, f64, f64, f64)], net: f64) -> Interest {
    let row = |&(low, high, added, removed): &(f64, f64, f64, f64)| ProfileRow {
        low,
        high,
        added,
        removed,
    };
    Interest::Of {
        profile: Rc::new(Profile {
            coin: "BTC".to_owned(),
            covered_from: Some(3_600_000.0),
            net: Some(net),
            rows: rows.iter().map(row).collect(),
            ..Profile::default()
        }),
        stretch: (0.0, None),
        behind: false,
    }
}

#[test]
fn open_interest_by_price_is_bars_from_the_right_edge_at_its_prices() {
    let rows = [
        (8.0, 9.0, 0.0, 0.0),
        (9.0, 10.0, 30.0, 10.0),
        (10.0, 11.0, 5.0, 15.0),
        // Off the plot, so it does not say how long the others are.
        (100.0, 101.0, 900.0, 100.0),
    ];
    let bars = flat(50, 60.0);
    let one = Indicator::new(Kind::Profile, &[]);
    let outside = Outside {
        interest: Some(traded(&rows, -1_240.5)),
        ..Outside::default()
    };
    let computed = Computed::of(
        std::slice::from_ref(&one),
        &Over {
            outside: &outside,
            ..minutes(&bars)
        },
    );
    let scene = Scene::build(
        &bars,
        &Viewport::showing(50.0),
        Mode::Candles,
        1_000.0,
        400.0,
    );
    let drawn = profile::bars(&scene, &computed);
    let long: Vec<(f64, f64)> = drawn.iter().map(|bar| (bar.added, bar.removed)).collect();
    // The bars fit the plot's prices at 9.9 to 10.1: both rows are on it, the
    // longest three tenths of it across.
    assert_eq!(long, [(225.0, 75.0), (37.5, 112.5)]);
    assert!((drawn[1].y + drawn[1].height + 1.0 - scene.y_of(10.0)).abs() < 1e-9);
    assert_eq!((drawn[0].y, drawn[1].y), (scene.y_of(10.0), 0.0));

    // It makes no room for itself, and says what came on balance.
    assert_eq!(computed.room(50, 0, 50, (9.0, 11.0)), None);
    let row = said(&computed, 0, &one, &scene, None).unwrap();
    assert_eq!(row.0, [("-1.2k BTC".to_owned(), Hue::Rises(false))]);
}

#[test]
fn open_interest_by_price_says_why_there_is_none_and_what_is_left_out() {
    let bars = flat(5, 60.0);
    let one = Indicator::new(Kind::Profile, &[]);
    let note = |interest: Option<Interest>, pair: bool| {
        let outside = Outside {
            interest,
            ..Outside::default()
        };
        let output = one.over(&Over {
            outside: &outside,
            pair,
            ..minutes(&bars)
        });
        (output.profile.is_some(), output.note.unwrap())
    };
    let says = |why| (false, Note::Says(why));
    assert_eq!(note(None, true), says("No open interest"));
    assert_eq!(note(None, false), says("Loading"));
    assert_eq!(note(Some(Interest::Refused("why")), false), says("why"));
    assert_eq!(
        note(Some(traded(&[], 0.0)), false),
        says("Nothing recorded yet for this stretch")
    );
    let rows = [(9.0, 10.0, 1.0, 1.0)];
    // What is recorded begins an hour into the stretch: so it adds up from
    // there.
    let over = |said: &str| {
        let said = said.to_owned();
        let from = 3_600.0;
        (
            true,
            Note::Over {
                from,
                to: None,
                said,
            },
        )
    };
    assert_eq!(note(Some(traded(&rows, 0.0)), false), over(""));
    let Interest::Of {
        profile, stretch, ..
    } = traded(&rows, 0.0)
    else {
        unreachable!()
    };
    let gaps = Profile {
        skipped: 3.0,
        ..(*profile).clone()
    };
    let gaps = Interest::Of {
        profile: Rc::new(gaps),
        stretch,
        behind: true,
    };
    assert_eq!(
        note(Some(gaps), false),
        over("3 gaps not counted \u{b7} could not refresh")
    );
}
