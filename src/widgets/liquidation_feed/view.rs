//! The Liquidation Feed's view, a column of blocks under the pane header:
//!
//! - its bar: what was liquidated over the window, longs then shorts (what
//!   they were worth, and how many there were), then the Min size and
//!   Window selects. In a pane [`NARROW`] points wide or less the selects
//!   hide (the settings panel has them too), the counts with them, and the
//!   two totals name the window instead;
//! - a warning for the markets whose trades cannot stream, and, while no
//!   liquidation shows, a strip saying why: connecting, none of the
//!   minimum size yet, or none at all, with what the feed can and cannot
//!   see;
//! - with several markets, each one's totals over the window, a line each
//!   (at most [`MOST_TOTALS`] before they scroll);
//! - the liquidations, newest first, under titles: when, the market (with
//!   several), the position closed (`LONG` in the sell color, `SHORT` in
//!   the buy color: a long is closed by selling), the price, the size and
//!   what it was worth. Narrower panes drop the size, then with several
//!   markets the price ([`Tier`]).
//!
//! With no market to watch, one piece in the middle instead: "Add a
//! market", over what the feed follows.
//!
//! The liquidations are a keyed `each` in a scroll view, not a virtual
//! list: there are at most 200, so every row exists and none can show blank
//! while scrolling. A liquidation never changes, so its row is made once.

use nsh_core::prelude::*;

use super::{
    panel::{pick_size, pick_window, picker, size_items, window_items},
    session::{Closed, Event, Liquidations, MarketTotal, Status, Sum, Totals},
    settings::{LiquidationFeedSettings, Window, size_label},
};
use crate::{
    data::ferris::MarketSelection,
    exchanges, format,
    shell::clock::{self, Clock},
    theme::{self, Role},
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            LogoStyle, Shared,
            access::{Voice, stacked, strip},
            books::{quick_select, shown_text},
            exchange_logo, market_name, tag_text,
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
/// A market's line of totals, its line included.
const TOTAL_HEIGHT: f32 = 28.0;
/// The markets' totals that show before they scroll.
const MOST_TOTALS: usize = 4;
/// The width of a market's total of one side.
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
/// The widest the piece in the middle of a feed with no market is, and the
/// room around it.
const ASK_WIDTH: f32 = 360.0;
const ASK_PADDING: f32 = 16.0;
/// How the rows and the totals draw exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT_MUTED,
    initials_size: 6.0,
    boxed: true,
};
/// What the feed can see, said wherever it shows nothing.
const ONLY_WATCHED: &str = "Liquidations show for the markets watched here only: there is no feed \
                            of every market's.";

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

/// How the liquidations are laid out: from the market count, the feed's
/// width and the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    /// Several markets show, so each liquidation names its market.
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

/// What the feed says while no liquidation shows; `None` once one does.
pub(super) fn waiting_text(status: &Status, shown: usize, min_size: u32) -> Option<String> {
    if shown > 0 {
        return None;
    }
    Some(if status.kept > 0 {
        format!(
            "None worth {} or more yet: {} smaller {} hidden.",
            size_label(min_size),
            format::grouped(status.kept as f64, 0),
            if status.kept == 1 {
                "one is"
            } else {
                "ones are"
            }
        )
    } else if status.loading {
        "Connecting to the markets' trades…".to_owned()
    } else {
        format!(
            "No liquidations yet. {ONLY_WATCHED} A market whose exchange does not mark forced \
             closes among its trades stays quiet."
        )
    })
}

/// The feed of `feed`, for the markets and the filter its tab's settings
/// say.
pub(super) fn feed_view(feed: &Liquidations, tab: &TabContext<LiquidationFeedSettings>) -> View {
    let saved = tab.settings;
    let count = computed(move || saved.with(|settings| settings.markets().len()));
    let none = computed(move || count.get() == 0);
    let multiple = computed(move || count.get() > 1);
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

    let liquidations = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .child(dynamic(move || list(rows, layout.get())));
    let content = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || none.get(), |s| s.hidden())
        .child(bar(totals, window, narrow, tab))
        .child(failed(status))
        .child(waiting(status, rows, min_size))
        .child(market_totals(totals, multiple))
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
        .child(ask(picking).style_when(move || !none.get(), |s| s.hidden()))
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

/// `Hyperliquid BTC/USDC`: a market's exchange and pair.
fn short_name(market: &MarketSelection) -> String {
    format!(
        "{} {}",
        exchanges::display_name(&market.exchange),
        market.symbol
    )
}

/// A warning naming the markets whose trades the server refused, while
/// there are any; the others keep streaming.
fn failed(status: Signal<Status>) -> View {
    let message = computed(move || {
        status.with(|status| {
            (!status.failed.is_empty()).then(|| {
                let names: Vec<String> = status
                    .failed
                    .iter()
                    .map(|market| short_name(market))
                    .collect();
                format!(
                    "No trades stream for {}, so no liquidation of it can show. The other \
                     markets keep streaming.",
                    names.join(", ")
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

/// Why no liquidation shows, while none does ([`waiting_text`]).
fn waiting(status: Signal<Status>, rows: Signal<Shared<Vec<Event>>>, min_size: Memo<u32>) -> View {
    let message = computed(move || {
        let shown = rows.with(|rows| rows.0.len());
        status.with(|status| waiting_text(status, shown, min_size.get()))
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

/// Each market's totals over the window, under their titles, while several
/// markets are watched: at most [`MOST_TOTALS`] lines, the rest scroll.
fn market_totals(totals: Signal<Totals>, multiple: Memo<bool>) -> View {
    let lines = each(
        move || totals.with(|totals| totals.markets.clone()),
        |total: &MarketTotal| total.key.clone(),
        |total, _| total_line(total),
    );
    let height = computed(move || {
        let lines = totals.with(|totals| totals.markets.len()).min(MOST_TOTALS);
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
        .style_when(move || !multiple.get(), |s| s.hidden())
        .child(titles)
        .child(
            view()
                .w_full()
                .flex_none()
                .h(move || px(height.get()))
                .child(scroll().size_full().child(view().flex_col().child(lines))),
        )
}

/// One market's line of totals: its exchange's logo, its pair and its
/// tags, then what its longs and its shorts liquidated were worth.
fn total_line(total: ReadSignal<MarketTotal>) -> View {
    // A line keeps its market for as long as it is watched.
    let market = total.with_untracked(|total| total.market.clone());
    let name = market_name(&market);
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
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            tag_text(text(market.tags()))
                .flex_none()
                .text_color(theme::TEXT_FAINT),
        );
    view()
        .h(px(TOTAL_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Text)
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
        .child(figure(Closed::Short))
}

/// The liquidations' titles.
fn titles(layout: Layout) -> View {
    columns(layout)
        .into_iter()
        .fold(title_row().px(px(EDGE_PADDING)), |titles, column| {
            titles.child(cell(title_text(column.title()), column, layout))
        })
}

/// The liquidations, newest first.
fn list(rows: Signal<Shared<Vec<Event>>>, layout: Layout) -> impl IntoElement {
    let clock = use_context::<Clock>();
    scroll()
        .absolute()
        .inset_0()
        .child(view().flex_col().child(each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            Event::key,
            move |event, _| row(&event.get_untracked(), layout, clock),
        )))
}

/// One liquidation: when, its market when several show, the position it
/// closed, and its price, size and worth as the layout has room for.
fn row(event: &Event, layout: Layout, clock: Option<Clock>) -> View {
    let trade = &event.trade.trade;
    let closed = event.closed();
    let figure = |content: Text| content.number_of_lines(1).tabular_nums();
    let line = view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(EDGE_PADDING))
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)));
    columns(layout).into_iter().fold(line, |line, column| {
        let content = match column {
            Column::Time => {
                let at = event.at();
                figure(text(move || time_text(at, clock))).text_color(theme::TEXT_MUTED)
            }
            Column::Market => return line.child(market_cell(&event.market, layout)),
            Column::Closed => tag_text(text(closed_label(closed))).text_color(color(closed)),
            Column::Price => figure(text(price_text(trade.price))).text_size(px(12.0)),
            Column::Size => figure(text(format::quantity(trade.amount)))
                .text_size(px(12.0))
                .text_color(theme::TEXT_MUTED),
            Column::Value => figure(text(value_text(event.value())))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(closed)),
        };
        line.child(cell(content, column, layout))
    })
}

/// A liquidation's market: its exchange's logo and its pair, with its
/// whole name for assistive tech and in its tooltip.
fn market_cell(market: &MarketSelection, layout: Layout) -> View {
    let name = market_name(market);
    let named = view()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .overflow_hidden()
        .label(name.clone())
        .tooltip(ui::hint(move || name.clone()))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
        );
    cell(named, Column::Market, layout)
}

/// `14:05:09`: when a liquidation printed, as the Everything Bar's clock
/// reads.
fn time_text(at: f64, clock: Option<Clock>) -> String {
    let prefs = clock.map(Clock::get).unwrap_or_default();
    clock::format_time((at / 1_000.0).floor() as i64, prefs)
}

/// What a feed with no market shows, in the middle of its body: "Add a
/// market", which opens the market picker, over what the feed follows.
fn ask(picking: Signal<bool>) -> View {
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
    let piece = stacked(vec![add, strip(ONLY_WATCHED, Voice::Plain)])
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
