//! The Book Imbalance's view, a table under the pane header: a row per
//! measured market, under titles that stay at the top while the rows
//! scroll, then "Add market".
//!
//! - Market: its exchange's logo, its pair and its tags, a button that
//!   opens the market picker to put another in its place (its Clear removes
//!   it). While the row has no reading it says why beside the pair.
//! - Spread: the best ask less the best bid, in basis points of the mid
//!   price.
//! - A column per band (±0.5%, ±1%, ±2%): what rests on the bids and on
//!   the asks inside it, `bids / asks`, in the book's amounts.
//! - Imbalance: a bar split between the bids' and the asks' share of the
//!   settings' band, and the imbalance as a signed percentage.
//! - Quote depth: the same band's bids and asks in the market's quote
//!   currency.
//! - ×, which stops measuring the market.
//!
//! A figure with `+` after it is a floor: the loaded book ends before the
//! band's edge on that side ([`SideDepth::reached`](super::imbalance::SideDepth::reached)).
//! The cell's tooltip says so, with the whole reading, and that a band's edge
//! is estimated where it falls within levels grouped by price.
//!
//! A pane too narrow for every column keeps the settings' band alone, then
//! drops the quote depth and the markets' tags ([`Tier`]); narrower than
//! that, the table scrolls sideways. Over the table, a strip names the
//! markets that can show nothing (their exchange streams no book, or the
//! server refused it). With no market to measure, one piece in the middle
//! instead: "Add a market", over what the widget shows.
//!
//! A row is made once per market and its cells follow its row's values, so
//! a repaint rewrites text and makes no view.

use nsh_core::{element::ImageSrc, prelude::*};

use super::{
    imbalance::{BandDepth, NONE, Reading, Unit, imbalance_text, spread_text},
    session::{Imbalances, Row, notice_text},
    settings::{Band, BookImbalanceSettings, MAX_MARKETS},
};
use crate::{
    data::ferris::{Channel, MarketKey, MarketSelection, Requirement},
    format, theme,
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, MarketPicker, Shared,
            access::{Voice, stacked, strip},
            exchange_logo, market_name, sends, tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "book-imbalance";
/// A title's height: 28 and its line.
const TITLE_HEIGHT: f32 = 29.0;
/// A row's height, and "Add market"'s: 32 and its line.
const ROW_HEIGHT: f32 = 33.0;
/// A cell's side padding.
const PADDING: f32 = 8.0;
/// The × column's width.
const REMOVE_WIDTH: f32 = 34.0;
/// The table's text size.
const TEXT_SIZE: f32 = 11.0;
/// The bar's thickness.
const BAR_HEIGHT: f32 = 6.0;
/// The width of the imbalance's figure beside its bar: `-100.0%`.
const RATIO_WIDTH: f32 = 50.0;
/// Over this width every band has its column; at or under it the
/// settings' band alone has one.
const WIDE: f32 = 960.0;
/// At or under this width the quote depth and the markets' tags go too.
const MEDIUM: f32 = 710.0;
/// The widest the piece in the middle of a widget with no market is, and
/// the room around it.
const ASK_WIDTH: f32 = 360.0;
const ASK_PADDING: f32 = 16.0;
/// How the table draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};
/// What the widget shows, said where it shows nothing.
const WHAT_IT_SHOWS: &str = "A row per market: its spread, and the bids and asks resting within \
                             0.5%, 1% and 2% of its mid price.";

/// How much room the table has, which says the columns it gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tier {
    /// Every column.
    Wide,
    /// One band: the settings'.
    Medium,
    /// One band, no quote depth, and no tags beside a market.
    Compact,
}

impl Tier {
    /// The tier of a widget `width` points wide.
    pub fn of(width: f32) -> Self {
        if width > WIDE {
            Self::Wide
        } else if width > MEDIUM {
            Self::Medium
        } else {
            Self::Compact
        }
    }
}

/// How the table is laid out: from the widget's width and the settings'
/// band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    pub tier: Tier,
    /// The band of the bar and of the quote depth.
    pub band: Band,
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Column {
    Market,
    Spread,
    /// A band's bids and asks.
    Depth(Band),
    Imbalance,
    Quote,
    Remove,
}

impl Column {
    /// What its title reads, in a table measuring the bar in `band`.
    fn title(self, band: Band) -> String {
        match self {
            Self::Market => "Market".to_owned(),
            Self::Spread => "Spread bps".to_owned(),
            Self::Depth(band) => band.label().to_owned(),
            Self::Imbalance => format!("Imbalance {}", band.label()),
            Self::Quote => format!("Quote depth {}", band.label()),
            Self::Remove => String::new(),
        }
    }

    /// What its title says on hover.
    fn hint(self, band: Band) -> Option<String> {
        let within = |band: Band| format!("within {} of the mid price", band.label());
        match self {
            Self::Market | Self::Remove => None,
            Self::Spread => {
                Some("The best ask less the best bid, in basis points of the mid price".to_owned())
            }
            Self::Depth(band) => Some(format!(
                "Bids / asks resting {}, in the book's amounts",
                within(band)
            )),
            Self::Imbalance => Some(format!(
                "Bids less asks over their sum, {}: +100% is all bids, -100% all asks",
                within(band)
            )),
            Self::Quote => Some(format!(
                "Bids / asks resting {}, in the market's quote currency",
                within(band)
            )),
        }
    }

    /// Its track of the grid: at least wide enough for its content, with
    /// its share of the room left over; the × column is fixed.
    fn track(self, tier: Tier) -> String {
        match self {
            Self::Market if tier == Tier::Compact => "minmax(128px,1.4fr)".to_owned(),
            Self::Market => "minmax(190px,1.6fr)".to_owned(),
            Self::Spread => "minmax(64px,0.6fr)".to_owned(),
            Self::Depth(_) => "minmax(124px,1fr)".to_owned(),
            Self::Imbalance => "minmax(128px,1.2fr)".to_owned(),
            Self::Quote => "minmax(168px,1.3fr)".to_owned(),
            Self::Remove => format!("{REMOVE_WIDTH}px"),
        }
    }

    /// Whether it is a figure, set against its column's right edge.
    fn figure(self) -> bool {
        matches!(self, Self::Spread | Self::Depth(_) | Self::Quote)
    }
}

/// The columns of `layout`, in order.
pub(super) fn columns(layout: Layout) -> Vec<Column> {
    let mut columns = vec![Column::Market, Column::Spread];
    match layout.tier {
        Tier::Wide => columns.extend(Band::ALL.map(Column::Depth)),
        Tier::Medium | Tier::Compact => columns.push(Column::Depth(layout.band)),
    }
    columns.push(Column::Imbalance);
    if layout.tier != Tier::Compact {
        columns.push(Column::Quote);
    }
    columns.push(Column::Remove);
    columns
}

/// What a book's amounts are counted in, for `market`.
fn unit_name(unit: Unit, market: &MarketSelection) -> String {
    match unit {
        Unit::Base => market.base.clone(),
        Unit::Quote => market.quote.clone(),
        Unit::Contracts => "contracts".to_owned(),
        Unit::Unknown => "units".to_owned(),
    }
}

/// Which sides of `depth` the loaded book ends before the band's edge on;
/// none when it reaches the edge on both.
fn short_sides(depth: &BandDepth) -> Option<&'static str> {
    if depth.reached() {
        return None;
    }
    Some(match (depth.bid.reached, depth.ask.reached) {
        (false, true) => "the bids",
        (true, false) => "the asks",
        _ => "both sides",
    })
}

/// What a row says of `band` to assistive tech and in its cells' tooltips:
/// the whole reading, and what a `+` means where there is one.
pub(super) fn band_text(row: &Row, band: Band) -> String {
    let name = market_name(&row.market);
    let Some(reading) = row.state.reading() else {
        return format!("{name}: {}", row.state.word().unwrap_or(NONE));
    };
    let depth = reading.band(band);
    let unit = unit_name(reading.unit, &row.market);
    let mut said = format!(
        "{name}, within {} of the mid price {}: bids {} {unit}, asks {} {unit}",
        band.label(),
        format::price_text(reading.mid),
        depth.bid.amount_text(),
        depth.ask.amount_text(),
    );
    if let Some(ratio) = depth.imbalance() {
        said.push_str(&format!(", imbalance {}", imbalance_text(ratio)));
    }
    said.push('.');
    match (depth.bid.quote, depth.ask.quote) {
        (Some(_), Some(_)) => said.push_str(&format!(
            " In {}: bids {}, asks {}.",
            row.market.quote,
            depth.bid.quote_text(),
            depth.ask.quote_text()
        )),
        _ => said.push_str(&format!(
            " Its depth in {} is not known: the book's amounts are in {unit} of a size that \
             is not verified.",
            row.market.quote
        )),
    }
    if depth.estimated() {
        said.push_str(
            " The band's edge is estimated: past the exchange's finest levels the book comes \
             grouped by price, and the group the edge falls in counts in proportion.",
        );
    }
    if let Some(sides) = short_sides(depth) {
        said.push_str(&format!(
            " The loaded book ends before the band's edge on {sides}: a figure with + is at \
             least that much. A deeper Book depth in the settings loads more levels."
        ));
    }
    said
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
/// and open and close the picker.
#[derive(Clone)]
struct Controls {
    tab: TabContext<BookImbalanceSettings>,
    picking: Signal<Option<Picking>>,
}

impl Controls {
    /// Opens the picker for `picking`.
    fn open(&self, picking: Picking) {
        self.picking.set(Some(picking));
    }

    /// Saves a change to the markets (one that changes nothing saves
    /// nothing).
    fn change(&self, change: impl FnOnce(BookImbalanceSettings) -> BookImbalanceSettings) {
        self.tab.save(&change(self.tab.settings.get_untracked()));
    }

    /// Stops measuring the market `key` names, closing the picker.
    fn remove(&self, key: &MarketKey) {
        self.change(|settings| settings.without(key));
        self.picking.set(None);
    }
}

/// The table of `session`, for the markets and the band its tab's settings
/// say.
pub(super) fn imbalance_view(
    session: &Imbalances,
    tab: &TabContext<BookImbalanceSettings>,
) -> View {
    let saved = tab.settings;
    let controls = Controls {
        tab: tab.clone(),
        picking: signal(None),
    };
    let picking = controls.picking;
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.with_untracked(Option::is_some) {
            picking.set(None);
        }
    });
    let picker = {
        let controls = controls.clone();
        dynamic(move || picking.get().map(|target| picker(target, &controls)))
    };

    let count = computed(move || saved.with(BookImbalanceSettings::market_count));
    let none = computed(move || count.get() == 0);
    let full = computed(move || count.get() >= MAX_MARKETS);
    let band = computed(move || saved.with(BookImbalanceSettings::band));
    // Unmeasured counts as wide, so the first frame is the full layout.
    let width = signal(f32::INFINITY);
    let tier = computed(move || Tier::of(width.get()));
    let wide = session.wide;
    // Unmeasured, every band would be followed for a moment.
    effect(move || wide.set(width.get().is_finite() && tier.get() == Tier::Wide));
    let layout = computed(move || Layout {
        tier: tier.get(),
        band: band.get(),
    });
    let rows = session.rows;
    let table = {
        let controls = controls.clone();
        dynamic(move || table(layout.get(), rows, full, &controls))
    };

    // The pane's room below the notice, which the table fills (and scrolls
    // past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let body = view()
        .flex_none()
        .min_w(move || px(viewport.get().width.0))
        .h(move || px(viewport.get().height.0))
        .child(scroll().size_full().child(table));
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .child(scroll().horizontal().absolute().inset_0().child(body));
    let content = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || none.get(), |s| s.hidden())
        .child(notice(rows))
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
        .text_size(px(TEXT_SIZE))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(content)
        .child(ask(&controls).style_when(move || !none.get(), |s| s.hidden()))
        .child(picker)
}

/// A warning naming the markets that can show nothing, while there are
/// any ([`notice_text`]).
fn notice(rows: Signal<Shared<Vec<Row>>>) -> View {
    let message = computed(move || rows.with(|rows| notice_text(&rows.0)));
    view()
        .test_id(&format!("{ID}-notice"))
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || message.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            message.get().map(|message| strip(message, Voice::Waiting))
        }))
}

/// The table: the titles, a row per measured market, then "Add market"
/// across every column while there is room for another.
fn table(
    layout: Layout,
    rows: Signal<Shared<Vec<Row>>>,
    full: Memo<bool>,
    controls: &Controls,
) -> View {
    let columns = columns(layout);
    let last = columns.len() - 1;
    let template = columns
        .iter()
        .map(|column| column.track(layout.tier))
        .collect::<Vec<_>>()
        .join(" ");
    let titles: Vec<View> = columns
        .iter()
        .enumerate()
        .map(|(at, column)| title(*column, layout.band, at == last))
        .collect();
    let lines = {
        let controls = controls.clone();
        each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            |row: &Row| row.key.clone(),
            move |row, _| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(at, column)| cell(*column, at == last, row, layout, &controls))
                    .collect::<Vec<_>>()
            },
        )
    };
    view()
        .test_id(&format!("{ID}-table"))
        .w_full()
        .grid()
        .grid_template_columns(move || template.clone())
        .children(titles)
        .child(lines)
        .child(add_market(controls).style_when(move || full.get(), |s| s.hidden()))
}

/// What every cell of the table is: as high as its row, its content in the
/// middle of its height, a line under it and, unless it is the last of its
/// row, one at its right.
fn boxed(height: f32, last: bool) -> View {
    let cell = view()
        .h(px(height))
        .min_w(px(0.0))
        .flex()
        .items_center()
        .overflow_hidden()
        .border_b_1()
        .border_color(theme::BORDER);
    if last { cell } else { cell.border_r_1() }
}

/// A column's title, which stays at the top while the rows scroll.
fn title(column: Column, band: Band, last: bool) -> View {
    let name = text(column.title(band))
        .number_of_lines(1)
        .uppercase()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .text_color(theme::TEXT_FAINT);
    let cell = boxed(TITLE_HEIGHT, last)
        .sticky()
        .top(px(0.0))
        .z_index(1)
        .px(px(PADDING))
        .bg(theme::SURFACE)
        .child(name);
    let cell = if column.figure() {
        cell.justify_end()
    } else {
        cell
    };
    match column.hint(band) {
        Some(hint) => cell.tooltip(ui::hint(move || hint.clone())),
        None => cell,
    }
}

/// A figure of a cell: on one line, its digits as wide as each other.
fn figure(content: Text) -> Text {
    content.flex_none().number_of_lines(1).tabular_nums()
}

/// `bids / asks`: two figures of a row, the bids' in the buy color and the
/// asks' in the sell color.
fn pair(
    bids: impl Fn() -> String + 'static,
    asks: impl Fn() -> String + 'static,
) -> (Text, Text, Text) {
    (
        figure(text(bids)).text_color(theme::BID),
        figure(text("/")).text_color(theme::TEXT_FAINT),
        figure(text(asks)).text_color(theme::ASK),
    )
}

/// `row`'s cell of `column`. A press on one
/// that is no control sends the row's market to the link color.
fn cell(
    column: Column,
    last: bool,
    row: ReadSignal<Row>,
    layout: Layout,
    controls: &Controls,
) -> View {
    let cell = content(column, last, row, layout, controls);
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
    last: bool,
    row: ReadSignal<Row>,
    layout: Layout,
    controls: &Controls,
) -> View {
    let cell = boxed(ROW_HEIGHT, last);
    // A row keeps its market for as long as it is measured.
    let (key, market) = row.with_untracked(|row| (row.key.clone(), row.market.clone()));
    let name = market_name(&market);
    let band = layout.band;
    let reading = move |read: fn(&Reading) -> String| {
        move || row.with(|row| row.state.reading().map_or_else(|| NONE.to_owned(), read))
    };
    let depth = move |band: Band, read: fn(&BandDepth) -> String| {
        move || {
            row.with(|row| {
                let reading = row.state.reading();
                reading.map_or_else(|| NONE.to_owned(), |reading| read(reading.band(band)))
            })
        }
    };
    match column {
        Column::Market => {
            let controls = controls.clone();
            let word =
                text(move || row.with(|row| row.state.word().unwrap_or_default().to_owned()))
                    .flex_none()
                    .number_of_lines(1)
                    .text_color(theme::TEXT_FAINT)
                    .style_when(
                        move || row.with(|row| row.state.word().is_none()),
                        |s| s.hidden(),
                    );
            let hint = format!("Change market: {name}");
            let named = cell
                .gap(px(6.0))
                .px(px(PADDING))
                .role(AccessibilityRole::Button)
                .label(hint.clone())
                .tooltip(ui::hint(move || hint.clone()))
                .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
                .on_press(move || controls.open(Picking::Change(key.clone())))
                .child(exchange_logo(&market.exchange, LOGO))
                .child(
                    text(market.symbol.clone())
                        .min_w(px(0.0))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM),
                );
            let named = if layout.tier == Tier::Compact {
                named
            } else {
                named.child(
                    tag_text(text(market.tags()))
                        .flex_none()
                        .text_color(theme::TEXT_FAINT),
                )
            };
            named.child(word)
        }
        Column::Spread => cell
            .justify_end()
            .px(px(PADDING))
            .child(figure(text(reading(|reading| spread_text(reading.spread_bps)))).select_text()),
        Column::Depth(band) => {
            let (bids, slash, asks) = pair(
                depth(band, |depth| depth.bid.amount_text()),
                depth(band, |depth| depth.ask.amount_text()),
            );
            let said = move || row.with(|row| band_text(row, band));
            cell.justify_end()
                .gap(px(5.0))
                .px(px(PADDING))
                .role(AccessibilityRole::Text)
                .label(said)
                .tooltip(ui::hint(said))
                .child(bids)
                .child(slash)
                .child(asks)
        }
        Column::Imbalance => {
            let ratio = move || {
                row.with(|row| {
                    let reading = row.state.reading();
                    reading.and_then(|reading| reading.band(band).imbalance())
                })
            };
            let share = move |bids: bool| {
                move || {
                    let bid = row.with(|row| {
                        let reading = row.state.reading();
                        reading.and_then(|reading| reading.band(band).bid_share())
                    });
                    let share = match (bid, bids) {
                        (Some(bid), true) => bid,
                        (Some(bid), false) => 1.0 - bid,
                        (None, _) => 0.0,
                    };
                    share.clamp(0.0, 1.0) as f32
                }
            };
            let bar = view()
                .h(px(BAR_HEIGHT))
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .overflow_hidden()
                .bg(theme::BORDER)
                .child(view().flex_grow(share(true)).bg(theme::BID))
                .child(view().flex_grow(share(false)).bg(theme::ASK));
            let tone = move || match ratio() {
                Some(ratio) if ratio > 0.0 => theme::BID.get(),
                Some(ratio) if ratio < 0.0 => theme::ASK.get(),
                _ => theme::TEXT_MUTED.get(),
            };
            let said = move || row.with(|row| band_text(row, band));
            cell.gap(px(6.0))
                .px(px(PADDING))
                .role(AccessibilityRole::Text)
                .label(said)
                .tooltip(ui::hint(said))
                .child(bar)
                .child(
                    figure(text(move || {
                        ratio().map_or_else(|| NONE.to_owned(), imbalance_text)
                    }))
                    .w(px(RATIO_WIDTH))
                    .text_right()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tone),
                )
        }
        Column::Quote => {
            let (bids, slash, asks) = pair(
                depth(band, |depth| depth.bid.quote_text()),
                depth(band, |depth| depth.ask.quote_text()),
            );
            let said = move || row.with(|row| band_text(row, band));
            cell.justify_end()
                .gap(px(5.0))
                .px(px(PADDING))
                .role(AccessibilityRole::Text)
                .label(said)
                .tooltip(ui::hint(said))
                .child(bids)
                .child(slash)
                .child(asks)
                .child(
                    tag_text(text(market.quote.clone()))
                        .flex_none()
                        .text_color(theme::TEXT_FAINT),
                )
        }
        Column::Remove => {
            let controls = controls.clone();
            cell.justify_center()
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Button)
                .label(format!("Remove {name}"))
                .tooltip(ui::hint(|| "Remove market".to_owned()))
                .transition_colors()
                .hover(|s| s.bg(theme::ACCENT.opacity(0.06)).text_color(theme::DANGER))
                .on_press(move || controls.remove(&key))
                .child(
                    svg(ImageSrc::svg_markup(include_str!(
                        "../../../assets/icons/remove.svg"
                    )))
                    .size(px(10.0)),
                )
        }
    }
}

/// "Add market", under the rows and across every column.
fn add_market(controls: &Controls) -> View {
    let controls = controls.clone();
    boxed(ROW_HEIGHT, true)
        .col_span_full()
        .justify_center()
        .gap(px(6.0))
        .px(px(PADDING))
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
            .size(px(12.0)),
        )
        .child(text("Add market").number_of_lines(1))
}

/// What a widget with no market shows, in the middle of its body: "Add a
/// market", which opens the market picker, over what the widget shows.
fn ask(controls: &Controls) -> View {
    let (picking, controls) = (controls.picking, controls.clone());
    let add = ui::button("Add a market", Tone::Normal)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .label("Add a market to measure")
        .test_id(&format!("{ID}-add-first"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.with(|picking| *picking == Some(Picking::Add))),
            ..Default::default()
        })
        .on_press(move || controls.open(Picking::Add));
    let piece = stacked(vec![add, strip(WHAT_IT_SHOWS, Voice::Plain)])
        .test_id(&format!("{ID}-no-market"))
        .w_full()
        .max_w(px(ASK_WIDTH))
        .bg(theme::PANEL)
        .border_1()
        .border_color(theme::BORDER);
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .p(px(ASK_PADDING))
        .child(piece)
}

/// The market picker, open for `target`: a pick is saved, and Clear
/// removes the market being changed. It offers the markets whose exchange
/// streams an order book.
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
        .requires(Requirement::realtime(Channel::OrderBook))
        .current(current);
    if let Picking::Change(key) = target {
        let controls = controls.clone();
        picker = picker.on_clear("Remove market", move || controls.remove(&key));
    }
    let picking = controls.picking;
    picker.view(move || picking.set(None))
}
