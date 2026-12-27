//! The Running TWAPs' view, a column of full-width blocks:
//!
//! - what is to be said of the list, as strips hidden while there is nothing
//!   to say: that it is on its way, in muted text; that Hyperliquid is not
//!   answering, or that the server has no such list, as a warning;
//! - the sums: how many orders show, and what is left of them to buy and to
//!   sell; hidden with none;
//! - the table, a row per order ([`fitted`](crate::widgets::common::table::fitted)):
//!   its market with its side, which a press sends to the link color; its
//!   wallet, whose card a press opens; what it is worth and what is left;
//!   how much is filled, over a bar as long, with a tag when it is behind
//!   schedule; its average price; and the time it has left;
//! - its strip: since when the list is complete, then the credit.
//!
//! A row is made once per order and its cells follow its row's values, so
//! each second's new time rewrites text and makes no view.

use std::rc::Rc;

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    session::{Board, Row, Sum, TwapsSession, nothing},
    settings::RunningTwapsSettings,
};
use crate::{
    data::{
        ferris::{
            Side,
            rankings::{SOURCE_URL, VENUE},
            twaps::LIMIT,
        },
        portfolio::Account,
    },
    format,
    shell::clock::{Clock, ClockPrefs, format_day_time, format_minute},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            Ground, Shared,
            access::{Voice, strip_when, warning},
            accounts::{WalletNames, opens_card, shown},
            credit_strip,
            request::Standing,
            sends, source_credit, strip_cell,
            table::fitted::{Columns, Fitted, breadth, every},
        },
    },
};

/// What its test ids start with.
const ID: &str = "running-twaps";
/// A row's height, and a title's, each with the line under it.
const ROW_HEIGHT: f32 = 37.0;
const TITLE_HEIGHT: f32 = 29.0;
/// A cell's side padding.
const PADDING: f32 = 10.0;
/// The size of a row's text, and what a character of a tag in it takes,
/// spaced out as it is, as a size.
const FIGURE_SIZE: f32 = 12.0;
const TAG_SIZE: f32 = 11.0;
/// What the tag of an order that lags its time reads.
const BEHIND: &str = "Behind schedule";
/// The table's columns: each at least as wide as its widest cell, sharing
/// the room left over.
const TEMPLATE: &str = "minmax(max-content,12fr) minmax(max-content,11fr) \
                        minmax(max-content,8fr) minmax(max-content,8fr) \
                        minmax(max-content,14fr) minmax(max-content,8fr) \
                        minmax(max-content,8fr)";

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Column {
    Market,
    Wallet,
    Worth,
    Left,
    Filled,
    Average,
    Time,
}

impl Column {
    const ALL: [Self; 7] = [
        Self::Market,
        Self::Wallet,
        Self::Worth,
        Self::Left,
        Self::Filled,
        Self::Average,
        Self::Time,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Wallet => "Wallet",
            Self::Worth => "Worth",
            Self::Left => "Left",
            Self::Filled => "Filled",
            Self::Average => "Avg. Price",
            Self::Time => "Time Left",
        }
    }

    /// What its title says on hover.
    fn hint(self) -> &'static str {
        match self {
            Self::Market => "What the order trades, and which way",
            Self::Wallet => "Whose the order is",
            Self::Worth => "The whole order at the last price, filled or not, in US dollars",
            Self::Left => "What is not filled, at the last price, in US dollars",
            Self::Filled => {
                "How much of the order has traded. It is behind schedule when that lags the share \
                 of its time gone by 10 points or more"
            }
            Self::Average => "What its slices traded at, on average",
            Self::Time => "Until the order's time is up",
        }
    }

    fn figure(self, row: &Row) -> String {
        match self {
            Self::Market => row.market.clone(),
            Self::Wallet => row.whose.clone(),
            Self::Worth => row.worth.clone(),
            Self::Left => row.left.clone(),
            Self::Filled => row.filled.clone(),
            Self::Average => row.average.clone(),
            Self::Time => row.time.clone(),
        }
    }

    /// Whether its cells begin at their left.
    fn leads(self) -> bool {
        matches!(self, Self::Market | Self::Wallet)
    }
}

/// What a side's tag reads, and its color.
fn side_tag(side: Side) -> (&'static str, theme::Role) {
    match side {
        Side::Buy => ("Buy", theme::POSITIVE),
        Side::Sell => ("Sell", theme::NEGATIVE),
    }
}

/// The time of day `at_ms` was, with its day unless that is today's, on the
/// clock `prefs` set.
fn moment(at_ms: f64, now_ms: f64, prefs: ClockPrefs) -> String {
    #[expect(clippy::cast_possible_truncation)]
    let seconds = |ms: f64| (ms / 1000.0).floor() as i64;
    let day = |seconds: i64| (seconds + i64::from(prefs.offset) * 60).div_euclid(86_400);
    let (at, now) = (seconds(at_ms), seconds(now_ms));
    if day(at) == day(now) {
        format_minute(at, prefs)
    } else {
        format_day_time(at, prefs)
    }
}

/// What the strip says of a list watched since `since_ms`, as long as it
/// gets when it is `cut`.
pub(super) fn watching(since_ms: Option<f64>, cut: bool, now_ms: f64, prefs: ClockPrefs) -> String {
    const SHOWS: &str = "A TWAP shows after its first slices.";
    let since = since_ms.map(|since| format!("Watching since {}. ", moment(since, now_ms, prefs)));
    let cut = if cut {
        format!(" Only the {LIMIT} with the most left are listed.")
    } else {
        String::new()
    };
    format!("{}{SHOWS}{cut}", since.unwrap_or_default())
}

/// The Running TWAPs of `session`, as its tab's settings say.
pub(super) fn twaps_view(
    session: &Rc<TwapsSession>,
    tab: &TabContext<RunningTwapsSettings>,
) -> View {
    let (standing, trouble, list, board) = (
        session.standing,
        session.trouble,
        session.list,
        session.board,
    );
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        let cut = board.with(|board| board.0.cut);
        list.with(|list| {
            list.as_ref().map_or_else(String::new, |list| {
                watching(list.0.watching_since_ms, cut, unix_ms(), prefs)
            })
        })
    };
    let page = move || {
        list.with_untracked(|list| {
            list.as_ref().map_or_else(
                || SOURCE_URL.to_owned(),
                |list| list.0.credit.source_url.clone(),
            )
        })
    };
    let said = strip_cell(text(says).tabular_nums())
        .test_id(&format!("{ID}-watching"))
        .tooltip(ui::hint(|| {
            "Lattice's server finds the orders in the public trades, so one that has not traded \
             since then is not listed"
                .to_owned()
        }));
    view()
        .size_full()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .test_id(ID)
        .text_size(px(FIGURE_SIZE))
        .text_color(theme::TEXT)
        .child(strip_when(
            move || (standing.get() == Standing::Loading).then(|| "Loading TWAPs…".to_owned()),
            Voice::Plain,
        ))
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(sums(session, tab))
        .child(table(session, tab))
        .child(credit_strip(
            said,
            source_credit("Hyperliquid", page).test_id(&format!("{ID}-credit")),
        ))
}

/// A small title in capitals.
fn capitals(name: &'static str) -> Text {
    text(name)
        .number_of_lines(1)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// The line of sums over the table: of the sides that show.
fn sums(session: &Rc<TwapsSession>, tab: &TabContext<RunningTwapsSettings>) -> View {
    let (board, saved) = (session.board, tab.settings);
    let sides = computed(move || saved.with(RunningTwapsSettings::sides));
    let cell = |name: &'static str, id: &str| {
        view()
            .h_full()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(PADDING))
            .border_r_1()
            .border_color(theme::BORDER)
            .test_id(&format!("{ID}-{id}"))
            .child(capitals(name))
    };
    let figure = |says: Box<dyn Fn() -> String>| {
        text(says)
            .number_of_lines(1)
            .tabular_nums()
            .font_weight(FontWeight::MEDIUM)
    };
    let sum = |name, id, side: Side, read: fn(&Board) -> Sum| {
        cell(name, id)
            .style_when(move || !sides.get().takes(side), |s| s.hidden())
            .tooltip(ui::hint(move || {
                let unknown = board.with(|board| read(&board.0).unknown);
                let what = "What the orders listed have not filled, at the last price";
                match unknown {
                    0 => what.to_owned(),
                    1 => format!("{what}. 1 order whose fills are not known yet is left out"),
                    more => {
                        format!("{what}. {more} orders whose fills are not known yet are left out")
                    }
                }
            }))
            .child(
                figure(Box::new(move || {
                    let left = board.with(|board| read(&board.0).left);
                    shown(left, format::compact_usd)
                }))
                .text_color(side_tag(side).1),
            )
    };
    view()
        .h(px(TITLE_HEIGHT))
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-sums"))
        .style_when(
            move || board.with(|board| board.0.rows.is_empty()),
            |s| s.hidden(),
        )
        .child(cell("TWAPs", "count").child(figure(Box::new(move || {
            board.with(|board| board.0.rows.len().to_string())
        }))))
        .child(sum("Left to buy", "buys", Side::Buy, |board| board.buys))
        .child(sum("Left to sell", "sells", Side::Sell, |board| {
            board.sells
        }))
}

/// The table: the titles, then a row per order; that there is none, once a
/// list says so.
fn table(session: &Rc<TwapsSession>, tab: &TabContext<RunningTwapsSettings>) -> View {
    let (board, standing, saved) = (session.board, session.standing, tab.settings);
    let empty = view()
        .test_id(&format!("{ID}-empty"))
        .px(px(PADDING))
        .py(px(10.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(
            move || {
                !standing.with(Standing::has_data) || board.with(|board| !board.0.rows.is_empty())
            },
            |s| s.hidden(),
        )
        .child(text(move || {
            saved.with(|settings| nothing(settings.least(), settings.sides()))
        }));
    let (finder, tab) = (session.finder.clone(), tab.clone());
    let clock = use_context::<Clock>();
    let columns = Columns {
        columns: every(&Column::ALL),
        moved: None,
        rows: computed(move || Shared(board.with(|board| board.0.rows.clone()))),
        key: |row: &Row| row.key.clone(),
        template: Rc::new(|| TEMPLATE.to_owned()),
        title: Rc::new(|column: Column| {
            boxed(TITLE_HEIGHT, column)
                .bg(theme::SURFACE)
                .tooltip(ui::hint(move || column.hint().to_owned()))
                .child(capitals(column.title()))
        }),
        cell: Rc::new(move |column, row| match column {
            Column::Market => {
                // A press on the market sends it to the link color.
                let finder = finder.clone();
                sends(market_cell(row), Ground::Rows, &tab, move || {
                    row.with(|row| finder.traded(VENUE, &row.coin))
                })
            }
            Column::Wallet => wallet_cell(row),
            Column::Filled => filled_cell(row),
            Column::Time => time_cell(row, clock),
            _ => boxed(ROW_HEIGHT, column).child(figure(column, row)),
        }),
        breadth: |column, row| {
            let figure = breadth(&column.figure(row), FIGURE_SIZE);
            Some(match column {
                Column::Market => figure + breadth(side_tag(row.side).0, TAG_SIZE),
                Column::Filled if row.behind => figure + breadth(BEHIND, TAG_SIZE),
                _ => figure,
            })
        },
    };
    Fitted {
        id: format!("{ID}-table"),
        label: "Running TWAPs",
        scrollbar: "Scroll TWAPs",
        columns,
        row_id: None,
        row_height: ROW_HEIGHT,
        title_height: TITLE_HEIGHT,
        empty,
        above: None,
        below: None,
        untitled: true,
    }
    .view()
    .font_weight(FontWeight::MEDIUM)
    .selectable(true)
}

/// What every cell is: as high as its row, with a line under it and, unless
/// it is the last of its row, one at its right.
fn boxed(height: f32, column: Column) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .px(px(PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    let cell = if column == Column::Time {
        cell
    } else {
        cell.border_r_1()
    };
    if column.leads() {
        cell
    } else {
        cell.justify_end()
    }
}

/// What `row` reads in `column`.
fn figure(column: Column, row: ReadSignal<Row>) -> Text {
    text(move || row.with(|row| column.figure(row)))
        .number_of_lines(1)
        .tabular_nums()
        .select_text()
}

/// A word beside a figure, in small capitals.
fn tag(says: &'static str) -> Text {
    text(says)
        .flex_none()
        .number_of_lines(1)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.6))
        .uppercase()
}

/// The market, and which way the order goes, which it does to its end.
fn market_cell(row: ReadSignal<Row>) -> View {
    let (says, color) = side_tag(row.with_untracked(|row| row.side));
    boxed(ROW_HEIGHT, Column::Market)
        .gap(px(8.0))
        .child(
            figure(Column::Market, row)
                .min_w(px(0.0))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(tag(says).text_color(color))
}

/// The wallet, as high as its row: a press opens its card.
fn wallet_cell(row: ReadSignal<Row>) -> View {
    let names = WalletNames::get();
    // An order stays its wallet's.
    let address = row.with_untracked(|row| row.address.clone());
    let account = Account {
        venue: VENUE.to_owned(),
        address: address.clone(),
    };
    let color = {
        let address = address.clone();
        move || names.called(&address).color()
    };
    let cell = boxed(ROW_HEIGHT, Column::Wallet).child(
        text(move || row.with(|row| row.whose.clone()))
            .number_of_lines(1)
            .min_w(px(0.0))
            .truncate()
            .tabular_nums()
            .text_color(color),
    );
    let whose = move || format!("Wallet {}", row.with(|row| row.whose.clone()));
    opens_card(cell, &account, whose).tooltip(ui::hint(move || names.spelled(&address)))
}

/// How much is filled, over a bar as long, and whether that lags.
fn filled_cell(row: ReadSignal<Row>) -> View {
    let behind = computed(move || row.with(|row| row.behind));
    boxed(ROW_HEIGHT, Column::Filled)
        .relative()
        .gap(px(8.0))
        .tooltip(ui::hint(move || row.with(|row| row.sizes.clone())))
        .child(ui::progress_fill(move || row.with(|row| row.share)))
        .child(
            tag(BEHIND)
                .text_color(theme::WARNING)
                .style_when(move || !behind.get(), |s| s.hidden()),
        )
        .child(figure(Column::Filled, row))
}

/// The time left, whose tooltip says when the order began and ends, and how
/// it trades.
fn time_cell(row: ReadSignal<Row>, clock: Option<Clock>) -> View {
    boxed(ROW_HEIGHT, Column::Time)
        .tooltip(ui::hint(move || {
            let prefs = clock.map(Clock::get).unwrap_or_default();
            row.with(|row| {
                let now = unix_ms();
                let mut says = format!(
                    "Began {}, ends {}",
                    moment(row.started_ms, now, prefs),
                    moment(row.ends_ms, now, prefs)
                );
                if row.randomize {
                    says.push_str("\nIts slices differ in size at random");
                }
                if row.reduce_only {
                    says.push_str("\nReduce only: it can only close a position");
                }
                says
            })
        }))
        .child(figure(Column::Time, row))
}
