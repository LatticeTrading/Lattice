//! The Open Interest Tracker's view: the quadrant ([`quadrant_view`]) or the
//! table, which is laid out as the Funding Rates' is: what could not be read or changed in strips, then the table (a row
//! per market, titles that stay at the top while the rows scroll), and "Add
//! market" under the rows.
//!
//! - The table is one grid, so a column is as wide as its widest cell and
//!   the titles line up with the rows; the room left over is shared between
//!   the columns in proportion to their content, worked out from the text
//!   (exact enough in the app's monospace face). The × column keeps its
//!   42pt. A pane narrower than the columns scrolls sideways, and one
//!   shorter than the rows scrolls down under the titles.
//! - A market's cell opens the market picker to change it (its Clear
//!   removes it), × removes it, and "Add market" opens the picker to add
//!   one. The picker offers the perpetuals and futures of the exchanges
//!   that report open interest. A change that cannot
//!   be made says why in a warning strip.
//! - Nothing is left blank without a word: a change that is not known is a
//!   dash whose hint says why, and a strip says it where it is so of every
//!   market (the server records nothing, or stopped); a row whose exchange
//!   serves no open interest says so where the figure would be, and a strip
//!   says it whole; one whose open interest is not read yet shows a dash,
//!   and a quiet strip says that it comes.
//!
//! A row is made once per market and its cells follow its row's values, so
//! a tick's new figures rewrite text and make no view.

use std::rc::Rc;

use nsh_core::{LineHeight, element::ImageSrc, prelude::*};

use super::{
    quadrant::quadrant_view,
    session::{Change, Direction, NONE, Row, Status, Tag, Tracker},
    settings::{OpenInterestSettings, Refused, Shown, Toggle, Window},
};
use crate::{
    data::ferris::{MarketKey, MarketSelection, Product, StatsFieldName},
    exchanges,
    shell::clock::{self, Clock},
    theme, ui,
    widgets::{
        TabContext,
        common::{Ground, LogoStyle, MarketPicker, Shared, exchange_logo, sends, tag_text},
    },
};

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
/// What marks the market the widget's link color was last sent.
const LINKED: &str = "LINKED";

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Market,
    /// The open interest as the venue counts it.
    Coins,
    /// What it is worth.
    Worth,
    /// The open interest's change over a window.
    Interest(Window),
    /// The price's change over a window.
    Price(Window),
    /// The positioning tag, over a window.
    Tag(Window),
    Remove,
}

impl Column {
    /// The columns `settings` show, in order: the market and × always.
    fn shown(settings: &OpenInterestSettings) -> Vec<Self> {
        let mut columns = vec![Self::Market];
        if settings.shows(Toggle::Coins) {
            columns.push(Self::Coins);
        }
        if settings.shows(Toggle::Usd) {
            columns.push(Self::Worth);
        }
        for window in settings.windows() {
            columns.push(Self::Interest(window));
            if settings.shows(Toggle::Price) {
                columns.push(Self::Price(window));
            }
        }
        if settings.shows(Toggle::Tag) {
            columns.push(Self::Tag(settings.tag_window()));
        }
        columns.push(Self::Remove);
        columns
    }

    fn title(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Coins => "OI",
            Self::Worth => "OI value",
            Self::Interest(Window::Hour) => "OI 1h",
            Self::Interest(Window::Day) => "OI 24h",
            Self::Price(Window::Hour) => "Price 1h",
            Self::Price(Window::Day) => "Price 24h",
            Self::Tag(Window::Hour) => "Positioning 1h",
            Self::Tag(Window::Day) => "Positioning 24h",
            Self::Remove => "X",
        }
    }

    /// What its title says on hover.
    fn hint(self) -> Option<&'static str> {
        match self {
            Self::Coins => Some(
                "Open interest as the exchange counts it: in the base asset, or in contracts \
                 for a market settled in it",
            ),
            Self::Worth => Some(
                "What the open interest is worth in the quote asset: as reported, or the \
                 amount at the market's mark price",
            ),
            Self::Interest(_) => Some(
                "The open interest's change over the window, counted in coins, as the server \
                 recorded it",
            ),
            Self::Price(_) => Some("The price's change over the window, from five-minute candles"),
            Self::Tag(_) => Some(
                "Price up and OI up: longs opening. Price down and OI up: shorts opening. \
                 Price down and OI down: longs closing. Price up and OI down: shorts covering. \
                 Both as the server last recorded them",
            ),
            Self::Market | Self::Remove => None,
        }
    }

    /// Whether it is where a row without open interest says why: the first
    /// of the figure columns `columns` show.
    fn leads(self, columns: &[Self]) -> bool {
        let lead = columns
            .iter()
            .find(|column| matches!(column, Self::Coins | Self::Worth));
        lead == Some(&self)
    }

    /// What `row`'s cell of it reads (a market's and ×'s are not text);
    /// `lead` is [`Self::leads`].
    fn text(self, row: &Row, lead: bool) -> String {
        let figure = |figure: &String| match &row.trouble {
            Some(trouble) if lead => trouble.short.to_owned(),
            _ => figure.clone(),
        };
        match self {
            Self::Coins => figure(&row.coins),
            Self::Worth => figure(&row.worth),
            Self::Interest(window) => row.interest[window.index()].text(),
            Self::Price(window) => row.price[window.index()].text(),
            Self::Tag(_) => row.tag.text().to_owned(),
            Self::Market | Self::Remove => String::new(),
        }
    }

    /// What `row`'s cell of it says on hover, when there is more to say
    /// than it reads, with a time in `date`'s words.
    fn said(self, row: &Row, lead: bool, date: impl Fn(f64) -> String) -> Option<String> {
        match self {
            Self::Coins | Self::Worth => match &row.trouble {
                Some(trouble) if lead => Some(trouble.why.clone()),
                None if row.stale => {
                    Some("Stale: older than its exchange's freshness window.".to_owned())
                }
                _ => None,
            },
            Self::Interest(window) => match &row.interest[window.index()] {
                Change::Unknown(missing) => Some(missing.why(window.span(), date)),
                _ => None,
            },
            Self::Price(window) => match &row.price[window.index()] {
                Change::Unknown(missing) => Some(format!(
                    "No candles reach {} back. {}",
                    window.id(),
                    missing.why(window.span(), date)
                )),
                _ => None,
            },
            Self::Tag(window) => match &row.tag {
                Tag::Unknown(missing) => Some(missing.why(window.span(), date)),
                _ => None,
            },
            Self::Market | Self::Remove => None,
        }
    }

    /// How wide `row`'s cell of it is, borders and padding included.
    fn cell_width(self, row: &Row, lead: bool) -> f32 {
        let text = |text: &str| text.chars().count() as f32 * TEXT_SIZE * ADVANCE;
        let market = &row.market;
        match self {
            Self::Market => {
                // A tag's letters are spaced 0.4pt apart.
                let tag = |tag: &str| tag.chars().count() as f32 * (TAG_SIZE * ADVANCE + 0.4);
                let detail = market.detail().map_or(0.0, |detail| 4.0 + tag(&detail));
                let linked = if row.linked { 4.0 + tag(LINKED) } else { 0.0 };
                2.0 * BUTTON_PADDING
                    + LOGO.size
                    + 2.0 * BUTTON_GAP
                    + text(&market.symbol)
                    + tag(market.kind.label())
                    + detail
                    + linked
            }
            Self::Remove => REMOVE_WIDTH,
            column => 2.0 * CELL_PADDING + text(&column.text(row, lead)),
        }
    }

    /// Its content's width: its widest cell's, or its title's.
    fn width(self, rows: &[Row], lead: bool) -> f32 {
        let title = 2.0 * CELL_PADDING + self.title().chars().count() as f32 * TEXT_SIZE * ADVANCE;
        rows.iter()
            .map(|row| self.cell_width(row, lead))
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
            column => format!(
                "minmax(max-content,{:.1}fr)",
                column.width(rows, column.leads(columns))
            ),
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
    tab: TabContext<OpenInterestSettings>,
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
        change: impl FnOnce(OpenInterestSettings) -> Result<OpenInterestSettings, Refused>,
    ) {
        match change(self.tab.settings.get_untracked()) {
            Ok(settings) => {
                self.tab.save(&settings);
                self.refusal.set(None);
            }
            Err(refused) => self.refusal.set(Some(refused.message())),
        }
    }

    /// Stops showing the market `key` names, closing the picker.
    fn remove(&self, key: &MarketKey) {
        self.change(|settings| Ok(settings.without(key)));
        self.picking.set(None);
    }
}

pub(super) fn tracker_view(tracker: &Rc<Tracker>, tab: &TabContext<OpenInterestSettings>) -> View {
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

    let refused = warning(move || refusal.get().map(str::to_owned));
    let rows = tracker.rows;
    // Why rows show no open interest, each reason once: what is wrong, and
    // what only has to be waited for.
    let why = move |passing: bool| {
        rows.with(|rows| {
            let mut said: Vec<&str> = Vec::new();
            let troubles = rows.0.iter().filter_map(|row| row.trouble.as_ref());
            for trouble in troubles.filter(|trouble| trouble.passing == passing) {
                if !said.contains(&trouble.why.as_str()) {
                    said.push(&trouble.why);
                }
            }
            (!said.is_empty()).then(|| said.join(" "))
        })
    };
    let troubles = warning(move || why(false));
    let awaited = note(move || why(true));
    // Why no row shows a change, when it is so of every market.
    let date = date_text();
    let unrecorded = note(move || {
        rows.with(|rows| {
            let mut changes = rows.0.iter().flat_map(|row| row.interest.iter());
            changes.find_map(|change| match change {
                Change::Unknown(missing) if missing.is_of_all() => {
                    Some(missing.why(Window::default().span(), date))
                }
                _ => None,
            })
        })
    });
    let empty = note(move || {
        saved
            .with(|settings| settings.view() == Shown::Table && settings.markets().is_empty())
            .then(|| "Add a perpetual or a future to track its open interest.".to_owned())
    });

    let picker = {
        let controls = controls.clone();
        dynamic(move || picking.get().map(|target| picker(target, &controls)))
    };

    let picked = computed(move || saved.with(OpenInterestSettings::view));
    let area = {
        let (tracker, tab) = (tracker.clone(), tab.clone());
        dynamic(move || match picked.get() {
            Shown::Table => table_area(&tracker, &controls),
            Shown::Quadrant => quadrant_view(&tracker, &tab),
        })
    };

    view()
        .test_id("open-interest")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(TEXT_SIZE))
        .child(refused)
        .child(troubles)
        .child(awaited)
        .child(unrecorded)
        .child(empty)
        .child(area)
        .child(picker)
}

/// The table, in the room under the strips.
fn table_area(tracker: &Tracker, controls: &Controls) -> View {
    let (saved, rows) = (controls.tab.settings, tracker.rows);
    let status = tracker.status;
    let loading = note(move || {
        (status.get() == Status::Loading).then(|| "Loading open interest…".to_owned())
    });
    let failed = warning(move || match status.get() {
        Status::Failed(message) => Some(message),
        _ => None,
    });
    let unsupported = warning(move || {
        (status.get() == Status::Unsupported)
            .then(|| "No exchange reports open interest: there is nothing to track.".to_owned())
    });
    // The columns shown, and whether there is a row to title.
    let shape = computed(move || {
        saved.with(|settings| (Column::shown(settings), !settings.markets().is_empty()))
    });
    let table = {
        let controls = controls.clone();
        dynamic(move || {
            let (columns, titled) = shape.get();
            table(&columns, titled, rows, &controls)
        })
    };
    // The pane's room, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let content = view()
        .flex_col()
        .child(loading)
        .child(failed)
        .child(unsupported)
        .child(table);
    let body = view()
        .flex_none()
        .min_w(move || px(viewport.get().width.0))
        .h(move || px(viewport.get().height.0))
        .child(scroll().size_full().child(content));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .child(scroll().horizontal().absolute().inset_0().child(body))
}

/// A Unix time in milliseconds as the Everything Bar's clock shows it, with
/// its day: `Dec 26 15:42`.
pub(super) fn date_text() -> impl Fn(f64) -> String + Copy + 'static {
    let clock = use_context::<Clock>();
    move |at| {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        clock::format_day_time((at / 1_000.0) as i64, prefs)
    }
}

/// A strip above the table saying `content` in small muted text, with a
/// line under it; hidden while there is nothing to say.
pub(super) fn note(content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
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
fn warning(content: impl Fn() -> Option<String> + 'static) -> View {
    note(content)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_color(theme::WARNING)
}

/// The table: the titles (while there is a row), a row per market, then
/// "Add market" across every column.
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
                    .map(|(at, column)| {
                        cell(*column, column.leads(&columns), at == last, row, &controls)
                    })
                    .collect::<Vec<_>>()
            },
        )
    };
    view()
        .test_id("open-interest-table")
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
        .test_id(&format!("open-interest-title-{}", column.title()))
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

/// How a figure's cell is colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Up,
    Down,
    /// A figure that says nothing either way.
    Plain,
    /// Something in a figure's place: on its way, a reason, nothing.
    Quiet,
}

impl Tone {
    fn of(change: &Change) -> Self {
        match change.direction() {
            Some(Direction::Up) => Self::Up,
            Some(Direction::Down) => Self::Down,
            Some(Direction::Flat) => Self::Plain,
            None => Self::Quiet,
        }
    }
}

/// How `row`'s cell of `column` is colored.
fn tone(column: Column, row: &Row, lead: bool) -> Tone {
    match column {
        Column::Coins | Column::Worth => {
            let quiet = row.stale || column.text(row, lead) == NONE;
            if quiet || (lead && row.trouble.is_some()) {
                Tone::Quiet
            } else {
                Tone::Plain
            }
        }
        Column::Interest(window) => Tone::of(&row.interest[window.index()]),
        Column::Price(window) => Tone::of(&row.price[window.index()]),
        Column::Tag(_) => match &row.tag {
            Tag::Is(quadrant) if quadrant.rising() => Tone::Up,
            Tag::Is(_) => Tone::Down,
            Tag::Flat => Tone::Plain,
            Tag::Loading | Tag::Unknown(_) => Tone::Quiet,
        },
        Column::Market | Column::Remove => Tone::Plain,
    }
}

/// `row`'s cell of `column`; `lead` is [`Column::leads`]. A press on one
/// that is no control sends the row's market to the link color.
fn cell(column: Column, lead: bool, last: bool, row: ReadSignal<Row>, controls: &Controls) -> View {
    let cell = content(column, lead, last, row, controls);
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
fn content(
    column: Column,
    lead: bool,
    last: bool,
    row: ReadSignal<Row>,
    controls: &Controls,
) -> View {
    let cell = boxed(ROW_HEIGHT, last);
    // A row keeps its market for as long as it is shown.
    let (key, market, linked) =
        row.with_untracked(|row| (row.key.clone(), row.market.clone(), row.linked));
    let exchange = exchanges::display_name(&market.exchange).to_owned();
    match column {
        Column::Market => {
            let controls = controls.clone();
            pair(cell, &market, &exchange, linked)
                .on_press(move || controls.open(Picking::Change(key.clone())))
        }
        Column::Remove => {
            let controls = controls.clone();
            cell.justify_center()
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Button)
                .label(format!("Remove market: {exchange} {}", market.symbol))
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
            let color = move || match row.with(|row| tone(column, row, lead)) {
                Tone::Up => theme::POSITIVE.get(),
                Tone::Down => theme::NEGATIVE.get(),
                Tone::Plain => theme::TEXT.get(),
                Tone::Quiet => theme::TEXT_MUTED.get(),
            };
            let date = date_text();
            let said = computed(move || row.with(|row| column.said(row, lead, date)));
            cell.relative()
                .px(px(CELL_PADDING))
                .child(
                    text(move || row.with(|row| column.text(row, lead)))
                        .number_of_lines(1)
                        .tabular_nums()
                        .select_text()
                        .text_color(color),
                )
                // Over the whole cell while it has more to say than it reads.
                .child(dynamic(move || {
                    said.get().map(|said| {
                        view()
                            .absolute()
                            .inset_0()
                            .tooltip(ui::hint(move || said.clone()))
                    })
                }))
        }
    }
}

/// A market's cell, a button: its exchange's logo, its pair and its tags
/// (bare text, as the Funding Rates' table draws them), and a mark on the
/// market the widget's link color was last sent.
fn pair(cell: View, market: &MarketSelection, exchange: &str, linked: bool) -> View {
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
        )
        .children(linked.then(|| tag_text(text(LINKED)).text_color(theme::ACCENT)));
    cell.px(px(BUTTON_PADDING))
        .gap(px(BUTTON_GAP))
        .role(AccessibilityRole::Button)
        .label(format!("Change market: {exchange} {}", market.symbol))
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
        .test_id("open-interest-add-market")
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
/// offers the perpetuals and futures of the exchanges that report open
/// interest.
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
        .products(&[Product::Perp, Product::Future])
        .with_statistics(StatsFieldName::OpenInterest)
        .current(current);
    if let Picking::Change(key) = target {
        let controls = controls.clone();
        picker = picker.on_clear("Remove market", move || controls.remove(&key));
    }
    let picking = controls.picking;
    picker.view(move || picking.set(None))
}
