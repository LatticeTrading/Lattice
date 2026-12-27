//! The Bitcoin Mining's view. From the top:
//!
//! - a strip that warns while a request failed or Ferris serves its last
//!   good copy;
//! - the shared plot of a measure over a period ([`period_plot::block`]),
//!   which draws the measure as a line. Over it, a badge each for the
//!   period and the measure, which open their menus; under them, the
//!   latest figure and how far it moved over the period (green up, red
//!   down);
//! - under the hashrate and the difficulty, the epoch under way: how much
//!   of it is mined, on a track, with the blocks left, then a cell each for
//!   the next retarget's estimate, when it is due, the last one, and the
//!   pace of its blocks. Under what miners earn, a cell each for the last
//!   day's revenue, the fees' share of it, the fees a block, and what an
//!   EH/s earned. A setting hides either;
//! - a strip: the hashrate and the difficulty now, or how many blocks a
//!   point averages, and when the data is from, then the credit
//!   mempool.space is given, which opens its own chart.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{BitcoinHashrateSession, Cell, DayFigure, EpochBoard, EpochFigure},
    settings::BitcoinHashrateSettings,
};
use crate::{
    data::ferris::bitcoin::{MiningHistory, MiningSeries},
    shell::clock::{Clock, ClockPrefs},
    theme,
    widgets::{
        TabContext,
        common::{
            access,
            bitcoin::{
                self as common, counted, hashrate,
                period_plot::{self, PeriodSettings},
                short,
            },
            figures::Sign,
            plot::Times,
            request, stats,
        },
    },
};

/// What its test ids start with.
const ID: &str = BitcoinHashrateSettings::TEST_ID;
/// The epoch's progress row, its track's thickness, and the narrowest the
/// track gets.
const PROGRESS_HEIGHT: f32 = 30.0;
const TRACK: f32 = 4.0;
const TRACK_MIN: f32 = 40.0;

/// What the strip says of `history`: the hashrate and the difficulty now,
/// or how many blocks a point of the revenue averages where it is more than
/// one, and when Ferris got it, on the clock `prefs` set.
pub(super) fn summary(history: &MiningHistory, prefs: ClockPrefs) -> String {
    let said = match history {
        MiningHistory::Hashrate(now) => [
            now.current_hashrate.map(hashrate),
            now.current_difficulty
                .map(|difficulty| format!("difficulty {}", short(difficulty))),
        ],
        MiningHistory::Revenue(revenue) => [
            revenue
                .blocks_a_point()
                .filter(|blocks| *blocks >= 1.5)
                .map(|blocks| format!("~{} a point", counted(blocks, "block", "blocks"))),
            None,
        ],
    };
    said.into_iter()
        .chain([request::as_of(history.credit(), prefs)])
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The Bitcoin Mining of `session`, as its tab's settings say.
pub(super) fn hashrate_view(
    session: &Rc<BitcoinHashrateSession>,
    tab: &TabContext<BitcoinHashrateSettings>,
) -> View {
    let (standing, epoch_standing) = (session.plot.standing, session.epoch_standing);
    let (rewards, now) = (session.rewards_standing, session.now_standing);
    let (saved, board, day) = (tab.settings, session.board, session.day);
    let series = computed(move || saved.with(|settings| settings.measure().series()));
    let shown = computed(move || {
        saved.with(|settings| settings.figures().then(|| settings.measure().series()))
    });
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
                        (
                            &standing.get(),
                            match series.get() {
                                MiningSeries::Hashrate => "hashrate",
                                MiningSeries::Revenue => "miner revenue",
                            },
                        ),
                        (&epoch_standing.get(), "difficulty epoch"),
                        (&rewards.get(), "last day's rewards"),
                        (&now.get(), "network hashrate"),
                    ],
                )
            })
            .test_id(&format!("{ID}-warning")),
        )
        // The points are a day apart, or averages: a time of day says
        // nothing.
        .child(period_plot::block(&session.plot, tab, |_| Times::Date))
        .child(dynamic(move || {
            shown.get().map(|series| match series {
                MiningSeries::Hashrate => epoch(board, width),
                MiningSeries::Revenue => earned(day, width),
            })
        }))
        .child(period_plot::strip(ID, &session.plot, summary))
}

/// The epoch under way: its progress, then its figures' cells.
fn epoch(board: Signal<EpochBoard>, width: Signal<f32>) -> View {
    let clock = use_context::<Clock>();
    let cells = grid("epoch-figures", width, move || {
        EpochFigure::ALL
            .into_iter()
            .map(|figure| {
                cell(
                    (figure.id(), figure.title(), figure.hint()),
                    move || {
                        let prefs = clock.map(Clock::get).unwrap_or_default();
                        board.with(|board| board.note(figure, prefs))
                    },
                    move || board.with(|board| board.cell(figure).cloned()),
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

/// What miners earned over the last day: a cell each of `day`.
fn earned(day: Signal<Vec<Cell>>, width: Signal<f32>) -> View {
    let cells = grid("day-figures", width, move || {
        DayFigure::ALL
            .into_iter()
            .enumerate()
            .map(|(at, figure)| {
                let read = move || day.with(|day| day.get(at).cloned());
                cell(
                    (figure.id(), figure.title(), figure.hint()),
                    move || read().map(|cell| cell.note).unwrap_or_default(),
                    read,
                )
            })
            .collect()
    });
    view()
        .test_id(&format!("{ID}-day"))
        .w_full()
        .flex_none()
        .child(cells)
}

/// The figures' cells, as many across as the pane has room for.
fn grid(name: &str, width: Signal<f32>, cells: impl Fn() -> Vec<View> + 'static) -> AnyElement {
    let columns = computed(move || if width.get() >= 440.0 { 4 } else { 2 });
    stats::stat_grid(format!("{ID}-{name}"), columns, cells)
}

/// A figure's cell: what its test id ends in, its title and its tooltip,
/// the `note` beside the title, and what it reads, colored by which way.
fn cell(
    (id, title, hint): (&str, &'static str, &'static str),
    note: impl Fn() -> String + 'static,
    read: impl Fn() -> Option<Cell> + Copy + 'static,
) -> View {
    stats::stat(
        &format!("{ID}-{id}"),
        title,
        note,
        move || read().map(|cell| cell.text).unwrap_or_default(),
        move || match read().map_or(Sign::Flat, |cell| cell.sign) {
            Sign::Flat => theme::TEXT.get(),
            sign => sign.color(),
        },
        move || hint.to_owned(),
    )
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
