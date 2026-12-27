//! The Funding Heatmap's view, a column of full-width blocks:
//!
//! - its bar: what the map is of and its color scale, or while a cell (or a
//!   coin's name) is pointed at, or was pressed last, what that is: the
//!   coin, the time, the market, and its rate in full or why it has none;
//!   then the one select that says what the columns are;
//! - what is loading or wrong, as strips hidden while there is nothing;
//! - the map: titles over a virtualized list of rows, a coin each. The
//!   columns share the pane's width between them, so a pane of any width
//!   shows all of them: a cell writes its rate to a tenth, whole, or in a
//!   pane too narrow for that not at all ([`written`]), and its color stays.
//!
//! A cell with a rate is filled ([`heat::fill`]), one of a rate of zero with
//! the plain surface; one without a rate is left empty.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    board::{self, Board, Cell, Column, FULL_RATE, NONE, Note, Row, percent, text_size, written},
    session::{Heat, Status},
    settings::{COLUMNS, Columns, HeatSettings},
};
use crate::{
    data::ferris::coin::Key,
    data::markets::Found,
    exchanges, format, theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared,
            access::{Voice, strip_when, warning},
            aimed,
            choice::{Choice, choice_select},
            exchange_logo, heat, sends, table,
        },
    },
};

/// What its test ids start with.
const ID: &str = "funding-heatmap";
/// A row, with the line under it.
const ROW_HEIGHT: f32 = 26.0;
/// The titles: 28 and their line.
const TITLE_HEIGHT: f32 = 29.0;
/// The coins' column: a name of eight characters, 7 in from each edge.
const LABEL_WIDTH: f32 = 68.0;
const LABEL_PADDING: f32 = 7.0;
/// The scrollbar's room beside the columns, while there is one.
const BAR_WIDTH: f32 = 10.0;
/// The narrowest cell with a line at its right: under it the lines would
/// outweigh the color.
const RULED: f32 = 18.0;
/// How much of its color the figure of an old rate keeps.
const STALE: f32 = 0.6;
/// The select's width in the bar: `View By exchange` and its padding.
const SELECT_WIDTH: f32 = 128.0;
/// The bar's rate: `-1095.00%` and its padding, and with `a year` after it.
const RATE_WIDTH: f32 = 84.0;
const RATE_WIDE: f32 = 128.0;
/// The pane width at and under which the bar keeps to what a cell is.
const NARROW: f32 = 560.0;
/// How the titles draw exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT_MUTED,
    initials_size: 6.0,
    boxed: true,
};

/// The place read out: a row, and the column of a cell of it.
type Place = (usize, Option<usize>);

/// How wide the map's columns are: they share what the names leave, in whole
/// points, so a line between two is one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Widths {
    room: f32,
    columns: usize,
}

impl Widths {
    fn of(self, column: usize) -> f32 {
        let edge = |at: usize| (self.room * at as f32 / self.columns.max(1) as f32).round();
        (edge(column + 1) - edge(column)).max(0.0)
    }

    /// The width of the narrowest: what the columns' text is made for, so
    /// they all write alike.
    fn least(self) -> f32 {
        (self.room / self.columns.max(1) as f32).floor()
    }
}

/// What the bar says of a place of the map.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    coin: Rc<str>,
    /// The time and the market, or what is not of one cell.
    detail: String,
    rate: Option<f64>,
}

/// What the bar says of the row's `column`, or of the row.
fn reading(board: &Board, (row, column): Place) -> Option<Reading> {
    let row = board.rows.get(row)?;
    let coin: Rc<str> = Key::read(&row.coin).spoken().into();
    let Some(column) = column else {
        let volume = match row.volume {
            Some(volume) => format!("24h volume {}", format::compact_usd(volume)),
            None => "24h volume not published".to_owned(),
        };
        return Some(Reading {
            coin,
            detail: format!("Mean of its row · {volume}"),
            rate: row.mean,
        });
    };
    let (cell, column) = (row.cells.get(column)?, board.columns.get(column)?);
    let mut parts: Vec<String> = Vec::new();
    if matches!(column, Column::Time { .. }) || cell.market.is_none() {
        parts.push(column.name());
    }
    if let Err(why) = cell.rate {
        parts.push(why.says());
    } else if let Some(note) = cell.note {
        parts.push(note.says().to_owned());
    }
    parts.extend(cell.market.as_ref().map(|market| market.name()));
    Some(Reading {
        coin,
        detail: parts.join(" · "),
        rate: cell.rate.ok(),
    })
}

/// What `rate` is as a part of a full one; nothing for one that reads zero.
fn part(rate: f64) -> f64 {
    if percent(rate) == "0.00%" {
        0.0
    } else {
        rate / FULL_RATE
    }
}

/// A cell's fill: its rate's, and none without one.
fn fill(rate: Option<f64>, lifted: bool) -> AdaptiveColor {
    match rate {
        Some(rate) => heat::fill(part(rate), lifted),
        None if lifted => theme::SURFACE.get(),
        None => theme::BACKGROUND.opacity(0.0).get(),
    }
}

/// The map of `session`, as its tab's settings say.
pub(super) fn heatmap_view(session: &Rc<Heat>, tab: &TabContext<HeatSettings>) -> View {
    let (saved, board, status) = (tab.settings, session.board, session.status);
    // Unmeasured counts as wide, so the first frame has the whole bar.
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    let focus = signal(None::<Place>);
    // Another view or another exchange is another map.
    let of = computed(move || saved.with(|s| (s.columns(), s.exchange().to_owned())));
    effect(move || {
        of.with(|_| ());
        focus.set(None);
    });
    let read = computed(move || {
        let place = focus.get()?;
        board.with(|board| reading(&board.0, place))
    });

    let loading = strip_when(
        move || match status.get() {
            Status::Loading => Some("Loading exchanges…".to_owned()),
            Status::Ready => board.with(|board| board.0.loading.clone()),
            Status::Failed(_) | Status::Unserved => None,
        },
        Voice::Plain,
    );
    let failed = strip_when(
        move || match status.get() {
            Status::Failed(why) => Some(format!("Could not load exchanges: {why}")),
            _ => None,
        },
        Voice::Failed,
    );
    let troubles = warning(move || match status.get() {
        Status::Ready => board.with(|board| {
            let troubles = &board.0.troubles;
            (!troubles.is_empty()).then(|| troubles.join(" "))
        }),
        Status::Unserved => Some(saved.with(|settings| match settings.columns() {
            Columns::Time => format!(
                "{} serves no funding statistics. Choose another exchange in the settings.",
                exchanges::display_name(settings.exchange())
            ),
            Columns::Exchange => "No exchange reports funding statistics.".to_owned(),
        })),
        Status::Loading | Status::Failed(_) => None,
    });

    table::frame(ID)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(
            table::bar()
                .child(summary(saved, board).style_when(move || reads(read), |s| s.hidden()))
                .child(scale().style_when(move || reads(read) || narrow.get(), |s| s.hidden()))
                .child(named(read).style_when(move || !reads(read), |s| s.hidden()))
                .child(rate(read, narrow).style_when(move || !reads(read), |s| s.hidden()))
                .child(choice_select(tab, &COLUMNS, SELECT_WIDTH)),
        )
        .child(failed)
        .child(troubles.test_id(&format!("{ID}-warning")))
        .child(loading.test_id(&format!("{ID}-loading")))
        .child(map(session, focus, tab))
}

fn reads(read: Memo<Option<Reading>>) -> bool {
    read.with(Option::is_some)
}

/// What the map is of, while no place of it is read out.
fn summary(saved: Memo<HeatSettings>, board: Signal<Shared<Board>>) -> View {
    let said = computed(move || {
        let of = saved.with(|settings| match settings.columns() {
            Columns::Time => format!(
                "{} · Funding a year, % · {}, UTC",
                exchanges::display_name(settings.exchange()),
                settings.span().days()
            ),
            Columns::Exchange => {
                format!("Funding a year, % · {}", settings.period().label())
            }
        });
        let coins = board.with(|board| board.0.rows.len());
        let named = saved.with(|settings| !settings.assets().is_empty());
        match coins {
            0 => of,
            1 => format!("{of} · 1 coin"),
            _ if named => format!("{of} · {coins} coins"),
            _ => format!("{of} · {coins} coins by 24h volume"),
        }
    });
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .px(px(10.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .test_id(&format!("{ID}-summary"))
        .tooltip(ui::hint(move || said.get()))
        .child(text(move || said.get()).flex_1().min_w(px(0.0)).truncate())
}

/// The color scale: from shorts paying a full rate to longs paying it.
fn scale() -> View {
    let ends = [-FULL_RATE, FULL_RATE].map(|rate| format::grouped(rate, 0) + "%");
    let label = format!(
        "Cell color: from {} a year, shorts pay, to {}, longs pay",
        ends[0], ends[1]
    );
    heat::scale(ends, label).test_id(&format!("{ID}-scale"))
}

/// The coin read out, then the time and the market.
fn named(read: Memo<Option<Reading>>) -> View {
    let of = move |part: fn(&Reading) -> &str| {
        move || {
            read.with(|read| {
                read.as_ref()
                    .map_or_else(String::new, |read| part(read).to_owned())
            })
        }
    };
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .overflow_hidden()
        .test_id(&format!("{ID}-reading"))
        .child(
            text(of(|read| &read.coin))
                .flex_none()
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(of(|read| &read.detail))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        )
}

/// The rate read out, in full, or a dash.
fn rate(read: Memo<Option<Reading>>, narrow: Memo<bool>) -> View {
    let rate = move || read.with(|read| read.as_ref().and_then(|read| read.rate));
    view()
        .h_full()
        .w(move || px(if narrow.get() { RATE_WIDTH } else { RATE_WIDE }))
        .flex_none()
        .flex_row()
        .items_center()
        .justify_end()
        .px(px(10.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || match rate().map(part) {
            Some(part) if part > 0.0 => theme::POSITIVE.get(),
            Some(part) if part < 0.0 => theme::NEGATIVE.get(),
            _ => theme::TEXT_MUTED.get(),
        })
        .test_id(&format!("{ID}-rate"))
        .child(
            text(move || match rate() {
                Some(rate) if narrow.get() => percent(rate),
                Some(rate) => format!("{} a year", percent(rate)),
                None => NONE.to_owned(),
            })
            .number_of_lines(1)
            .tabular_nums(),
        )
}

/// What the rows' and titles' cells are made from.
#[derive(Clone)]
struct Cells {
    session: Rc<Heat>,
    tab: TabContext<HeatSettings>,
    board: Signal<Shared<Board>>,
    widths: Memo<Widths>,
    focus: Signal<Option<Place>>,
}

/// The titles over the rows, which scroll under them with the scrollbar
/// beside them.
fn map(session: &Rc<Heat>, focus: Signal<Option<Place>>, tab: &TabContext<HeatSettings>) -> View {
    let board = session.board;
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let count = move || board.with(|board| board.0.rows.len());
    let widths = computed(move || {
        let size = viewport.get();
        let scrolls = count() as f32 * ROW_HEIGHT > size.height.0 - TITLE_HEIGHT;
        let bar = if scrolls { BAR_WIDTH } else { 0.0 };
        Widths {
            room: (size.width.0 - LABEL_WIDTH - bar).max(0.0).floor(),
            columns: board.with(|board| board.0.columns.len()),
        }
    });
    let cells = Cells {
        session: session.clone(),
        tab: tab.clone(),
        board,
        widths,
        focus,
    };
    let list = element_ref();
    let vertical = RowScroll::new(list, ROW_HEIGHT, count);
    // The scroll keys are the map's while the pointer is over it.
    let hovered = signal(false);
    vertical.bind_keys(move || hovered.get());
    let titles = titles(&cells);
    let rows = vertical
        .drive(nsh_core::element::list(count, move |at: Position| {
            row(&cells, at)
        }))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0))
        .label("Coins");
    view()
        .test_id(&format!("{ID}-map"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden()
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| {
            hovered.set(false);
            focus.set(None);
        })
        .child(
            view()
                .absolute()
                .inset_0()
                .flex_col()
                .child(titles)
                .child(rows),
        )
        .child(
            vertical
                .scrollbar("Scroll coins")
                .absolute()
                .top(px(TITLE_HEIGHT))
                .bottom(px(0.0))
                .right(px(0.0)),
        )
}

/// The titles: a cell a column, lit while a cell of it is read out.
fn titles(cells: &Cells) -> View {
    let Cells {
        board,
        widths,
        focus,
        ..
    } = *cells;
    let columns = computed(move || board.with(|board| board.0.columns.clone()));
    let said = computed(move || {
        let width = widths.get().least();
        columns.with(|columns| board::titles(columns, width))
    });
    view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .style_when(move || columns.with(Vec::is_empty), |s| s.hidden())
        .child(
            titled(view().w(px(LABEL_WIDTH)).border_r_1().px(px(LABEL_PADDING)))
                .text_color(theme::TEXT_FAINT)
                .child(text("Coin").number_of_lines(1)),
        )
        .child(each(
            move || columns.get().into_iter().enumerate().collect::<Vec<_>>(),
            |(at, column)| (*at, column.key()),
            move |column, _| {
                let (at, column) = column.get_untracked();
                title(at, &column, said, widths, focus)
            },
        ))
}

/// A cell of the titles' row, in its text.
fn titled(cell: View) -> View {
    cell.h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .border_color(theme::BORDER)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
}

fn title(
    at: usize,
    column: &Column,
    titles: Memo<Vec<String>>,
    widths: Memo<Widths>,
    focus: Signal<Option<Place>>,
) -> View {
    let width = computed(move || widths.get().of(at));
    let least = computed(move || widths.get().least());
    let name = column.name();
    let logo = match column {
        Column::Exchange(exchange) => Some(exchange_logo(exchange, LOGO)),
        Column::Time { .. } => None,
    };
    let said = computed(move || titles.with(|titles| titles.get(at).cloned().unwrap_or_default()));
    titled(view().w(move || px(width.get())))
        .justify_center()
        .gap(px(4.0))
        .text_size(move || px(text_size(least.get())))
        .style_when(move || least.get() >= RULED, |s| s.border_r_1())
        .text_color(move || {
            if focus.get().is_some_and(|(_, column)| column == Some(at)) {
                theme::ACCENT.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        })
        .role(AccessibilityRole::Text)
        .label(name.clone())
        .tooltip(ui::hint(move || name.clone()))
        .test_id(&format!("{ID}-title-{at}"))
        .children(logo)
        .child(
            text(move || said.get())
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .style_when(move || said.with(String::is_empty), |s| s.hidden()),
        )
}

/// The row at its place: the coin's name, then a cell a column.
fn row(cells: &Cells, at: Position) -> View {
    let (board, widths, made) = (cells.board, cells.widths, cells.clone());
    let columns = computed(move || widths.get().columns);
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(name(
            cells,
            computed(move || board.with(|board| board.0.rows.get(at.index()).cloned())),
            at,
        ))
        .child(dynamic(move || {
            (0..columns.get())
                .map(|column| cell(&made, at, column))
                .collect::<Vec<_>>()
        }))
}

/// A coin's name at the side of its row: a press sends its market that
/// trades most.
fn name(cells: &Cells, row: Memo<Option<Row>>, at: Position) -> View {
    let (session, focus) = (cells.session.clone(), cells.focus);
    let part = move |part: for<'a> fn(Key<'a>) -> &'a str| {
        move || {
            row.with(|row| {
                let coin = row.as_ref().map(|row| part(Key::read(&row.coin)));
                coin.unwrap_or_default().to_owned()
            })
        }
    };
    let cell = view()
        .w(px(LABEL_WIDTH))
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(LABEL_PADDING))
        .border_r_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_color(move || {
            if focus.get().is_some_and(|(row, _)| row == at.index()) {
                theme::ACCENT.get()
            } else {
                theme::TEXT.get()
            }
        })
        .on_mouse_enter(move |_: &MouseEvent| focus.set(Some((at.index(), None))))
        .child(
            text(part(|key| key.ticker))
                .min_w(px(0.0))
                .flex_shrink(1.0)
                .truncate()
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            text(part(|key| key.apart.unwrap_or_default()))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .pl(px(4.0))
                .text_size(px(9.0))
                .text_color(theme::TEXT_FAINT),
        );
    sends(cell, Ground::Bar, &cells.tab, move || -> Option<Found> {
        let market = row.with(|row| row.as_ref().map(|row| row.market.clone()))?;
        session.market(&market)
    })
}

/// The cell of the row at its place and `column`: a press reads it out, and
/// sends the market it went down on to the link color.
fn cell(cells: &Cells, at: Position, column: usize) -> View {
    let Cells {
        board,
        widths,
        focus,
        ..
    } = *cells;
    let (session, tab) = (cells.session.clone(), cells.tab.clone());
    let shown = computed(move || {
        board.with(|board| {
            let row = board.0.rows.get(at.index())?;
            row.cells.get(column).cloned()
        })
    });
    let of = move |read: fn(&Cell) -> Option<f64>| shown.with(|cell| cell.as_ref().and_then(read));
    let rate = move || of(|cell| cell.rate.ok());
    let width = computed(move || widths.get().of(column));
    let least = computed(move || widths.get().least());
    let place = move || (at.index(), Some(column));
    let cell = view()
        .w(move || px(width.get()))
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .border_color(theme::BORDER)
        .style_when(move || least.get() >= RULED, |s| s.border_r_1())
        .bg(move || fill(rate(), false))
        .role(AccessibilityRole::Button)
        .test_id(&format!("{ID}-cell-{column}"))
        // A map has a thousand cells: the keyboard stops at the coins.
        .focusable(false)
        .label(move || {
            board.with(|board| {
                reading(&board.0, place()).map_or_else(String::new, |read| {
                    let rate = match read.rate {
                        Some(rate) => format!("{} a year", percent(rate)),
                        None => "no rate".to_owned(),
                    };
                    format!("{} · {}: {rate}", read.coin, read.detail)
                })
            })
        })
        .hover(move |s| s.bg(move || fill(rate(), true)))
        .active(|s| s.bg(theme::BORDER))
        .on_mouse_enter(move |_: &MouseEvent| focus.set(Some(place())))
        .child(
            text(move || rate().map_or_else(String::new, |rate| written(rate, least.get())))
                .number_of_lines(1)
                .tabular_nums()
                .text_size(move || px(text_size(least.get())))
                .text_color(move || {
                    if shown.with(|cell| {
                        cell.as_ref()
                            .is_some_and(|cell| cell.note == Some(Note::Stale))
                    }) {
                        theme::TEXT.opacity(STALE).get()
                    } else {
                        theme::TEXT.get()
                    }
                }),
        );
    aimed(
        cell,
        move || shown.with(|cell| cell.as_ref().and_then(|cell| cell.market.clone())),
        move |market| {
            focus.set(Some(place()));
            if let Some(market) = market.and_then(|market| session.market(&market)) {
                tab.link_market(&market);
            }
        },
    )
}
