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
//! - the blocks mined last, in a table alike, whose fees and transactions
//!   stand under the projected ones' (hidden by another);
//! - its strip: when the data is from, then the credit mempool.space is
//!   given, which opens its site.
//!
//! The cells and the tables scroll together in a pane too short for them.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{
        BitcoinFeesSession, BlockRow, Board, LOADING, MinedRow, NO_BLOCKS, NO_MINED, Tier, Waiting,
    },
    settings::BitcoinFeesSettings,
};
use crate::{
    shell::clock::{self, Clock, ClockPrefs},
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
/// The narrowest a table's flexible column gets (the fee range's, the
/// pool's): the table scrolls sideways in a pane with less room.
const FLEXIBLE_MIN: f32 = 130.0;

/// The time a row is read at: the second it is, which only an age reads
/// and so follows, and the clock the user set.
#[derive(Clone, Copy)]
struct Now {
    seconds: Signal<i64>,
    clock: Option<Clock>,
}

impl Now {
    fn prefs(self) -> ClockPrefs {
        self.clock.map(Clock::get).unwrap_or_default()
    }
}

/// A column of one of the two tables of blocks.
trait BlockColumn: Copy + PartialEq + 'static {
    /// A row of its table.
    type Row: 'static;

    /// Every column, in order; the first names the block.
    const ALL: &'static [Self];
    /// What the test ids of its table's rows start with, after the
    /// widget's; the table's own ends in an `s` more.
    const NAME: &'static str;
    /// What its table says of a reply without a block.
    const NOTHING: &'static str;

    /// The rows of its table.
    fn rows(board: &Board) -> &[Self::Row];
    fn title(self) -> &'static str;
    fn hint(self) -> &'static str;
    /// Its width; nothing for the flexible one, which takes what the
    /// others leave.
    fn fixed(self) -> Option<f32>;
    /// Whether its cells are figures: set against its right edge.
    fn numeric(self) -> bool;
    /// Whether it is the figure a row is read for, in medium weight.
    fn leads(self) -> bool;
    /// What `row` reads in it.
    fn read(self, row: &Self::Row, now: Now) -> String;
    /// What `row`'s tooltip says.
    fn row_hint(row: &Self::Row, now: Now) -> String;

    /// Its width in a table `table` wide.
    fn width(self, table: f32) -> f32 {
        self.fixed()
            .unwrap_or_else(|| (table - Self::taken()).max(FLEXIBLE_MIN))
    }

    /// What every column but the flexible one takes together.
    fn taken() -> f32 {
        Self::ALL.iter().filter_map(|column| column.fixed()).sum()
    }
}

/// A column of the projected blocks' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Due,
    Median,
    Range,
    Fees,
    Transactions,
    Size,
}

impl BlockColumn for Column {
    type Row = BlockRow;

    const ALL: &'static [Self] = &[
        Self::Due,
        Self::Median,
        Self::Range,
        Self::Fees,
        Self::Transactions,
        Self::Size,
    ];
    const NAME: &'static str = "block";
    const NOTHING: &'static str = NO_BLOCKS;

    fn rows(board: &Board) -> &[BlockRow] {
        &board.blocks
    }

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

    fn fixed(self) -> Option<f32> {
        match self {
            Self::Due | Self::Transactions => Some(64.0),
            Self::Median => Some(76.0),
            Self::Range => None,
            Self::Fees => Some(104.0),
            Self::Size => Some(88.0),
        }
    }

    fn numeric(self) -> bool {
        self != Self::Due
    }

    fn leads(self) -> bool {
        self == Self::Median
    }

    fn read(self, row: &BlockRow, _: Now) -> String {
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

    fn row_hint(row: &BlockRow, _: Now) -> String {
        row.hint.clone()
    }
}

/// A column of the mined blocks' table. Its last three are as wide as the
/// projected blocks', so that the fees and the transactions line up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MinedColumn {
    Height,
    Pool,
    Median,
    Fees,
    Transactions,
    Age,
}

impl BlockColumn for MinedColumn {
    type Row = MinedRow;

    const ALL: &'static [Self] = &[
        Self::Height,
        Self::Pool,
        Self::Median,
        Self::Fees,
        Self::Transactions,
        Self::Age,
    ];
    const NAME: &'static str = "mined-block";
    const NOTHING: &'static str = NO_MINED;

    fn rows(board: &Board) -> &[MinedRow] {
        &board.mined
    }

    fn title(self) -> &'static str {
        match self {
            Self::Height => "Mined",
            Self::Pool => "Pool",
            Self::Median => "Median",
            Self::Fees => "Fees",
            Self::Transactions => "Txs",
            Self::Age => "Age",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Height => "The mined block's height.",
            Self::Pool => "The mining pool that found the block. A dash: mempool.space knows none.",
            Self::Median => {
                "The fee rate at the middle of the block, in sat/vB. A dash: the block is less \
                 than half full, so its middle is empty."
            }
            Self::Fees => "The fees the block collected.",
            Self::Transactions => "The transactions in the block.",
            Self::Age => "How long ago the block was mined, by its miner's clock.",
        }
    }

    fn fixed(self) -> Option<f32> {
        match self {
            Self::Height | Self::Transactions => Some(64.0),
            Self::Pool => None,
            Self::Median => Some(76.0),
            Self::Fees => Some(104.0),
            Self::Age => Some(88.0),
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Height | Self::Pool)
    }

    fn leads(self) -> bool {
        self == Self::Median
    }

    fn read(self, row: &MinedRow, now: Now) -> String {
        match self {
            Self::Height => &row.height,
            Self::Pool => &row.pool,
            Self::Median => &row.median,
            Self::Fees => &row.fees,
            Self::Transactions => &row.transactions,
            Self::Age => return row.age(now.seconds.get()),
        }
        .clone()
    }

    fn row_hint(row: &MinedRow, now: Now) -> String {
        row.hint(now.prefs())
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
    let mined = session.mined_standing;
    let (board, saved) = (session.board, tab.settings);
    let width = signal(0.0_f32);
    let now = Now {
        seconds: clock::ticking_seconds(),
        clock: use_context::<Clock>(),
    };
    let shown = computed(move || saved.with(BitcoinFeesSettings::blocks));
    let mined_shown = computed(move || saved.with(BitcoinFeesSettings::mined));
    let content = view()
        .w_full()
        .flex_col()
        .child(rates(board, width))
        .child(waiting(board, width))
        .child(dynamic(move || {
            shown
                .get()
                .then(|| blocks::<Column>(board, fees, width, now, true))
        }))
        .child(dynamic(move || {
            // The projected blocks' last row ends in a line already.
            let line = !shown.get();
            mined_shown
                .get()
                .then(|| blocks::<MinedColumn>(board, mined, width, now, line))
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
                    &[
                        (&fees.get(), "fee rates"),
                        (&mempool.get(), "mempool"),
                        (&mined.get(), "mined blocks"),
                    ],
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
                    move || board.with(|board| board.rate(tier).is_some_and(|rate| rate.known));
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
                    board.with(|board| board.waits(figure).is_some_and(|figure| figure.known))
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

/// A table of blocks: its titles over a row each, as wide as the pane, or
/// as its columns need, which it then scrolls sideways to; under a `line`
/// of its own unless what is over it ends in one.
fn blocks<C: BlockColumn>(
    board: Signal<Board>,
    standing: Memo<Standing>,
    width: Signal<f32>,
    now: Now,
    line: bool,
) -> View {
    let table = computed(move || width.get().max(C::taken() + FLEXIBLE_MIN));
    let count = computed(move || board.with(|board| C::rows(board).len()));
    let titles = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .children(C::ALL.iter().map(|column| title(*column, table)));
    let rows = dynamic(move || {
        (0..count.get())
            .map(|at| row::<C>(board, table, now, at))
            .collect::<Vec<_>>()
    });
    // The strips say what is loading or wrong; this, that there is none.
    let empty = move || {
        if standing.with(Standing::has_data) && count.get() == 0 {
            C::NOTHING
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
        .test_id(&format!("{ID}-{}s", C::NAME))
        .w(move || px(table.get()))
        .flex_col()
        .child(titles)
        .child(rows)
        .child(nothing);
    let over = if line { 1.0 } else { 0.0 };
    view()
        .w_full()
        .flex_none()
        // The line over the table, its titles and a row a block (one for
        // none).
        .h(move || px(over + TITLE_HEIGHT + count.get().max(1) as f32 * ROW_HEIGHT))
        .border_t(px(over))
        .border_color(theme::BORDER)
        .child(scroll().horizontal().size_full().child(body))
}
/// A column's title, as wide as its cells.
fn title<C: BlockColumn>(column: C, table: Memo<f32>) -> View {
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
    if column.numeric() {
        cell.justify_end()
    } else {
        cell
    }
}

/// The row of the block at `at`: a cell a column.
fn row<C: BlockColumn>(board: Signal<Board>, table: Memo<f32>, now: Now, at: usize) -> View {
    let cells = C::ALL.iter().map(|&column| {
        let cell = text(move || {
            board.with(|board| {
                C::rows(board)
                    .get(at)
                    .map(|row| column.read(row, now))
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
        let cell = if column.numeric() {
            cell.text_right()
        } else {
            cell
        };
        if column == C::ALL[0] {
            cell.text_color(theme::TEXT_MUTED)
        } else if column.leads() {
            cell.font_weight(FontWeight::MEDIUM)
        } else {
            cell
        }
    });
    view()
        .test_id(&format!("{ID}-{}-{at}", C::NAME))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .tooltip(ui::hint(move || {
            board.with(|board| {
                C::rows(board)
                    .get(at)
                    .map(|row| C::row_hint(row, now))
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
