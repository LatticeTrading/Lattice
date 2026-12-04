//! The Market Data's view: one market as a tile of flush blocks, top to
//! bottom:
//!
//! ```text
//! ┌──────────────────────────────────────────┬──────┬────────┐
//! │ ◧ BTC/USDT  Bybit                      ▾ │ PERP │ USDT-M │  40, the market: opens the picker
//! ├──────────────────────────────────────────┴──────┴────────┤
//! │▌what is loading or wrong (while there is something)      │
//! ├──────────────────────────────────────────────────────────┤
//! │ 61,234.5                                                 │  the price, as large as the
//! │ +1.25%  +756.2  24H                                      │  pane affords
//! ├──────────────────────────────────────────────────────────┤
//! │ LOW 60,100.0  ━━━━━━━━━━━━━━━━┃──────────  62,000.0 HIGH │  37
//! ├──────────────┬──────────────┬──────────────┬─────────────┤
//! │ 24H VOLUME   │ FUNDING      │ OPEN INTEREST│ MARK        │  45 a row, as many across
//! │ 1.250B  USDT │ +0.01% per 8h│ 3.214B  USDT │ 61,230.1    │  as the width affords
//! └──────────────┴──────────────┴──────────────┴─────────────┘
//! ```
//!
//! It reads from the smallest pane to the largest ([`Shape`]):
//!
//! - The price block takes the room the other blocks leave, and the price
//!   is as large as that block's width and height afford ([`price_size`]).
//!   A block too short to stack them puts the change beside the price.
//! - The statistics are a grid as many across as fit at [`CELL_MIN`] each,
//!   its last row filled out with blank cells, so every seam runs whole.
//! - A pane too short for all of it scrolls under the market's bar, the
//!   price first.
//! - A pane too short for the bar and a price block ([`COMPACT_BELOW`]; the
//!   shortest pane is) is one row: the market, then its price over its
//!   change.
//!
//! Every text follows the session's signals, so a new price rewrites text
//! and makes no view; the blocks are made again only when the market, the
//! columns or the form change.

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    figures::{Figure, Quote, Standing, Stat, Stats, Tone},
    panel,
    session::MarketDataSession,
    settings::MarketDataSettings,
};
use crate::{
    data::ferris::MarketSelection,
    exchanges, theme, ui,
    widgets::{
        TabContext,
        common::{
            LogoStyle,
            access::{Voice, strip},
            exchange_logo, market_name, tag_segment, tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "market-data";
/// The market's bar: a widget's own top bar.
const BAR_HEIGHT: f32 = 40.0;
/// The range's row: a panel row (`ui::ROW_HEIGHT`) and the line over it.
const RANGE_HEIGHT: f32 = 37.0;
/// A statistic's cell: its title over its figure, and the line over it.
const CELL_HEIGHT: f32 = 45.0;
/// The narrowest a statistic's cell is: the narrowest pane has two across.
const CELL_MIN: f32 = 150.0;
/// The side padding of the price block, the range and the cells.
const PADDING: f32 = 12.0;
/// The price block at its shortest: the price with the change beside it.
const HEADLINE_MIN: f32 = 56.0;
/// From this height the price block puts the change under the price.
const STACKED_FROM: f32 = 96.0;
/// A body shorter than the bar and the shortest price block is one row.
const COMPACT_BELOW: f32 = BAR_HEIGHT + HEADLINE_MIN;
/// The price's size at its smallest and its largest, and in the one row
/// of a pane too short for more.
const PRICE_MIN: f32 = 18.0;
const PRICE_MAX: f32 = 64.0;
const COMPACT_PRICE: f32 = 18.0;
/// The price's line, as a multiple of its size.
const PRICE_LINE: f32 = 1.2;
/// The size the change is written in beside the price, and the space
/// between the two there.
const CHANGE_BESIDE: f32 = 12.0;
const BESIDE_GAP: f32 = 12.0;
/// The room the change takes under the price: its line and the space over
/// it.
const CHANGE_UNDER: f32 = 24.0;
/// The fewest characters a price is sized for, so a short one is not huge.
const PRICE_CHARS: usize = 7;
/// A character's width as a share of its size: 0.6 in IBM Plex Mono, and a
/// little over, so a host that rounds a width up never cuts the price.
const ADVANCE: f32 = 0.62;
/// The range's track: its thickness, its marker's width and height, and the
/// narrowest it is.
const TRACK: f32 = 4.0;
const MARKER: f32 = 2.0;
const MARKER_HEIGHT: f32 = 12.0;
const TRACK_MIN: f32 = 24.0;
/// How the bar draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// How the blocks are laid out in a body of some size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    /// The body is too short for more than one row: the market, then its
    /// price.
    pub compact: bool,
    /// How many statistics a row holds: no more than fit at [`CELL_MIN`]
    /// each, and no more than their rows need (five that fit four across
    /// are three and two, not four and one).
    pub columns: usize,
    /// The price block's height: what the range and the statistics leave
    /// of the room under the bar, [`HEADLINE_MIN`] at least.
    pub headline: f32,
    /// The change is under the price, not beside it.
    pub stacked: bool,
}

impl Shape {
    /// The shape for a body `width` by `height`, with `room` of that
    /// height under its bar and strip, showing `cells` statistics. A size
    /// not measured yet (zero) is laid out in full.
    pub fn of(width: f32, height: f32, room: f32, cells: usize) -> Self {
        let cells = cells.max(1);
        let fit = ((width / CELL_MIN).floor() as usize).clamp(1, cells);
        let rows = cells.div_ceil(fit);
        let columns = cells.div_ceil(rows);
        let rest = RANGE_HEIGHT + rows as f32 * CELL_HEIGHT;
        let headline = (room - rest).max(HEADLINE_MIN);
        Self {
            compact: height > 0.0 && height < COMPACT_BELOW,
            columns,
            headline,
            stacked: headline >= STACKED_FROM,
        }
    }
}

/// The size a price of `chars` characters is written in, in a price block
/// `width` by `headline`: the largest whole size that fits both ways, from
/// [`PRICE_MIN`] to [`PRICE_MAX`]. `beside` is how many characters the
/// longer figure of the change is while it is beside the price, which then
/// has the width they leave (`None`: the change is under the price, which
/// then has the height it leaves). A price too long for the smallest size
/// is cut short.
pub(super) fn price_size(width: f32, headline: f32, beside: Option<usize>, chars: usize) -> f32 {
    let (beside, under) = match beside {
        Some(figure) => (figure as f32 * ADVANCE * CHANGE_BESIDE + BESIDE_GAP, 0.0),
        None => (0.0, CHANGE_UNDER),
    };
    let chars = chars.max(PRICE_CHARS) as f32;
    let by_width = (width - 2.0 * PADDING - beside) / (ADVANCE * chars);
    let by_height = (headline - PADDING - under) / PRICE_LINE;
    by_width.min(by_height).floor().clamp(PRICE_MIN, PRICE_MAX)
}

/// The size the change is written in under a price of `price` points.
fn change_size(price: f32) -> f32 {
    (price * 0.36).floor().clamp(12.0, 18.0)
}

/// The color of a tone (tracked).
fn tone_color(tone: Tone) -> AdaptiveColor {
    match tone {
        Tone::Up => theme::POSITIVE.get(),
        Tone::Down => theme::NEGATIVE.get(),
        Tone::Plain => theme::TEXT.get(),
    }
}

/// The Market Data of `session`, for the market its tab's settings name.
pub(super) fn market_view(
    session: &Rc<MarketDataSession>,
    tab: &TabContext<MarketDataSettings>,
) -> View {
    let (market, quote, stats) = (session.market, session.quote, session.stats);
    let picking = signal(false);
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| panel::picker(&tab, picking)))
    };

    // The body's size, and the room under its bar and strip.
    let size = signal((0.0_f32, 0.0_f32));
    let room = signal(0.0_f32);
    let figures = computed(move || market.with(|market| Figure::of(market.kind)));
    let shape = computed(move || {
        let (width, height) = size.get();
        Shape::of(width, height, room.get(), figures.get().len())
    });
    let compact = computed(move || shape.with(|shape| shape.compact));
    let form = dynamic(move || {
        if compact.get() {
            ticker(market, quote, picking)
        } else {
            full(market, quote, stats, shape, size, room, picking)
        }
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
        .text_size(px(12.0))
        .on_layout(move |bounds: &Bounds<Points>| {
            size.set((bounds.size.width.0, bounds.size.height.0));
        })
        .child(form)
        .child(picker)
}

/// The whole tile: the market's bar, what is loading or wrong, then the
/// price, the range and the statistics, which scroll in a pane too short
/// for them.
fn full(
    market: Memo<MarketSelection>,
    quote: Signal<Quote>,
    stats: Signal<Stats>,
    shape: Memo<Shape>,
    size: Signal<(f32, f32)>,
    room: Signal<f32>,
    picking: Signal<bool>,
) -> View {
    let bar = dynamic(move || market.with(|market| bar(market, picking)));
    let columns = computed(move || shape.with(|shape| shape.columns));
    let figures = computed(move || market.with(|market| Figure::of(market.kind)));
    let grid = dynamic(move || statistics(stats, figures.get(), columns.get()));
    let content = view()
        .selectable(true)
        .flex_col()
        .child(headline(quote, shape, size))
        .child(range(quote))
        .child(grid);
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .on_layout(move |bounds: &Bounds<Points>| room.set(bounds.size.height.0))
        .child(scroll().absolute().inset_0().child(content));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(bar)
        .child(notice(quote))
        .child(area)
}

/// What names the market in its bar: its exchange's logo, its pair, its
/// exchange, and the mark of what opens a list.
fn named(market: &MarketSelection) -> View {
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .px(px(8.0))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(exchanges::display_name(&market.exchange).to_owned())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED),
        )
        .child(text("▾").flex_none().text_color(theme::TEXT_FAINT))
}

/// `cell` as what opens the market picker: its whole block takes the press
/// and lights up.
fn opens_picker(cell: View, market: &MarketSelection, picking: Signal<bool>) -> View {
    let name = market_name(market);
    let hint = name.clone();
    cell.role(AccessibilityRole::Button)
        .label(format!("Change market: {name}"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            has_popup: true,
            ..Default::default()
        })
        .test_id(&format!("{ID}-market"))
        .tooltip(ui::hint(move || hint.clone()))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || picking.set(true))
}

/// The market's bar: what names it, then its type and its settlement or
/// expiry as cells at its far edge. The whole bar opens the market picker.
fn bar(market: &MarketSelection, picking: Signal<bool>) -> View {
    let bar = view()
        .h(px(BAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(named(market))
        .child(tag_segment(
            market.kind.label().to_owned(),
            theme::TEXT_FAINT,
        ));
    let bar = match market.detail() {
        Some(detail) => bar.child(tag_segment(detail, theme::WARNING)),
        None => bar,
    };
    opens_picker(bar, market, picking)
}

/// A strip under the bar saying what is loading or wrong; nothing while
/// all is well.
fn notice(quote: Signal<Quote>) -> View {
    let said = computed(move || quote.with(|quote| quote.notice.clone()));
    view()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-notice"))
        .style_when(move || said.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            said.get().map(|notice| {
                let voice = if notice.warns {
                    Voice::Waiting
                } else {
                    Voice::Plain
                };
                strip(notice.text, voice)
            })
        }))
}

/// The price as it reads now (tracked), in a text that is cut short
/// rather than run past its block.
fn price(quote: Signal<Quote>) -> Text {
    text(move || quote.with(|quote| quote.price.clone()))
        .test_id(&format!("{ID}-price"))
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .truncate()
        .tabular_nums()
        .select_text()
        .font_weight(FontWeight::MEDIUM)
}

/// One of the change's two figures (tracked), in the color of the way the
/// price went.
fn change(quote: Signal<Quote>, id: &str, read: fn(&Quote) -> &String) -> Text {
    text(move || quote.with(|quote| read(quote).clone()))
        .test_id(&format!("{ID}-{id}"))
        .flex_none()
        .number_of_lines(1)
        .tabular_nums()
        .select_text()
        .text_color(move || tone_color(quote.with(|quote| quote.tone)))
}

/// What the price block says for assistive tech.
fn spoken(quote: &Quote) -> String {
    format!("Price {}, 24 hour change {}", quote.price, quote.change)
}

/// The price block: the price, as large as the block affords, and how far
/// it is from where it was 24 hours ago: under the price, or beside it in
/// a block too short to stack them.
fn headline(quote: Signal<Quote>, shape: Memo<Shape>, size: Signal<(f32, f32)>) -> View {
    let stacked = computed(move || shape.with(|shape| shape.stacked));
    let chars = computed(move || quote.with(|quote| quote.price.chars().count()));
    // The change's longer figure, which the price leaves room for while
    // they are side by side.
    let beside = computed(move || {
        quote.with(|quote| {
            quote
                .change
                .chars()
                .count()
                .max(quote.moved.chars().count())
        })
    });
    let points = computed(move || {
        let shape = shape.get();
        let beside = (!shape.stacked).then(|| beside.get());
        price_size(size.get().0, shape.headline, beside, chars.get())
    });
    let moved = view()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(move || {
            px(if stacked.get() {
                change_size(points.get())
            } else {
                CHANGE_BESIDE
            })
        })
        .font_weight(FontWeight::MEDIUM)
        .style_when(
            move || !stacked.get(),
            |s| s.flex_col().items_end().gap(px(1.0)),
        )
        .child(change(quote, "change", |quote| &quote.change))
        .child(change(quote, "moved", |quote| &quote.moved))
        .child(
            tag_text(text("24h"))
                .flex_none()
                .text_color(theme::TEXT_FAINT)
                .style_when(move || !stacked.get(), |s| s.hidden()),
        );
    view()
        .test_id(&format!("{ID}-headline"))
        .h(move || px(shape.with(|shape| shape.headline)))
        .w_full()
        .flex_none()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex_col()
        .justify_center()
        .gap(px(4.0))
        .px(px(PADDING))
        .role(AccessibilityRole::Text)
        .label(move || quote.with(spoken))
        .tooltip(ui::hint(move || {
            quote.with(|quote| quote.price_hint.clone())
        }))
        .style_when(
            move || !stacked.get(),
            |s| {
                s.flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(BESIDE_GAP))
            },
        )
        .child(
            price(quote)
                .text_size(move || px(points.get()))
                .line_height(LineHeight::Multiple(PRICE_LINE)),
        )
        .child(moved)
}

/// One end of the range: its name in a tag's text and its price, the name
/// at the row's edge.
fn range_end(
    quote: Signal<Quote>,
    name: &'static str,
    read: fn(&Quote) -> &String,
    leads: bool,
) -> View {
    let title = tag_text(text(name))
        .flex_none()
        .text_color(theme::TEXT_FAINT);
    let figure = text(move || quote.with(|quote| read(quote).clone()))
        .test_id(&format!("{ID}-{}", name.to_lowercase()))
        .flex_none()
        .number_of_lines(1)
        .tabular_nums()
        .select_text()
        .font_weight(FontWeight::MEDIUM);
    let end = view().flex_none().flex_row().items_center().gap(px(6.0));
    if leads {
        end.child(title).child(figure)
    } else {
        end.child(figure).child(title)
    }
}

/// The last 24 hours' range: the low, a track with a marker where the
/// price sits between them, the high. The track is empty while there is
/// no range.
fn range(quote: Signal<Quote>) -> View {
    let position = move || quote.with(|quote| quote.position);
    let at = move || position().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
    let track = view()
        .test_id(&format!("{ID}-range-track"))
        .flex_1()
        .min_w(px(TRACK_MIN))
        .h(px(MARKER_HEIGHT))
        .flex_row()
        .items_center()
        .child(
            view()
                .test_id(&format!("{ID}-range-below"))
                .h(px(TRACK))
                .flex_grow(at)
                .bg(theme::TEXT_MUTED),
        )
        .child(
            view()
                .test_id(&format!("{ID}-range-marker"))
                .w(px(MARKER))
                .h_full()
                .flex_none()
                .bg(theme::TEXT)
                .style_when(move || position().is_none(), |s| s.hidden()),
        )
        .child(
            view()
                .h(px(TRACK))
                .flex_grow(move || 1.0 - at())
                .bg(theme::BORDER),
        );
    view()
        .test_id(&format!("{ID}-range"))
        .h(px(RANGE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(PADDING))
        .border_t_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Text)
        .label(move || {
            quote.with(|quote| format!("24 hour low {}, high {}", quote.low, quote.high))
        })
        .tooltip(ui::hint(move || quote.with(|quote| quote.day_hint.clone())))
        .child(range_end(quote, "Low", |quote| &quote.low, true))
        .child(track)
        .child(range_end(quote, "High", |quote| &quote.high, false))
}

/// A title in the widget's small capitals.
fn heading(name: &'static str) -> Text {
    text(name)
        .min_w(px(0.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// The statistics: `figures` in a grid `columns` across. Each cell draws
/// the line over it and, short of the last column, the line at its right;
/// blank cells fill out the last row so those lines run whole.
fn statistics(stats: Signal<Stats>, figures: &'static [Figure], columns: usize) -> View {
    let columns = columns.clamp(1, figures.len().max(1));
    let cells = (0..figures.len().div_ceil(columns) * columns).map(|at| {
        let cell = match figures.get(at) {
            Some(figure) => cell(stats, *figure),
            None => view(),
        }
        .h(px(CELL_HEIGHT))
        .min_w(px(0.0))
        .border_t_1()
        .border_color(theme::BORDER);
        if (at + 1) % columns == 0 {
            cell
        } else {
            cell.border_r_1()
        }
    });
    view()
        .test_id(&format!("{ID}-stats"))
        .w_full()
        .flex_none()
        .grid()
        .grid_cols(columns as u16)
        .children(cells.collect::<Vec<_>>())
}

/// `figure`'s cell: its title, with what its figure is in at the far edge,
/// over the figure. A figure there is none of is faint, a stale one is in
/// the warning color; its tooltip says why.
fn cell(stats: Signal<Stats>, figure: Figure) -> View {
    let read = move |read: fn(&Stat) -> String| {
        move || stats.with(|stats| stats.stat(figure).map(read).unwrap_or_default())
    };
    let color = move || {
        let stat = stats.with(|stats| stats.stat(figure).map(|stat| (stat.standing, stat.tone)));
        match stat {
            Some((Standing::Fresh, tone)) => tone_color(tone),
            Some((Standing::Stale, _)) => theme::WARNING.get(),
            Some((Standing::Absent, _)) | None => theme::TEXT_FAINT.get(),
        }
    };
    let title = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(heading(figure.title()))
        .child(
            text(read(|stat| stat.note.clone()))
                .flex_none()
                .number_of_lines(1)
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        );
    view()
        .test_id(&format!("{ID}-{}", figure.id()))
        .overflow_hidden()
        .flex_col()
        .justify_center()
        .gap(px(3.0))
        .px(px(PADDING))
        .role(AccessibilityRole::Text)
        .label(move || {
            stats.with(|stats| {
                let stat = stats.stat(figure);
                format!(
                    "{}: {} {}",
                    figure.title(),
                    stat.map_or("", |stat| stat.text.as_str()),
                    stat.map_or("", |stat| stat.note.as_str()),
                )
            })
        })
        .tooltip(ui::hint(read(|stat| stat.hint.clone())))
        .child(title)
        .child(
            text(read(|stat| stat.text.clone()))
                .test_id(&format!("{ID}-{}-value", figure.id()))
                .min_w(px(0.0))
                .truncate()
                .tabular_nums()
                .select_text()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color),
        )
}

/// The one row of a pane too short for more: the market, which opens the
/// picker, then its price over its change.
fn ticker(market: Memo<MarketSelection>, quote: Signal<Quote>, picking: Signal<bool>) -> View {
    let who = dynamic(move || {
        market.with(|market| opens_picker(named(market).bg(theme::SURFACE), market, picking))
    });
    let figures = view()
        .test_id(&format!("{ID}-headline"))
        .h_full()
        .flex_none()
        .flex_col()
        .justify_center()
        .items_end()
        .px(px(PADDING))
        .border_l_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Text)
        .label(move || quote.with(spoken))
        .tooltip(ui::hint(move || {
            quote.with(|quote| {
                format!(
                    "{} 24h low {}, high {}.",
                    quote.price_hint, quote.low, quote.high
                )
            })
        }))
        .child(price(quote).text_size(px(COMPACT_PRICE)))
        .child(change(quote, "change", |quote| &quote.change).text_size(px(11.0)));
    view()
        .test_id(&format!("{ID}-ticker"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_row()
        .child(who)
        .child(figures)
}
