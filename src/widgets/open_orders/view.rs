//! The Open Orders' view. Blocks edge to edge, top to bottom:
//!
//! - while there is no account whose orders to list: one bordered piece in
//!   the middle of the pane, the rows that connect a wallet and then the
//!   rows that enable each exchange for it
//!   ([`access`](crate::widgets::common::access), the wallet panel's own);
//! - a bar: a cell for each exchange trading lists (its logo, its name and
//!   how many of the account's orders are open there, or `off` while
//!   trading is not enabled on it; its tooltip says so in full), then
//!   `Cancel all` at the far edge. With cancelling confirmed (the settings'
//!   default) the first press turns it into the question (`Cancel 3
//!   orders?`, in red on a red tint) with × beside it; the second cancels.
//!   In a pane [`NARROW`] wide or less the exchanges' names are left out;
//! - what is to be said: that the orders are loading or could not be read,
//!   then what the last cancel came to, with × to take it away;
//! - the table ([`fitted`](crate::widgets::common::table::fitted)), a row
//!   per order under titles that stay at the top while the rows scroll: the
//!   market (its exchange's logo where there are several, named in its
//!   tooltip, then its instrument), the side (green
//!   buy, red sell), the kind as the exchange calls it, the price it may
//!   trade at (muted for an order that waits: it is then only how far past
//!   its trigger it may trade), what is left of it to fill, the price it
//!   waits for, the take profit and stop loss placed with it, and × which
//!   cancels it;
//! - a column is at least as wide as what it holds and they share the room
//!   left over; a pane narrower than the columns scrolls sideways, and one
//!   shorter than the rows scrolls down under the titles;
//! - `No open orders` under the titles once every exchange has said so.
//!
//! A row is made once per order, while it is near the ones in view, and its
//! cells follow its row's values, so a new report rewrites text and makes no
//! view.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{OpenOrdersSession, Row, Stand, stand_line, standing_line},
    settings::OpenOrdersSettings,
};
use crate::{
    data::{trading::Side, wallet::Phase},
    theme::{self, Role},
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle,
            access::{Said, stacked, strip, venue_rows, wallet_rows},
            accounts::mark_view,
            exchange_logo, sends,
            table::fitted::{Columns, Fitted, breadth, every},
            tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "open-orders";
/// The bar over the table: a strip, with the line under it.
const BAR_HEIGHT: f32 = 29.0;
/// A title's height and a row's, each with the line under it.
const TITLE_HEIGHT: f32 = 29.0;
const ROW_HEIGHT: f32 = 31.0;
/// A cell's side padding.
const PADDING: f32 = 10.0;
/// The width of the column whose cells cancel their rows' orders: a row's
/// height, without its line.
const CANCEL_WIDTH: f32 = 30.0;
/// The width of a × beside a strip: the one that lets the question go, and
/// the one that takes away what was said.
const DISMISS_WIDTH: f32 = 28.0;
/// The widest the piece is while there is no account whose orders to list.
const FORM_WIDTH: f32 = 360.0;
/// At or under this width the bar leaves out the exchanges' names.
const NARROW: f32 = 420.0;
/// The columns that say something: each at least as wide as its
/// widest cell, sharing the room left over in proportion to what a column
/// of its kind usually holds.
const COLUMNS: &str = "minmax(max-content,14fr) minmax(max-content,6fr) \
                       minmax(max-content,13fr) minmax(max-content,9fr) \
                       minmax(max-content,8fr) minmax(max-content,9fr) \
                       minmax(max-content,12fr)";
/// How the bar draws an exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 13.0,
    color: theme::TEXT,
    initials_size: 6.5,
    boxed: true,
};

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Column {
    Market,
    Side,
    Kind,
    Price,
    Size,
    Trigger,
    Exits,
    /// What cancels the row's order.
    Cancel,
}

impl Column {
    /// Every column, in the table's order.
    const ALL: [Self; 8] = [
        Self::Market,
        Self::Side,
        Self::Kind,
        Self::Price,
        Self::Size,
        Self::Trigger,
        Self::Exits,
        Self::Cancel,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Side => "Side",
            Self::Kind => "Type",
            Self::Price => "Price",
            Self::Size => "Size",
            Self::Trigger => "Trigger",
            Self::Exits => "TP / SL",
            Self::Cancel => "",
        }
    }

    /// What `row`'s cell of it reads; the side's is a tag, and the last
    /// one's a control.
    fn figure(self, row: &Row) -> String {
        match self {
            Self::Market => row.instrument.clone(),
            Self::Side => row.side.label().to_owned(),
            Self::Kind => row.kind.clone(),
            Self::Price => row.price.clone(),
            Self::Size => row.size.clone(),
            Self::Trigger => row.trigger.clone(),
            Self::Exits => row.exits.clone(),
            Self::Cancel => String::new(),
        }
    }
}

/// The color of a side: the book's own.
fn side_color(side: Side) -> Role {
    match side {
        Side::Buy => theme::BID,
        Side::Sell => theme::ASK,
    }
}

/// The Open Orders of `session`.
pub(super) fn orders_view(
    session: &Rc<OpenOrdersSession>,
    tab: &TabContext<OpenOrdersSettings>,
) -> View {
    let (traders, reports, rows) = (session.traders, session.reports, session.rows);
    let ready = computed(move || traders.with(|traders| !traders.is_empty()));
    let gate = {
        let session = session.clone();
        dynamic(move || (!ready.get()).then(|| ask(&session)))
    };
    // Nothing open: said once every exchange has arrived to say it.
    let none_open = computed(move || reports.settled() && rows.with(|rows| rows.0.is_empty()));
    let empty = view()
        .test_id(&format!("{ID}-empty"))
        .px(px(PADDING))
        .py(px(10.0))
        .font_weight(FontWeight::NORMAL)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || !none_open.get(), |s| s.hidden())
        .child(text("No open orders"));

    let area = table(session, tab, empty);

    let width = signal(0.0_f32);
    let narrow = computed(move || width.get() <= NARROW);
    let body = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || !ready.get(), |s| s.hidden())
        .child(bar(session, tab, narrow))
        .child(report_strip(session))
        .child(said_strip(session.said))
        .child(area);
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(12.0))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(gate)
        .child(body)
}

/// What the widget shows while there is no account whose orders to list:
/// the rows that connect a wallet, then the rows that enable each exchange
/// for its account, one bordered piece in the middle (tracked: made again
/// as the connection comes along).
fn ask(session: &OpenOrdersSession) -> View {
    let wallet = &session.wallet;
    let state = wallet.with(Clone::clone);
    let rows = match &state.phase {
        Phase::Connected(account) => {
            let (trading, reach) = (&session.trading, wallet.reach());
            let rows = |venue| venue_rows(trading, venue, &account.wallet, reach);
            trading.venues().flat_map(rows).collect()
        }
        _ => wallet_rows(wallet, &state),
    };
    view()
        .test_id(&format!("{ID}-ask"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.0))
        .child(
            stacked(rows)
                .w_full()
                .max_w(px(FORM_WIDTH))
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER),
        )
}

/// The bar over the table: the exchanges, each with how many orders are
/// open on it, then what cancels them all.
fn bar(
    session: &Rc<OpenOrdersSession>,
    tab: &TabContext<OpenOrdersSettings>,
    narrow: Memo<bool>,
) -> View {
    let venues = session.venues.iter();
    let cells: Vec<View> = venues
        .map(|&(venue, name)| venue_cell(session, venue, name, narrow))
        .collect();
    let (ask_again, keep) = cancel_all(session, tab);
    view()
        .h(px(BAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .test_id(&format!("{ID}-bar"))
        .children(cells)
        .child(view().h_full().flex_1().min_w(px(0.0)))
        .child(ask_again)
        .child(keep)
}

/// An exchange's cell of the bar: its logo, its name (left out in a narrow
/// pane) and where it stands, said in full in its tooltip.
fn venue_cell(
    session: &Rc<OpenOrdersSession>,
    venue: &'static str,
    name: &'static str,
    narrow: Memo<bool>,
) -> View {
    let stand = {
        let session = session.clone();
        computed(move || session.stand(venue))
    };
    let listed = move || stand.with(|stand| matches!(stand, Stand::Listed(_)));
    view()
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(PADDING))
        .border_r_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-venue-{venue}"))
        .tooltip(ui::hint(move || {
            stand.with(|stand| stand_line(name, stand))
        }))
        .child(
            exchange_logo(venue, LOGO)
                .role(AccessibilityRole::Image)
                .label(name),
        )
        .child(
            text(name)
                .flex_none()
                .number_of_lines(1)
                .style_when(move || narrow.get(), |s| s.hidden()),
        )
        .child(
            text(move || stand.with(Stand::figure))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if listed() {
                        theme::TEXT.get()
                    } else {
                        theme::TEXT_FAINT.get()
                    }
                }),
        )
}

/// The cell that cancels every order, and the × that lets its question go.
/// Asked again in place: the first press turns it into how many orders it
/// would cancel, in red on a red tint, with × beside it; the second cancels
/// them. A setting turns the question off.
fn cancel_all(
    session: &Rc<OpenOrdersSession>,
    tab: &TabContext<OpenOrdersSettings>,
) -> (View, View) {
    let (rows, armed, clearing) = (session.rows, session.armed, session.clearing);
    let saved = tab.settings;
    let asked = move || armed.with(Option::is_some);
    let says = move || {
        if clearing.get() {
            return "Cancelling…".to_owned();
        }
        match armed.with(|armed| armed.as_ref().map(Vec::len)) {
            Some(1) => "Cancel 1 order?".to_owned(),
            Some(count) => format!("Cancel {count} orders?"),
            None => "Cancel all".to_owned(),
        }
    };
    let label = move || {
        if asked() || clearing.get() {
            says()
        } else {
            "Cancel all open orders".to_owned()
        }
    };
    let unusable = move || clearing.get() || rows.with(|rows| rows.0.is_empty());
    let ask_again = {
        let session = session.clone();
        view()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(PADDING))
            .border_l_1()
            .border_color(theme::BORDER)
            .text_color(move || {
                if asked() {
                    theme::DANGER.get()
                } else {
                    theme::TEXT_MUTED.get()
                }
            })
            .role(AccessibilityRole::Button)
            .label(label)
            .test_id(&format!("{ID}-cancel-all"))
            .disabled(unusable)
            .hover(|s| s.bg(theme::PANEL))
            .active(|s| s.bg(theme::BORDER))
            .disabled_style(|s| s.opacity(0.5))
            .style_when(asked, |s| s.bg(theme::DANGER.opacity(0.10)))
            .on_press(move || session.cancel_all(saved.with_untracked(OpenOrdersSettings::confirm)))
            .child(text(says).number_of_lines(1))
    };
    let keep = {
        let session = session.clone();
        view()
            .h_full()
            .w(px(DISMISS_WIDTH))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(theme::BORDER)
            .text_color(theme::TEXT_FAINT)
            .role(AccessibilityRole::Button)
            .label("Do not cancel the orders")
            .test_id(&format!("{ID}-keep"))
            .hover(|s| s.bg(theme::PANEL))
            .active(|s| s.bg(theme::BORDER))
            .style_when(move || !asked(), |s| s.hidden())
            .on_press(move || session.disarm())
            .child(text("×"))
    };
    (ask_again, keep)
}

/// What is to be said of the orders' reports: that they are loading, in
/// muted text; that some could not be read or are not up to date, as a
/// warning. Hidden while all is well.
fn report_strip(session: &Rc<OpenOrdersSession>) -> View {
    let standing = session.reports.standing;
    let said = computed(move || standing.with(standing_line));
    view()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-report"))
        .style_when(move || said.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            said.get().map(|(voice, text)| strip(text, voice))
        }))
}

/// What the last cancel came to, over the table, with × which takes it
/// away; hidden with nothing to say.
fn said_strip(said: Signal<Option<Said>>) -> View {
    let dismiss = ui::button("×", Tone::Quiet)
        .w(px(DISMISS_WIDTH))
        .flex_none()
        .justify_center()
        .border_l_1()
        .border_color(theme::BORDER)
        .label("Dismiss")
        .test_id(&format!("{ID}-said-dismiss"))
        .on_press(move || said.set(None));
    view()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-said"))
        .style_when(move || said.with(Option::is_none), |s| s.hidden())
        .child(view().flex_1().min_w(px(0.0)).child(dynamic(move || {
            said.get().map(|said| strip(said.text, said.voice))
        })))
        .child(dismiss)
}

/// The table: the titles, then a row per order; `empty` with none.
fn table(
    session: &Rc<OpenOrdersSession>,
    tab: &TabContext<OpenOrdersSettings>,
    empty: View,
) -> View {
    let rows = session.rows;
    let (session, tab) = (session.clone(), tab.clone());
    let columns = Columns {
        columns: every(&Column::ALL),
        moved: None,
        rows: computed(move || rows.get()),
        key: |row: &Row| row.key.clone(),
        template: Rc::new(|| format!("{COLUMNS} {CANCEL_WIDTH}px")),
        title: Rc::new(title),
        cell: Rc::new(move |column, row| match column {
            Column::Cancel => cancel_cell(&session, row),
            Column::Market => market_cell(&session, &tab, row),
            _ => cell(column, row),
        }),
        breadth: |column, row| match column {
            Column::Cancel => None,
            _ => Some(breadth(&column.figure(row), 1.0)),
        },
    };
    let table = Fitted {
        id: format!("{ID}-table"),
        label: "Open orders",
        scrollbar: "Scroll open orders",
        columns,
        row_id: Some(|row| format!("{ID}-order-{}-{}", row.account.venue, row.id)),
        row_height: ROW_HEIGHT,
        title_height: TITLE_HEIGHT,
        empty,
        above: None,
        below: None,
        untitled: false,
    };
    // One selection across the table, as a page's.
    table
        .view()
        .font_weight(FontWeight::MEDIUM)
        .selectable(true)
}

/// What every cell of the table is: as high as its row, its content in the
/// middle of its height, a line under it and one between it and the next.
/// The last column that says something has none at its right: the line
/// there is the cancelling column's own left edge. Words start at their
/// cell's left and figures end at its right.
fn boxed(height: f32, column: Column) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER);
    match column {
        Column::Cancel => cell.border_l_1(),
        Column::Exits => cell.px(px(PADDING)).justify_end(),
        Column::Market | Column::Side | Column::Kind => cell.px(px(PADDING)).border_r_1(),
        _ => cell.px(px(PADDING)).border_r_1().justify_end(),
    }
}

/// A column's title.
fn title(column: Column) -> View {
    boxed(TITLE_HEIGHT, column).bg(theme::SURFACE).child(
        text(column.title())
            .number_of_lines(1)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .letter_spacing(px(0.8))
            .uppercase()
            .text_color(theme::TEXT_FAINT),
    )
}

/// `row`'s cell of `column`, one of the columns that say something.
fn cell(column: Column, row: ReadSignal<Row>) -> View {
    let figure = move || {
        text(move || row.with(|row| column.figure(row)))
            .number_of_lines(1)
            .tabular_nums()
    };
    match column {
        Column::Market => {
            // A row keeps its account: it is in its key.
            let mark = row.with_untracked(|row| row.mark.clone());
            boxed(ROW_HEIGHT, column)
                .gap(px(8.0))
                .children(mark.as_ref().map(mark_view))
                .child(
                    figure()
                        .min_w(px(0.0))
                        .truncate()
                        .select_text()
                        .font_weight(FontWeight::SEMIBOLD),
                )
        }
        Column::Side => {
            // An order keeps its side.
            let side = row.with_untracked(|row| row.side);
            boxed(ROW_HEIGHT, column).child(
                tag_text(text(side.label()))
                    .flex_none()
                    .text_color(side_color(side)),
            )
        }
        Column::Price => {
            // What an order that waits may trade at is only a bound.
            let color = move || {
                if row.with(|row| row.waits) {
                    theme::TEXT_MUTED.get()
                } else {
                    theme::TEXT.get()
                }
            };
            boxed(ROW_HEIGHT, column).child(figure().select_text().text_color(color))
        }
        _ => boxed(ROW_HEIGHT, column).child(figure().select_text()),
    }
}

/// `row`'s cell of its market: a press sends it to the link color.
fn market_cell(
    session: &OpenOrdersSession,
    tab: &TabContext<OpenOrdersSettings>,
    row: ReadSignal<Row>,
) -> View {
    let finder = session.finder.clone();
    sends(cell(Column::Market, row), Ground::Rows, tab, move || {
        row.with(|row| finder.traded(&row.account.venue, &row.instrument))
    })
}

/// `row`'s cell of the last column: × which cancels its order, and takes
/// no press while that is on its way or every order is being cancelled.
fn cancel_cell(session: &Rc<OpenOrdersSession>, row: ReadSignal<Row>) -> View {
    // A row keeps its key, its account and its order.
    let (key, venue, id) =
        row.with_untracked(|row| (row.key.clone(), row.account.venue.clone(), row.id.clone()));
    let (cancelling, clearing) = (session.cancelling, session.clearing);
    let waiting = {
        let key = key.clone();
        move || clearing.get() || cancelling.with(|cancelling| cancelling.contains(&key))
    };
    let session = session.clone();
    let cancel = ui::button("×", Tone::Quiet)
        .flex_1()
        .justify_center()
        .label(move || format!("Cancel {}", row.with(|row| row.line.clone())))
        .test_id(&format!("{ID}-cancel-{venue}-{id}"))
        .disabled(waiting)
        .on_press(move || session.cancel(&key));
    boxed(ROW_HEIGHT, Column::Cancel).flex_row().child(cancel)
}
