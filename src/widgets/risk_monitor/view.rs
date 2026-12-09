//! The Risk Monitor's view: the frame every account widget has (the
//! accounts' strip, what could not be read, the form while no account is
//! set: [`account_frame`]) around two tables that scroll as one.
//!
//! - The accounts: a line each, under titles: the account (its exchange's
//!   logo and its address in short), what it is worth, the margin its
//!   positions hold with how much of its equity that is, its effective
//!   leverage, its free collateral, and how far the position nearest its
//!   liquidation is from it, in that position's band's color.
//! - The positions: a row each, the nearest its liquidation first: the
//!   market (whose it is, while several accounts show; its instrument,
//!   which way it faces, green long and red short, and its leverage
//!   setting), its size, what it is worth, its mark and liquidation prices,
//!   how far apart they are in percent of the mark with its band's tag, and
//!   the margin it holds. A row in the warning band is tinted in the
//!   warning color and one in the danger band in red; a position with no
//!   liquidation price reads a dash and has no tint. The rows of the market
//!   the widget's link color was last sent come first, with an accent edge.
//! - Under them: that nothing is open, once every account has said so, and
//!   what could not be shown (an account with no margin summary, positions
//!   with no liquidation price).
//!
//! A row is made once per position and its cells follow its row's values,
//! so a new report or price rewrites text and makes no view.

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    risk::Band,
    session::{AccountRow, RiskSession, Row},
    settings::RiskMonitorSettings,
};
use crate::{
    data::portfolio::Direction,
    theme,
    widgets::{
        TabContext,
        common::accounts::{account_frame, mark_view},
    },
};

/// What its test ids start with.
const ID: &str = "risk-monitor";
/// A row's height, and a title's, each with the line under it.
const ROW_HEIGHT: f32 = 37.0;
const TITLE_HEIGHT: f32 = 29.0;
/// A cell's side padding.
const PADDING: f32 = 10.0;
/// The grids' columns: each at least as wide as its widest cell, sharing
/// the room left over.
const ACCOUNT_COLUMNS: &str = "minmax(max-content,17fr) minmax(max-content,9fr) \
                               minmax(max-content,12fr) minmax(max-content,7fr) \
                               minmax(max-content,10fr) minmax(max-content,9fr)";
const POSITION_COLUMNS: &str = "minmax(max-content,17fr) minmax(max-content,7.5fr) \
                                minmax(max-content,9.5fr) minmax(max-content,8fr) \
                                minmax(max-content,8fr) minmax(max-content,12fr) \
                                minmax(max-content,8fr)";

/// A column of the accounts' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    Account,
    Equity,
    Margin,
    Leverage,
    Free,
    Nearest,
}

impl Standing {
    const ALL: [Self; 6] = [
        Self::Account,
        Self::Equity,
        Self::Margin,
        Self::Leverage,
        Self::Free,
        Self::Nearest,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Equity => "Equity",
            Self::Margin => "Margin used",
            Self::Leverage => "Leverage",
            Self::Free => "Free collateral",
            Self::Nearest => "Nearest liq.",
        }
    }

    fn figure(self, row: &AccountRow) -> String {
        match self {
            Self::Account => row.account.named.clone(),
            Self::Equity => row.equity.clone(),
            Self::Margin => row.margin.clone(),
            Self::Leverage => row.leverage.clone(),
            Self::Free => row.free.clone(),
            Self::Nearest => row.nearest.clone(),
        }
    }
}

/// A column of the positions' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Market,
    Size,
    Value,
    Mark,
    Liquidation,
    Distance,
    Margin,
}

impl Column {
    const ALL: [Self; 7] = [
        Self::Market,
        Self::Size,
        Self::Value,
        Self::Mark,
        Self::Liquidation,
        Self::Distance,
        Self::Margin,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Size => "Size",
            Self::Value => "Value",
            Self::Mark => "Mark",
            Self::Liquidation => "Liq. Price",
            Self::Distance => "Liq. Distance",
            Self::Margin => "Margin",
        }
    }

    fn figure(self, row: &Row) -> String {
        match self {
            Self::Market => row.instrument.clone(),
            Self::Size => row.size.clone(),
            Self::Value => row.value.clone(),
            Self::Mark => row.mark.clone(),
            Self::Liquidation => row.liquidation.clone(),
            Self::Distance => row.away.clone(),
            Self::Margin => row.margin.clone(),
        }
    }
}

/// The color a figure of a position in `band` is written in now (tracked):
/// the warning color, red for danger, primary text otherwise.
fn band_color(band: Option<Band>) -> AdaptiveColor {
    match band {
        Some(Band::Danger) => theme::NEGATIVE.get(),
        Some(Band::Warn) => theme::WARNING.get(),
        Some(Band::Safe) | None => theme::TEXT.get(),
    }
}

/// The Risk Monitor of `session`, for the accounts its tab's settings name.
pub(super) fn risk_view(session: &Rc<RiskSession>, tab: &TabContext<RiskMonitorSettings>) -> View {
    let (reports, board) = (session.reports, session.board);
    // Nothing open: said once every account has arrived to say it.
    let none_open =
        computed(move || reports.settled() && board.with(|board| board.0.rows.is_empty()));
    let empty = view()
        .test_id(&format!("{ID}-empty"))
        .px(px(PADDING))
        .py(px(10.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || !none_open.get(), |s| s.hidden())
        .child(text("No open positions"));

    // The pane's room below the strip, which the tables fill (and scroll
    // past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    // One selection across the tables, as a page's.
    let content = view()
        .selectable(true)
        .flex_col()
        .child(accounts_table(session))
        .child(positions_table(session))
        .child(empty)
        .child(notes(session));
    let body = view()
        .flex_none()
        .min_w(move || px(viewport.get().width.0))
        .h(move || px(viewport.get().height.0))
        .child(scroll().size_full().child(content));
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .child(scroll().horizontal().absolute().inset_0().child(body));

    account_frame(
        tab,
        &session.portfolio,
        reports.standing,
        "positions and margin",
        area,
    )
}

/// What every cell of a table is: as high as its row, its content in the
/// middle of its height, a line under it and, unless it is the `last` of
/// its row, one at its right; its content at the right unless it is the
/// `first`.
fn boxed(height: f32, first: bool, last: bool) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .px(px(PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    let cell = if last { cell } else { cell.border_r_1() };
    if first { cell } else { cell.justify_end() }
}

/// A column's title, which stays at the top of its table.
fn title(name: &'static str, first: bool, last: bool) -> View {
    boxed(TITLE_HEIGHT, first, last).bg(theme::SURFACE).child(
        text(name)
            .number_of_lines(1)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .letter_spacing(px(0.8))
            .uppercase()
            .text_color(theme::TEXT_FAINT),
    )
}

/// The accounts' table: the titles, then a line per account. Hidden until
/// an account's report has arrived.
fn accounts_table(session: &Rc<RiskSession>) -> View {
    let board = session.board;
    let lines = each(
        move || board.with(|board| board.0.accounts.clone()),
        |row: &AccountRow| row.key.clone(),
        move |row, _| {
            Standing::ALL
                .iter()
                .map(|column| account_cell(*column, row))
                .collect::<Vec<_>>()
        },
    );
    let last = Standing::ALL.len() - 1;
    view()
        .test_id(&format!("{ID}-accounts"))
        .w_full()
        .grid()
        .grid_template_columns(ACCOUNT_COLUMNS)
        .font_weight(FontWeight::MEDIUM)
        .style_when(
            move || board.with(|board| board.0.accounts.is_empty()),
            |s| s.hidden(),
        )
        .children(
            Standing::ALL
                .iter()
                .enumerate()
                .map(|(at, column)| title(column.title(), at == 0, at == last)),
        )
        .child(lines)
}

/// `row`'s cell of `column` in the accounts' table.
fn account_cell(column: Standing, row: ReadSignal<AccountRow>) -> View {
    let figure = text(move || row.with(|row| column.figure(row)))
        .number_of_lines(1)
        .tabular_nums()
        .select_text();
    match column {
        Standing::Account => {
            // A line keeps its account: it is its key.
            let account = row.with_untracked(|row| row.account.clone());
            boxed(ROW_HEIGHT, true, false)
                .gap(px(8.0))
                .child(mark_view(&account))
                .child(figure.min_w(px(0.0)).truncate())
        }
        Standing::Nearest => {
            let color = move || band_color(row.with(|row| row.band));
            boxed(ROW_HEIGHT, false, true).child(figure.text_color(color))
        }
        _ => boxed(ROW_HEIGHT, false, false).child(figure),
    }
}

/// The positions' table: the titles, then a row per position. Hidden with
/// none.
fn positions_table(session: &Rc<RiskSession>) -> View {
    let board = session.board;
    let lines = each(
        move || board.with(|board| board.0.rows.clone()),
        |row: &Row| row.key.clone(),
        move |row, _| {
            Column::ALL
                .iter()
                .map(|column| cell(*column, row))
                .collect::<Vec<_>>()
        },
    );
    let last = Column::ALL.len() - 1;
    view()
        .test_id(&format!("{ID}-table"))
        .w_full()
        .grid()
        .grid_template_columns(POSITION_COLUMNS)
        .font_weight(FontWeight::MEDIUM)
        .style_when(
            move || board.with(|board| board.0.rows.is_empty()),
            |s| s.hidden(),
        )
        .children(
            Column::ALL
                .iter()
                .enumerate()
                .map(|(at, column)| title(column.title(), at == 0, at == last)),
        )
        .child(lines)
}

/// `row`'s cell of `column` in the positions' table, tinted by the row's
/// band.
fn cell(column: Column, row: ReadSignal<Row>) -> View {
    let band = computed(move || row.with(|row| row.band));
    let figure = move || {
        text(move || row.with(|row| column.figure(row)))
            .number_of_lines(1)
            .tabular_nums()
            .select_text()
    };
    let tinted = |cell: View| {
        cell.style_when(
            move || band.get() == Some(Band::Warn),
            |s| s.bg(theme::WARNING.opacity(0.1)),
        )
        .style_when(
            move || band.get() == Some(Band::Danger),
            |s| s.bg(theme::NEGATIVE.opacity(0.14)),
        )
    };
    match column {
        Column::Market => {
            // A row keeps its account, its instrument and its direction:
            // they are its key.
            let (direction, account) =
                row.with_untracked(|row| (row.direction, row.account.clone()));
            let side = match direction {
                Direction::Long => theme::POSITIVE,
                Direction::Short => theme::NEGATIVE,
            };
            let owner = view()
                .flex_none()
                .style_when(move || !row.with(|row| row.marked), |s| s.hidden())
                .child(mark_view(&account));
            tinted(boxed(ROW_HEIGHT, true, false))
                .gap(px(8.0))
                .style_when(
                    move || row.with(|row| row.linked),
                    |s| s.border_l(px(3.0)).border_l_color(theme::ACCENT),
                )
                .child(owner)
                .child(
                    figure()
                        .min_w(px(0.0))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(direction.label())
                        .flex_none()
                        .number_of_lines(1)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .letter_spacing(px(0.6))
                        .uppercase()
                        .text_color(side),
                )
                .child(
                    text(move || row.with(|row| row.leverage.clone()))
                        .flex_none()
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(theme::TEXT_FAINT),
                )
        }
        Column::Distance => {
            let color = move || band_color(band.get());
            // The band's name beside the figure, for the two that warn.
            let tag = text(move || band.get().map_or("", Band::label).to_owned())
                .flex_none()
                .number_of_lines(1)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.6))
                .uppercase()
                .text_color(color)
                .style_when(
                    move || !matches!(band.get(), Some(Band::Warn | Band::Danger)),
                    |s| s.hidden(),
                );
            tinted(boxed(ROW_HEIGHT, false, false))
                .gap(px(8.0))
                .child(tag)
                .child(figure().text_color(color))
        }
        Column::Margin => tinted(boxed(ROW_HEIGHT, false, true)).child(figure()),
        _ => tinted(boxed(ROW_HEIGHT, false, false)).child(figure()),
    }
}

/// What could not be shown, a line each, under the tables; hidden with
/// nothing to say.
fn notes(session: &Rc<RiskSession>) -> View {
    let board = session.board;
    let said = computed(move || board.with(|board| board.0.notes.join("\n")));
    view()
        .test_id(&format!("{ID}-notes"))
        .px(px(PADDING))
        .py(px(8.0))
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || said.with(String::is_empty), |s| s.hidden())
        .child(text(move || said.get()).line_height(LineHeight::Multiple(1.5)))
}
