//! The Bitcoin Hashrate's session: its two watches, its plot, and what its
//! view says of the period plotted and of the epoch under way.
//!
//! - The hashrate of a period, with the retargets inside it, is one
//!   watched request, shared with every widget plotting the same period
//!   and asked again every ten minutes. The watch follows the settings:
//!   another period is watched before the last one is let go.
//! - The difficulty epoch is another, asked again every minute. It is
//!   watched only while the settings show it: hidden, it is neither asked
//!   for nor warned of.
//! - The difficulty is plotted from the retargets: a point a day of the
//!   hashrate's, at the difficulty in force that day ([`difficulty_bars`]).
//! - The plot and the epoch's figures are made again while the widget
//!   shows; a hidden one keeps its watches and makes nothing.

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use super::settings::{BitcoinHashrateSettings, Measure};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            bitcoin::{Epoch, Hashrate, Period},
        },
        net::Watch,
    },
    format,
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        Shared,
        bitcoin::{count, span},
        figures::{NONE, Sign},
        plot::{self, Mode, Plot, Refit},
        request::{self, Standing, State},
    },
};

/// What the plot says in its middle while it has no point: asked for, not
/// answered; answered with none; and not answered at all.
pub(super) const LOADING: &str = "Loading hashrate…";
pub(super) const EMPTY: &str = "No hashrate for this period.";
pub(super) const UNAVAILABLE: &str = "Hashrate unavailable.";
/// How many points the plot looks at until it is fitted to a series.
const UNFITTED: f64 = 100.0;

/// The difficulty over the days `hashrate` has a point for: each day at
/// the difficulty of the last retarget before it. The days before the
/// period's first retarget are at what that retarget moved it from; a
/// period with no retarget is at the difficulty now. The days and the
/// retargets both run oldest first, so each retarget is passed once.
pub(super) fn difficulty_bars(hashrate: &Hashrate) -> Vec<Candle> {
    let before = match hashrate.retargets.first() {
        Some(first) => first
            .change_percent
            .map(|percent| first.difficulty / (1.0 + percent / 100.0))
            .filter(|difficulty| difficulty.is_finite() && *difficulty > 0.0),
        None => hashrate.current_difficulty,
    };
    let mut retargets = hashrate.retargets.iter().peekable();
    let mut in_force = before;
    plot::bars_of(hashrate.hashrates.iter().filter_map(|(time_ms, _)| {
        while let Some(retarget) = retargets.next_if(|retarget| retarget.time_ms <= *time_ms) {
            in_force = Some(retarget.difficulty);
        }
        Some((*time_ms, in_force?))
    }))
}

/// What `measure` plots of `hashrate`, oldest first.
pub(super) fn bars_of(hashrate: &Hashrate, measure: Measure) -> Vec<Candle> {
    match measure {
        Measure::Hashrate => plot::bars_of(hashrate.hashrates.iter().copied()),
        Measure::Difficulty => difficulty_bars(hashrate),
    }
}

/// What the widget says of the period plotted, under its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Readout {
    /// The latest figure plotted (`893.3 EH/s`).
    pub value: String,
    /// How far it moved over the period (`+68.75%`).
    pub change: String,
    /// What colors [`Self::change`], by what shows of it.
    pub sign: Sign,
}

impl Readout {
    /// The readout of `bars`, the series plotted of `measure`; dashes with
    /// nothing plotted.
    pub fn of(measure: Measure, bars: &[Candle]) -> Self {
        let moved = plot::moved(bars);
        Self {
            value: bars
                .last()
                .map_or_else(|| NONE.to_owned(), |bar| measure.written(bar.close)),
            change: moved.map_or_else(|| NONE.to_owned(), format::signed_percent),
            sign: moved.map_or(Sign::Flat, Sign::of_percent),
        }
    }
}

/// One of the epoch's figures, a cell each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EpochFigure {
    /// What the next retarget is estimated to move the difficulty by.
    Estimate,
    /// When it is due.
    Due,
    /// What the last one moved it by.
    Previous,
    /// How far apart this epoch's blocks come.
    BlockTime,
}

impl EpochFigure {
    pub const ALL: [Self; 4] = [Self::Estimate, Self::Due, Self::Previous, Self::BlockTime];

    /// What its test ids end in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Estimate => "estimate",
            Self::Due => "due",
            Self::Previous => "previous",
            Self::BlockTime => "block-time",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Estimate => "Next Retarget",
            Self::Due => "Retarget In",
            Self::Previous => "Last Retarget",
            Self::BlockTime => "Block Time",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Estimate => {
                "What the next retarget is estimated to change the difficulty by, at the pace \
                 this epoch's blocks come, and the block it takes effect at."
            }
            Self::Due => "When the next retarget is estimated to come, and the time until then.",
            Self::Previous => "What the last retarget changed the difficulty by.",
            Self::BlockTime => {
                "How far apart this epoch's blocks come on average. The difficulty is set so \
                 that they come ten minutes apart."
            }
        }
    }
}

/// A cell of the epoch's: what it reads, the note beside its title, and
/// which way it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub text: String,
    pub note: String,
    pub sign: Sign,
}

impl Cell {
    fn plain(text: Option<String>, note: Option<String>) -> Self {
        Self {
            text: text.unwrap_or_else(|| NONE.to_owned()),
            note: note.unwrap_or_default(),
            sign: Sign::Flat,
        }
    }

    /// A change of `percent`, colored by what shows of it.
    fn change(percent: Option<f64>, note: Option<String>) -> Self {
        let fraction = percent.map(|percent| percent / 100.0);
        Self {
            text: fraction.map_or_else(|| NONE.to_owned(), format::signed_percent),
            note: note.unwrap_or_default(),
            sign: fraction.map_or(Sign::Flat, Sign::of_percent),
        }
    }
}

/// What the view says of the epoch under way.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EpochBoard {
    /// How much of the epoch is mined, from 0 to 1; none until it is
    /// known.
    pub progress: Option<f64>,
    /// What is said beside the track (`56.1% · 885 blocks left`). The
    /// share is cut to a tenth, not rounded: an epoch with a block left is
    /// not 100.0% mined.
    pub progress_text: String,
    /// The cells, one an [`EpochFigure`], in their order.
    pub cells: Vec<Cell>,
    /// When the next retarget is estimated to come, in Unix milliseconds.
    pub due_at_ms: Option<f64>,
}

impl EpochBoard {
    /// What `epoch` has to show; dashes for what is missing.
    pub fn of(epoch: Option<&Epoch>) -> Self {
        let progress = epoch.and_then(|epoch| epoch.progress_percent);
        let left = epoch.and_then(|epoch| epoch.remaining_blocks);
        let progress_text = match (progress, left) {
            (None, None) => NONE.to_owned(),
            (progress, left) => [
                progress.map(|percent| format!("{:.1}%", (percent * 10.0).floor() / 10.0)),
                left.map(|left| match count(left) {
                    one if one == "1" => "1 block left".to_owned(),
                    many => format!("{many} blocks left"),
                }),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        };
        let cells = EpochFigure::ALL
            .into_iter()
            .map(|figure| match figure {
                EpochFigure::Estimate => Cell::change(
                    epoch.and_then(|epoch| epoch.estimated_change_percent),
                    epoch
                        .and_then(|epoch| epoch.next_retarget_height)
                        .map(|height| format!("at {}", count(height))),
                ),
                EpochFigure::Due => Cell::plain(
                    epoch.and_then(|epoch| epoch.remaining_time_ms).map(span),
                    None,
                ),
                EpochFigure::Previous => {
                    Cell::change(epoch.and_then(|epoch| epoch.previous_change_percent), None)
                }
                EpochFigure::BlockTime => Cell::plain(
                    epoch.and_then(|epoch| epoch.avg_block_time_ms).map(span),
                    Some("target 10m".to_owned()),
                ),
            })
            .collect();
        Self {
            progress: progress.map(|percent| (percent / 100.0).clamp(0.0, 1.0)),
            progress_text,
            cells,
            due_at_ms: epoch.and_then(|epoch| epoch.estimated_retarget_at_ms),
        }
    }

    /// The note beside `figure`'s title: its cell's, or for when the
    /// retarget is due, the day and the time on the clock `prefs` set.
    pub fn note(&self, figure: EpochFigure, prefs: ClockPrefs) -> String {
        match (figure, self.due_at_ms) {
            (EpochFigure::Due, Some(at)) => {
                clock::format_day_time((at / 1000.0).floor() as i64, prefs)
            }
            _ => self
                .cell(figure)
                .map(|cell| cell.note.clone())
                .unwrap_or_default(),
        }
    }

    /// The cell of `figure`.
    pub fn cell(&self, figure: EpochFigure) -> Option<&Cell> {
        let at = EpochFigure::ALL
            .iter()
            .position(|listed| *listed == figure)?;
        self.cells.get(at)
    }
}

/// A Bitcoin Hashrate's session state: its watches, its plot, and what
/// its view says.
pub(crate) struct BitcoinHashrateSession {
    /// The hashrate of the period, as watched.
    pub(super) hashrate: Signal<State<Hashrate>>,
    /// How each stands.
    pub(super) standing: Memo<Standing>,
    pub(super) epoch_standing: Memo<Standing>,
    /// Its plot. Where it looks starts over, on the whole period, when
    /// another series is plotted, and follows the series as it grows until
    /// the user moves it.
    pub(super) plot: Rc<Plot>,
    /// The latest figure and how far it moved, updated while it shows.
    pub(super) readout: Signal<Readout>,
    /// What the plot says in its middle while it has no point.
    pub(super) status: Signal<&'static str>,
    /// What is said of the epoch, made again while the widget shows.
    pub(super) board: Signal<EpochBoard>,
}

impl BitcoinHashrateSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BitcoinHashrateSettings>,
    ) -> Self {
        let period = computed(move || settings.with(BitcoinHashrateSettings::period));
        let measure = computed(move || settings.with(BitcoinHashrateSettings::measure));
        let hashrate = {
            let ferris = ferris.clone();
            request::follow(scope, period, move |period: &Period| {
                ferris.watch_bitcoin_hashrate(*period)
            })
        };
        // The epoch is watched only while the settings show it: hidden, it
        // has no watch, so it is not asked for and warns of nothing.
        let shown = computed(move || settings.with(BitcoinHashrateSettings::epoch));
        let epoch: Signal<State<Epoch>> = signal(None);
        {
            let held: RefCell<Option<Watch<Epoch>>> = RefCell::new(None);
            effect(move || {
                let shown = shown.get();
                untracked(|| {
                    // Under the session, not this run of the effect.
                    let watch = shown.then(|| scope.run(|| ferris.watch_bitcoin_epoch()));
                    epoch.set(watch.as_ref().map(Watch::state));
                    *held.borrow_mut() = watch;
                });
            });
        }
        let standing =
            computed(move || Standing::read(hashrate.get(), |hashrate| hashrate.credit.stale));
        let epoch_standing =
            computed(move || Standing::read(epoch.get(), |epoch| epoch.credit.stale));
        // The reply as it last came, whatever came after: asking for it
        // again changes nothing that is plotted.
        let data = computed(move || request::data_of(hashrate.get()).map(Shared));

        let plot = Plot::new(Mode::Line, UNFITTED);
        let readout = signal(Readout::of(Measure::DEFAULT, &[]));
        let status = signal(LOADING);
        let board = signal(EpochBoard::of(None));
        let refit: Rc<Refit<(Period, Measure)>> = Rc::default();
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                effect(move || {
                    let next = EpochBoard::of(request::data_of(epoch.get()).as_deref());
                    if board.with_untracked(|board| *board != next) {
                        board.set(next);
                    }
                });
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
                        .map_or_else(Vec::new, |hashrate| bars_of(&hashrate.0, measure));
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
            hashrate,
            standing,
            epoch_standing,
            plot,
            readout,
            status,
            board,
        }
    }
}
