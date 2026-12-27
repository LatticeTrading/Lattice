//! The Liquidation Feed's view, a column of blocks under the pane header:
//!
//! - its bar: what was liquidated over the window, longs then shorts (what
//!   they were worth, and how many there were), then the Min size and
//!   Window selects. In a pane [`NARROW`] points wide or less the selects
//!   hide (the settings panel has them too), the counts with them, and the
//!   two totals name the window instead;
//! - warnings: what is watched whose stream the server ended, an exchange
//!   watched that publishes no liquidations (with the backend's reason),
//!   and the markets past the most a feed watches;
//! - how the recorded last day stands ([`recorded_text`]): what did not
//!   load, what was interrupted, and since when the totals are where that is
//!   not all of their window;
//! - what the totals leave out, while they leave something out: the
//!   liquidations with no worth published, and the deleverages;
//! - while no liquidation shows, a strip saying why: connecting, none of
//!   the minimum size yet, or none at all, with what the feed can see and
//!   the limits each exchange's source has, as the capabilities state them
//!   ([`sources_text`]);
//! - with several things watched, each one's totals over the window, a
//!   line each (at most [`MOST_TOTALS`] before they scroll);
//! - the liquidations, newest first, under titles: when, the market (with
//!   several, or an exchange watched whole), the position closed (`LONG`
//!   in the sell color, `SHORT` in the buy color: a long is closed by
//!   selling; `ADL` for a deleverage, which closes no one side), the
//!   price (marked `BKR` where it is the position's bankruptcy price, not
//!   what anything traded at; a dash where the exchange gave none), the
//!   size and what it was worth (a dash where no worth is published: it
//!   is not worked out). Narrower panes drop the size, then with several
//!   markets the price ([`Tier`]).
//!
//! With nothing to watch, one piece in the middle instead: "Add a market",
//! over what the feed follows.
//!
//! The liquidations are a keyed `each` in a scroll view, not a virtual
//! list: there are at most 200, so every row exists and none can show blank
//! while scrolling. A liquidation never changes, so its row is made once.

use nsh_core::prelude::*;

use super::{
    panel::{pick_size, pick_window, picker, size_items, window_items},
    session::{
        Closed, Event, LineTotal, Liquidations, MAX_KEPT, MAX_TOPICS, Note, Plan, Status, Sum,
        Totals, Watched,
    },
    settings::{LiquidationFeedSettings, Window, size_label},
};
use crate::{
    data::{ferris::Forced, markets::Finder},
    format,
    shell::clock::{self, Clock},
    theme::{self, Role},
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared,
            access::{Voice, stacked, strip},
            books::{quick_select, shown_text},
            exchange_logo, sends, tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "liquidation-feed";
/// The bar's height: a widget's own top bar, its line included.
const BAR_HEIGHT: f32 = 40.0;
/// A bar cell's side padding.
const BAR_PADDING: f32 = 8.0;
/// The widths of the bar's selects.
const MIN_SELECT_WIDTH: f32 = 104.0;
const WINDOW_SELECT_WIDTH: f32 = 96.0;
/// At or under this width the bar's selects and counts hide (the width
/// the books' bars hide theirs at).
const NARROW: f32 = 500.0;
/// At or under this width the liquidations have no Size column.
const NO_SIZE_WIDTH: f32 = 520.0;
/// At or under this width, with several markets, they have no Price
/// column either.
const NO_PRICE_WIDTH: f32 = 400.0;
/// A title's height: 28 and its line.
const TITLE_HEIGHT: f32 = 29.0;
/// A liquidation's row: 30 and its line.
const ROW_HEIGHT: f32 = 31.0;
/// A line of totals, its line included.
const TOTAL_HEIGHT: f32 = 28.0;
/// The lines of totals that show before they scroll.
const MOST_TOTALS: usize = 4;
/// The width of a line's total of one side.
const TOTAL_WIDTH: f32 = 76.0;
/// A row's and a title's padding at the pane's edges, and a cell's at each
/// of its sides: a cell's text starts 10 points in, and two columns' are
/// 12 apart.
const EDGE_PADDING: f32 = 4.0;
const CELL_PADDING: f32 = 6.0;
/// The widths of the columns that do not share the room: the time on a
/// 24-hour clock and on a 12-hour one, the position closed, and what it
/// was worth.
const TIME_WIDTH: f32 = 66.0;
const TIME_WIDTH_12H: f32 = 86.0;
const CLOSED_WIDTH: f32 = 46.0;
const VALUE_WIDTH: f32 = 60.0;
/// The widest the piece in the middle of a feed with nothing to watch is,
/// and the room around it.
const ASK_WIDTH: f32 = 360.0;
const ASK_PADDING: f32 = 16.0;
/// How the rows and the totals draw exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT_MUTED,
    initials_size: 6.0,
    boxed: true,
};
/// What it says while the recorded last day is on its way.
const LOADING_DAY: &str = "Loading the last 24 hours…";
/// What a figure there is none of reads.
const NONE: &str = "—";
/// What the feed can see, said wherever it shows nothing, of a server that
/// records nothing ([`what_shows`]).
pub(super) const WHAT_SHOWS: &str = "Liquidations show for the markets and exchanges watched \
                                     here, from when they are watched: there is no history of \
                                     them.";
/// The same where some of it is recorded, before since when that is.
const WHAT_SHOWS_RECORDED: &str = "Liquidations show for the markets and exchanges watched here, \
                                   with those of the last 24 hours where they are recorded";
/// What a price marked `BKR` is.
const BANKRUPTCY: &str = "The bankruptcy price of the position closed, as its exchange publishes \
                          it: not a price anything traded at.";
/// What a deleverage is.
const DELEVERAGE: &str = "Auto-deleverage: a position reduced against a bankrupt one. It closes \
                          no one side, and is in neither side's total.";
/// Why a liquidation has no worth.
const NO_WORTH: &str = "Its exchange published no worth for it, and none is worked out: it is \
                        in no total.";

/// How much room the liquidations have, which says the columns they get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    /// Every column.
    Wide,
    /// No Size.
    Medium,
    /// No Size, and with several markets no Price.
    Compact,
}

impl Tier {
    /// The tier of a feed `width` points wide.
    fn of(width: f32) -> Self {
        if width <= NO_PRICE_WIDTH {
            Self::Compact
        } else if width <= NO_SIZE_WIDTH {
            Self::Medium
        } else {
            Self::Wide
        }
    }
}

/// How the liquidations are laid out: from what is watched, the feed's
/// width and the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    /// Several markets' liquidations show, so each names its market.
    multiple: bool,
    tier: Tier,
    /// The clock reads in 12-hour time, which is longer.
    hour12: bool,
}

/// A column of the liquidations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Time,
    Market,
    Closed,
    Price,
    Size,
    Value,
}

impl Column {
    fn title(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Market => "Market",
            Self::Closed => "Side",
            Self::Price => "Price",
            Self::Size => "Size",
            Self::Value => "Value",
        }
    }

    /// Its width, for the columns that have one of their own; the others
    /// share the room left over by [`Self::share`].
    fn width(self, layout: Layout) -> Option<f32> {
        match self {
            Self::Time if layout.hour12 => Some(TIME_WIDTH_12H),
            Self::Time => Some(TIME_WIDTH),
            Self::Closed => Some(CLOSED_WIDTH),
            Self::Value => Some(VALUE_WIDTH),
            Self::Market | Self::Price | Self::Size => None,
        }
    }

    /// How much of the room left over it takes, against the others'.
    fn share(self) -> f32 {
        if self == Self::Market { 1.4 } else { 1.0 }
    }

    /// Whether it is a figure, set against its column's right edge.
    fn figure(self) -> bool {
        matches!(self, Self::Price | Self::Size | Self::Value)
    }
}

/// The columns of `layout`, in order.
fn columns(layout: Layout) -> Vec<Column> {
    let mut columns = vec![Column::Time];
    if layout.multiple {
        columns.push(Column::Market);
    }
    columns.push(Column::Closed);
    if !(layout.multiple && layout.tier == Tier::Compact) {
        columns.push(Column::Price);
    }
    if layout.tier == Tier::Wide {
        columns.push(Column::Size);
    }
    columns.push(Column::Value);
    columns
}

/// `content` as a cell of `column`: as wide as the column, padded as every
/// cell, a figure against its right edge.
fn cell<E: Styled>(content: E, column: Column, layout: Layout) -> E {
    let content = content.px(px(CELL_PADDING));
    let content = match column.width(layout) {
        Some(width) => content.w(px(width)).flex_none(),
        None => content.flex_1().flex_grow(column.share()).min_w(px(0.0)),
    };
    if column.figure() {
        content.text_right()
    } else {
        content
    }
}

/// The color a closed position is said in: a long is closed by selling, a
/// short by buying.
fn color(closed: Closed) -> Role {
    match closed {
        Closed::Long => theme::ASK,
        Closed::Short => theme::BID,
    }
}

/// `LONG`, `SHORT`: the position a liquidation closed.
fn closed_label(closed: Closed) -> &'static str {
    match closed {
        Closed::Long => "Long",
        Closed::Short => "Short",
    }
}

/// `Longs`, `Shorts`: the positions a total counts.
fn closed_plural(closed: Closed) -> &'static str {
    match closed {
        Closed::Long => "Longs",
        Closed::Short => "Shorts",
    }
}

/// What a liquidation, or a total of them, is worth, in four figures:
/// `7.151B`, `72.84M`, `728.4K`, `950`. No currency is named: it is each
/// market's quote currency.
pub(super) fn value_text(value: f64) -> String {
    let text = format::compact_usd(value);
    match text.strip_prefix('$') {
        Some(figure) => figure.to_owned(),
        None => text,
    }
}

/// A price with its thousands apart, fewer decimals the larger it is.
pub(super) fn price_text(price: f64) -> String {
    format::grouped(price, format::price_places(price))
}

/// What a liquidation's Side cell reads: the position it closed, or `ADL`
/// for a deleverage.
pub(super) fn side_text(event: &Event) -> &'static str {
    match (event.kind, event.closed) {
        (Forced::Deleverage, _) | (_, None) => "ADL",
        (_, Some(closed)) => closed_label(closed),
    }
}

/// What a liquidation's Size cell reads: its amount, and what that counts
/// when it is not the base asset (`120 cts`), never relabelled.
pub(super) fn size_text(event: &Event) -> String {
    let amount = format::quantity(event.amount);
    match event.unit {
        None => amount,
        Some("contracts") => format!("{amount} cts"),
        Some(_) => format!("{amount} ?"),
    }
}

/// `14 liquidations`, `1 liquidation`.
fn counted(count: u32) -> String {
    let noun = if count == 1 {
        "liquidation"
    } else {
        "liquidations"
    };
    format!("{} {noun}", format::grouped(f64::from(count), 0))
}

/// What a total says to assistive tech and in its tooltip: `Longs
/// liquidated in the last 1h: 1.240M in 14 liquidations`.
pub(super) fn total_text(closed: Closed, sum: Sum, window: Window) -> String {
    format!(
        "{} liquidated in the last {}: {} in {}",
        closed_plural(closed),
        window.id(),
        value_text(sum.value),
        counted(sum.count)
    )
}

/// `text` as a sentence: with its full stop.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.ends_with(['.', '!', '?', '…']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

/// What the feed can see: with what was before it is watched where the
/// server records that (`records`), and since when it does of each of
/// `recorded`, a time in `date`'s words.
pub(super) fn what_shows(
    records: bool,
    recorded: &[(String, Option<f64>)],
    date: impl Fn(f64) -> String,
) -> String {
    if !records {
        return WHAT_SHOWS.to_owned();
    }
    let since = recorded
        .iter()
        .filter_map(|(name, since)| Some(format!("{name} since {}", date((*since)?))));
    let since: Vec<String> = since.collect();
    if since.is_empty() {
        format!("{WHAT_SHOWS_RECORDED}.")
    } else {
        format!("{WHAT_SHOWS_RECORDED}: {}.", since.join(", "))
    }
}

/// How the recorded last day of what is watched stands, where there is
/// something to say: each a strip, `time` writing a time.
pub(super) fn recorded_text(status: &Status, time: impl Fn(f64) -> String) -> Vec<(String, Voice)> {
    let mut said = Vec::new();
    if !status.unrecalled.is_empty() {
        let names = status.unrecalled.join(", ");
        said.push((
            format!("The last 24 hours of {names} did not load: trying again."),
            Voice::Waiting,
        ));
    }
    if !status.interrupted.is_empty() {
        let names = status.interrupted.join(", ");
        said.push((
            format!("The recording of {names} was interrupted: some liquidations may be missing."),
            Voice::Waiting,
        ));
    }
    // Without a liquidation the feed says so in the place of them.
    if status.recalling && status.unrecalled.is_empty() && status.kept > 0 {
        said.push((LOADING_DAY.to_owned(), Voice::Plain));
    }
    if let Some(cut) = status.cut {
        said.push((
            format!(
                "The totals are since {}: a feed keeps the newest {} liquidations.",
                time(cut),
                format::grouped(MAX_KEPT as f64, 0)
            ),
            Voice::Plain,
        ));
    } else if !status.since.is_empty() {
        let since = status.since.iter();
        let since = since.map(|(name, at)| format!("{} for {name}", time(*at)));
        said.push((
            format!(
                "The totals are since {}.",
                since.collect::<Vec<_>>().join(", ")
            ),
            Voice::Plain,
        ));
    }
    said
}

/// What each exchange's source of liquidations is and what its limits
/// are, as the capabilities state them (Binance: at most one liquidation
/// per market per second; Bybit: a bankruptcy price): a sentence or two
/// per source, the exchanges that share one named together. The exchanges
/// that publish none are not in it ([`warnings`] names those).
pub(super) fn sources_text(notes: &[Note]) -> Vec<String> {
    let mut grouped: Vec<(Vec<&str>, &str)> = Vec::new();
    for note in notes.iter().filter(|note| !note.silent) {
        let said = note.text.trim();
        if said.is_empty() {
            continue;
        }
        match grouped.iter_mut().find(|(_, text)| *text == said) {
            Some((names, _)) => names.push(&note.exchange),
            None => grouped.push((vec![&note.exchange], said)),
        }
    }
    grouped
        .into_iter()
        .map(|(names, said)| format!("{}: {}", names.join(", "), sentence(said)))
        .collect()
}

/// What is watched and cannot show: an exchange that publishes no
/// liquidations (with the backend's reason), and the markets past the
/// most a feed watches.
pub(super) fn warnings(plan: &Plan) -> Vec<String> {
    let mut said: Vec<String> = plan
        .notes
        .iter()
        .filter(|note| note.silent)
        .map(|note| {
            let why = sentence(&note.text);
            if why.is_empty() {
                format!("{} publishes no liquidations.", note.exchange)
            } else {
                format!("No liquidations from {}: {why}", note.exchange)
            }
        })
        .collect();
    if plan.unwatched > 0 {
        said.push(format!(
            "{} of the {} markets that need a stream of their own are not watched: a feed \
             watches at most {MAX_TOPICS} of them, the first in its settings. Remove some to \
             watch the others.",
            plan.unwatched, plan.topics
        ));
    }
    said
}

/// What the totals leave out, while they leave something out.
pub(super) fn left_out_text(totals: &Totals) -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    match totals.unvalued {
        0 => {}
        1 => said.push("1 liquidation has no worth published and is not in the totals.".into()),
        count => said.push(format!(
            "{} liquidations have no worth published and are not in the totals.",
            format::grouped(f64::from(count), 0)
        )),
    }
    match totals.deleverages {
        0 => {}
        1 => said.push("1 deleverage closed no one side and is in neither total.".into()),
        count => said.push(format!(
            "{} deleverages closed no one side and are in neither total.",
            format::grouped(f64::from(count), 0)
        )),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// What the feed says while no liquidation shows; `None` once one does.
/// `notes` are its exchanges' sources, `shows` what it can see
/// ([`what_shows`]).
pub(super) fn waiting_text(
    status: &Status,
    shown: usize,
    min_size: u32,
    notes: &[Note],
    shows: &str,
) -> Option<String> {
    if shown > 0 {
        return None;
    }
    Some(if status.kept > 0 {
        format!(
            "None worth {} or more yet: {} {} hidden.",
            size_label(min_size),
            format::grouped(status.kept as f64, 0),
            if status.kept == 1 {
                "other is"
            } else {
                "others are"
            }
        )
    } else if status.loading {
        "Connecting to the liquidation streams…".to_owned()
    } else if status.recalling {
        LOADING_DAY.to_owned()
    } else {
        let mut said = vec![format!("No liquidations yet. {shows}")];
        said.extend(sources_text(notes));
        said.join(" ")
    })
}

/// The feed of `feed`, for what its tab's settings watch and the filter
/// they say.
pub(super) fn feed_view(feed: &Liquidations, tab: &TabContext<LiquidationFeedSettings>) -> View {
    let saved = tab.settings;
    let plan = feed.plan;
    // How many lines are watched, and whether one is an exchange whole;
    // `None` until the capabilities say what the settings come to.
    let lines = computed(move || {
        plan.with(|plan| {
            plan.as_ref().map(|plan| {
                let lines = &plan.0.lines;
                let whole = lines
                    .iter()
                    .any(|line| matches!(line.watched, Watched::Exchange(_)));
                (lines.len(), whole)
            })
        })
    });
    let none = computed(move || match lines.get() {
        Some((count, _)) => count == 0,
        None => {
            saved.with(|settings| settings.markets().is_empty() && settings.exchanges().is_empty())
        }
    });
    let several = computed(move || lines.get().is_some_and(|(count, _)| count > 1));
    let multiple = computed(move || lines.get().is_some_and(|(count, whole)| count > 1 || whole));
    let min_size = computed(move || saved.with(LiquidationFeedSettings::min_size));
    let window = computed(move || saved.with(LiquidationFeedSettings::window));
    // Unmeasured counts as wide, so the first frame is the full layout.
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    let tier = computed(move || Tier::of(width.get()));
    let hour12 = use_context::<Clock>().map(|clock| computed(move || clock.get().hour12));
    let layout = computed(move || Layout {
        multiple: multiple.get(),
        tier: tier.get(),
        hour12: hour12.is_some_and(|hour12| hour12.get()),
    });
    let (rows, totals, status) = (feed.rows, feed.totals, feed.status);

    // The picker "Add a market" opens; a tab that is not shown has none.
    let picking = signal(false);
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    let open = {
        let tab = tab.clone();
        dynamic(move || {
            picking
                .get()
                .then(|| picker(&tab, None, move || picking.set(false)))
        })
    };

    let (sender, finder) = (tab.clone(), feed.finder.clone());
    let liquidations = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .child(dynamic(move || list(rows, layout.get(), &sender, &finder)));
    let content = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || none.get(), |s| s.hidden())
        .child(bar(totals, window, narrow, tab))
        .child(failed(status))
        .child(notes(plan, status, totals))
        .child(waiting(status, rows, min_size, plan))
        .child(line_totals(totals, several, tab))
        .child(dynamic(move || titles(layout.get())))
        .child(liquidations);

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
        .child(content)
        .child(ask(picking, plan).style_when(move || !none.get(), |s| s.hidden()))
        .child(open)
}

/// The bar: the longs' and the shorts' totals over the window, then the
/// Min size and Window selects (hidden while the pane is narrow).
fn bar(
    totals: Signal<Totals>,
    window: Memo<Window>,
    narrow: Memo<bool>,
    tab: &TabContext<LiquidationFeedSettings>,
) -> View {
    let saved = tab.settings;
    let min_size = computed(move || saved.with(LiquidationFeedSettings::min_size));
    let min_select = {
        let tab = tab.clone();
        quick_select(
            "Min size",
            MIN_SELECT_WIDTH,
            shown_text(move || size_label(min_size.get())),
            size_items,
            move || SharedString::from(min_size.get().to_string()),
            move |picked| pick_size(&tab, picked),
        )
    };
    let window_select = {
        let tab = tab.clone();
        quick_select(
            "Window",
            WINDOW_SELECT_WIDTH,
            shown_text(move || window.get().id().to_owned()),
            window_items,
            move || SharedString::from(window.get().id()),
            move |picked| pick_window(&tab, picked),
        )
    };
    let selects = view()
        .h_full()
        .flex_none()
        .flex_row()
        .style_when(move || narrow.get(), |s| s.hidden())
        .child(min_select)
        .child(window_select);
    view()
        .test_id(&format!("{ID}-bar"))
        .h(px(BAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(side_total(Closed::Long, totals, window, narrow))
        .child(
            side_total(Closed::Short, totals, window, narrow)
                .border_l_1()
                .border_color(theme::BORDER),
        )
        .child(selects)
}

/// One side's total over the window, a cell of the bar: its name (with
/// the window, while the pane is too narrow for the Window select), what
/// the liquidations were worth, and how many there were (while there is
/// room).
fn side_total(
    closed: Closed,
    totals: Signal<Totals>,
    window: Memo<Window>,
    narrow: Memo<bool>,
) -> View {
    let sum = computed(move || totals.with(|totals| totals.of(closed)));
    let said = move || total_text(closed, sum.get(), window.get());
    let name = tag_text(text(move || {
        if narrow.get() {
            format!("{} {}", closed_plural(closed), window.get().id())
        } else {
            closed_plural(closed).to_owned()
        }
    }))
    .flex_none()
    .text_color(color(closed));
    let worth = text(move || value_text(sum.get().value))
        .min_w(px(0.0))
        .truncate()
        .tabular_nums()
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT);
    let count = text(move || format!("({})", format::grouped(f64::from(sum.get().count), 0)))
        .flex_none()
        .number_of_lines(1)
        .tabular_nums()
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .style_when(move || narrow.get(), |s| s.hidden());
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(BAR_PADDING))
        .overflow_hidden()
        .role(AccessibilityRole::Text)
        .label(said)
        .test_id(&format!(
            "{ID}-{}",
            closed_plural(closed).to_ascii_lowercase()
        ))
        .tooltip(ui::hint(said))
        .child(name)
        .child(worth)
        .child(count)
}

/// A warning naming what is watched whose stream the server ended or
/// refused, while there is any; the rest keeps streaming.
fn failed(status: Signal<Status>) -> View {
    let message = computed(move || {
        status.with(|status| {
            (!status.failed.is_empty()).then(|| {
                format!(
                    "No liquidations stream for {}, so none of it can show. The rest keeps \
                     streaming.",
                    status.failed.join(", ")
                )
            })
        })
    });
    view()
        .test_id(&format!("{ID}-failed"))
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || message.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            message.get().map(|message| strip(message, Voice::Waiting))
        }))
}

/// What is watched and cannot show ([`warnings`]), then how the recorded
/// last day stands ([`recorded_text`]) and what the totals leave out
/// ([`left_out_text`]): a strip each, while there is any.
fn notes(
    plan: Signal<Option<Shared<Plan>>>,
    status: Signal<Status>,
    totals: Signal<Totals>,
) -> View {
    let clock = use_context::<Clock>();
    let said = computed(move || {
        let mut said: Vec<(String, Voice)> = plan.with(|plan| {
            let warned = plan.as_ref().map(|plan| warnings(&plan.0));
            let warned = warned.unwrap_or_default().into_iter();
            warned.map(|warning| (warning, Voice::Waiting)).collect()
        });
        let time = |at: f64| {
            let prefs = clock.map(Clock::get).unwrap_or_default();
            clock::format_day_time((at / 1_000.0) as i64, prefs)
        };
        said.extend(status.with(|status| recorded_text(status, time)));
        said.extend(
            totals
                .with(left_out_text)
                .map(|left_out| (left_out, Voice::Plain)),
        );
        said
    });
    view()
        .test_id(&format!("{ID}-notes"))
        .w_full()
        .flex_none()
        .flex_col()
        .style_when(move || said.with(Vec::is_empty), |s| s.hidden())
        .child(dynamic(move || {
            said.get()
                .into_iter()
                .map(|(said, voice)| {
                    strip(said, voice)
                        .flex_none()
                        .border_b_1()
                        .border_b_color(theme::BORDER)
                })
                .collect::<Vec<_>>()
        }))
}

/// What the feed of `plan` can see ([`what_shows`]), with since when each
/// exchange is recorded where its `status` is given.
pub(super) fn shows(
    plan: Signal<Option<Shared<Plan>>>,
    status: Option<Signal<Status>>,
) -> Memo<String> {
    let clock = use_context::<Clock>();
    computed(move || {
        let records = plan.with(|plan| plan.as_ref().is_some_and(|plan| plan.0.records));
        let recorded = status.map(|status| status.with(|status| status.recorded.clone()));
        what_shows(records, &recorded.unwrap_or_default(), |at| {
            let prefs = clock.map(Clock::get).unwrap_or_default();
            clock::format_date((at / 1_000.0) as i64, prefs)
        })
    })
}

/// Why no liquidation shows, while none does ([`waiting_text`]).
fn waiting(
    status: Signal<Status>,
    rows: Signal<Shared<Vec<Event>>>,
    min_size: Memo<u32>,
    plan: Signal<Option<Shared<Plan>>>,
) -> View {
    let shows = shows(plan, Some(status));
    let message = computed(move || {
        let shown = rows.with(|rows| rows.0.len());
        plan.with(|plan| {
            let notes = plan.as_ref().map_or(&[][..], |plan| &plan.0.notes);
            shows.with(|shows| {
                status.with(|status| waiting_text(status, shown, min_size.get(), notes, shows))
            })
        })
    });
    view()
        .test_id(&format!("{ID}-waiting"))
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || message.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            message.get().map(|message| strip(message, Voice::Plain))
        }))
}

/// A column's title: small, semibold, spaced capitals.
fn title_text(name: &'static str) -> Text {
    text(name)
        .number_of_lines(1)
        .uppercase()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .text_color(theme::TEXT_FAINT)
}

/// A row of titles: as high as a title with its line, on the bars'
/// surface.
fn title_row() -> View {
    view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
}

/// Each line's totals over the window, under their titles, while several
/// things are watched: at most [`MOST_TOTALS`] lines, the rest scroll.
fn line_totals(
    totals: Signal<Totals>,
    several: Memo<bool>,
    tab: &TabContext<LiquidationFeedSettings>,
) -> View {
    let tab = tab.clone();
    let lines = each(
        move || totals.with(|totals| totals.lines.clone()),
        |total: &LineTotal| total.key.clone(),
        move |total, _| total_line(total, &tab),
    );
    let height = computed(move || {
        let lines = totals.with(|totals| totals.lines.len()).min(MOST_TOTALS);
        lines as f32 * TOTAL_HEIGHT
    });
    let side_title = |closed: Closed| {
        title_text(closed_plural(closed))
            .w(px(TOTAL_WIDTH))
            .flex_none()
            .px(px(EDGE_PADDING + CELL_PADDING))
            .text_right()
    };
    let titles = title_row()
        .child(
            title_text("Market")
                .flex_1()
                .min_w(px(0.0))
                .px(px(EDGE_PADDING + CELL_PADDING)),
        )
        .child(side_title(Closed::Long))
        .child(side_title(Closed::Short));
    view()
        .test_id(&format!("{ID}-markets"))
        .w_full()
        .flex_none()
        .flex_col()
        .style_when(move || !several.get(), |s| s.hidden())
        .child(titles)
        .child(
            view()
                .w_full()
                .flex_none()
                .h(move || px(height.get()))
                .child(scroll().size_full().child(view().flex_col().child(lines))),
        )
}

/// One line of totals: its exchange's logo, its pair and its tags (or
/// `ALL MARKETS` for an exchange watched whole), then what its longs and
/// its shorts liquidated were worth. A press on a market's sends it to the
/// link color; an exchange watched whole is no one market.
fn total_line(total: ReadSignal<LineTotal>, tab: &TabContext<LiquidationFeedSettings>) -> View {
    // A line keeps what it is of for as long as that is watched.
    let watched = total.with_untracked(|total| total.watched.clone());
    let name = watched.name();
    let (exchange, pair, tags) = match &watched {
        Watched::Market(market) => (
            market.exchange.clone(),
            market.symbol.clone(),
            market.tags(),
        ),
        Watched::Exchange(exchange) => (
            exchange.to_string(),
            crate::exchanges::display_name(exchange).to_owned(),
            "All markets".to_owned(),
        ),
    };
    let figure = move |closed: Closed| {
        let sum = move || {
            total.with(|total| match closed {
                Closed::Long => total.longs,
                Closed::Short => total.shorts,
            })
        };
        let tone = move || {
            if sum().count > 0 {
                color(closed).get()
            } else {
                theme::TEXT_FAINT.get()
            }
        };
        text(move || value_text(sum().value))
            .w(px(TOTAL_WIDTH))
            .flex_none()
            .px(px(EDGE_PADDING + CELL_PADDING))
            .text_right()
            .number_of_lines(1)
            .tabular_nums()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tone)
            .tooltip(ui::hint(move || counted(sum().count)))
    };
    let hint = name.clone();
    let named = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(EDGE_PADDING + CELL_PADDING))
        .overflow_hidden()
        .tooltip(ui::hint(move || hint.clone()))
        .child(exchange_logo(&exchange, LOGO))
        .child(
            text(pair)
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            tag_text(text(tags))
                .flex_none()
                .text_color(theme::TEXT_FAINT),
        );
    let line = view()
        .h(px(TOTAL_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .label(move || {
            total.with(|total| {
                format!(
                    "{name}: longs {} in {}, shorts {} in {}",
                    value_text(total.longs.value),
                    counted(total.longs.count),
                    value_text(total.shorts.value),
                    counted(total.shorts.count)
                )
            })
        })
        .child(named)
        .child(figure(Closed::Long))
        .child(figure(Closed::Short));
    sends(line, Ground::Rows, tab, move || match &watched {
        Watched::Market(market) => Some(market.clone()),
        Watched::Exchange(_) => None,
    })
}

/// The liquidations' titles.
fn titles(layout: Layout) -> View {
    columns(layout)
        .into_iter()
        .fold(title_row().px(px(EDGE_PADDING)), |titles, column| {
            titles.child(cell(title_text(column.title()), column, layout))
        })
}

/// The liquidations, newest first: a press on one sends its market to the
/// link color.
fn list(
    rows: Signal<Shared<Vec<Event>>>,
    layout: Layout,
    tab: &TabContext<LiquidationFeedSettings>,
    finder: &Finder,
) -> impl IntoElement + use<> {
    let (clock, tab, finder) = (use_context::<Clock>(), tab.clone(), finder.clone());
    scroll()
        .absolute()
        .inset_0()
        .child(view().flex_col().child(each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            Event::key,
            move |event, _| {
                let event = event.get_untracked();
                let line = row(&event, layout, clock);
                let finder = finder.clone();
                sends(line, Ground::Rows, &tab, move || event.sent(&finder))
            },
        )))
}

/// One liquidation: when, its market when several show, the position it
/// closed, and its price, size and worth as the layout has room for.
fn row(event: &Event, layout: Layout, clock: Option<Clock>) -> View {
    // A deleverage closes no one side, and has no side's color.
    let tone = event.closed.map_or(theme::TEXT_MUTED, color);
    let figure = |content: Text| content.number_of_lines(1).tabular_nums();
    let line = view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(EDGE_PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    columns(layout).into_iter().fold(line, |line, column| {
        let content = match column {
            Column::Time => {
                let at = event.at();
                figure(text(move || time_text(at, clock))).text_color(theme::TEXT_MUTED)
            }
            Column::Market => return line.child(market_cell(event, layout)),
            Column::Closed => {
                let side = tag_text(text(side_text(event))).text_color(tone);
                if event.closed.is_none() {
                    side.tooltip(ui::hint(|| DELEVERAGE.to_owned()))
                } else {
                    side
                }
            }
            Column::Price => return line.child(price_cell(event, layout)),
            Column::Size => figure(text(size_text(event)))
                .text_size(px(12.0))
                .text_color(theme::TEXT_MUTED),
            Column::Value => match event.value {
                Some(value) => figure(text(value_text(value)))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone),
                None => figure(text(NONE))
                    .text_size(px(12.0))
                    .text_color(theme::TEXT_FAINT)
                    .label("No worth published")
                    .tooltip(ui::hint(|| NO_WORTH.to_owned())),
            },
        };
        line.child(cell(content, column, layout))
    })
}

/// A liquidation's price: marked `BKR` where it is the bankruptcy price of
/// the position closed, and a dash where its exchange gave none.
fn price_cell(event: &Event, layout: Layout) -> View {
    let priced = view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(4.0))
        .overflow_hidden();
    let figure = |content: Text| {
        content
            .min_w(px(0.0))
            .number_of_lines(1)
            .tabular_nums()
            .text_size(px(12.0))
    };
    let priced = match event.price {
        Some(price) if event.bankruptcy => priced
            .label(format!("Bankruptcy price {}", price_text(price)))
            .tooltip(ui::hint(|| BANKRUPTCY.to_owned()))
            .child(
                tag_text(text("Bkr"))
                    .flex_none()
                    .text_color(theme::TEXT_FAINT),
            )
            .child(figure(text(price_text(price)))),
        Some(price) => priced.child(figure(text(price_text(price)))),
        None => priced
            .label("No price published")
            .tooltip(ui::hint(|| {
                "Its exchange published no price for it.".to_owned()
            }))
            .child(figure(text(NONE)).text_color(theme::TEXT_FAINT)),
    };
    cell(priced, Column::Price, layout)
}

/// A liquidation's market: its exchange's logo and its pair, with its
/// whole name for assistive tech and in its tooltip.
fn market_cell(event: &Event, layout: Layout) -> View {
    let name = event.name.to_string();
    let named = view()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .overflow_hidden()
        .label(name.clone())
        .tooltip(ui::hint(move || name.clone()))
        .child(exchange_logo(&event.exchange, LOGO))
        .child(
            text(event.pair.to_string())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
        );
    cell(named, Column::Market, layout)
}

/// `14:05:09`: when a liquidation happened, as the Everything Bar's clock
/// reads.
fn time_text(at: f64, clock: Option<Clock>) -> String {
    let prefs = clock.map(Clock::get).unwrap_or_default();
    clock::format_time((at / 1_000.0).floor() as i64, prefs)
}

/// What a feed with nothing to watch shows, in the middle of its body:
/// "Add a market", which opens the market picker, over what the feed
/// follows.
fn ask(picking: Signal<bool>, plan: Signal<Option<Shared<Plan>>>) -> View {
    let shows = shows(plan, None);
    let shows = view().child(dynamic(move || strip(shows.get(), Voice::Plain)));
    let add = ui::button("Add a market", Tone::Normal)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .label("Add a market to watch")
        .test_id(&format!("{ID}-add"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            ..Default::default()
        })
        .on_press(move || picking.set(true));
    let piece = stacked(vec![add, shows])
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
