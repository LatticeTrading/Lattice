//! The Bitcoin Fees' view. From the top:
//!
//! - a strip that warns while a request failed or Ferris serves its last
//!   good copy;
//! - the recommended rates, a cell each, as many across as the pane has
//!   room for: the rate in large figures, with its fractions, and in its
//!   tooltip what it gets and how much of the queue pays as much;
//! - what waits, a cell each: the transactions, their size with the
//!   blocks it fills, the fees they pay, and what the next block collects;
//! - the projected blocks, a row each under their titles, which scroll
//!   sideways in a pane too narrow for them (hidden by a setting);
//! - its strip: when the data is from, then the credit mempool.space is
//!   given, which opens its site.
//!
//! The cells and the table scroll together in a pane too short for them.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{BitcoinFeesSession, BlockRow, Board, LOADING, NO_BLOCKS, Tier, Waiting},
    settings::BitcoinFeesSettings,
};
use crate::{
    shell::clock::Clock,
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access, bitcoin as common,
            request::{self, Standing},
            stats,
        },
    },
};

/// What its test ids start with.
const ID: &str = "bitcoin-fees";
/// A rate's figure's size.
const RATE_SIZE: f32 = 16.0;
/// A block's row, and the titles over them, each with the line under it.
const ROW_HEIGHT: f32 = 30.0;
const TITLE_HEIGHT: f32 = 29.0;
const CELL_PADDING: f32 = 8.0;
/// The narrowest the fee range's column gets: the table scrolls sideways
/// in a pane with less room.
const RANGE_MIN: f32 = 130.0;

/// A column of the blocks' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Due,
    Median,
    Range,
    Fees,
    Transactions,
    Size,
}

impl Column {
    const ALL: [Self; 6] = [
        Self::Due,
        Self::Median,
        Self::Range,
        Self::Fees,
        Self::Transactions,
        Self::Size,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Due => "Block",
            Self::Median => "Median",
            Self::Range => "Fee Range",
            Self::Fees => "Fees",
            Self::Transactions => "Txs",
            Self::Size => "Size",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Due => "When the block is due, at a block every ten minutes.",
            Self::Median => "The fee rate half the block's transactions pay more than, in sat/vB.",
            Self::Range => "The lowest and the highest fee rate in the block, in sat/vB.",
            Self::Fees => "The fees the block collects.",
            Self::Transactions => "The transactions in the block.",
            Self::Size => "The block's virtual size.",
        }
    }

    /// Its width; the range's takes what the others leave of `table`.
    fn width(self, table: f32) -> f32 {
        match self {
            Self::Due => 64.0,
            Self::Median => 76.0,
            Self::Range => (table - Self::fixed()).max(RANGE_MIN),
            Self::Fees => 104.0,
            Self::Transactions => 64.0,
            Self::Size => 88.0,
        }
    }

    /// What every column but the range's takes together.
    fn fixed() -> f32 {
        64.0 + 76.0 + 104.0 + 64.0 + 88.0
    }

    /// What `row` reads in it.
    fn read(self, row: &BlockRow) -> String {
        match self {
            Self::Due => &row.due,
            Self::Median => &row.median,
            Self::Range => &row.range,
            Self::Fees => &row.fees,
            Self::Transactions => &row.transactions,
            Self::Size => &row.size,
        }
        .clone()
    }
}

/// How many of `cells` cells go across a pane `width` wide.
fn columns_for(width: f32, cells: usize) -> usize {
    match width {
        width if width >= 96.0 * cells as f32 => cells,
        width if width >= 300.0 => cells.div_ceil(2),
        _ => 2,
    }
}

/// The Bitcoin Fees of `session`, as its tab's settings say.
pub(super) fn fees_view(
    session: &Rc<BitcoinFeesSession>,
    tab: &TabContext<BitcoinFeesSettings>,
) -> View {
    let (fees, mempool) = (session.fees_standing, session.mempool_standing);
    let (board, saved) = (session.board, tab.settings);
    let width = signal(0.0_f32);
    let shown = computed(move || saved.with(BitcoinFeesSettings::blocks));
    let content = view()
        .w_full()
        .flex_col()
        .child(rates(board, width))
        .child(waiting(board, width))
        .child(dynamic(move || {
            shown.get().then(|| blocks(board, fees, width))
        }));
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(scroll().absolute().inset_0().child(content));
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
        .child(
            access::warning(move || {
                request::warnings(
                    &common::WORDS,
                    &[(&fees.get(), "fee rates"), (&mempool.get(), "mempool")],
                )
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(area)
        .child(strip(session))
}

/// The recommended rates, a cell each.
fn rates(board: Signal<Board>, width: Signal<f32>) -> AnyElement {
    let columns = computed(move || columns_for(width.get(), Tier::ALL.len()));
    stats::stat_grid(format!("{ID}-rates"), columns, move || {
        Tier::ALL
            .into_iter()
            .map(|tier| {
                let read = move |read: fn(&super::session::Figure) -> String| {
                    move || board.with(|board| board.rate(tier).map(read).unwrap_or_default())
                };
                let known =
                    move || board.with(|board| board.rate(tier).is_some_and(|rate| rate.is_some()));
                stats::stat(
                    &format!("{ID}-rate-{}", tier.id()),
                    tier.title(),
                    read(|figure| figure.note.clone()),
                    read(|figure| figure.text.clone()),
                    move || {
                        if known() {
                            theme::TEXT.get()
                        } else {
                            theme::TEXT_FAINT.get()
                        }
                    },
                    read(|figure| figure.hint.clone()),
                )
                .text_size(px(RATE_SIZE))
            })
            .collect()
    })
}

/// What waits, a cell each.
fn waiting(board: Signal<Board>, width: Signal<f32>) -> AnyElement {
    let columns = computed(move || columns_for(width.get(), Waiting::ALL.len()));
    stats::stat_grid(format!("{ID}-waiting"), columns, move || {
        Waiting::ALL
            .into_iter()
            .map(|figure| {
                let read = move |read: fn(&super::session::Figure) -> String| {
                    move || board.with(|board| board.waits(figure).map(read).unwrap_or_default())
                };
                let known = move || {
                    board.with(|board| board.waits(figure).is_some_and(|figure| figure.is_some()))
                };
                stats::stat(
                    &format!("{ID}-waiting-{}", figure.id()),
                    figure.title(),
                    read(|figure| figure.note.clone()),
                    read(|figure| figure.text.clone()),
                    move || {
                        if known() {
                            theme::TEXT.get()
                        } else {
                            theme::TEXT_FAINT.get()
                        }
                    },
                    read(|figure| figure.hint.clone()),
                )
            })
            .collect()
    })
}

/// The projected blocks: their titles over a row each, as wide as the
/// pane, or as its columns need, which it then scrolls sideways to.
fn blocks(board: Signal<Board>, standing: Memo<Standing>, width: Signal<f32>) -> View {
    let table = computed(move || width.get().max(Column::fixed() + RANGE_MIN));
    let count = computed(move || board.with(|board| board.blocks.len()));
    let titles = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .children(Column::ALL.into_iter().map(|column| title(column, table)));
    let rows = dynamic(move || {
        (0..count.get())
            .map(|at| row(board, table, at))
            .collect::<Vec<_>>()
    });
    // The strips say what is loading or wrong; this, that nothing waits.
    let empty = move || {
        if standing.with(Standing::has_data) && count.get() == 0 {
            NO_BLOCKS
        } else {
            ""
        }
    };
    let nothing = view()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .text_color(theme::TEXT_FAINT)
        .style_when(move || count.get() > 0, |s| s.hidden())
        .child(text(move || empty().to_owned()));
    let body = view()
        .test_id(&format!("{ID}-blocks"))
        .w(move || px(table.get()))
        .flex_col()
        .child(titles)
        .child(rows)
        .child(nothing);
    view()
        .w_full()
        .flex_none()
        // The line over the table, its titles and a row a block (one for
        // none).
        .h(move || px(1.0 + TITLE_HEIGHT + count.get().max(1) as f32 * ROW_HEIGHT))
        .border_t_1()
        .border_color(theme::BORDER)
        .child(scroll().horizontal().size_full().child(body))
}

/// A column's title, as wide as its cells.
fn title(column: Column, table: Memo<f32>) -> View {
    let cell = view()
        .h_full()
        .w(move || px(column.width(table.get())))
        .flex_none()
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .tooltip(ui::hint(move || column.hint().to_owned()))
        .child(
            text(column.title())
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    if column == Column::Due {
        cell
    } else {
        cell.justify_end()
    }
}

/// The row of the block at `at`: a cell a column.
fn row(board: Signal<Board>, table: Memo<f32>, at: usize) -> View {
    let cells = Column::ALL.into_iter().map(|column| {
        let cell = text(move || {
            board.with(|board| {
                board
                    .blocks
                    .get(at)
                    .map(|row| column.read(row))
                    .unwrap_or_default()
            })
        })
        .w(move || px(column.width(table.get())))
        .h_full()
        .flex_none()
        .px(px(CELL_PADDING))
        .number_of_lines(1)
        // A cell is as tall as its row.
        .inline_style(ui::middle())
        .tabular_nums();
        match column {
            Column::Due => cell.text_color(theme::TEXT_MUTED),
            Column::Median => cell.text_right().font_weight(FontWeight::MEDIUM),
            _ => cell.text_right(),
        }
    });
    view()
        .test_id(&format!("{ID}-block-{at}"))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .tooltip(ui::hint(move || {
            board.with(|board| {
                board
                    .blocks
                    .get(at)
                    .map(|row| row.hint.clone())
                    .unwrap_or_default()
            })
        }))
        .children(cells)
}

/// The strip under the widget: when the rates are from, then
/// mempool.space's credit.
fn strip(session: &Rc<BitcoinFeesSession>) -> View {
    let (fees, standing) = (session.fees, session.fees_standing);
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        match fees.with(|state| state.data.clone()) {
            Some(fees) => request::as_of(&fees.credit, prefs)
                .map(|at| format!("Fee rates in sat/vB · {at}"))
                .unwrap_or_else(|| "Fee rates in sat/vB".to_owned()),
            None if standing.get() == Standing::Loading => LOADING.to_owned(),
            None => String::new(),
        }
    };
    let page = move || {
        untracked(|| fees.with(|state| state.data.clone()))
            .map(|fees| fees.credit.source_url.clone())
    };
    common::strip(ID, says, page)
}
