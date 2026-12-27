use nsh_core::{Checked, prelude::*};
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    returns::{Against, Returned, prices_at},
    session::{self, Btc, Compared, EMPTY, LOADING, Readout, UNAVAILABLE, UNFUNDED, UNVALUED},
    settings::{AccountPerformanceSettings, Metric},
};
use crate::{
    data::{
        ferris::Candle,
        portfolio::{Period, Point, Scope, Unavailable, Window},
    },
    widgets::{
        WidgetKind,
        common::{
            accounts::{
                AccountSettings, NONE, Standing, Tone,
                testing::{
                    HISTORY, IDLE, LIMITED, TRADER, TRADER_MAIN, TRADER_SUB, USER, account,
                    accounts, asked, asked_lighter, count, on, start, start_at, txflow_account,
                    workspace_of,
                },
            },
            choice::Choice,
            correlation::Comovement,
            plot::{Mode, Scene, Style, Viewport},
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: no account, a month of the whole account's
    // value, with the grid.
    let defaults = AccountPerformanceSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.period(), defaults.scope(), defaults.metric()),
        (Period::Month, Scope::Total, Metric::Value)
    );
    assert!(defaults.grid() && defaults.accounts().is_empty());
    let written = json!({
        "period": "month", "scope": "total", "metric": "value", "style": "line", "showGrid": true,
    });
    assert_eq!(AccountPerformanceSettings::from(written), defaults);

    // Each choice under its id, beside the account.
    let mut saved = account(USER);
    saved["period"] = json!("allTime");
    saved["scope"] = json!("perps");
    saved["metric"] = json!("pnl");
    saved["style"] = json!("area");
    saved["showGrid"] = json!(false);
    let settings = AccountPerformanceSettings::from(saved.clone());
    assert_eq!(
        (settings.period(), settings.scope(), settings.metric()),
        (Period::AllTime, Scope::Perps, Metric::Pnl)
    );
    assert!(!settings.grid());
    assert_eq!(settings.style(), Style::Area);
    assert_eq!(settings.accounts()[0].address, USER);
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_period(Period::Month)
                .with_scope(Scope::Total)
                .with_metric(Metric::Value)
                .with_style(Style::Line)
                .with_grid(true)
        )
        .unwrap(),
        account(USER)
    );

    // The return against BTC's is a third choice of what is plotted.
    let compared = AccountPerformanceSettings::from(json!({ "metric": "return" }));
    assert_eq!(compared.metric(), Metric::Return);
    assert_eq!(
        serde_json::to_value(&compared).unwrap(),
        json!({ "metric": "return" })
    );

    // A choice it does not know, or of the wrong type, is the default.
    let damaged = AccountPerformanceSettings::from(json!({
        "period": "year", "scope": 7, "metric": null, "style": "bars", "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    // Every choice reads back from what it saves.
    assert!(
        Period::ALL
            .iter()
            .all(|period| Period::from_id(period.id()) == Some(*period))
    );
    assert!(
        Scope::ALL
            .iter()
            .all(|scope| Scope::from_id(scope.id()) == Some(*scope))
    );
}

fn window(value: &[(f64, f64)], pnl: &[(f64, f64)], volume: Option<f64>) -> Window {
    let points = |samples: &[(f64, f64)]| {
        samples
            .iter()
            .map(|(time_ms, value)| Point {
                time_ms: *time_ms,
                value: *value,
            })
            .collect()
    };
    Window {
        period: Period::Day,
        scope: Scope::Total,
        value: points(value),
        pnl: points(pnl),
        volume,
    }
}

#[test]
fn a_window_plots_as_a_bar_a_sample_and_reads_what_it_made() {
    let window = window(
        &[
            (1_000.0, 100.0),
            (61_000.0, 104.5),
            (61_400.0, 105.0),
            (121_999.0, 99.0),
        ],
        &[(1_000.0, 2.0), (61_000.0, 6.5), (121_000.0, 1.0)],
        Some(2_500.75),
    );
    // The value: whole seconds, the later of two samples in one second.
    let bars = session::bars_of(&window, Metric::Value);
    let plotted: Vec<(f64, f64)> = bars.iter().map(|bar| (bar.time, bar.close)).collect();
    assert_eq!(plotted, [(1.0, 100.0), (61.0, 105.0), (121.0, 99.0)]);
    assert!(
        bars.iter()
            .all(|bar| bar.open == bar.close && bar.high == bar.close && bar.low == bar.close)
    );
    // The profit and loss is another series of the same window.
    let made = session::bars_of(&window, Metric::Pnl);
    assert_eq!(made.len(), 3);
    assert_eq!(made[1].close, 6.5);

    // What the window made is counted from its first sample.
    let readout = Readout::of(Some(&window));
    assert_eq!(readout.pnl, "-$1.00");
    assert_eq!(readout.tone, Some(Tone::Loss));
    assert_eq!(readout.volume, "$2,500.75");

    // Nothing sampled, or no window: dashes, and nothing to color.
    let quiet = Readout::of(Some(&self::window(&[], &[], None)));
    assert_eq!((quiet.pnl.as_str(), quiet.volume.as_str()), (NONE, NONE));
    assert_eq!(quiet.tone, None);
    assert_eq!(Readout::of(None), quiet);
    assert!(session::bars_of(&self::window(&[], &[], None), Metric::Value).is_empty());
}

#[test]
fn the_line_is_green_above_its_baseline_and_red_below_it() {
    let window = window(
        &[(1_000.0, 100.0), (61_000.0, 90.0)],
        &[(1_000.0, 2.0), (61_000.0, -3.0)],
        None,
    );
    // Profit and loss about nothing; value about where the window began.
    assert_eq!(session::baseline_of(Some(&window), Metric::Pnl), 0.0);
    assert_eq!(session::baseline_of(Some(&window), Metric::Value), 100.0);
    assert_eq!(session::baseline_of(None, Metric::Value), 0.0);

    // The newest value's mark takes the color of its side.
    let scene = |metric: Metric, style: Style| {
        let bars = session::bars_of(&window, metric);
        Scene::build(&bars, &Viewport::showing(2.0), style.mode(), 200.0, 100.0)
            .with_baseline(session::baseline_of(Some(&window), metric))
    };
    assert!(!scene(Metric::Pnl, Style::Line).last.unwrap().rising);
    assert!(!scene(Metric::Value, Style::Area).last.unwrap().rising);
    let flat = Scene::build(
        &session::bars_of(&window, Metric::Value),
        &Viewport::showing(2.0),
        Mode::Signed,
        200.0,
        100.0,
    );
    assert!(flat.last.unwrap().rising, "90 is above nothing");
}

/// The returns since the first sample, one a bar.
fn line(returned: &Returned) -> Vec<f64> {
    returned.bars.iter().map(|bar| bar.close).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A window of an account sampled every hour: what it was worth and had made.
fn sampled(samples: &[(f64, f64)]) -> Window {
    let at = |read: fn(&(f64, f64)) -> f64| -> Vec<(f64, f64)> {
        samples
            .iter()
            .enumerate()
            .map(|(hour, sample)| (hour as f64 * 3_600_000.0, read(sample)))
            .collect()
    };
    window(&at(|(value, _)| *value), &at(|(_, pnl)| *pnl), None)
}

#[test]
fn a_return_is_of_what_was_made_never_of_money_moved() {
    // Doubled by a deposit alone, then halved by a withdrawal.
    let moved = Returned::of(&sampled(&[(1_000.0, 0.0), (2_000.0, 0.0), (1_000.0, 0.0)]));
    assert_eq!(line(&moved), [0.0, 0.0, 0.0]);
    let read = Compared::of(Some(&moved), &Btc::Waiting);
    assert_eq!((read.made.as_str(), read.tone), ("0.00%", Some(Tone::Flat)));

    // 10% made, a deposit, then 10% of the larger account: compounded.
    let grown = Returned::of(&sampled(&[
        (1_000.0, 50.0),
        (1_100.0, 150.0),
        (5_000.0, 150.0),
        (5_500.0, 650.0),
    ]));
    assert!(near(grown.total().unwrap(), 0.21), "{grown:?}");
    // The plot is about nothing, above and below it.
    assert_eq!(session::baseline_of(None, Metric::Return), 0.0);
}

#[test]
fn a_deposit_counts_from_the_start_of_the_step_it_came_in() {
    // 9,900 came in and 1,000 was made in one step: a tenth of the 10,000 at
    // work, not ten times the 100 there was before.
    let deposited = Returned::of(&sampled(&[(100.0, 0.0), (11_000.0, 1_000.0)]));
    assert!(near(deposited.total().unwrap(), 0.1), "{deposited:?}");
    // What was taken out was at work too: a tenth of the 10,000 before.
    let withdrawn = Returned::of(&sampled(&[(10_000.0, 0.0), (2_000.0, 1_000.0)]));
    assert!(near(withdrawn.total().unwrap(), 0.1), "{withdrawn:?}");
}

#[test]
fn a_step_from_next_to_nothing_has_no_return_and_a_loss_takes_all_at_most() {
    // Not funded yet: it begins with the first sample that is. A step from
    // a few dollars left behind is passed over.
    let sparse = Returned::of(&sampled(&[
        (0.0, 0.0),
        (99.0, 0.0),
        (1_000.0, 0.0),
        (50.0, -950.0),
        (1_050.0, 50.0),
        (1_155.0, 155.0),
    ]));
    let expected = [0.0, -0.95, -0.95, 0.05 * 1.1 - 1.0];
    assert!(
        line(&sparse).iter().zip(expected).all(|(a, b)| near(*a, b)) && sparse.bars.len() == 4,
        "{sparse:?}"
    );
    assert_eq!(sparse.bars[0].time, 7_200.0);

    // Money that came and was lost between two samples with nothing in the
    // account says nothing of a return, and does not end it.
    let emptied = Returned::of(&sampled(&[
        (1_000.0, 0.0),
        (0.0, -100.0),
        (0.0, -7_100.0),
        (0.0, -14_100.0),
        (10_000.0, -14_100.0),
        (11_000.0, -13_100.0),
    ]));
    assert!(
        near(emptied.total().unwrap(), 0.9 * 1.1 - 1.0),
        "{emptied:?}"
    );

    // 5,000 lost by an account that had 1,000: 9,000 came in before it was
    // lost, and half of the 10,000 went.
    let topped = Returned::of(&sampled(&[(1_000.0, 0.0), (5_000.0, -5_000.0)]));
    assert!(near(topped.total().unwrap(), -0.5), "{topped:?}");
    let wiped = Returned::of(&sampled(&[(1_000.0, 0.0), (-20.0, -1_020.0)]));
    assert_eq!(wiped.total(), Some(-1.0));

    // Never funded, there is no return.
    assert!(
        Returned::of(&sampled(&[(20.0, 0.0), (90.0, 70.0)]))
            .bars
            .is_empty()
    );
}

#[test]
fn btc_is_read_at_the_last_close_before_each_sample() {
    let bars: Vec<Candle> = [(0, 10.0), (1, 11.0), (2, 12.0), (6, 16.0)]
        .map(|(hour, close)| Candle {
            time: f64::from(hour) * 3_600.0,
            open: close,
            high: close,
            low: close,
            close,
            volume: None,
        })
        .into();
    let at = |hours: &[f64]| prices_at(&bars, 3_600.0, hours.iter().map(|hour| hour * 3_600.0));
    // The bar still forming at a sample is not read, one closing on it is.
    assert_eq!(
        at(&[0.5, 1.0, 1.9, 3.5]),
        [None, Some(10.0), Some(10.0), Some(12.0)]
    );
    // Where bars are missing there is no price rather than an old one.
    assert_eq!(at(&[4.5, 5.5, 7.0]), [Some(12.0), None, Some(16.0)]);
}

/// BTC's price at each of `count` hours, up and down.
fn btc_prices(count: usize) -> Vec<f64> {
    (0..count)
        .map(|hour| 60_000.0 * (1.0 + 0.02 * (hour as f64 * 1.3).sin()))
        .collect()
}

/// An account that makes twice what BTC does at each of `prices`, with
/// money moved in and out of it on the way.
fn twice(prices: &[f64]) -> Window {
    let (mut value, mut pnl) = (10_000.0, 0.0);
    let mut samples = vec![(value, pnl)];
    for (hour, pair) in prices.windows(2).enumerate() {
        let moved = [0.0_f64, 5_000.0, 0.0, -4_000.0][hour % 4];
        // What comes in is at work from the start of its step.
        let made = (value + moved.max(0.0)) * 2.0 * (pair[1] / pair[0] - 1.0);
        pnl += made;
        value += made + moved;
        samples.push((value, pnl));
    }
    sampled(&samples)
}

#[test]
fn an_account_that_moves_twice_btc_has_a_beta_of_two() {
    let prices = btc_prices(30);
    let at: Vec<Option<f64>> = prices.iter().copied().map(Some).collect();
    let returned = Returned::of(&twice(&prices));
    let read = Compared::of(Some(&returned), &Btc::At(at.clone()));
    assert_eq!(
        (read.beta.as_str(), read.correlation.as_str()),
        ("2.00", "1.00")
    );
    // BTC's line is its return since the first sample.
    assert_eq!(read.line.len(), 30);
    assert_eq!(read.line[0], Some(0.0));
    assert!(near(read.line[9].unwrap(), prices[9] / prices[0] - 1.0));
    assert_eq!(
        read.btc,
        crate::format::signed_percent(prices[29] / prices[0] - 1.0)
    );

    // A price missing on the way takes the two steps it is in.
    let mut holed = at.clone();
    holed[10] = None;
    let against = Against::of(&returned, &holed).unwrap();
    assert_eq!(against.beta.samples(), 27);
    assert!(near(against.beta.value().unwrap(), 2.0));
    // One missing at the start leaves nothing to count from.
    holed[0] = None;
    assert_eq!(Against::of(&returned, &holed), None);
}

#[test]
fn a_figure_there_is_none_of_says_why() {
    let prices = btc_prices(13);
    let returned = Returned::of(&twice(&prices));
    let at = Btc::At(prices.into_iter().map(Some).collect());
    let few = Compared::of(Some(&returned), &at);
    assert_eq!(few.beta, "— Too few samples (12)");
    assert_eq!(few.correlation, few.beta);
    assert!(few.made != NONE && few.btc != NONE);

    // Until BTC's candles come the account is told alone.
    let waiting = Compared::of(Some(&returned), &Btc::Waiting);
    assert_eq!(waiting.made, few.made);
    assert_eq!(
        [&waiting.btc, &waiting.beta, &waiting.correlation],
        [NONE; 3]
    );
    assert!(waiting.line.is_empty());
    let missing = Compared::of(Some(&returned), &Btc::Missing);
    assert_eq!(missing.btc, "— No candles for this period");

    // An account that did nothing has a beta of nothing, and no correlation.
    let prices = btc_prices(25);
    let idle = Returned::of(&sampled(&[(1_000.0, 0.0); 25]));
    let at = Btc::At(prices.into_iter().map(Some).collect());
    let idle = Compared::of(Some(&idle), &at);
    assert_eq!(idle.beta, "0.00");
    assert_eq!(idle.correlation, "— No change in 24 samples");
    assert_eq!(
        Against::of(&Returned::default(), &[]).map(|against| against.beta),
        None::<Comovement>
    );
}

#[test]
fn the_plot_says_why_it_has_no_point_and_nothing_once_it_has_one() {
    assert_eq!(session::said(&Standing::Loading, false), LOADING);
    assert_eq!(session::said(&Standing::Ready, false), EMPTY);
    assert_eq!(
        session::said(&Standing::Stale("offline".to_owned()), false),
        EMPTY
    );
    assert_eq!(
        session::said(&Standing::Failed("offline".to_owned()), false),
        UNAVAILABLE
    );
    assert_eq!(
        session::said(&Standing::Unavailable(Unavailable::NotReported), false),
        UNAVAILABLE
    );
    assert_eq!(session::said(&Standing::Unset, false), "");
    assert_eq!(session::said(&Standing::Ready, true), "");
    assert_eq!(session::said(&Standing::Loading, true), "");
}

/// A workspace of one Account Performance watching the stubbed account.
#[component]
fn Watching() -> impl IntoElement {
    workspace_of(WidgetKind::AccountPerformance, Some(account(USER)))
}

/// One watching an account that never traded.
#[component]
fn Idle() -> impl IntoElement {
    workspace_of(WidgetKind::AccountPerformance, Some(account(IDLE)))
}

/// Whether the bar's figure `id` reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:account-performance-{id} >> text:{read}"))
        .unwrap()
}

#[test]
fn the_plot_shows_the_window_its_settings_pick_of_one_report() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Watching>());

    // A month of the whole account's value by default: the newest value's
    // tag, and what the month made and traded under the header.
    app.wait_for("id:account-performance-last-price").unwrap();
    app.wait_for("12450.0").unwrap();
    assert!(reads(&app, "pnl", "+$2,450.00"));
    assert!(reads(&app, "volume", "$250,000.50"));
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
    // Its samples are hours apart: the axis names their day too.
    assert!(app.shows("Mar 13 17:23"));
    // The header names the account and the period; there is no strip or
    // bar besides.
    assert!(
        app.screen()
            .matches(
                "id:account-performance-header >> label:Change account: Hyperliquid 0x0123…4567"
            )
            .unwrap()
    );
    assert!(reads(&app, "period", "30D"));
    assert!(!app.screen().matches("id:account-performance-bar").unwrap());

    // The period's badge opens the menu of them, the one plotted checked;
    // another is another window of the same report.
    app.press("id:account-performance-period").unwrap();
    app.wait_for("id:account-performance-period-menu").unwrap();
    let checked = |app: &Headless, period: &str| {
        app.screen()
            .accessibility_state(&format!("id:account-performance-period-{period}"))
            .unwrap()
            .checked
            == Some(Checked::True)
    };
    assert!(checked(&app, "month") && !checked(&app, "day"));
    app.press("id:account-performance-period-day").unwrap();
    app.wait_for_gone("id:account-performance-period-menu", WAIT)
        .unwrap();
    app.wait_for("13058.0").unwrap();
    assert!(reads(&app, "pnl", "+$58.00"));
    assert!(reads(&app, "period", "24H"));

    // So is the account's perpetuals alone, and what it made instead of
    // what it was worth, picked in the settings panel, which holds the
    // account too.
    app.press("Widget settings").unwrap();
    app.wait_for("id:account-performance-settings").unwrap();
    assert!(app
        .screen()
        .matches("id:account-performance-settings >> id:account-performance-accounts >> text:0x0123…4567")
        .unwrap());
    app.press("id:account-performance-settings >> label:Of")
        .unwrap();
    app.press("role:option[Perpetuals]").unwrap();
    app.wait_for("8971.00").unwrap();
    assert!(reads(&app, "pnl", "-$29.00"));
    app.press("id:account-performance-settings >> label:Plot")
        .unwrap();
    app.press("role:option[PnL]").unwrap();
    app.wait_for("-29.000").unwrap();
    app.press("label:Close Account Performance settings")
        .unwrap();
    app.wait_for_gone("id:account-performance-settings", WAIT)
        .unwrap();

    // All time runs over years: the axis names each day with its year.
    app.press("id:account-performance-period").unwrap();
    app.press("id:account-performance-period-allTime").unwrap();
    app.wait_for("Mar 13 2025").unwrap();
    assert!(!app.shows("Mar 13 17:23"));
    assert!(reads(&app, "period", "All"));

    // One request carried every window, and nothing else was asked for.
    let requests = asked(&network);
    assert_eq!(count(&requests, "portfolio", USER), 1);
    assert_eq!(requests.len(), 1);
}

/// Whether the header's account badge is named `label`.
fn badge_is(app: &Headless, label: &str) -> bool {
    app.screen()
        .matches(&format!("id:account-performance-header >> label:{label}"))
        .unwrap()
}

#[test]
fn the_account_badge_opens_the_rows_that_list_add_and_take_out_accounts() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Watching>());
    app.wait_for("12450.0").unwrap();
    app.press("id:account-performance-account").unwrap();
    app.wait_for("id:account-performance-account-panel")
        .unwrap();
    const PANEL: &str = "id:account-performance-account-panel";
    const FIELD: &str = "id:account-performance-account-panel >> id:account-performance-address";
    // The account plotted is listed; the field is for the next one.
    assert!(
        app.screen()
            .matches(&format!(
                "{PANEL} >> id:account-performance-accounts >> text:0x0123…4567"
            ))
            .unwrap()
    );
    assert_eq!(app.screen().input_text(FIELD).unwrap(), Some(""));

    // What is no address of the exchange picked is not added.
    app.type_text(FIELD, "vitalik.eth\n").unwrap();
    app.wait_for("id:account-performance-address-problem")
        .unwrap();
    assert!(badge_is(&app, "Change account: Hyperliquid 0x0123…4567"));

    // An address on another exchange: both are plotted as one, and the
    // panel stays for the next.
    app.clear(FIELD).unwrap();
    app.press(&format!("{PANEL} >> label:Exchange")).unwrap();
    app.press("role:option[Lighter]").unwrap();
    app.type_text(
        FIELD,
        &format!("{}\n", TRADER.to_uppercase().replace("0X", "0x")),
    )
    .unwrap();
    app.wait_for("36850.0").unwrap();
    assert!(reads(&app, "pnl", "+$2,950.00"));
    assert!(reads(&app, "volume", "$281,000.50"));
    assert!(reads(&app, "account", "2 accounts"));
    assert!(badge_is(
        &app,
        "Change accounts: Hyperliquid 0x0123…4567, Lighter 0xe117…b9a8"
    ));
    assert!(app.screen().matches(PANEL).unwrap());
    assert_eq!(app.screen().input_text(FIELD).unwrap(), Some(""));
    // Two accounts, each with its wallet and its ×.
    assert_eq!(
        app.screen()
            .count("id:account-performance-accounts >> role:button")
            .unwrap(),
        4
    );
    // Added again, it is still there once, and nothing more is asked for.
    app.type_text(FIELD, &format!("{TRADER}\n")).unwrap();
    app.wait_for("36850.0").unwrap();
    assert!(reads(&app, "account", "2 accounts"));
    assert_eq!(asked_lighter(&network).len(), 5);
    assert_eq!(count(&asked(&network), "portfolio", USER), 1);

    // × takes an account out: the other is plotted alone.
    app.press("id:account-performance-remove-0").unwrap();
    app.wait_for("24400.0").unwrap();
    assert!(reads(&app, "pnl", "+$500.00"));
    assert!(badge_is(&app, "Change account: Lighter 0xe117…b9a8"));

    // Its close button closes it.
    app.press("label:Close Accounts").unwrap();
    app.wait_for_gone(PANEL, WAIT).unwrap();
    app.wait_for("24400.0").unwrap();
}

/// One watching an address with two accounts on Lighter.
#[component]
fn Trading() -> impl IntoElement {
    let saved = json!({ "account": on("lighterxyz", TRADER) });
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn a_lighter_address_plots_its_accounts_together() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Trading>());

    // A month of what its main account and its sub-account are worth
    // together, and made and traded together.
    app.wait_for("24400.0").unwrap();
    assert!(reads(&app, "pnl", "+$500.00"));
    assert!(reads(&app, "volume", "$31,000.00"));
    assert!(badge_is(&app, "Change account: Lighter 0xe117…b9a8"));
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));

    // The day is cut from the same report.
    app.press("id:account-performance-period").unwrap();
    app.press("id:account-performance-period-day").unwrap();
    app.wait_for_gone("id:account-performance-period-menu", WAIT)
        .unwrap();
    assert!(reads(&app, "period", "24H"));
    app.wait_for("+$72.00").unwrap();
    assert!(reads(&app, "volume", "$26,400.00"));

    // Its perpetuals alone are worth it all but its spot; Lighter says what
    // the whole account traded, not what its perpetuals did.
    app.press("Widget settings").unwrap();
    app.wait_for("id:account-performance-settings").unwrap();
    app.press("id:account-performance-settings >> label:Of")
        .unwrap();
    app.press("role:option[Perpetuals]").unwrap();
    app.wait_for("23900.0").unwrap();
    assert!(reads(&app, "pnl", "+$72.00"));
    assert!(reads(&app, "volume", NONE));

    // Its accounts were asked for once, then a week of hours and every day
    // of each; the pool it runs, not at all.
    let requests = asked_lighter(&network);
    assert_eq!(requests.len(), 5, "{requests:?}");
    assert!(requests[0].starts_with("/api/v1/account?by=l1_address&value=0xe117"));
    for index in [TRADER_MAIN, TRADER_SUB] {
        for resolution in ["1h", "1d"] {
            let asked = format!("/api/v1/pnl?by=index&value={index}&resolution={resolution}&");
            assert_eq!(
                requests
                    .iter()
                    .filter(|request| request.starts_with(&asked))
                    .count(),
                1,
                "{asked}"
            );
        }
    }
    assert!(
        asked(&network).is_empty(),
        "nothing is asked of Hyperliquid"
    );
}

/// One watching the same address on Hyperliquid and on Lighter, and an
/// address Lighter holds no account of.
#[component]
fn Everywhere() -> impl IntoElement {
    let saved = accounts(&[on("hyperliquid", USER), on("lighterxyz", TRADER)]);
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn accounts_on_several_exchanges_are_plotted_as_one() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Everywhere>());

    // A month of what both are worth, made and traded, together.
    app.wait_for("36850.0").unwrap();
    assert!(reads(&app, "pnl", "+$2,950.00"));
    assert!(reads(&app, "volume", "$281,000.50"));
    assert!(reads(&app, "account", "2 accounts"));
    assert!(badge_is(
        &app,
        "Change accounts: Hyperliquid 0x0123…4567, Lighter 0xe117…b9a8"
    ));
    assert!(!app.shows("Not every account is shown"));

    // What they made instead, over all time: each counted from its start.
    app.press("id:account-performance-period").unwrap();
    app.press("id:account-performance-period-allTime").unwrap();
    app.wait_for("37200.0").unwrap();
    assert!(reads(&app, "pnl", "+$12,700.00"));

    // Each exchange was asked for its own account, once.
    assert_eq!(count(&asked(&network), "portfolio", USER), 1);
    assert_eq!(asked(&network).len(), 1);
    assert_eq!(asked_lighter(&network).len(), 5);

    // The settings list them, and save them as a list.
    app.press("Widget settings").unwrap();
    app.wait_for("id:account-performance-settings").unwrap();
    // Two accounts, each with its wallet and its ×.
    assert_eq!(
        app.screen()
            .count(
                "id:account-performance-settings >> id:account-performance-accounts >> role:button"
            )
            .unwrap(),
        4
    );
    let saved = AccountPerformanceSettings::from(accounts(&[
        on("hyperliquid", USER),
        on("lighterxyz", TRADER),
    ]));
    assert_eq!(saved.accounts().len(), 2);
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        accounts(&[on("hyperliquid", USER), on("lighterxyz", TRADER)])
    );
}

/// One watching an account on Hyperliquid and one Lighter refuses.
#[component]
fn Halved() -> impl IntoElement {
    let saved = accounts(&[on("hyperliquid", USER), on("lighterxyz", LIMITED)]);
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn an_account_that_cannot_be_read_is_named_over_what_the_others_add_up_to() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Halved>());
    app.wait_for(
        "Not every account is shown. Lighter 0x0000…00ff: Lighter's request limit for this \
         connection was reached; requests resume within a minute",
    )
    .unwrap();
    // The other is plotted alone meanwhile.
    app.wait_for("12450.0").unwrap();
    assert!(reads(&app, "pnl", "+$2,450.00"));
    assert!(reads(&app, "account", "2 accounts"));
}

/// One watching an address Lighter holds no account of.
#[component]
fn Unknown() -> impl IntoElement {
    let saved = json!({ "account": on("lighterxyz", IDLE) });
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn an_address_with_no_account_on_lighter_is_an_empty_account() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Unknown>());
    app.wait_for(EMPTY).unwrap();
    assert!(reads(&app, "pnl", NONE));
    assert!(reads(&app, "volume", "$0.00"));
    assert!(!app.shows("Could not load"));
    assert_eq!(asked_lighter(&network).len(), 1);
}

#[test]
fn an_account_with_no_history_says_so_in_the_plot() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Idle>());
    app.wait_for(EMPTY).unwrap();
    assert!(reads(&app, "pnl", NONE));
    assert!(reads(&app, "volume", "$0.00"));
    assert!(
        !app.screen()
            .matches("id:account-performance-last-price")
            .unwrap()
    );
}

/// One plotting the stubbed account's return against BTC's.
#[component]
fn Comparing() -> impl IntoElement {
    let mut saved = account(USER);
    saved["metric"] = json!("return");
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn the_plot_shows_the_return_beside_btcs_and_leaves_it_again() {
    const HOUR: u64 = 3_600_000;
    let (mut app, network) = start_at(
        nsh_testing::windowed_root::<Comparing>(),
        HISTORY + 60 * HOUR,
    );
    // The account made 50 an hour from 10,000 and BTC 500 from 100,000 at
    // the closes before: the same line.
    app.wait_until("BTC's candles", WAIT, |screen| {
        screen
            .matches("id:account-performance-correlation >> text:1.00")
            .unwrap()
    })
    .unwrap();
    assert!(reads(&app, "return", "+24.50%"));
    assert!(reads(&app, "btc", "+24.50%"));
    assert!(reads(&app, "beta", "1.00"));
    assert!(
        app.screen()
            .matches("id:account-performance-btc-line")
            .unwrap()
    );
    assert!(!app.screen().matches("id:account-performance-pnl").unwrap());
    // The axis is in percent.
    assert!(
        app.screen()
            .matches("id:account-performance-last-price >> text:+24.50%")
            .unwrap()
    );
    // The return says how a deposit counts.
    app.hover("id:account-performance-return").unwrap();
    app.wait_for("Deposits count from the start of the step they came in.")
        .unwrap();
    let candles = |network: &nsh_testing::StubNetwork| -> Vec<serde_json::Value> {
        network
            .requests()
            .into_iter()
            .filter(|request| request.url.ends_with("/v1/fetchOHLCV"))
            .filter_map(|request| match &request.body {
                nsh_engine::HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
                _ => None,
            })
            .collect()
    };
    let asked = candles(&network);
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|body| body["exchange"] == "bybit"
        && body["symbol"] == "BTC/USDT:USDT"
        && body["timeframe"] == "1h"));

    // The day is read from finer candles.
    app.press("id:account-performance-period").unwrap();
    app.press("id:account-performance-period-day").unwrap();
    app.wait_until("the day's candles", WAIT, |screen| {
        screen
            .matches("id:account-performance-btc >> text:+14.48%")
            .unwrap()
    })
    .unwrap();
    assert_eq!(candles(&network).last().unwrap()["timeframe"], "5m");

    // Its value again, as it was: amounts, and no line of BTC's.
    app.press("Widget settings").unwrap();
    app.wait_for("id:account-performance-settings").unwrap();
    app.press("id:account-performance-settings >> label:Plot")
        .unwrap();
    app.press("role:option[Account Value]").unwrap();
    app.wait_for("13058.0").unwrap();
    assert!(reads(&app, "pnl", "+$58.00"));
    assert!(
        !app.screen()
            .matches("id:account-performance-btc-line")
            .unwrap()
    );

    // And the return again: the candles let go are asked for anew.
    app.press("id:account-performance-settings >> label:Plot")
        .unwrap();
    app.press("role:option[Return vs BTC]").unwrap();
    app.wait_until("BTC again", WAIT, |screen| {
        screen
            .matches("id:account-performance-btc >> text:+14.48%")
            .unwrap()
    })
    .unwrap();
}

/// One plotting it over all time.
#[component]
fn ComparingAll() -> impl IntoElement {
    let mut saved = account(USER);
    saved["metric"] = json!("return");
    saved["period"] = json!("allTime");
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn candles_older_than_a_feeds_first_are_asked_for() {
    const DAY: u64 = 86_400_000;
    // A daily feed begins with 720 bars; the history is 900 days old.
    let (mut app, _network) = start_at(
        nsh_testing::windowed_root::<ComparingAll>(),
        HISTORY + 900 * DAY,
    );
    app.wait_until("BTC's older candles", WAIT, |screen| {
        screen
            .matches("id:account-performance-btc >> text:+39.34%")
            .unwrap()
    })
    .unwrap();
}

/// One plotting the return of an account on an exchange that says only what
/// it made.
#[component]
fn Unvalued() -> impl IntoElement {
    let mut saved = txflow_account(USER);
    saved["metric"] = json!("return");
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

/// The same beside an account whose exchange does say what it was worth.
#[component]
fn HalfValued() -> impl IntoElement {
    let mut saved = accounts(&[on("hyperliquid", USER), on("txflow", USER)]);
    saved["metric"] = json!("return");
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn an_account_whose_value_is_not_published_has_no_return() {
    for root in [
        nsh_testing::windowed_root::<Unvalued>(),
        nsh_testing::windowed_root::<HalfValued>(),
    ] {
        let (mut app, _network) = start(root);
        app.wait_for(UNVALUED).unwrap();
        assert!(reads(&app, "return", NONE) && reads(&app, "btc", NONE));
        assert!(!app.shows(UNFUNDED));
    }
}

/// One plotting an account on an exchange that reports no history.
#[component]
fn Untold() -> impl IntoElement {
    let saved = accounts(&[on("gmx", USER)]);
    workspace_of(WidgetKind::AccountPerformance, Some(saved))
}

#[test]
fn an_exchange_without_a_history_says_so() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Untold>());
    app.wait_for("GMX does not report account history.")
        .unwrap();
}
