//! The Bitcoin Mining Pools' view. From the top:
//!
//! - its bar: the blocks found over the period and the hashrate estimated
//!   from them, then the period ranked, which opens the list of them;
//! - a strip that warns while the request failed or Ferris serves its
//!   last good copy;
//! - the table: its titles, which order the rows on a press, over the
//!   rows. A share has a bar under its figure, as long as the pool's
//!   share is of the largest one's. It scrolls sideways in a pane too
//!   narrow for its columns, and its rows up and down as the table tells
//!   them to ([`RowScroll`]), with its scrollbar at the pane's right edge;
//! - its strip: how many pools show and when the data is from, then the
//!   credit mempool.space is given, which opens its own ranking.

use std::{cell::Cell, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::{self, BitcoinMiningPoolsSession, EMPTY, LOADING, Table, Tone},
    settings::{BitcoinMiningPoolsSettings, Column},
};
use crate::{
    data::ferris::bitcoin::{Period, Pools},
    shell::clock::{Clock, ClockPrefs},
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{
            Shared, access,
            bitcoin::{self as common, count, hashrate},
            books::quick_select,
            request::{self, Standing},
        },
    },
};

/// What its test ids start with.
const ID: &str = "bitcoin-mining-pools";
/// A row, and the titles over them.
const ROW_HEIGHT: f32 = 30.0;
const TITLE_HEIGHT: f32 = 29.0;
const CELL_PADDING: f32 = 8.0;
/// The narrowest the name's column gets: the table scrolls sideways in a
/// pane with less room.
const NAME_MIN: f32 = 150.0;
/// The period select's width, and a share's bar's thickness.
const SELECT_WIDTH: f32 = 120.0;
const BAR: f32 = 2.0;

/// A column's width; the name's is `name`.
fn width_of(column: Column, name: f32) -> f32 {
    match column {
        Column::Rank => 40.0,
        Column::Name => name,
        Column::Blocks => 76.0,
        Column::Share => 96.0,
        Column::Empty => 64.0,
        Column::Health => 76.0,
        Column::FeeDelta => 84.0,
    }
}

/// What every column but the name's takes together.
fn fixed_width() -> f32 {
    Column::ALL
        .into_iter()
        .filter(|column| *column != Column::Name)
        .map(|column| width_of(column, 0.0))
        .sum()
}

/// What the bar says of `ranking`: the blocks found over the period, and
/// the hashrate estimated from them.
pub(super) fn totals(ranking: &Pools) -> String {
    [
        ranking.block_count.map(|blocks| match count(blocks) {
            one if one == "1" => "1 block".to_owned(),
            many => format!("{many} blocks"),
        }),
        ranking
            .estimated_hashrate
            .map(|hashes| format!("est. {}", hashrate(hashes))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// What the strip under the table says of `ranking`: how many pools show,
/// and when Ferris got them, on the clock `prefs` set.
pub(super) fn summary(ranking: &Pools, prefs: ClockPrefs) -> String {
    let pools = match ranking.pools.len() {
        1 => "1 pool".to_owned(),
        pools => format!("{} pools", count(pools as f64)),
    };
    match request::as_of(&ranking.credit, prefs) {
        Some(at) => format!("{pools} · {at}"),
        None => pools,
    }
}

/// The Bitcoin Mining Pools of `session`, as its tab's settings say.
pub(super) fn pools_view(
    session: &Rc<BitcoinMiningPoolsSession>,
    tab: &TabContext<BitcoinMiningPoolsSettings>,
) -> View {
    let list = element_ref();
    let (table, standing, saved) = (session.table, session.standing, tab.settings);
    let vertical = RowScroll::new(list, ROW_HEIGHT, move || table.with(|table| table.0.len()));

    // Another period or order starts at the top.
    let first = Cell::new(true);
    effect(move || {
        saved.with(|_| ());
        if !first.replace(false) {
            vertical.to(0.0);
        }
    });

    let said =
        move || table.with(|table| table.0.ranking.as_deref().map(totals).unwrap_or_default());
    let bar = view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::TEXT_MUTED)
                .test_id(&format!("{ID}-totals"))
                .child(text(said).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(period_select(tab));

    // The pane's size, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let name_width = computed(move || (viewport.get().width.0 - fixed_width()).max(NAME_MIN));
    let body = view()
        .test_id(&format!("{ID}-table"))
        .w(move || px(fixed_width() + name_width.get()))
        .h(move || px(viewport.get().height.0))
        .flex_col()
        .child(titles(tab, name_width))
        .child(rows(table, standing, name_width, list, vertical));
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
                .scrollbar("Scroll mining pools")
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
        .child(
            access::warning(move || {
                standing.with(|standing| standing.warning(&common::WORDS, "mining pools"))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(area)
        .child(strip(session))
}

/// The bar's period select: "Period", then the one ranked, which opens the
/// list of them.
fn period_select(tab: &TabContext<BitcoinMiningPoolsSettings>) -> impl IntoElement + use<> {
    let (saved, tab) = (tab.settings, tab.clone());
    let period = computed(move || saved.with(BitcoinMiningPoolsSettings::period));
    let shown = text(move || period.get().label().to_owned())
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .number_of_lines(1)
        .tabular_nums();
    quick_select(
        "Period",
        SELECT_WIDTH,
        shown,
        || {
            Period::POOLS
                .iter()
                .map(|period| SelectItem::new(period.id(), period.label()))
                .collect()
        },
        move || SharedString::from(period.get().id()),
        move |picked| {
            if let Some(period) = Period::from_id(picked) {
                tab.save(&saved.get_untracked().with_period(period));
            }
        },
    )
}

/// The titles, over the rows: a cell a column, as wide as its cells.
fn titles(tab: &TabContext<BitcoinMiningPoolsSettings>, name_width: Memo<f32>) -> View {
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
    tab: TabContext<BitcoinMiningPoolsSettings>,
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
    name_width: Memo<f32>,
    list: ElementRef,
    vertical: RowScroll,
) -> List {
    // The strip over the table says what is wrong; this, what is on its
    // way or that nothing was found.
    let empty = move || standing.with(|standing| standing.said(false, [LOADING, "", EMPTY]));
    vertical
        .drive(nsh_core::element::list(
            move || table.with(|table| table.0.len()),
            move |at: Position| row(table, name_width, at),
        ))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0))
        .label("Mining pools")
        .empty(
            view()
                .p(px(CELL_PADDING))
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Text)
                .child(text(move || empty().to_owned())),
        )
}

/// One row: its cells, bound to the pool at its position.
fn row(table: Signal<Shared<Table>>, name_width: Memo<f32>, at: Position) -> View {
    let last = Column::ALL.len() - 1;
    let cells = Column::ALL
        .into_iter()
        .enumerate()
        .map(|(index, column)| cell(table, name_width, column, at, index == last));
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .children(cells)
}

/// A row's cell: its column's width and the row's height, with a line at
/// its right unless it is the last. Sized by its style, it is never
/// measured: binding it to another row only typesets it. A share's has
/// its bar along its bottom edge.
fn cell(
    table: Signal<Shared<Table>>,
    name_width: Memo<f32>,
    column: Column,
    at: Position,
    last: bool,
) -> View {
    let shown = computed(move || {
        table.with(|table| {
            table.0.row(at.index()).map_or_else(
                || (String::new(), Tone::Plain),
                |pool| session::cell_of(pool, column),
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
    let figure = text(move || shown.with(|(text, _)| text.clone()))
        .size_full()
        .px(px(CELL_PADDING))
        .number_of_lines(1)
        // A cell is as tall as its row.
        .inline_style(ui::middle())
        .text_color(tone);
    let figure = match column {
        Column::Name => figure.font_weight(FontWeight::MEDIUM),
        _ => figure.text_right().tabular_nums(),
    };
    let cell = view()
        .w(move || px(width_of(column, name_width.get())))
        .h_full()
        .flex_none()
        .relative()
        .border_color(theme::BORDER)
        .child(figure);
    let cell = if last { cell } else { cell.border_r_1() };
    if column != Column::Share {
        return cell;
    }
    let length = move || table.with(|table| table.0.bar(at.index()));
    cell.child(
        view()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .h(px(BAR))
            .flex_row()
            .child(view().h_full().flex_grow(length).bg(theme::ACCENT))
            .child(view().h_full().flex_grow(move || 1.0 - length())),
    )
}

/// The strip under the table: how many pools show and when they are from,
/// then mempool.space's credit.
fn strip(session: &Rc<BitcoinMiningPoolsSession>) -> View {
    let ranking = session.ranking;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        request::data_of(ranking.get())
            .map(|ranking| summary(&ranking, prefs))
            .unwrap_or_default()
    };
    let page = move || {
        untracked(|| request::data_of(ranking.get()))
            .map(|ranking| ranking.credit.source_url.clone())
    };
    common::strip(ID, says, page)
}
