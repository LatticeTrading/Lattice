//! The Basis Monitor's view, laid out as the Funding Rates' table: what
//! could not be read or changed in strips, then the table (a row per
//! watched market, titles that stay at the top while the rows scroll), and
//! "Add market" under the rows.
//!
//! - The strips say what a blank table or a blank row would not: the
//!   statistics are loading, could not be read, or no exchange reports
//!   them; no market is watched; and, for each market with nothing to show,
//!   why (a spot market has no basis, its exchange reports none, a request
//!   failed).
//! - The table is one grid, so a column is as wide as its widest cell and
//!   the titles line up with the rows; the room left over is shared between
//!   the columns in proportion to their content. The × column keeps its
//!   42pt. A pane narrower than the columns scrolls sideways, and one
//!   shorter than the rows scrolls down under the titles.
//! - The basis and the two fundings are colored by their sign; a row whose
//!   figures are stale is drawn muted.
//! - A market's cell opens the market picker to change it (its Clear
//!   removes it), × removes it, and "Add market" opens the picker to add
//!   one. The picker offers the perpetuals and futures of the exchanges
//!   that report a mark price. A change that cannot be made says why.
//!
//! A row is made once per market and its cells follow its row's values, so
//! each second's new countdowns rewrite text and make no view.

use nsh_core::{LineHeight, element::ImageSrc, prelude::*};

use super::{
    session::{BasisSession, NONE, Row, Status},
    settings::{BasisMonitorSettings, Refused, Toggle},
};
use crate::{
    data::ferris::{MarketKey, MarketSelection, Product, StatsFieldName},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, MarketPicker, Shared, exchange_logo, market_name, sends, tag_text,
        },
        funding_rates::session::Sign,
    },
};

/// What its test ids start with.
const ID: &str = "basis-monitor";
/// A title's height: 18pt of text, 7pt above and below, and its border.
const TITLE_HEIGHT: f32 = 33.0;
/// A row's height, and "Add market"'s.
const ROW_HEIGHT: f32 = 43.0;
/// A cell's side padding, and a button's.
const CELL_PADDING: f32 = 8.0;
const BUTTON_PADDING: f32 = 12.0;
/// The × column's width.
const REMOVE_WIDTH: f32 = 42.0;
/// The table's text size, and a tag's.
const TEXT_SIZE: f32 = 12.0;
const TAG_SIZE: f32 = 9.0;
/// How wide a character of the app's face (IBM Plex Mono) is, per point of
/// text size.
const ADVANCE: f32 = 0.6;
/// How the table draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};
/// The gaps in a market's button.
const BUTTON_GAP: f32 = 6.0;

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Market,
    Mark,
    Index,
    Last,
    Basis,
    Funding,
    Settled,
    Next,
    Interval,
    Remove,
}

impl Column {
    /// The columns `settings` show, in order.
    fn shown(settings: &BasisMonitorSettings) -> Vec<Self> {
        let mut columns = vec![Self::Market, Self::Mark, Self::Index];
        if settings.shows(Toggle::Last) {
            columns.push(Self::Last);
        }
        columns.extend([Self::Basis, Self::Funding]);
        if settings.shows(Toggle::Settled) {
            columns.push(Self::Settled);
        }
        columns.push(Self::Next);
        if settings.shows(Toggle::Interval) {
            columns.push(Self::Interval);
        }
        columns.push(Self::Remove);
        columns
    }

    fn title(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Mark => "Mark",
            Self::Index => "Index",
            Self::Last => "Last",
            Self::Basis => "Basis bps",
            Self::Funding => "Funding 1Y",
            Self::Settled => "Settled 1Y",
            Self::Next => "Next funding",
            Self::Interval => "Interval",
            Self::Remove => "X",
        }
    }

    /// What its test id ends with.
    fn id(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Mark => "mark",
            Self::Index => "index",
            Self::Last => "last",
            Self::Basis => "basis",
            Self::Funding => "funding",
            Self::Settled => "settled",
            Self::Next => "next",
            Self::Interval => "interval",
            Self::Remove => "remove",
        }
    }

    /// What its title says on hover.
    fn hint(self) -> Option<&'static str> {
        match self {
            Self::Basis => Some("(mark − index) / index, in basis points"),
            Self::Funding => Some(
                "Current funding rate per year (API-supplied simple APR, not compounded), so \
                 venues that pay at different intervals compare",
            ),
            Self::Settled => {
                Some("Last settled funding rate per year (API-supplied simple APR, not compounded)")
            }
            Self::Next => Some(
                "Time to the next funding: the exchange's own time where it publishes one, \
                 else counted from the payment interval on the UTC schedule",
            ),
            Self::Interval => Some("How often funding is paid"),
            _ => None,
        }
    }

    /// What `row`'s cell of it reads, for a column of figures.
    fn figure(self, row: &Row) -> String {
        let or_none = |text: Option<&String>| text.map_or_else(|| NONE.to_owned(), String::clone);
        match self {
            Self::Mark => row.mark.clone(),
            Self::Index => row.index.clone(),
            Self::Last => row.last.clone(),
            Self::Basis => or_none(row.basis.as_ref().map(|basis| &basis.text)),
            Self::Funding => or_none(row.funding.as_ref().map(|rate| &rate.text)),
            Self::Settled => or_none(row.settled.as_ref().map(|rate| &rate.text)),
            Self::Next => row.countdown.clone(),
            Self::Interval => row.interval.clone(),
            Self::Market | Self::Remove => String::new(),
        }
    }

    /// The sign `row`'s cell of it is colored by, for a signed figure.
    fn sign(self, row: &Row) -> Option<Sign> {
        match self {
            Self::Basis => row.basis.as_ref().map(|basis| basis.sign),
            Self::Funding => row.funding.as_ref().map(|rate| rate.sign),
            Self::Settled => row.settled.as_ref().map(|rate| rate.sign),
            _ => None,
        }
    }

    /// How wide `row`'s cell of it is, borders and padding included.
    fn cell_width(self, row: &Row) -> f32 {
        let text = |text: &str| text.chars().count() as f32 * TEXT_SIZE * ADVANCE;
        match self {
            Self::Market => {
                let market = &row.market;
                // A tag's letters are spaced 0.4pt apart.
                let tag = |tag: &str| tag.chars().count() as f32 * (TAG_SIZE * ADVANCE + 0.4);
                let detail = market.detail().map_or(0.0, |detail| 4.0 + tag(&detail));
                2.0 * BUTTON_PADDING
                    + LOGO.size
                    + 2.0 * BUTTON_GAP
                    + text(&market.symbol)
                    + tag(market.kind.label())
                    + detail
            }
            Self::Remove => REMOVE_WIDTH,
            column => 2.0 * CELL_PADDING + text(&column.figure(row)),
        }
    }

    /// Its content's width: its widest cell's, or its title's.
    fn width(self, rows: &[Row]) -> f32 {
        let title = 2.0 * CELL_PADDING + self.title().chars().count() as f32 * TEXT_SIZE * ADVANCE;
        rows.iter()
            .map(|row| self.cell_width(row))
            .fold(title, f32::max)
    }
}

/// The grid's columns: each at least as wide as its content, sharing the
/// room left over in proportion to it, and the × column fixed.
fn tracks(columns: &[Column], rows: &[Row]) -> String {
    columns
        .iter()
        .map(|column| match column {
            Column::Remove => format!("{REMOVE_WIDTH}px"),
            column => format!("minmax(max-content,{:.1}fr)", column.width(rows)),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the market picker is open for.
#[derive(Clone, Debug, PartialEq)]
enum Picking {
    /// A market to add.
    Add,
    /// A market to put in place of the one this names.
    Change(MarketKey),
}

/// What the table's buttons and the picker do: change the tab's markets,
/// open and close the picker, and say why a change was not made.
#[derive(Clone)]
struct Controls {
    tab: TabContext<BasisMonitorSettings>,
    picking: Signal<Option<Picking>>,
    /// Why the last change was not made, until the next one.
    refusal: Signal<Option<&'static str>>,
}

impl Controls {
    /// Opens the picker for `picking`.
    fn open(&self, picking: Picking) {
        self.refusal.set(None);
        self.picking.set(Some(picking));
    }

    /// Saves a change to the markets, or says why it was refused.
    fn change(
        &self,
        change: impl FnOnce(BasisMonitorSettings) -> Result<BasisMonitorSettings, Refused>,
    ) {
        match change(self.tab.settings.get_untracked()) {
            Ok(settings) => {
                self.tab.save(&settings);
                self.refusal.set(None);
            }
            Err(refused) => self.refusal.set(Some(refused.message())),
        }
    }

    /// Stops watching the market `key` names, closing the picker.
    fn remove(&self, key: &MarketKey) {
        self.change(|settings| Ok(settings.without(key)));
        self.picking.set(None);
    }
}

/// What the strip above the table says of the rows with nothing to show:
/// each one's reason, a line each. `None` while every row shows.
pub(super) fn gaps(rows: &[Row]) -> Option<String> {
    let notes: Vec<&str> = rows.iter().filter_map(|row| row.note.as_deref()).collect();
    (!notes.is_empty()).then(|| notes.join("\n"))
}

pub(super) fn basis_view(session: &BasisSession, tab: &TabContext<BasisMonitorSettings>) -> View {
    let saved = tab.settings;
    let controls = Controls {
        tab: tab.clone(),
        picking: signal(None),
        refusal: signal(None),
    };
    let (picking, refusal) = (controls.picking, controls.refusal);
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.with_untracked(Option::is_some) {
            picking.set(None);
        }
    });

    let refused = warning("refused", move || refusal.get().map(str::to_owned));
    let status = session.status;
    let loading = note("loading", move || {
        (status.get() == Status::Loading).then(|| "Loading market statistics…".to_owned())
    });
    let failed = warning("failed", move || match status.get() {
        Status::Failed(message) => Some(message),
        _ => None,
    });
    let unsupported = note("unsupported", move || {
        (status.get() == Status::Unsupported)
            .then(|| "No exchange reports mark and index prices.".to_owned())
    });

    // The columns shown, and whether there is a row to title.
    let shape = computed(move || {
        saved.with(|settings| (Column::shown(settings), !settings.markets().is_empty()))
    });
    let empty = note("empty", move || {
        shape.with(|(_, titled)| {
            (!titled).then(|| {
                "No market is watched. Add a perpetual or a future to see its basis and funding."
                    .to_owned()
            })
        })
    });
    let rows = session.rows;
    let missing = note("gaps", move || rows.with(|rows| gaps(&rows.0)));
    let table = {
        let controls = controls.clone();
        dynamic(move || {
            let (columns, titled) = shape.get();
            table(&columns, titled, rows, &controls)
        })
    };
    let picker = {
        let controls = controls.clone();
        dynamic(move || picking.get().map(|target| picker(target, &controls)))
    };

    // The pane's room, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let content = view()
        .flex_col()
        .child(loading)
        .child(failed)
        .child(unsupported)
        .child(empty)
        .child(missing)
        .child(table);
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

    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(TEXT_SIZE))
        .child(refused)
        .child(area)
        .child(picker)
}

/// A strip above the table saying `content` in small muted text, with a
/// line under it; hidden while there is nothing to say.
fn note(id: &str, content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .test_id(&format!("{ID}-{id}"))
        .flex_none()
        .px(px(CELL_PADDING))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// A [`note`] that warns: the warning color, on a tint of it, behind a
/// thick left edge.
fn warning(id: &str, content: impl Fn() -> Option<String> + 'static) -> View {
    note(id, content)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_color(theme::WARNING)
}

/// The table: the titles (while there is a row), a row per watched market,
/// then "Add market" across every column.
fn table(
    columns: &[Column],
    titled: bool,
    rows: Signal<Shared<Vec<Row>>>,
    controls: &Controls,
) -> View {
    let last = columns.len() - 1;
    let template = {
        let columns = columns.to_vec();
        computed(move || rows.with(|rows| tracks(&columns, &rows.0)))
    };
    let titles = columns
        .iter()
        .enumerate()
        .filter(|_| titled)
        .map(|(at, column)| title(*column, at == last));
    let lines = {
        let (columns, controls) = (columns.to_vec(), controls.clone());
        each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            |row: &Row| row.key.clone(),
            move |row, _| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(at, column)| cell(*column, at == last, row, &controls))
                    .collect::<Vec<_>>()
            },
        )
    };
    view()
        .test_id(&format!("{ID}-table"))
        .w_full()
        .grid()
        .grid_template_columns(move || template.get())
        .children(titles)
        .child(lines)
        .child(add_market(controls))
}

/// What every cell of the table is: as high as its row, its content in the
/// middle of its height, a line under it and, unless it is the last of its
/// row, one at its right.
fn boxed(height: f32, last: bool) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER);
    if last { cell } else { cell.border_r_1() }
}

/// A column's title, which stays at the top while the rows scroll.
fn title(column: Column, last: bool) -> View {
    let name = text(column.title())
        .number_of_lines(1)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT_FAINT);
    let cell = boxed(TITLE_HEIGHT, last)
        .sticky()
        .top(px(0.0))
        .z_index(1)
        .px(px(CELL_PADDING))
        .bg(theme::SURFACE)
        .test_id(&format!("{ID}-title-{}", column.id()))
        .child(name);
    let cell = if column == Column::Remove {
        cell.justify_center()
    } else {
        cell
    };
    match column.hint() {
        Some(hint) => cell.tooltip(ui::hint(move || hint.to_owned())),
        None => cell,
    }
}

/// `row`'s cell of `column`. A press on one
/// that is no control sends the row's market to the link color.
fn cell(column: Column, last: bool, row: ReadSignal<Row>, controls: &Controls) -> View {
    let cell = content(column, last, row, controls);
    if matches!(column, Column::Market | Column::Remove) {
        return cell;
    }
    // A row keeps its market for as long as it shows.
    let market = row.with_untracked(|row| row.market.clone());
    sends(cell, Ground::Rows, &controls.tab, move || {
        Some(market.clone())
    })
}

/// What `row`'s cell of `column` holds.
fn content(column: Column, last: bool, row: ReadSignal<Row>, controls: &Controls) -> View {
    let cell = boxed(ROW_HEIGHT, last);
    // A row keeps its market for as long as it is watched.
    let (key, market) = row.with_untracked(|row| (row.key.clone(), row.market.clone()));
    // `Bybit BTC/USDT PERP USDT-M`: its tags too, which tell a perpetual
    // from the spot market of the same pair.
    let name = market_name(&market);
    match column {
        Column::Market => {
            let controls = controls.clone();
            pair(cell, &market, name).on_press(move || controls.open(Picking::Change(key.clone())))
        }
        Column::Remove => {
            let controls = controls.clone();
            cell.justify_center()
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Button)
                .label(format!("Remove market: {name}"))
                .transition_colors()
                .hover(|s| s.bg(theme::ACCENT.opacity(0.06)).text_color(theme::DANGER))
                .on_press(move || controls.remove(&key))
                .child(
                    svg(ImageSrc::svg_markup(include_str!(
                        "../../../assets/icons/remove.svg"
                    )))
                    .size(px(12.0)),
                )
        }
        column => {
            // Colored by its sign; muted while the row's figures are stale.
            let tone = move || {
                let (sign, stale) = row.with(|row| (column.sign(row), row.stale));
                match sign {
                    Some(Sign::Positive) => theme::POSITIVE.get(),
                    Some(Sign::Negative) => theme::NEGATIVE.get(),
                    Some(Sign::Zero) | None if stale => theme::TEXT_MUTED.get(),
                    Some(Sign::Zero) | None => theme::TEXT.get(),
                }
            };
            cell.px(px(CELL_PADDING)).child(
                text(move || row.with(|row| column.figure(row)))
                    .number_of_lines(1)
                    .tabular_nums()
                    .select_text()
                    .text_color(tone),
            )
        }
    }
}

/// A market's cell, a button: its exchange's logo, its pair and its tags,
/// with its whole `name` for assistive tech and in its tooltip.
fn pair(cell: View, market: &MarketSelection, name: String) -> View {
    let tags = view()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .child(tag_text(text(market.kind.label())).text_color(theme::TEXT_FAINT))
        .children(
            market
                .detail()
                .map(|detail| tag_text(text(detail)).text_color(theme::WARNING)),
        );
    cell.px(px(BUTTON_PADDING))
        .gap(px(BUTTON_GAP))
        .role(AccessibilityRole::Button)
        .label(format!("Change market: {name}"))
        .tooltip(ui::hint(move || name.clone()))
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(text(market.symbol.clone()).number_of_lines(1))
        .child(tags)
}

/// "Add market", under the rows and across every column.
fn add_market(controls: &Controls) -> View {
    let controls = controls.clone();
    boxed(ROW_HEIGHT, true)
        .col_span_full()
        .justify_center()
        .gap(px(BUTTON_GAP))
        .px(px(BUTTON_PADDING))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label("Add market")
        .test_id(&format!("{ID}-add"))
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)).text_color(theme::TEXT))
        .on_press(move || controls.open(Picking::Add))
        .child(
            svg(ImageSrc::svg_markup(include_str!(
                "../../../assets/icons/plus.svg"
            )))
            .size(px(14.0)),
        )
        .child(text("Add market").number_of_lines(1))
}

/// The market picker, open for `target`: a pick is saved (or refused, which
/// the widget then says), and Clear removes the market being changed. It
/// offers the perpetuals and futures of the exchanges that report a mark
/// price.
fn picker(target: Picking, controls: &Controls) -> View {
    let current = match &target {
        Picking::Add => None,
        Picking::Change(key) => controls
            .tab
            .settings
            .with_untracked(|settings| settings.market(key)),
    };
    let pick = {
        let (target, controls) = (target.clone(), controls.clone());
        move |picked: MarketSelection| {
            controls.change(|settings| match &target {
                Picking::Add => settings.adding(picked),
                Picking::Change(replaced) => settings.replacing(replaced, picked),
            });
        }
    };
    let mut picker = MarketPicker::new(pick)
        .with_statistics(StatsFieldName::MarkPrice)
        .products(&[Product::Perp, Product::Future])
        .current(current);
    if let Picking::Change(key) = target {
        let controls = controls.clone();
        picker = picker.on_clear("Remove market", move || controls.remove(&key));
    }
    let picking = controls.picking;
    picker.view(move || picking.set(None))
}
