//! The Bitcoin Mempool's session: its history's watch, its plot, and what
//! its view says of the period plotted.
//!
//! - The history of a period is one watched request, shared with every
//!   widget plotting the same period and asked again while watched: every
//!   minute over two hours or a day, every ten minutes over longer. The
//!   watch follows the settings: another period is watched before the last
//!   one is let go.
//! - Every measure is read from the one reply.
//! - The plot is made again while the widget shows; a hidden one keeps its
//!   watch and draws nothing.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{BitcoinMempoolSettings, Measure};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            bitcoin::{MempoolHistory, Period},
        },
    },
    format,
    widgets::common::{
        Shared,
        figures::NONE,
        plot::{self, Mode, Plot, Refit},
        request::{self, Standing, State},
    },
};

/// What the plot says in its middle while it has no point: asked for, not
/// answered; answered with none; and not answered at all.
pub(super) const LOADING: &str = "Loading mempool history…";
pub(super) const EMPTY: &str = "No mempool history for this period.";
pub(super) const UNAVAILABLE: &str = "Mempool history unavailable.";
/// How many points the plot looks at until it is fitted to a series.
const UNFITTED: f64 = 100.0;

/// What `measure` plots of `history`: a bar a point that says it, oldest
/// first.
pub(super) fn bars_of(history: &MempoolHistory, measure: Measure) -> Vec<Candle> {
    plot::bars_of(
        history
            .points
            .iter()
            .filter_map(|point| Some((point.time_ms, measure.of(point)?))),
    )
}

/// What the widget says of the period plotted, under its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Readout {
    /// The latest figure, with its unit (`39.65 MvB`).
    pub value: String,
    /// How far it moved over the period (`-20.38%`).
    pub change: String,
    /// How many points are plotted.
    pub points: usize,
}

impl Readout {
    /// The readout of `bars`, the series plotted of `measure`; dashes with
    /// nothing plotted, and no change from a period that began at nothing.
    pub fn of(measure: Measure, bars: &[Candle]) -> Self {
        Self {
            value: bars
                .last()
                .map_or_else(|| NONE.to_owned(), |bar| measure.written(bar.close)),
            change: plot::moved(bars).map_or_else(|| NONE.to_owned(), format::signed_percent),
            points: bars.len(),
        }
    }
}

/// A Bitcoin Mempool's session state: its history, its plot, and what its
/// view says of the period plotted.
pub(crate) struct BitcoinMempoolSession {
    /// The history of the period, as watched.
    pub(super) history: Signal<State<MempoolHistory>>,
    /// How it stands.
    pub(super) standing: Memo<Standing>,
    /// Its plot. Where it looks starts over, on the whole period, when
    /// another series is plotted, and follows the series as it grows until
    /// the user moves it.
    pub(super) plot: Rc<Plot>,
    /// The latest figure and how far it moved, updated while it shows.
    pub(super) readout: Signal<Readout>,
    /// What the plot says in its middle while it has no point.
    pub(super) status: Signal<&'static str>,
}

impl BitcoinMempoolSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BitcoinMempoolSettings>,
    ) -> Self {
        let period = computed(move || settings.with(BitcoinMempoolSettings::period));
        let measure = computed(move || settings.with(BitcoinMempoolSettings::measure));
        let history = request::follow(scope, period, move |period: &Period| {
            ferris.watch_bitcoin_mempool_history(*period)
        });
        let standing =
            computed(move || Standing::read(history.get(), |history| history.credit.stale));
        // The reply as it last came, whatever came after: asking for it
        // again changes nothing that is plotted.
        let data = computed(move || request::data_of(history.get()).map(Shared));

        let plot = Plot::new(Mode::Line, UNFITTED);
        let readout = signal(Readout::of(Measure::DEFAULT, &[]));
        let status = signal(LOADING);
        let refit: Rc<Refit<(Period, Measure)>> = Rc::default();
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                // New data, another period or another measure: the plot
                // draws again.
                {
                    let plot = plot.clone();
                    effect(move || {
                        data.with(|_| ());
                        standing.with(|_| ());
                        period.get();
                        measure.get();
                        plot.mark();
                    });
                }
                let (drawn, refit) = (plot.clone(), refit.clone());
                plot.drive(move || {
                    let plot = &drawn;
                    let (period, measure) = (period.get_untracked(), measure.get_untracked());
                    let (data, standing) = untracked(|| (data.get(), standing.get()));
                    let bars = data
                        .as_ref()
                        .map_or_else(Vec::new, |history| bars_of(&history.0, measure));
                    refit.fit(plot, (period, measure), bars.len());
                    let (held, scene) = plot.frame(&bars, 0, Mode::Line);
                    batch(|| {
                        plot.show(held, scene);
                        readout.try_set(Readout::of(measure, &bars));
                        status.try_set(
                            standing.said(!bars.is_empty(), [LOADING, UNAVAILABLE, EMPTY]),
                        );
                    });
                });
            });
        }

        Self {
            history,
            standing,
            plot,
            readout,
            status,
        }
    }
}
