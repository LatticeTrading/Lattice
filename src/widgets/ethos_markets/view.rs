//! The Ethos Markets' view, a column of full-width blocks:
//!
//! - its bar: the search field, which fills it, then the unit select;
//! - what is to be said of the markets, as strips hidden while there is
//!   nothing to say: that they are loading, in muted text; that Ethos is
//!   not answering, or that a request failed, as a warning;
//! - the table: titles that order the rows by their column (the ordered
//!   one in the accent color, with which way it runs), then a virtualized
//!   list of rows. The person's column takes the room the others leave; a
//!   pane narrower than the columns scrolls sideways, and the rows scroll
//!   down as the table tells them to ([`RowScroll`]), with its scrollbar
//!   at the pane's right edge;
//! - its strip: how many markets show, what every market holds and traded
//!   over the day and when the data is from, then Ethos's credit.
//!
//! Only the rows near the viewport exist, and a row is cheap to bind: each
//! cell is one text sized by its column, typeset when its row changes and
//! never measured.

use std::{cell::Cell, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::{LineHeight, prelude::*};

use super::{
    session::{self, EthosMarketsSession, Table, Tone},
    settings::{Column, EthosMarketsSettings},
};
use crate::{
    data::ferris::ethos::{Markets, SITE_URL},
    shell::clock::{self, Clock, ClockPrefs},
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{
            Shared,
            books::quick_select,
            ethos::{self, CREDIT, Unit, amount_text},
            figures::NONE,
            request::Standing,
            source_credit,
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-markets";
/// A row's height, with the line under it.
const ROW_HEIGHT: f32 = 30.0;
/// The titles' height, and the strip's under the table: 28 and its line.
const TITLE_HEIGHT: f32 = 29.0;
const STRIP_HEIGHT: f32 = 29.0;
/// Cells' side padding.
const CELL_PADDING: f32 = 8.0;
/// The person's column at its narrowest.
const NAME_MIN: f32 = 190.0;
/// The unit select's width in the bar.
const SELECT_WIDTH: f32 = 110.0;

/// A column's width; `name` is the person's, which takes what the others
/// leave. The others fit their widest figure in the table's 11pt text.
fn width_of(column: Column, name: f32) -> f32 {
    match column {
        Column::Rank => 40.0,
        Column::Name => name,
        Column::Trust | Column::Distrust | Column::Change => 72.0,
        Column::Volume24h | Column::Volume | Column::Backing => 84.0,
        Column::Score => 64.0,
        Column::Level => 110.0,
    }
}

/// What every column but the person's takes together.
pub(super) fn fixed_width() -> f32 {
    Column::ALL
        .into_iter()
        .filter(|column| *column != Column::Name)
        .map(|column| width_of(column, 0.0))
        .sum()
}

/// What the strip under the table says of `list`, `shown` of whose markets
/// are listed: how many (of how many, when a search hides some), what
/// every market holds and traded over the day in `unit`, and when Ferris
/// got them, on the clock `prefs` set.
pub(super) fn summary(list: &Markets, shown: usize, unit: Unit, prefs: ClockPrefs) -> String {
    let all = list.markets.len();
    let mut parts = vec![match (shown, all) {
        (1, 1) => "1 market".to_owned(),
        (shown, all) if shown < all => format!("{shown} of {all} markets"),
        (_, all) => format!("{all} markets"),
    }];
    // WHUF is named with its figure; a dollar figure names itself.
    let amount = |amount: Option<f64>| match (amount_text(amount, unit, list.whuf_usd), unit) {
        (text, _) if text == NONE => None,
        (text, Unit::Whuf) => Some(format!("{text} WHUF")),
        (text, Unit::Usd) => Some(text),
    };
    if let Some(backing) = amount(list.backing) {
        parts.push(format!("{backing} backing"));
    }
    if let Some(volume) = amount(list.volume_24h) {
        parts.push(format!("{volume} 24h volume"));
    }
    if let Some(fetched) = list.credit.fetched_at_ms {
        let at = clock::format_day_time((fetched / 1000.0).floor() as i64, prefs);
        parts.push(format!("as of {at}"));
    }
    parts.join(" · ")
}

/// The Ethos Markets of `session`, as its tab's settings say.
pub(super) fn markets_view(
    session: &Rc<EthosMarketsSession>,
    tab: &TabContext<EthosMarketsSettings>,
) -> View {
    let list = element_ref();
    let (table, standing, saved) = (session.table, session.standing, tab.settings);
    let vertical = RowScroll::new(list, ROW_HEIGHT, move || table.with(|table| table.0.len()));
    let sorting = computed(move || saved.with(|settings| (settings.sort(), settings.descending())));
    let unit = computed(move || saved.with(EthosMarketsSettings::unit));

    // Another order starts at the top, as a new search does.
    let first = Cell::new(true);
    effect(move || {
        sorting.get();
        if !first.replace(false) {
            vertical.to(0.0);
        }
    });

    let search = ui::text_field(session.search)
        .placeholder("Search people…")
        .label("Search markets")
        .test_id(&format!("{ID}-search"))
        .flex_1()
        .on_change(move |_: &str| vertical.to(0.0));
    let bar = view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(search)
        .child(unit_select(tab));

    // The pane's size, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let name_width = computed(move || (viewport.get().width.0 - fixed_width()).max(NAME_MIN));
    let body = view()
        .test_id(&format!("{ID}-table"))
        .w(move || px(fixed_width() + name_width.get()))
        .h(move || px(viewport.get().height.0))
        .flex_col()
        .child(titles(tab, name_width))
        .child(rows(table, standing, unit, name_width, list, vertical));
    // The scroll keys are the table's while the pointer is over it, as the
    // platform's keyboard scrolling follows the pointer.
    let hovered = signal(false);
    vertical.bind_keys(move || hovered.get());
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(scroll().horizontal().absolute().inset_0().child(body))
        // Beside the rows, at the pane's edge whatever the sideways scroll.
        .child(
            vertical
                .scrollbar("Scroll markets")
                .absolute()
                .top(px(TITLE_HEIGHT))
                .bottom(px(0.0))
                .right(px(0.0)),
        );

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
        .child(bar)
        .child(note(move || {
            (standing.get() == Standing::Loading).then(|| "Loading markets…".to_owned())
        }))
        .child(ethos::warning(ID, move || {
            standing.with(|standing| standing.warning(&ethos::WORDS, "markets"))
        }))
        .child(area)
        .child(strip(session, unit))
}

/// The bar's unit select: "Unit", then the one amounts are counted in,
/// which opens the list of them.
fn unit_select(tab: &TabContext<EthosMarketsSettings>) -> impl IntoElement + use<> {
    let (saved, tab) = (tab.settings, tab.clone());
    let unit = move || saved.with(EthosMarketsSettings::unit);
    let shown = text(move || unit().label().to_owned())
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .truncate();
    quick_select(
        "Unit",
        SELECT_WIDTH,
        shown,
        || {
            Unit::ALL
                .iter()
                .map(|unit| SelectItem::new(unit.id(), unit.label()))
                .collect()
        },
        move || SharedString::from(unit().id()),
        move |picked| {
            if let Some(unit) = Unit::from_id(picked) {
                tab.save(&saved.get_untracked().with_unit(unit));
            }
        },
    )
}

/// A strip over the table saying `content` in small muted text, with a
/// line under it; hidden while there is nothing to say.
fn note(content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// The titles, over the rows: a cell a column, as wide as its cells.
fn titles(tab: &TabContext<EthosMarketsSettings>, name_width: Memo<f32>) -> View {
    let last = Column::ALL.len() - 1;
    let cells = Column::ALL
        .into_iter()
        .enumerate()
        .map(|(at, column)| title(tab.clone(), column, name_width, at == last));
    view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .children(cells)
}

/// A column's title. A press orders the rows by it, and again the other
/// way round; while they are, it is in the accent color and says which
/// way they run.
fn title(
    tab: TabContext<EthosMarketsSettings>,
    column: Column,
    name_width: Memo<f32>,
    last: bool,
) -> View {
    let saved = tab.settings;
    let ordered = move || saved.with(|settings| settings.sort() == column);
    let says = move || {
        saved.with(
            |settings| match (settings.sort() == column, settings.descending()) {
                (false, _) => column.title().to_owned(),
                (true, true) => format!("{} ▾", column.title()),
                (true, false) => format!("{} ▴", column.title()),
            },
        )
    };
    let cell = view()
        .h_full()
        .w(move || px(width_of(column, name_width.get())))
        .flex_none()
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .border_color(theme::BORDER)
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .tooltip(ui::hint(move || column.hint().to_owned()))
        .test_id(&format!("{ID}-title-{}", column.id()))
        .child(
            text(says)
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    let cell = if column.numeric() {
        cell.justify_end()
    } else {
        cell
    };
    let cell = if last { cell } else { cell.border_r_1() };
    if !column.sorts() {
        return cell;
    }
    cell.role(AccessibilityRole::Button)
        .label(format!("Sort by {}", column.title()))
        .accessibility_state(move || AccessibilityState {
            selected: ordered(),
            ..Default::default()
        })
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .style_when(ordered, |s| s.text_color(theme::ACCENT))
        .on_press(move || tab.save(&saved.get_untracked().sorted_by(column)))
}

/// The rows, virtualized. They scroll vertically only as `vertical` says
/// (the wheel over them sets it); sideways, with the table.
fn rows(
    table: Signal<Shared<Table>>,
    standing: Memo<Standing>,
    unit: Memo<Unit>,
    name_width: Memo<f32>,
    list: ElementRef,
    vertical: RowScroll,
) -> List {
    // The strips say what is loading or wrong; this, that nothing matched.
    let empty = move || {
        if standing.with(Standing::has_data) {
            "No markets match."
        } else {
            ""
        }
    };
    vertical
        .drive(nsh_core::element::list(
            move || table.with(|table| table.0.len()),
            move |at: Position| row(table, unit, name_width, at),
        ))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0))
        .label("Markets")
        .empty(
            view()
                .p(px(CELL_PADDING))
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Text)
                .child(text(move || empty().to_owned())),
        )
}

/// One row: its cells, bound to the market at its position.
fn row(
    table: Signal<Shared<Table>>,
    unit: Memo<Unit>,
    name_width: Memo<f32>,
    at: Position,
) -> View {
    let last = Column::ALL.len() - 1;
    let cells = Column::ALL
        .into_iter()
        .enumerate()
        .map(|(index, column)| cell(table, unit, name_width, column, at, index == last));
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .children(cells)
}

/// A row's cell as one text: its column's width and the row's height, with
/// a line at its right unless it is the last. Sized by its style, it is
/// never measured: binding it to another row only typesets it. The
/// person's has their handle after it, in small faint text.
fn cell(
    table: Signal<Shared<Table>>,
    unit: Memo<Unit>,
    name_width: Memo<f32>,
    column: Column,
    at: Position,
    last: bool,
) -> Text {
    let shown = computed(move || {
        let unit = unit.get();
        table.with(|table| {
            let rate = table.0.list.as_ref().and_then(|list| list.whuf_usd);
            table.0.row(at.index()).map_or_else(
                || (String::new(), Tone::Plain),
                |(rank, market)| session::cell_of(rank, market, column, unit, rate),
            )
        })
    });
    let tone = move || match shown.with(|(_, tone)| *tone) {
        Tone::Plain => theme::TEXT.get(),
        Tone::Muted => theme::TEXT_MUTED.get(),
        Tone::Faint => theme::TEXT_FAINT.get(),
        Tone::Up => theme::POSITIVE.get(),
        Tone::Down => theme::NEGATIVE.get(),
    };
    let cell = text(move || shown.with(|(text, _)| text.clone()))
        .w(move || px(width_of(column, name_width.get())))
        .h_full()
        .flex_none()
        .px(px(CELL_PADDING))
        .number_of_lines(1)
        // A cell is as tall as its row.
        .inline_style(ui::middle())
        .border_color(theme::BORDER)
        .text_color(tone);
    let cell = if last { cell } else { cell.border_r_1() };
    let cell = if column.numeric() {
        cell.text_right().tabular_nums()
    } else {
        cell
    };
    if column != Column::Name {
        return cell;
    }
    // A span of the one text, laid out with it: empty for a person with
    // no handle, so it takes no room. Its gap is an en space at its size.
    let handle = text(move || {
        table.with(|table| {
            table
                .0
                .row(at.index())
                .and_then(|(_, market)| market.subject.as_ref()?.handle())
                .map(|handle| format!("\u{2002}{handle}"))
                .unwrap_or_default()
        })
    })
    .text_size(px(10.0))
    .text_color(theme::TEXT_FAINT);
    cell.font_weight(FontWeight::MEDIUM).child(handle)
}

/// The strip under the table: what shows and when it is from, which takes
/// what room there is, then Ethos's credit.
fn strip(session: &Rc<EthosMarketsSession>, unit: Memo<Unit>) -> View {
    let table = session.table;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        let unit = unit.get();
        table.with(|table| {
            table
                .0
                .list
                .as_deref()
                .map(|list| summary(list, table.0.len(), unit, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || SITE_URL.to_owned(),
                |list| list.credit.source_url.clone(),
            )
        })
    };
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_color(theme::TEXT_MUTED)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .test_id(&format!("{ID}-summary"))
                .child(text(says).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(source_credit(CREDIT, page).test_id(&format!("{ID}-credit")))
}
