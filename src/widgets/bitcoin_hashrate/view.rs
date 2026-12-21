//! The Bitcoin Hashrate's view. From the top:
//!
//! - a strip that warns while a request failed or Ferris serves its last
//!   good copy;
//! - the shared plot, which draws the hashrate or the difficulty over the
//!   period as a line. Over it, a badge each for the period and the
//!   measure, which open their menus; under them, the latest figure and
//!   how far it moved over the period (green up, red down);
//! - the epoch under way (hidden by a setting): how much of it is mined,
//!   on a track, with the blocks left, then a cell each for the next
//!   retarget's estimate, when it is due, the last one, and the pace of
//!   its blocks;
//! - a strip: the hashrate and the difficulty now and when the data is
//!   from, then the credit mempool.space is given, which opens its own
//!   chart.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{BitcoinHashrateSession, EpochBoard, EpochFigure},
    settings::{BitcoinHashrateSettings, Measure},
};
use crate::{
    data::ferris::bitcoin::{Hashrate, Period},
    shell::clock::{Clock, ClockPrefs},
    theme,
    widgets::{
        TabContext,
        common::{
            access,
            bitcoin::{self as common, Choice, hashrate, short},
            figures::Sign,
            plot::{self, LINE, PlotLook, Times},
            request, stats,
        },
    },
};

/// What its test ids start with.
const ID: &str = "bitcoin-hashrate";
/// How many figures' lines are under the header.
const FIGURES: usize = 2;
/// The epoch's progress row, its track's thickness, and the narrowest the
/// track gets.
const PROGRESS_HEIGHT: f32 = 30.0;
const TRACK: f32 = 4.0;
const TRACK_MIN: f32 = 40.0;

/// What the strip says of `hashrate`: the hashrate and the difficulty now,
/// and when Ferris got them, on the clock `prefs` set.
pub(super) fn summary(hashrate_now: &Hashrate, prefs: ClockPrefs) -> String {
    [
        hashrate_now.current_hashrate.map(hashrate),
        hashrate_now
            .current_difficulty
            .map(|difficulty| format!("difficulty {}", short(difficulty))),
        request::as_of(&hashrate_now.credit, prefs),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The Bitcoin Hashrate of `session`, as its tab's settings say.
pub(super) fn hashrate_view(
    session: &Rc<BitcoinHashrateSession>,
    tab: &TabContext<BitcoinHashrateSettings>,
) -> View {
    let (standing, epoch_standing) = (session.standing, session.epoch_standing);
    let (saved, board) = (tab.settings, session.board);
    let shown = computed(move || saved.with(BitcoinHashrateSettings::epoch));
    let width = signal(0.0_f32);
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(11.0))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(
            access::warning(move || {
                request::warnings(
                    &common::WORDS,
                    &[
                        (&standing.get(), "hashrate"),
                        (&epoch_standing.get(), "difficulty epoch"),
                    ],
                )
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(dynamic(move || shown.get().then(|| epoch(board, width))))
        .child(strip(session))
}

/// The plot, with its badges and the figures under them.
fn plot(session: &Rc<BitcoinHashrateSession>, tab: &TabContext<BitcoinHashrateSettings>) -> View {
    let saved = tab.settings;
    let (status, readout) = (session.status, session.readout);
    let period = computed(move || saved.with(BitcoinHashrateSettings::period));
    let measure = computed(move || saved.with(BitcoinHashrateSettings::measure));
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(BitcoinHashrateSettings::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A point is a day: a time of day says nothing.
        times: computed(|| Times::Date),
        // Hashes a second or a difficulty: `921.8E`, `134.7T`.
        values: short,
    };
    let period_badge = {
        let tab = tab.clone();
        common::choice_badge(
            format!("{ID}-period"),
            "Period",
            Choice::periods(&Period::HASHRATE),
            move || period.get().id(),
            move |id| {
                if let Some(period) = Period::from_id(id) {
                    tab.save(&saved.get_untracked().with_period(period));
                }
            },
        )
    };
    let measure_badge = {
        let tab = tab.clone();
        common::choice_badge(
            format!("{ID}-measure"),
            "Measure",
            Measure::choices(),
            move || measure.get().id(),
            move |id| {
                if let Some(measure) = Measure::from_id(id) {
                    tab.save(&saved.get_untracked().with_measure(measure));
                }
            },
        )
    };
    let latest = plot::figure(
        move || measure.get().label().to_owned(),
        move || readout.with(|readout| readout.value.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-value"));
    let moved = plot::figure(
        move || period.get().label().to_owned(),
        move || readout.with(|readout| readout.change.clone()),
        move || readout.with(|readout| readout.sign).color(),
    )
    .test_id(&format!("{ID}-change"));
    plot::plot_block(
        &session.plot,
        look,
        vec![period_badge, measure_badge],
        vec![latest, moved],
    )
}

/// The epoch under way: its progress, then its figures' cells, as many
/// across as the pane has room for.
fn epoch(board: Signal<EpochBoard>, width: Signal<f32>) -> View {
    let columns = computed(move || if width.get() >= 440.0 { 4 } else { 2 });
    let clock = use_context::<Clock>();
    let cells = stats::stat_grid(format!("{ID}-epoch-figures"), columns, move || {
        EpochFigure::ALL
            .into_iter()
            .map(|figure| {
                stats::stat(
                    &format!("{ID}-{}", figure.id()),
                    figure.title(),
                    move || {
                        let prefs = clock.map(Clock::get).unwrap_or_default();
                        board.with(|board| board.note(figure, prefs))
                    },
                    move || {
                        board.with(|board| {
                            board
                                .cell(figure)
                                .map(|cell| cell.text.clone())
                                .unwrap_or_default()
                        })
                    },
                    move || match board
                        .with(|board| board.cell(figure).map(|cell| cell.sign))
                        .unwrap_or(Sign::Flat)
                    {
                        Sign::Flat => theme::TEXT.get(),
                        sign => sign.color(),
                    },
                    move || figure.hint().to_owned(),
                )
            })
            .collect()
    });
    view()
        .test_id(&format!("{ID}-epoch"))
        .w_full()
        .flex_none()
        .flex_col()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(progress(board))
        .child(cells)
}

/// The epoch's progress: its title, a track filled as far as the epoch is
/// mined, and what is said of it.
fn progress(board: Signal<EpochBoard>) -> View {
    let mined = move || board.with(|board| board.progress).unwrap_or(0.0) as f32;
    let track = view()
        .test_id(&format!("{ID}-progress-track"))
        .flex_1()
        .min_w(px(TRACK_MIN))
        .h(px(TRACK))
        .flex_row()
        .bg(theme::BORDER)
        .child(
            view()
                .test_id(&format!("{ID}-progress-mined"))
                .h_full()
                .flex_grow(mined)
                .bg(theme::ACCENT),
        )
        .child(view().h_full().flex_grow(move || 1.0 - mined()));
    view()
        .test_id(&format!("{ID}-progress"))
        .h(px(PROGRESS_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .role(AccessibilityRole::Text)
        .label(move || board.with(|board| format!("Difficulty epoch: {}", board.progress_text)))
        .tooltip(crate::ui::hint(|| {
            "The difficulty epoch: 2,016 blocks, after which the difficulty is set again so \
             that blocks come ten minutes apart."
                .to_owned()
        }))
        .child(stats::heading("Epoch").flex_none())
        .child(track)
        .child(
            text(move || board.with(|board| board.progress_text.clone()))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        )
}

/// The strip under the widget: the hashrate and the difficulty now and
/// when they are from, then mempool.space's credit.
fn strip(session: &Rc<BitcoinHashrateSession>) -> View {
    let hashrate = session.hashrate;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        request::data_of(hashrate.get())
            .map(|hashrate| summary(&hashrate, prefs))
            .unwrap_or_default()
    };
    let page = move || {
        untracked(|| request::data_of(hashrate.get()))
            .map(|hashrate| hashrate.credit.source_url.clone())
    };
    common::strip(ID, says, page)
}
