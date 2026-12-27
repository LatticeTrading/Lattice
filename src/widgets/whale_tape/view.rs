//! The Whale Tape's view, a column of blocks under the pane header:
//!
//! - its bar: whether the list is live or paused, and how many prints show
//!   (or wait, while it is paused), then the Min and Alert selects. In a
//!   pane [`NARROW`] points wide or less the selects hide (the settings
//!   panel has them too);
//! - a warning for the markets whose exchange does not stream trades, one
//!   for those whose topic the server refused, and, while no print shows,
//!   a strip saying why: connecting, or none worth the minimum yet;
//! - the prints, newest first, under titles: when, the venue (its
//!   exchange's logo and name), the market (with several), the trader who
//!   took it (while a market's exchange says who trades), the side (`BUY`
//!   in the buy color, `SELL` in the sell color, with `TWAP` beside it for
//!   a slice of one), the price, the size and what it was worth, in its
//!   side's color. Of an order that filled in several prints the last three
//!   say how many in their tooltip. Narrower panes drop the size, then the
//!   trader, then the price, and with several markets the venue's name
//!   ([`Tier`]).
//!
//! The trader is what the user calls the wallet, else its address in short,
//! or its number on Lighter until whose it is is known. A press on it opens
//! the wallet's card, and one on the rest of the row sends its market.
//!
//! The list is paused while the pointer is over the prints: the session
//! holds it as it is and counts what waits.
//!
//! With no market to watch, or none whose exchange streams trades, one
//! piece in the middle instead: "Add a market", over why.
//!
//! The prints are a keyed `each` in a scroll view, not a virtual list:
//! there are at most 200, so every row exists and none can show blank
//! while scrolling. A print never changes, so its row is made once.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    panel::{alert_id, alert_items, alert_label, minimum_items, pick_alert, pick_minimum, picker},
    session::{Print, Status, Whales, fills_text, price_text, print_price_text, value_text},
    settings::{Watched, WhaleTapeSettings, level_label},
    traders::Traders,
};
use crate::{
    data::ferris::{MarketSelection, Party, Side, names_traders},
    exchanges, format,
    shell::clock::{self, Clock},
    theme::{self, Role},
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared,
            access::{Voice, said_strip, stacked, strip},
            accounts::{NONE, wallet_button},
            books::{quick_select, shown_text},
            exchange_logo, market_name, sends, tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "whale-tape";
/// The bar's height: a widget's own top bar, its line included.
const BAR_HEIGHT: f32 = 40.0;
/// A bar cell's side padding.
const BAR_PADDING: f32 = 8.0;
/// The widths of the bar's selects.
const MIN_SELECT_WIDTH: f32 = 88.0;
const ALERT_SELECT_WIDTH: f32 = 96.0;
/// At or under this width the bar's selects hide.
const NARROW: f32 = 420.0;
/// At or under this width the prints have no Size column.
const NO_SIZE_WIDTH: f32 = 560.0;
/// The same for a tape with a Trader column, which has it over
/// [`NO_SIZE_WIDTH`].
const NO_SIZE_BESIDE_TRADER_WIDTH: f32 = 680.0;
/// At or under this width they have no Price column either, and with
/// several markets the venue is its logo alone.
const NO_PRICE_WIDTH: f32 = 420.0;
/// A title's height: 28 and its line.
const TITLE_HEIGHT: f32 = 29.0;
/// A print's row: 30 and its line.
const ROW_HEIGHT: f32 = 31.0;
/// A row's and a title's padding at the pane's edges, and a cell's at each
/// of its sides: a cell's text starts 10 points in, and two columns' are
/// 12 apart.
const EDGE_PADDING: f32 = 4.0;
const CELL_PADDING: f32 = 6.0;
/// The widths of the columns that do not share the room: the time on a
/// 24-hour clock and on a 12-hour one, a venue that is its logo alone, the
/// side, and what the print was worth.
const TIME_WIDTH: f32 = 66.0;
const TIME_WIDTH_12H: f32 = 86.0;
const LOGO_WIDTH: f32 = 26.0;
const SIDE_WIDTH: f32 = 40.0;
/// The side's where a print can be a slice of a TWAP, which it then says.
const TAGGED_SIDE_WIDTH: f32 = 72.0;
const VALUE_WIDTH: f32 = 72.0;
/// The widest the piece in the middle of a tape with nothing to watch is,
/// and the room around it.
const ASK_WIDTH: f32 = 360.0;
const ASK_PADDING: f32 = 16.0;
/// How the rows draw exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT_MUTED,
    initials_size: 6.0,
    boxed: true,
};
/// What the tape shows, said where it has no market.
const WATCHED_ONLY: &str = "The tape shows the large trades of the markets watched here, from \
                            when it starts watching them.";

/// How much room the prints have, which says the columns they get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    /// Every column.
    Wide,
    /// No Size.
    Medium,
    /// No Size and no Price, and with several markets the venue is its
    /// logo.
    Compact,
}

impl Tier {
    /// The tier of a tape `width` points wide, whose prints say who traded
    /// or not (`named`).
    fn of(width: f32, named: bool) -> Self {
        let no_size = if named {
            NO_SIZE_BESIDE_TRADER_WIDTH
        } else {
            NO_SIZE_WIDTH
        };
        if width <= NO_PRICE_WIDTH {
            Self::Compact
        } else if width <= no_size {
            Self::Medium
        } else {
            Self::Wide
        }
    }
}

/// How the prints are laid out: from the market count, the tape's width
/// and the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    /// Several markets show, so each print names its market.
    multiple: bool,
    tier: Tier,
    /// A market's exchange says who trades.
    named: bool,
    /// The prints have a Trader column.
    trader: bool,
    /// The clock reads in 12-hour time, which is longer.
    hour12: bool,
}

impl Layout {
    /// Whether a venue is its logo alone: there is no room for its name
    /// beside the market's, and the trader's.
    fn logo_only(self) -> bool {
        self.multiple
            && match self.tier {
                Tier::Compact => true,
                Tier::Medium => self.trader,
                Tier::Wide => false,
            }
    }
}

/// A column of the prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Time,
    Venue,
    Market,
    Trader,
    Side,
    Price,
    Size,
    Value,
}

impl Column {
    fn title(self, layout: Layout) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Venue if layout.logo_only() => "",
            Self::Venue => "Venue",
            Self::Market => "Market",
            Self::Trader => "Trader",
            Self::Side => "Side",
            Self::Price => "Price",
            Self::Size => "Size",
            Self::Value => "Notional",
        }
    }

    /// Its width, for the columns that have one of their own; the others
    /// share the room left over by [`Self::share`].
    fn width(self, layout: Layout) -> Option<f32> {
        match self {
            Self::Time if layout.hour12 => Some(TIME_WIDTH_12H),
            Self::Time => Some(TIME_WIDTH),
            Self::Venue if layout.logo_only() => Some(LOGO_WIDTH),
            Self::Side if layout.named => Some(TAGGED_SIDE_WIDTH),
            Self::Side => Some(SIDE_WIDTH),
            Self::Value => Some(VALUE_WIDTH),
            Self::Venue | Self::Market | Self::Trader | Self::Price | Self::Size => None,
        }
    }

    /// How much of the room left over it takes, against the others'.
    fn share(self) -> f32 {
        match self {
            Self::Trader => 1.4,
            Self::Market => 1.2,
            _ => 1.0,
        }
    }

    /// Whether it is a figure, set against its column's right edge.
    fn figure(self) -> bool {
        matches!(self, Self::Price | Self::Size | Self::Value)
    }
}

/// The columns of `layout`, in order.
fn columns(layout: Layout) -> Vec<Column> {
    let mut columns = vec![Column::Time, Column::Venue];
    if layout.multiple {
        columns.push(Column::Market);
    }
    if layout.trader {
        columns.push(Column::Trader);
    }
    columns.push(Column::Side);
    if layout.tier != Tier::Compact {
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

/// The color a side is said in.
fn color(side: Side) -> Role {
    match side {
        Side::Buy => theme::BID,
        Side::Sell => theme::ASK,
    }
}

/// `Buy`, `Sell`: the side that took a print.
fn side_label(side: Side) -> &'static str {
    match side {
        Side::Buy => "Buy",
        Side::Sell => "Sell",
    }
}

/// `Hyperliquid BTC/USDC`: a market's exchange and pair.
fn short_name(market: &MarketSelection) -> String {
    format!(
        "{} {}",
        exchanges::display_name(&market.exchange),
        market.symbol
    )
}

/// `Bybit BTC/USDT, Binance ETH/USDT`: `markets`' short names.
fn names(markets: &[Rc<MarketSelection>]) -> String {
    let names: Vec<String> = markets.iter().map(|market| short_name(market)).collect();
    names.join(", ")
}

/// What the bar says of the list: `Paused: 3 new prints wait` while the
/// pointer holds it, `14 prints` while it runs.
pub(super) fn state_text(paused: bool, waiting: usize, shown: usize) -> String {
    let counted = |count: usize| {
        let noun = if count == 1 { "print" } else { "prints" };
        format!("{} {noun}", format::grouped(count as f64, 0))
    };
    match (paused, waiting) {
        (true, 0) => "nothing new yet".to_owned(),
        (true, 1) => "1 new print waits".to_owned(),
        (true, waiting) => format!("{} new prints wait", format::grouped(waiting as f64, 0)),
        (false, _) if shown == 0 => "no prints yet".to_owned(),
        (false, _) => counted(shown),
    }
}

/// What the tape says of the markets whose exchange does not stream
/// trades; `None` when every market's does. `every` says there is no other
/// market.
pub(super) fn unsupported_text(markets: &[Rc<MarketSelection>], every: bool) -> Option<String> {
    if markets.is_empty() {
        return None;
    }
    let (verb, pronoun) = if markets.len() == 1 {
        ("does", "its")
    } else {
        ("do", "their")
    };
    let rest = if every {
        "Add a market whose exchange streams its trades."
    } else {
        "The other markets keep streaming."
    };
    Some(format!(
        "{} {verb} not stream trades, so none of {pronoun} prints can show. {rest}",
        names(markets)
    ))
}

/// What the tape says of the markets whose exchange does not say who
/// trades, while only the prints of followed wallets show; `None` without
/// such a market.
pub(super) fn unnamed_text(markets: &[Rc<MarketSelection>]) -> Option<String> {
    if markets.is_empty() {
        return None;
    }
    let (verb, pronoun) = if markets.len() == 1 {
        ("does", "its")
    } else {
        ("do", "their")
    };
    Some(format!(
        "{} {verb} not say who trades, so none of {pronoun} prints show while only wallets you \
         follow do.",
        names(markets)
    ))
}

/// What the tape says while no print shows; `None` once one does.
/// `followed` is how many wallets the user follows, while only theirs show.
pub(super) fn waiting_text(
    status: &Status,
    shown: usize,
    minimum: u32,
    followed: Option<usize>,
) -> Option<String> {
    if shown > 0 {
        return None;
    }
    Some(if status.loading {
        "Connecting to the markets' trades…".to_owned()
    } else if followed == Some(0) {
        "Only the prints of wallets you follow show, and no wallet has a name or is in an \
         address group yet. Uncheck “Only wallets I follow” in the settings \
         to see every trader: a press on one opens its card, where it is named or put in a \
         group."
            .to_owned()
    } else if followed.is_some() {
        format!(
            "No print worth {} or more by a wallet you follow yet.",
            level_label(minimum)
        )
    } else {
        format!(
            "No print worth {} or more yet. Prints show from when the tape starts watching a \
             market, with what its recent trades held; a market with a minimum of its own shows \
             what is worth that.",
            level_label(minimum)
        )
    })
}

/// The tape of `whales`, for the markets and the levels its tab's settings
/// say.
pub(super) fn tape_view(whales: &Whales, tab: &TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
    let count = computed(move || saved.with(WhaleTapeSettings::count));
    let multiple = computed(move || count.get() > 1);
    let minimum = computed(move || saved.with(WhaleTapeSettings::minimum));
    let (rows, waiting, status, unsupported, paused) = (
        whales.rows,
        whales.waiting,
        whales.status,
        whales.unsupported,
        whales.paused,
    );
    // No market at all, or none whose trades stream: the tape asks for one
    // in place of its prints.
    let none = computed(move || count.get() == 0);
    let silent = computed(move || {
        let watched = count.get();
        watched > 0 && unsupported.with(Vec::len) == watched
    });
    let asking = computed(move || none.get() || silent.get());
    // A view made over a tape whose last one was left paused: nothing
    // points at this one yet.
    if paused.get_untracked() {
        paused.set(false);
    }
    // Unmeasured counts as wide, so the first frame is the full layout.
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    let named = computed(move || {
        saved.with(|settings| {
            let watched = settings.watched();
            watched
                .iter()
                .any(|watched| names_traders(&watched.market().exchange))
        })
    });
    let tier = computed(move || Tier::of(width.get(), named.get()));
    let trader = computed(move || named.get() && width.get() > NO_SIZE_WIDTH);
    let hour12 = use_context::<Clock>().map(|clock| computed(move || clock.get().hour12));
    let layout = computed(move || Layout {
        multiple: multiple.get(),
        tier: tier.get(),
        named: named.get(),
        trader: trader.get(),
        hour12: hour12.is_some_and(|hour12| hour12.get()),
    });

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

    // While only the prints of followed wallets show: how many there are,
    // and the markets that have none to show.
    let only = computed(move || saved.with(WhaleTapeSettings::followed_only));
    let wallets = whales.traders.followed;
    let followed = computed(move || only.get().then(|| wallets.with(|wallets| wallets.count())));
    let unnamed = computed(move || {
        let watched = only.get().then(|| saved.with(WhaleTapeSettings::watched));
        let markets: Vec<Rc<MarketSelection>> = watched
            .into_iter()
            .flatten()
            .map(Watched::into_market)
            .filter(|market| !names_traders(&market.exchange))
            .map(Rc::new)
            .collect();
        unnamed_text(&markets)
    });

    // The titles and the prints: the pointer over them pauses the list.
    let sender = tab.clone();
    let traders = whales.traders.clone();
    let prints = view()
        .test_id(&format!("{ID}-prints"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .on_mouse_enter(move |_: &MouseEvent| paused.set(true))
        .on_mouse_leave(move |_: &MouseEvent| paused.set(false))
        .child(dynamic(move || titles(layout.get())))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .relative()
                .child(dynamic(move || list(rows, layout.get(), &sender, &traders))),
        );
    let content = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || asking.get(), |s| s.hidden())
        .child(bar(whales, narrow, tab))
        .child(said_strip(whales.traders.said, ID))
        .child(notice(
            "unsupported",
            Voice::Waiting,
            computed(move || unsupported.with(|markets| unsupported_text(markets, false))),
        ))
        .child(notice("unnamed", Voice::Waiting, unnamed))
        .child(notice(
            "failed",
            Voice::Waiting,
            computed(move || {
                status.with(|status| {
                    (!status.failed.is_empty()).then(|| {
                        format!(
                            "No trades stream for {}, so none of its prints can show. The other \
                             markets keep streaming.",
                            names(&status.failed)
                        )
                    })
                })
            }),
        ))
        .child(notice(
            "waiting",
            Voice::Plain,
            computed(move || {
                let shown = rows.with(|rows| rows.0.len());
                // A paused list that waits for its first print says so in
                // the bar.
                if waiting.get() > 0 {
                    return None;
                }
                status.with(|status| waiting_text(status, shown, minimum.get(), followed.get()))
            }),
        ))
        .child(prints);
    let why = computed(move || {
        unsupported
            .with(|markets| unsupported_text(markets, true))
            .filter(|_| silent.get())
            .unwrap_or_else(|| WATCHED_ONLY.to_owned())
    });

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
        .child(ask(picking, why, silent).style_when(move || !asking.get(), |s| s.hidden()))
        .child(open)
}

/// The bar: how the list stands, then the Min and Alert selects (hidden
/// while the pane is narrow).
fn bar(whales: &Whales, narrow: Memo<bool>, tab: &TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
    let minimum = computed(move || saved.with(WhaleTapeSettings::minimum));
    let alert = computed(move || saved.with(WhaleTapeSettings::alert));
    let min_select = {
        let tab = tab.clone();
        quick_select(
            "Min",
            MIN_SELECT_WIDTH,
            shown_text(move || level_label(minimum.get())),
            minimum_items,
            move || SharedString::from(minimum.get().to_string()),
            move |picked| pick_minimum(&tab, picked),
        )
    };
    let alert_select = {
        let tab = tab.clone();
        quick_select(
            "Alert",
            ALERT_SELECT_WIDTH,
            shown_text(move || alert_label(alert.get())),
            move || alert_items(minimum.get_untracked()),
            move || SharedString::from(alert_id(alert.get())),
            move |picked| pick_alert(&tab, picked),
        )
    };
    let selects = view()
        .h_full()
        .flex_none()
        .flex_row()
        .style_when(move || narrow.get(), |s| s.hidden())
        .child(min_select)
        .child(alert_select);
    view()
        .test_id(&format!("{ID}-bar"))
        .h(px(BAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(state(whales))
        .child(selects)
}

/// How the list stands, a cell of the bar: `LIVE` and how many prints
/// show, or `PAUSED` and how many wait.
fn state(whales: &Whales) -> View {
    let (rows, waiting, paused) = (whales.rows, whales.waiting, whales.paused);
    let said = move || {
        let (held, shown) = (paused.get(), rows.with(|rows| rows.0.len()));
        format!(
            "{}: {}",
            if held { "Paused" } else { "Live" },
            state_text(held, waiting.get(), shown)
        )
    };
    let name = tag_text(text(move || {
        if paused.get() { "Paused" } else { "Live" }.to_owned()
    }))
    .flex_none()
    .text_color(move || {
        if paused.get() {
            theme::WARNING.get()
        } else {
            theme::BID.get()
        }
    });
    let counted =
        text(move || state_text(paused.get(), waiting.get(), rows.with(|rows| rows.0.len())))
            .min_w(px(0.0))
            .truncate()
            .tabular_nums()
            .text_color(theme::TEXT_MUTED);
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
        .test_id(&format!("{ID}-state"))
        .tooltip(ui::hint(|| {
            "The list pauses while the pointer is over the prints.".to_owned()
        }))
        .child(name)
        .child(counted)
}

/// A strip under the bar that shows while `message` has something to say.
fn notice(name: &str, voice: Voice, message: Memo<Option<String>>) -> View {
    view()
        .test_id(&format!("{ID}-{name}"))
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || message.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            message.get().map(|message| strip(message, voice))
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

/// The prints' titles: as high as a title with its line, on the bars'
/// surface.
fn titles(layout: Layout) -> View {
    let row = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(EDGE_PADDING))
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER);
    columns(layout).into_iter().fold(row, |titles, column| {
        titles.child(cell(title_text(column.title(layout)), column, layout))
    })
}

/// The prints, newest first.
fn list(
    rows: Signal<Shared<Vec<Print>>>,
    layout: Layout,
    tab: &TabContext<WhaleTapeSettings>,
    traders: &Rc<Traders>,
) -> impl IntoElement + use<> {
    let (clock, tab, traders) = (use_context::<Clock>(), tab.clone(), traders.clone());
    scroll()
        .absolute()
        .inset_0()
        .child(view().flex_col().child(each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            Print::key,
            move |print, _| row(&print.get_untracked(), layout, clock, &tab, &traders),
        )))
}

/// One print: when, its venue, its market when several show, who took it
/// where there is a column for it, the side that did, and its price, size and worth as the layout has room for. A
/// press sends its market to the link color.
fn row(
    print: &Print,
    layout: Layout,
    clock: Option<Clock>,
    tab: &TabContext<WhaleTapeSettings>,
    traders: &Rc<Traders>,
) -> View {
    let side = print.side;
    let figure = |content: Text| content.number_of_lines(1).tabular_nums();
    // A figure of the whole order, which says of how many fills it is.
    let summed = |content: Text| {
        let content = figure(content).text_size(px(12.0));
        match fills_text(print.fills) {
            Some(fills) => {
                let said = print.price.map_or_else(
                    || fills.clone(),
                    |price| format!("{fills}, {} on average", price_text(price)),
                );
                content.tooltip(ui::hint(move || said.clone()))
            }
            None => content,
        }
    };
    let line = view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(EDGE_PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    let market = print.market.clone();
    let line = sends(line, Ground::Rows, tab, move || Some(market.clone()));
    columns(layout).into_iter().fold(line, |line, column| {
        let content = match column {
            Column::Time => {
                let at = print.at;
                figure(text(move || time_text(at, clock))).text_color(theme::TEXT_MUTED)
            }
            Column::Venue => return line.child(venue_cell(&print.market, layout)),
            Column::Market => text(print.market.symbol.clone())
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM),
            Column::Trader => return line.child(trader_cell(print, layout, traders)),
            Column::Side => return line.child(side_cell(print, layout)),
            Column::Price => summed(text(print_price_text(print.price))),
            Column::Size => {
                summed(text(format::quantity(print.amount))).text_color(theme::TEXT_MUTED)
            }
            Column::Value => summed(text(value_text(print.notional)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(side)),
        };
        line.child(cell(content, column, layout))
    })
}

/// The side that took a print, and that it is a slice of a TWAP.
fn side_cell(print: &Print, layout: Layout) -> View {
    let side = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(tag_text(text(side_label(print.side))).text_color(color(print.side)));
    let side = if print.twap {
        side.child(tag_text(text("TWAP")).text_color(theme::TEXT_MUTED))
            .tooltip(ui::hint(|| {
                "A slice of a TWAP: a larger order the exchange spreads over time".to_owned()
            }))
    } else {
        side
    };
    cell(side, Column::Side, layout)
}

/// Who took a print, as high as its row: a press opens the wallet's card. A
/// dash where the exchange does not say who.
fn trader_cell(print: &Print, layout: Layout, traders: &Rc<Traders>) -> View {
    let exchange = exchanges::display_name(&print.market.exchange).to_owned();
    let block = cell(view(), Column::Trader, layout)
        .h_full()
        .flex_row()
        .items_center();
    let Some(taker) = print.taker else {
        return block
            .text_color(theme::TEXT_FAINT)
            .tooltip(ui::hint(move || {
                format!("{exchange} does not say who trades")
            }))
            .child(text(NONE));
    };
    // The color of a name the user gave is that of what is read.
    let named = {
        let traders = traders.clone();
        move || {
            if traders.name(taker).is_some() {
                theme::TEXT.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        }
    };
    let whole = {
        let traders = traders.clone();
        move || match (traders.address(taker), taker) {
            (Some(address), _) => address,
            (None, Party::Account(number)) => {
                format!("{exchange} account {number}: press to see whose it is")
            }
            (None, Party::Wallet(_)) => String::new(),
        }
    };
    let called = {
        let traders = traders.clone();
        move || traders.called(taker)
    };
    let (label, traders, venue) = (
        called.clone(),
        traders.clone(),
        print.market.exchange.clone(),
    );
    wallet_button(
        block,
        move || format!("Trader {}", label()),
        move |card| traders.open(taker, &venue, card),
    )
    .tooltip(ui::hint(whole))
    .child(
        text(called)
            .min_w(px(0.0))
            .truncate()
            .tabular_nums()
            .text_color(named),
    )
}

/// A print's venue: its exchange's logo and, with room, its name, with the
/// market's whole name for assistive tech and in its tooltip.
fn venue_cell(market: &MarketSelection, layout: Layout) -> View {
    let name = market_name(market);
    let named = view()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .overflow_hidden()
        .label(name.clone())
        .tooltip(ui::hint(move || name.clone()))
        .child(exchange_logo(&market.exchange, LOGO));
    let named = if layout.logo_only() {
        named
    } else {
        named.child(
            text(exchanges::display_name(&market.exchange).to_owned())
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_MUTED),
        )
    };
    cell(named, Column::Venue, layout)
}

/// `14:05:09`: when a print printed, as the Everything Bar's clock reads.
fn time_text(at: f64, clock: Option<Clock>) -> String {
    let prefs = clock.map(Clock::get).unwrap_or_default();
    clock::format_time((at / 1_000.0).floor() as i64, prefs)
}

/// What a tape with nothing to watch shows, in the middle of its body:
/// "Add a market", which opens the market picker, over `why` (a warning
/// when the markets watched stream no trades).
fn ask(picking: Signal<bool>, why: Memo<String>, warns: Memo<bool>) -> View {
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
    let said = view().w_full().child(dynamic(move || {
        let voice = if warns.get() {
            Voice::Waiting
        } else {
            Voice::Plain
        };
        strip(why.get(), voice)
    }));
    let piece = stacked(vec![add, said])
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
