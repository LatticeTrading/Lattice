//! The Account Performance's session ([`AccountPerformanceSession`]): the
//! histories of the accounts its settings name, as one
//! ([`Performance::combined`]), the series it plots of it, and its plot
//! (the widget's data, described in the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{AccountPerformanceSettings, Metric};
use crate::{
    data::{
        Portfolio, SessionScope,
        ferris::Candle,
        portfolio::{Performance, Window},
    },
    format,
    widgets::common::{
        accounts::{AccountSettings, NONE, Reports, Standing, Tone, follow_all, shown},
        plot::{self, Mode, Series, SeriesPlot},
    },
};

/// What the plot says in its middle while it has no point.
pub(super) const LOADING: &str = "Loading account history...";
pub(super) const UNAVAILABLE: &str = "Account history is unavailable.";
pub(super) const EMPTY: &str = "No history for this period.";

/// What `metric` plots of `window`: a bar of one value a sample, oldest
/// first, a second apart at least (two samples of one second are the
/// later one).
pub(super) fn bars_of(window: &Window, metric: Metric) -> Vec<Candle> {
    let points = match metric {
        Metric::Value => &window.value,
        Metric::Pnl => &window.pnl,
    };
    plot::bars_of(points.iter().map(|point| (point.time_ms, point.value)))
}

/// What `metric`'s line of `window` is green above and red below: no
/// profit for its profit and loss, and for its value what it was worth as
/// the window began (a value is never below nothing).
pub(super) fn baseline_of(window: Option<&Window>, metric: Metric) -> f64 {
    match metric {
        Metric::Pnl => 0.0,
        Metric::Value => window
            .and_then(|window| window.value.first())
            .map_or(0.0, |first| first.value),
    }
}

/// What the widget says of the window plotted, beside its controls.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Readout {
    /// What the account made over the window (`+$2,450.00`): its profit
    /// and loss at the window's end less that at its start.
    pub pnl: String,
    /// What colors [`Self::pnl`]; `None` with nothing to say.
    pub tone: Option<Tone>,
    /// What it traded in the window.
    pub volume: String,
}

impl Readout {
    /// The readout of `window`; dashes without one, or with no sample.
    pub fn of(window: Option<&Window>) -> Self {
        let made = window.and_then(|window| {
            let (first, last) = (window.pnl.first()?, window.pnl.last()?);
            Some(last.value - first.value)
        });
        Self {
            pnl: shown(made, format::signed_usd),
            tone: made.map(Tone::of),
            volume: window
                .and_then(|window| window.volume)
                .map_or_else(|| NONE.to_owned(), format::usd),
        }
    }
}

/// What the plot says in its middle of a report standing as `standing`
/// with no point to plot; nothing once it has one.
pub(super) fn said(standing: &Standing, plotted: bool) -> &'static str {
    match standing {
        _ if plotted => "",
        Standing::Unset => "",
        Standing::Loading | Standing::Arriving { .. } => LOADING,
        Standing::Unavailable(_) | Standing::Failed(_) => UNAVAILABLE,
        Standing::Ready | Standing::Stale(_) | Standing::Partial(_) => EMPTY,
    }
}

/// An Account Performance's session state: its accounts' histories, its
/// plot, and what its view says of the window plotted (its watches live in
/// the effect `follow_all` starts).
pub(crate) struct AccountPerformanceSession {
    /// The exchanges that report accounts, which its account's rows list.
    pub(super) portfolio: Portfolio,
    /// The history of each account the settings name, and where they
    /// stand as one.
    pub(super) reports: Reports<Performance>,
    /// Its plot of the window, with what the window made and traded.
    pub(super) plotted: SeriesPlot<Readout>,
}

impl AccountPerformanceSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        portfolio: Portfolio,
        settings: Signal<AccountPerformanceSettings>,
    ) -> Self {
        let accounts = computed(move || settings.with(|settings| settings.accounts().to_vec()));
        let reports = {
            let portfolio = portfolio.clone();
            follow_all(scope, accounts, move |account| {
                portfolio.watch_performance(account)
            })
        };
        // What is plotted: the one account's history, or as one those of
        // the several accounts that have arrived so far.
        let history = computed(move || {
            let arrived = reports.arrived()?;
            Some(match &arrived[..] {
                [(_, only)] => only.clone(),
                several => Rc::new(Performance::combined(
                    several.iter().map(|(_, history)| &**history),
                )),
            })
        });
        // The window and the measure plotted, and how.
        let picked = computed(move || {
            settings.with(|settings| {
                (
                    settings.period(),
                    settings.scope(),
                    settings.metric(),
                    settings.style(),
                )
            })
        });
        // A new report, another account, another window or another style:
        // the series is made again.
        let plotted = SeriesPlot::new(scope, Mode::Signed, Readout::of(None), LOADING, move || {
            let (period, part, metric, style) = picked.get();
            let history = history.get();
            let window = history
                .as_ref()
                .and_then(|history| history.window(period, part));
            let bars = window.map_or_else(Vec::new, |window| bars_of(window, metric));
            Some(Series {
                key: (accounts.get(), period, part, metric),
                mode: style.mode(),
                baseline: Some(baseline_of(window, metric)),
                room: None,
                readout: Readout::of(window),
                status: reports
                    .standing
                    .with(|standing| said(standing, !bars.is_empty())),
                bars: Rc::new(bars),
            })
        });

        Self {
            portfolio,
            reports,
            plotted,
        }
    }
}
