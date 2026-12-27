use std::sync::Arc;

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    correlation::{self, Return},
    session::{Matrix, Standing},
    settings::{CorrelationSettings, Figure, MAX_MARKETS, Refused},
    view::{self, CELL_WIDTH, LABEL_WIDTH, NONE, ROW_HEIGHT, Reading, TITLE_HEIGHT},
};
use crate::{
    data::{
        DataServices,
        ferris::{Candle, FerrisConfig, MarketSelection, Timeframe},
    },
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    theme,
    widgets::{
        WidgetKind, WidgetSettings,
        common::correlation::{Comovement, MIN_SAMPLES, correlation as pearson, figure},
        picker::Picker,
    },
};

/// An hour, the step the bars of these tests are apart.
const STEP: i64 = 3_600;

/// A bar that opened at the `slot`th hour and closed at `close`.
fn bar(slot: i64, close: f64) -> Candle {
    Candle {
        time: (slot * STEP) as f64,
        open: close,
        high: close,
        low: close,
        close,
        volume: None,
    }
}

/// A number from -1 to 1 that `seed` and `at` alone decide, as good as
/// unrelated to its neighbours' and to another seed's.
fn noise(seed: u64, at: u64) -> f64 {
    let mut mixed = seed.wrapping_add(at.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^= mixed >> 31;
    (mixed >> 11) as f64 / (1_u64 << 53) as f64 * 2.0 - 1.0
}

/// The closes of `count` bars of a price that wanders from 100 by up to a
/// percent a bar.
fn walk(seed: u64, count: usize) -> Vec<f64> {
    let mut close = 100.0;
    (0..count as u64)
        .map(|at| {
            close *= (0.01 * noise(seed, at)).exp();
            close
        })
        .collect()
}

/// Bars of `closes`, an hour apart from the first hour on.
fn bars(closes: &[f64]) -> Vec<Candle> {
    closes
        .iter()
        .enumerate()
        .map(|(slot, close)| bar(slot as i64, *close))
        .collect()
}

/// Every return `bars` has.
fn all_returns(bars: &[Candle]) -> Vec<Return> {
    correlation::returns(bars, STEP, i64::MIN / 2..=i64::MAX / 2)
}

/// How the returns `a` and `b` move together.
fn related(a: &[Return], b: &[Return]) -> Comovement {
    pearson(&correlation::matched(a, b))
}

/// The coefficient of a figure, which must be one.
fn coefficient(cell: Comovement) -> f64 {
    cell.value()
        .unwrap_or_else(|| panic!("no figure: {cell:?}"))
}

#[test]
fn identical_opposite_and_unrelated_series() {
    let closes = walk(1, 300);
    let series = all_returns(&bars(&closes));
    assert_eq!(series.len(), 299);

    // The same returns, whatever the price they are of: one market at
    // three times the other's price moves exactly with it.
    let tripled: Vec<f64> = closes.iter().map(|close| close * 3.0).collect();
    let same = related(&series, &all_returns(&bars(&tripled)));
    assert!((coefficient(same) - 1.0).abs() < 1e-9, "{same:?}");
    assert_eq!(same.samples(), 299);

    // The reciprocal price has the same returns with the other sign.
    let inverse: Vec<f64> = closes.iter().map(|close| 1.0 / close).collect();
    let opposite = related(&series, &all_returns(&bars(&inverse)));
    assert!((coefficient(opposite) + 1.0).abs() < 1e-9, "{opposite:?}");

    // Two prices that wander on their own: near none, either way round.
    let (first, second) = (bars(&walk(7, 2_000)), bars(&walk(8, 2_000)));
    let (first, second) = (all_returns(&first), all_returns(&second));
    let unrelated = coefficient(related(&first, &second));
    assert!(unrelated.abs() < 0.1, "{unrelated}");
    let reversed = coefficient(related(&second, &first));
    assert!((unrelated - reversed).abs() < 1e-12);

    // Half of one and half of the other is in between.
    let blend: Vec<Return> = first
        .iter()
        .zip(&second)
        .map(|(a, b)| Return {
            time: a.time,
            value: a.value + b.value,
        })
        .collect();
    let partly = coefficient(related(&first, &blend));
    assert!((0.55..0.85).contains(&partly), "{partly}");
}

#[test]
fn returns_are_matched_by_time_and_missing_bars_are_dropped() {
    let closes = walk(3, 61);
    let whole = bars(&closes);
    // The other market, at twice the price, lacks three bars.
    let holed: Vec<Candle> = whole
        .iter()
        .enumerate()
        .filter(|(slot, _)| ![10, 11, 30].contains(slot))
        .map(|(_, bar)| Candle {
            close: bar.close * 2.0,
            ..*bar
        })
        .collect();
    let (a, b) = (all_returns(&whole), all_returns(&holed));
    assert_eq!(a.len(), 60);
    // A missing bar has no return, and neither has the bar after it: its
    // return would span the gap.
    let times: Vec<i64> = b.iter().map(|one| one.time / STEP).collect();
    let expected: Vec<i64> = (1..=60)
        .filter(|slot| ![10, 11, 12, 30, 31].contains(slot))
        .collect();
    assert_eq!(times, expected);

    // Matched by time, the two move as one over the 55 bars both have;
    // matched by position they would not.
    let matched = related(&a, &b);
    assert_eq!(matched.samples(), 55);
    assert!((coefficient(matched) - 1.0).abs() < 1e-9, "{matched:?}");
    let shifted: Vec<Return> = a
        .iter()
        .zip(&b)
        .map(|(a, b)| Return {
            time: a.time,
            value: b.value,
        })
        .collect();
    assert!(coefficient(related(&a, &shifted)) < 0.9);

    // Markets with no bar in common have nothing to compare.
    let later: Vec<Return> = a
        .iter()
        .map(|one| Return {
            time: one.time + 1_000 * STEP,
            ..*one
        })
        .collect();
    assert_eq!(related(&a, &later), Comovement::TooFew { samples: 0 });
}

#[test]
fn too_few_bars_and_flat_prices_give_no_figure() {
    // One return short of enough, then just enough.
    let closes = walk(5, MIN_SAMPLES + 1);
    let short = all_returns(&bars(&closes[..MIN_SAMPLES]));
    assert_eq!(
        related(&short, &short),
        Comovement::TooFew {
            samples: MIN_SAMPLES - 1
        }
    );
    let enough = all_returns(&bars(&closes));
    assert_eq!(related(&enough, &enough).samples(), MIN_SAMPLES);
    assert!(related(&enough, &enough).value().is_some());
    assert_eq!(related(&[], &enough), Comovement::TooFew { samples: 0 });

    // Enough bars of each, too few of both: a market that lacks every
    // other bar has no return at all.
    let sparse: Vec<Candle> = bars(&walk(5, 200)).into_iter().step_by(2).collect();
    assert!(all_returns(&sparse).is_empty());

    // A price that never moved correlates with nothing.
    let flat = all_returns(&bars(&[50.0; 40]));
    assert_eq!(flat.len(), 39);
    let moving = all_returns(&bars(&walk(6, 40)));
    assert_eq!(related(&flat, &moving), Comovement::Flat { samples: 39 });
    assert_eq!(related(&flat, &flat), Comovement::Flat { samples: 39 });
}

#[test]
fn returns_are_taken_inside_the_window_from_closed_bars() {
    let series = bars(&walk(9, 50));
    // The window's first bar has a return: its previous bar is before it.
    let inside = correlation::returns(&series, STEP, 10 * STEP..=19 * STEP);
    let times: Vec<i64> = inside.iter().map(|one| one.time / STEP).collect();
    assert_eq!(times, (10..=19).collect::<Vec<_>>());
    let expected = (series[10].close / series[9].close).ln();
    assert!((inside[0].value - expected).abs() < 1e-15);
    // The very first bar has none, and a window past the bars is empty.
    assert_eq!(correlation::returns(&series, STEP, 0..=2 * STEP).len(), 2);
    assert!(correlation::returns(&series, STEP, 60 * STEP..=70 * STEP).is_empty());
    assert!(correlation::returns(&[], STEP, 0..=STEP).is_empty());

    // A close that is no price makes no return, into it or out of it.
    let mut broken = series.clone();
    broken[5].close = 0.0;
    broken[20].close = f64::NAN;
    let times: Vec<i64> = all_returns(&broken)
        .iter()
        .map(|one| one.time / STEP)
        .collect();
    let expected: Vec<i64> = (1..50)
        .filter(|slot| ![5, 6, 20, 21].contains(slot))
        .collect();
    assert_eq!(times, expected);

    // The bar still forming is not closed: an hour's bar that opened at
    // the 49th hour closes at the 50th.
    let closed = |now: f64| correlation::newest_closed(&series, STEP, now);
    assert_eq!(closed((50 * STEP) as f64 - 1.0), Some(48 * STEP));
    assert_eq!(closed((50 * STEP) as f64), Some(49 * STEP));
    assert_eq!(closed(1.0), None);
    assert_eq!(correlation::newest_closed(&[], STEP, 1e12), None);
}

#[test]
fn a_matrix_is_square_symmetric_and_one_on_its_diagonal() {
    let closes = walk(11, 120);
    let inverse: Vec<f64> = closes.iter().map(|close| 1.0 / close).collect();
    let series = [
        all_returns(&bars(&closes)),
        all_returns(&bars(&inverse)),
        all_returns(&bars(&walk(12, 120))),
        // A market with too few bars.
        all_returns(&bars(&walk(13, 5))),
    ];
    let cells = correlation::matrix(&series, Figure::Correlation);
    assert_eq!(cells.len(), 16);
    let at = |row: usize, column: usize| cells[row * 4 + column];
    for row in 0..4 {
        for column in 0..4 {
            assert_eq!(at(row, column), at(column, row));
        }
    }
    for market in 0..3 {
        assert_eq!(
            at(market, market),
            Comovement::Value {
                value: 1.0,
                samples: 119
            }
        );
    }
    assert!((coefficient(at(0, 1)) + 1.0).abs() < 1e-9);
    assert!(coefficient(at(0, 2)).abs() < 0.5);
    // The short market has no figure, against itself either.
    for other in 0..4 {
        assert_eq!(at(3, other), Comovement::TooFew { samples: 4 });
    }
    assert!(correlation::matrix(&[], Figure::Correlation).is_empty());

    // Figures have two decimals, and a zero no sign.
    assert_eq!(figure(0.8749), "0.87");
    assert_eq!(figure(-1.0), "-1.00");
    assert_eq!(figure(-0.004), "0.00");
    assert_eq!(figure(1.0), "1.00");
}

#[test]
fn a_beta_is_the_rows_market_against_the_columns() {
    // Twice as far each bar, in log returns: the price squared.
    let closes = walk(11, 120);
    let twice: Vec<f64> = closes.iter().map(|close| close * close).collect();
    let series = [
        all_returns(&bars(&closes)),
        all_returns(&bars(&twice)),
        all_returns(&bars(&[50.0; 120])),
    ];
    let cells = correlation::matrix(&series, Figure::Beta);
    let at = |row: usize, column: usize| cells[row * 3 + column];
    assert!((coefficient(at(1, 0)) - 2.0).abs() < 1e-9);
    assert!((coefficient(at(0, 1)) - 0.5).abs() < 1e-9);
    assert_eq!((coefficient(at(0, 0)), coefficient(at(1, 1))), (1.0, 1.0));
    // One that stood still moved by nothing, and nothing moved with it.
    assert_eq!(coefficient(at(2, 0)), 0.0);
    assert_eq!(at(0, 2), Comovement::Flat { samples: 119 });

    // Full color at 2, and what it is said to be.
    assert_eq!(view::tint(1.0, Figure::Beta), Some((theme::POSITIVE, 0.5)));
    assert_eq!(view::tint(-3.1, Figure::Beta), Some((theme::NEGATIVE, 1.0)));
    assert_eq!(view::tint(0.004, Figure::Beta), None);
    assert_eq!(
        view::described(
            Figure::Beta,
            "Bybit SOL/USDT",
            "Bybit BTC/USDT",
            Some(at(1, 0))
        ),
        "Beta of Bybit SOL/USDT against Bybit BTC/USDT: 2.00"
    );
}

#[test]
fn the_figure_is_saved_only_when_it_is_the_beta() {
    let saved = |figure| {
        let settings = CorrelationSettings::default().with_figure(figure);
        serde_json::to_value(settings).unwrap()
    };
    assert_eq!(saved(Figure::Correlation), json!({}));
    assert_eq!(saved(Figure::Beta), json!({ "figure": "beta" }));
    let read = |value| CorrelationSettings::from(value).figure();
    assert_eq!(read(json!({ "figure": "beta" })), Figure::Beta);
    assert_eq!(read(json!({ "figure": "gamma" })), Figure::Correlation);
}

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
fn pairs(settings: &CorrelationSettings) -> Vec<String> {
    settings
        .markets()
        .iter()
        .map(|market| format!("{} {}", market.exchange, market.symbol))
        .collect()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &CorrelationSettings| serde_json::to_value(settings).unwrap();
    // Defaults save nothing, written out or not.
    let defaults = CorrelationSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        pairs(&defaults),
        ["bybit BTC/USDT", "bybit ETH/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(defaults.markets()[0], MarketSelection::bybit_btc_usdt());
    assert_eq!(
        (defaults.timeframe(), defaults.bars()),
        (Timeframe::H1, 200)
    );
    let written = json!({ "markets": defaults.markets(), "timeframe": "1h", "bars": 200 });
    assert_eq!(CorrelationSettings::from(written), defaults);

    // What differs is saved under its name and read back.
    let settings = defaults
        .clone()
        .with_timeframe(Timeframe::D1)
        .with_bars(90)
        .adding(market("binance", "BTC"))
        .unwrap();
    let value = saved(&settings);
    assert_eq!(value["timeframe"], "1d");
    assert_eq!(value["bars"], 90);
    assert_eq!(value["markets"].as_array().map(Vec::len), Some(4));
    assert_eq!(CorrelationSettings::from(value), settings);

    // What cannot be read is its default, and bars are held to their range.
    let damaged = json!({ "markets": "BTC", "timeframe": "3m", "bars": "many" });
    assert_eq!(CorrelationSettings::from(damaged), defaults);
    assert_eq!(CorrelationSettings::from(json!([1, 2])), defaults);
    let bars = |bars: Value| CorrelationSettings::from(json!({ "bars": bars })).bars();
    assert_eq!(bars(json!(5)), 30);
    assert_eq!(bars(json!(100_000)), 500);
    assert_eq!(bars(json!(-3)), 200);
    assert_eq!(defaults.clone().with_bars(9_999).bars(), 500);

    // A list keeps its readable markets, each once, up to the most a
    // matrix holds; an empty one stays empty.
    let (eth, sol) = (market("bybit", "ETH"), market("binance", "SOL"));
    let read = CorrelationSettings::from(json!({ "markets": [eth, null, sol, "BTC", eth] }));
    assert_eq!(pairs(&read), ["bybit ETH/USDT", "binance SOL/USDT"]);
    let many: Vec<MarketSelection> = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]
        .into_iter()
        .map(|base| market("bybit", base))
        .collect();
    let capped = CorrelationSettings::from(json!({ "markets": many }));
    assert_eq!(capped.markets(), many[..MAX_MARKETS]);
    let none = CorrelationSettings::from(json!({ "markets": [] }));
    assert!(none.markets().is_empty());
    assert_eq!(saved(&none), json!({ "markets": [] }));
}

#[test]
fn markets_are_added_changed_and_removed_within_the_cap() {
    let defaults = CorrelationSettings::default();
    let (btc, eth) = (market("bybit", "BTC"), market("bybit", "ETH"));
    assert_eq!(
        defaults.clone().adding(eth.clone()),
        Err(Refused::Duplicate)
    );

    // Up to eight; the ninth is refused, and a repeat is a repeat first.
    let mut full = defaults.clone();
    for base in ["A", "B", "C", "D", "E"] {
        full = full.adding(market("bybit", base)).unwrap();
    }
    assert_eq!(full.markets().len(), MAX_MARKETS);
    assert_eq!(
        full.clone().adding(market("bybit", "F")),
        Err(Refused::Full)
    );
    assert_eq!(full.clone().adding(btc.clone()), Err(Refused::Duplicate));
    assert!(Refused::Full.message().contains(&MAX_MARKETS.to_string()));

    // A market is changed in place: for itself, for another, not for one
    // already there, and not once it is gone.
    let doge = market("binance", "DOGE");
    let changed = defaults
        .clone()
        .replacing(&eth.identity(), doge.clone())
        .unwrap();
    assert_eq!(
        pairs(&changed),
        ["bybit BTC/USDT", "binance DOGE/USDT", "bybit SOL/USDT"]
    );
    assert_eq!(
        defaults.clone().replacing(&eth.identity(), eth.clone()),
        Ok(defaults.clone())
    );
    assert_eq!(
        defaults.clone().replacing(&eth.identity(), btc.clone()),
        Err(Refused::Duplicate)
    );
    assert_eq!(
        changed.clone().replacing(&eth.identity(), btc.clone()),
        Err(Refused::Gone)
    );
    // A full matrix still changes a market.
    assert!(full.replacing(&btc.identity(), doge.clone()).is_ok());

    // Taken out one by one, down to none; the defaults come back as such.
    let fewer = changed.without(&doge.identity());
    assert_eq!(pairs(&fewer), ["bybit BTC/USDT", "bybit SOL/USDT"]);
    assert_eq!(fewer.clone().without(&doge.identity()), fewer);
    let none = fewer
        .without(&btc.identity())
        .without(&market("bybit", "SOL").identity());
    assert!(none.markets().is_empty());
    let back = none
        .adding(btc)
        .and_then(|settings| settings.adding(eth))
        .and_then(|settings| settings.adding(market("bybit", "SOL")))
        .unwrap();
    assert_eq!(back, defaults);
}

#[test]
fn a_matrix_is_read_by_its_markets() {
    let markets = [market("bybit", "BTC"), market("bybit", "ETH")];
    let keys: Vec<_> = markets.iter().map(MarketSelection::identity).collect();
    let closes = walk(21, 80);
    let series = [
        all_returns(&bars(&closes)),
        all_returns(&bars(&closes[..10])),
    ];
    let matrix = Matrix::of(
        keys.clone(),
        vec![Standing::Ready, Standing::Loading],
        &series,
        Figure::Correlation,
    );
    let (btc, eth) = (&keys[0], &keys[1]);
    assert_eq!(
        matrix.cell(btc, btc),
        Some(Comovement::Value {
            value: 1.0,
            samples: 79
        })
    );
    // A pair's figure is the same whichever way round it is asked for.
    let few = Some(Comovement::TooFew { samples: 9 });
    assert_eq!((matrix.cell(btc, eth), matrix.cell(eth, btc)), (few, few));
    assert_eq!(matrix.cell(eth, eth), few);
    assert_eq!(matrix.standing(btc), Some(Standing::Ready));
    assert_eq!(matrix.standing(eth), Some(Standing::Loading));
    // A market it was not worked out of has nothing in it yet.
    let sol = market("bybit", "SOL").identity();
    assert_eq!(matrix.cell(btc, &sol), None);
    assert_eq!(matrix.cell(&sol, &sol), None);
    assert_eq!(matrix.standing(&sol), None);
    assert_eq!(Matrix::default().cell(btc, btc), None);
}

#[test]
fn the_readout_says_the_figure_or_why_there_is_none() {
    let value = Comovement::Value {
        value: -0.456,
        samples: 198,
    };
    assert_eq!(
        view::reading(Some(value), false),
        Reading {
            figure: "-0.46".to_owned(),
            value: Some(-0.456),
            note: "198 bars".to_owned(),
        }
    );
    // A figure shows while more candles are still on their way.
    assert_eq!(view::reading(Some(value), true).figure, "-0.46");
    let few = Comovement::TooFew { samples: 12 };
    let said = view::reading(Some(few), false);
    assert_eq!(
        (said.figure.as_str(), said.value, said.note.as_str()),
        (NONE, None, "12 shared bars, 20 needed")
    );
    assert_eq!(view::reading(Some(few), true).note, "Loading candles…");
    assert_eq!(view::reading(None, false).note, "Loading candles…");
    let flat = Comovement::Flat { samples: 40 };
    assert_eq!(
        view::reading(Some(flat), false).note,
        "No price change in 40 shared bars"
    );

    // The scale: its side by the sign, its strength by what the figure
    // shows, and neither for a zero.
    assert_eq!(
        view::tint(0.5, Figure::Correlation),
        Some((theme::POSITIVE, 0.5))
    );
    assert_eq!(
        view::tint(-1.0, Figure::Correlation),
        Some((theme::NEGATIVE, 1.0))
    );
    assert_eq!(view::tint(0.004, Figure::Correlation), None);
    assert_eq!(view::tint(-0.004, Figure::Correlation), None);
    assert_eq!(
        view::tint(0.006, Figure::Correlation),
        Some((theme::POSITIVE, 0.01))
    );

    // Cells are named for assistive tech with what they show.
    assert_eq!(
        view::described(
            Figure::Correlation,
            "Bybit BTC/USDT",
            "Bybit ETH/USDT",
            Some(value)
        ),
        "Correlation of Bybit BTC/USDT and Bybit ETH/USDT: -0.46"
    );
    assert!(view::described(Figure::Correlation, "A", "B", Some(few)).ends_with("not available"));

    // The markets with no candles are named, in the matrix's order.
    let markets = [
        market("bybit", "BTC"),
        market("binance", "ETH"),
        market("bybit", "SOL"),
    ];
    let standing = [
        Some(Standing::Unavailable),
        Some(Standing::Ready),
        Some(Standing::Unavailable),
    ];
    assert_eq!(
        view::missing(&markets, &standing, Timeframe::H4).as_deref(),
        Some("No 4h candles for Bybit BTC/USDT, Bybit SOL/USDT.")
    );
    let well = [Some(Standing::Ready), Some(Standing::Loading), None];
    assert_eq!(view::missing(&markets, &well, Timeframe::H4), None);

    // Eight markets at their smallest: wider than a 320pt pane, which
    // scrolls to them.
    assert_eq!(view::smallest(3), (276.0, 122.0));
    assert_eq!(view::smallest(MAX_MARKETS), (536.0, 277.0));
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Correlation Matrix, of `markets` or of its default
/// ones, with its data services as the shell provides them.
fn workspace_of(markets: Option<Vec<MarketSelection>>) -> View {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::CorrelationMatrix);
    if let Some(markets) = markets {
        let widget = layout::widget_ids(&saved)
            .into_iter()
            .next()
            .expect("the widget just added");
        let settings =
            WidgetSettings::read(WidgetKind::CorrelationMatrix, json!({ "markets": markets }));
        assert!(layout::set_tab_settings(&mut saved, widget, &settings));
    }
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

/// A matrix of its default markets.
#[component]
fn Harness() -> impl IntoElement {
    workspace_of(None)
}

/// A matrix of as many markets as one holds.
#[component]
fn FullHarness() -> impl IntoElement {
    let bases = ["A", "B", "C", "D", "E", "F", "G", "H"];
    workspace_of(Some(
        bases
            .into_iter()
            .map(|base| market("bybit", base))
            .collect(),
    ))
}

/// The app of `root` in a window `width` by `height`, over a Ferris that
/// answers candles alone.
fn start<C>(width: f32, height: f32) -> (Headless, Arc<StubNetwork>)
where
    C: Component,
    C::Props: Default,
{
    let network = Arc::new(StubNetwork::new([(
        format!("POST {FERRIS}/v1/fetchOHLCV"),
        StubRoute::Handler(Arc::new(stub_candles)),
    )]));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<C>());
    config.viewport = Size::new(px(width), px(height));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), network)
}

/// The price the stubbed BTC closes its `slot`th bar at: up and down, and
/// never flat.
fn stub_price(slot: i64) -> f64 {
    let at = slot as f64;
    1_000.0 + 100.0 * (at * 0.37).sin() + 37.0 * (at * 1.3).sin()
}

/// Answers `fetchOHLCV` with the bars of the range and timeframe asked
/// for, at most a thousand from its start, as Ferris does for Bybit. ETH
/// is twice BTC's price, so it moves exactly with it, and SOL its
/// reciprocal, so it moves exactly against it.
fn stub_candles(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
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

/// Where a view with a test id is laid out: its left edge, its top, its
/// width and its height.
fn placed(app: &Headless, test_id: &str) -> [f32; 4] {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    [
        node.bounds.origin.x.0,
        node.bounds.origin.y.0,
        node.bounds.size.width.0,
        node.bounds.size.height.0,
    ]
}

/// How many texts on screen say exactly `said`.
fn saying(app: &Headless, said: &str) -> usize {
    let texts = app.screen().texts();
    texts.iter().filter(|text| **text == said).count()
}

#[test]
fn the_matrix_shows_its_markets_correlations_and_follows_its_settings() {
    let (mut app, network) = start::<Harness>(1280.0, 800.0);

    // The three default markets' candles arrive: BTC and ETH move as one,
    // SOL against both, and each market is 1 against itself.
    app.wait_until("the matrix", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .filter(|text| **text == "-1.00")
            .count()
            == 4
    })
    .unwrap();
    assert_eq!(saying(&app, "1.00"), 5);
    assert_eq!(saying(&app, NONE), 0);
    for shown in ["BTC/USDT", "ETH/USDT", "SOL/USDT", "Add"] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(app.shows("Log-return correlation"));
    assert!(app.shows("1h · 200 bars"));
    assert!(!app.shows("Loading candles…"));
    // Hourly candles were asked for, for each market.
    let asked: Vec<Value> = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchOHLCV"))
        .filter_map(|request| match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
            _ => None,
        })
        .collect();
    assert!(asked.iter().all(|body| body["timeframe"] == "1h"));
    for symbol in ["BTC/USDT:USDT", "ETH/USDT:USDT", "SOL/USDT:USDT"] {
        assert!(
            asked.iter().any(|body| body["symbol"] == symbol),
            "{symbol}"
        );
    }

    // The matrix fills the pane: the titles over their columns, the
    // markets' column at the side, every column and row as large as the
    // others, and no cell smaller than its figure needs.
    let id = |part: &str| format!("correlation-matrix-{part}");
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let pane = placed(&app, "correlation-matrix");
    let table = placed(&app, &id("table"));
    let readout = placed(&app, &id("readout"));
    assert!(near(table[0], pane[0]) && near(table[2], pane[2]));
    assert!(near(readout[3], 29.0) && near(readout[2], pane[2]));
    assert!(near(table[1] + table[3], pane[1] + pane[3]), "{table:?}");
    let corner = placed(&app, &id("add"));
    assert!(near(corner[2], LABEL_WIDTH) && near(corner[3], TITLE_HEIGHT - 1.0));
    for column in 0..3 {
        let title = placed(&app, &id(&format!("title-{column}")));
        for row in 0..3 {
            let cell = placed(&app, &id(&format!("cell-{row}-{column}")));
            assert!(near(cell[0], title[0]) && near(cell[2], title[2]));
            let label = placed(&app, &id(&format!("market-{row}")));
            assert!(near(label[2], LABEL_WIDTH));
            assert!(near(cell[1], label[1]), "{cell:?} {label:?}");
            assert!(cell[2] >= CELL_WIDTH && label[3] >= ROW_HEIGHT - 1.0);
        }
    }
    let widths: Vec<f32> = (0..3)
        .map(|column| placed(&app, &id(&format!("title-{column}")))[2])
        .collect();
    // The room is shared evenly: the last column, which has no line at
    // its right, is that point narrower.
    assert!(near(widths[0], widths[1]) && near(widths[1], widths[2] + 1.0));
    assert!(
        near(LABEL_WIDTH + widths.iter().sum::<f32>(), table[2]),
        "{widths:?} in {table:?}"
    );
    // Each row but the last has its line under its cells.
    let heights: Vec<f32> = (0..3)
        .map(|row| placed(&app, &id(&format!("market-{row}")))[3])
        .collect();
    assert!(near(heights[0], heights[1]), "{heights:?}");
    assert!(
        near(TITLE_HEIGHT + heights.iter().sum::<f32>() + 2.0, table[3]),
        "{heights:?} in {table:?}"
    );

    // A pressed cell is what the readout is of, until it is pressed again.
    app.press("label:Correlation of Bybit BTC/USDT and Bybit SOL/USDT: -1.00")
        .unwrap();
    app.wait_for("Bybit BTC/USDT × Bybit SOL/USDT").unwrap();
    assert_eq!(saying(&app, "-1.00"), 5);
    assert!(app.shows("200 bars") && !app.shows("Log-return correlation"));
    app.press("id:correlation-matrix-cell-0-2").unwrap();
    app.wait_for("Log-return correlation").unwrap();
    assert_eq!(saying(&app, "-1.00"), 4);

    // The settings panel lists the markets; × takes one out of the matrix.
    app.press("Widget settings").unwrap();
    app.wait_for("id:correlation-matrix-settings").unwrap();

    // Beta instead of the correlation: BTC and ETH move as far as each
    // other, SOL as far the other way.
    app.press("id:correlation-matrix-settings >> label:Figure")
        .unwrap();
    app.press("role:option[Beta]").unwrap();
    app.wait_for("label:Beta of Bybit ETH/USDT against Bybit BTC/USDT: 1.00")
        .unwrap();
    app.wait_for("Log-return beta, row against column").unwrap();
    app.press("id:correlation-matrix-settings >> label:Figure")
        .unwrap();
    app.press("role:option[Correlation]").unwrap();
    app.wait_for("Log-return correlation").unwrap();
    assert!(app.shows("3 of 8"));
    app.press("label:Remove Bybit SOL/USDT PERP USDT-M from the matrix")
        .unwrap();
    app.wait_for("2 of 8").unwrap();
    app.wait_until("a matrix of two", WAIT, |screen| {
        let texts = screen.texts();
        texts.iter().filter(|text| **text == "1.00").count() == 4
            && !texts.contains(&"-1.00")
            && !texts.contains(&"SOL/USDT")
    })
    .unwrap();

    // The readout is of the markets that are left. The settings panel lies
    // over the cells, so it is closed to press one and opened again.
    assert!(app.shows("1h · 200 bars"));
    app.press("label:Close Correlation Matrix settings")
        .unwrap();
    app.press("id:correlation-matrix-cell-0-1").unwrap();
    app.wait_for("Bybit BTC/USDT × Bybit ETH/USDT").unwrap();
    assert!(app.shows("200 bars"));

    // With one market left there is nothing to compare, and the widget
    // says so.
    app.press("Widget settings").unwrap();
    app.wait_for("id:correlation-matrix-settings").unwrap();
    app.press("label:Remove Bybit ETH/USDT PERP USDT-M from the matrix")
        .unwrap();
    app.wait_for("Add a second market to compare it with.")
        .unwrap();
    assert!(app.shows("1 of 8"));
    app.wait_until("a matrix of one", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .filter(|text| **text == "1.00")
            .count()
            == 1
    })
    .unwrap();
    app.press("label:Close Correlation Matrix settings")
        .unwrap();
    app.wait_for_gone("id:correlation-matrix-settings", WAIT)
        .unwrap();
}

#[test]
fn a_full_matrix_in_a_narrow_pane_keeps_its_cells_whole_and_scrolls() {
    let (mut app, _network) = start::<FullHarness>(320.0, 300.0);
    // Every stubbed market but ETH and SOL is BTC's price.
    app.wait_until("the matrix", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .filter(|text| **text == "1.00")
            .count()
            == 64
    })
    .unwrap();
    let id = |part: &str| format!("correlation-matrix-{part}");
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let pane = placed(&app, "correlation-matrix");
    let table = placed(&app, &id("table"));
    let (width, height) = view::smallest(MAX_MARKETS);
    // Wider than the pane, and as high as its rows at their smallest when
    // the pane is shorter than them.
    assert!(pane[2] <= 320.0, "{pane:?}");
    assert!(near(table[2], width), "{table:?} in {pane:?}");
    assert!(table[3] >= height - 0.5, "{table:?}");
    for column in 0..MAX_MARKETS {
        let title = placed(&app, &id(&format!("title-{column}")));
        let cell = placed(&app, &id(&format!("cell-7-{column}")));
        assert!(near(title[2], CELL_WIDTH) && near(cell[2], CELL_WIDTH));
        assert!(near(title[0], cell[0]));
    }
    assert!(near(placed(&app, &id("market-7"))[2], LABEL_WIDTH));
    assert!(placed(&app, &id("market-0"))[3] >= ROW_HEIGHT - 1.5);
    // Its settings say it holds as many markets as a matrix can.
    app.set_viewport(Size::new(px(1280.0), px(800.0))).unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:correlation-matrix-settings").unwrap();
    assert!(app.shows("8 of 8"));
}
