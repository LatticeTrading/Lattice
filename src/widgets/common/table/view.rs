//! A table's view ([`Shown`]), in the view of a widget that is its table
//! ([`frame`], with its [`bar`]):
//!
//! - titles that order the rows by their column on a press, and again the
//!   other way round (the ordered one in the accent color, with which way
//!   it runs);
//! - over a list that comes a page at a time, titles that only name their
//!   columns ([`Shown::paged`]), and the next page asked for as the last
//!   row shows;
//! - a virtualized list of rows. The name's column takes the room the
//!   others leave; a pane narrower than the columns scrolls sideways, and
//!   the rows scroll down as the table tells them to ([`RowScroll`]), with
//!   its scrollbar at the pane's right edge. A row is a button where its
//!   widget says what a press on it does ([`RowPress`]).
//!
//! Only the rows near the viewport exist, and a row is cheap to bind: each
//! cell is one text sized by its column, typeset when its row changes and
//! never measured.

use std::{borrow::Cow, cell::Cell, rc::Rc};

use nsh_core::prelude::*;

use super::{
    Column, Listed, Rows, Table, TableSettings, Tone,
    columns::{Dragged, HOW_TO_MOVE, Moves, Places, undragged},
};
use crate::{
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{Ground, Shared, choice::Choice, pressable, request::Standing},
    },
};

/// A row's height, with the line under it.
const ROW_HEIGHT: f32 = 30.0;
/// The titles' height: 28 and its line.
const TITLE_HEIGHT: f32 = 29.0;
/// Cells' side padding.
const CELL_PADDING: f32 = 8.0;

/// The view of a widget that is its table, for its blocks from the top:
/// a column in the table's 11pt text. Its test id is `id`.
pub(crate) fn frame(id: &str) -> View {
    view()
        .test_id(id)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(11.0))
}

/// The bar over a table, for its widget's controls side by side: as tall
/// as a field, with its line under it.
pub(crate) fn bar() -> View {
    view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
}

/// What a column's cell has besides its text.
pub(crate) enum Extra<R> {
    None,
    /// What its row has to say after its text, in small faint text (a
    /// token's symbol, a handle).
    After(fn(&R) -> Option<Cow<'_, str>>),
    /// What stands before its text, with the room it takes (a logo).
    Lead(View),
    /// Both of those.
    Around(View, fn(&R) -> Option<Cow<'_, str>>),
    /// What the cell says of its row on hover: how the figure came to be, or
    /// why there is none.
    Says(Box<dyn Fn(&R) -> String>),
    /// What stands before its text, and what the cell says on hover.
    LeadSays(View, Box<dyn Fn(&R) -> String>),
    /// A press on the cell does something of its own, which goes before what
    /// one on its row does; and what the cell says on hover.
    Press(RowPress<R>, Box<dyn Fn(&R) -> String>),
    /// A mark its widget places in its box, under its text (a share's fill).
    Mark(View),
}

/// Whether a row is what it asks (tracked).
type Tells<R> = Box<dyn Fn(&R) -> bool>;

/// What a press on a row does, as its widget says: sends its market to the
/// widget's link color, opens what the row names.
pub(crate) struct RowPress<R> {
    /// Whether a press on the row does anything now (tracked): one it does
    /// nothing on is no button.
    pub offered: Tells<R>,
    /// Hears the row a press went down on, whatever its place shows by the
    /// release.
    pub press: Box<dyn Fn(&R)>,
    /// Whether the row is the one pressed last that still counts (tracked):
    /// the one charted. It is filled, with its name in the accent.
    pub chosen: Option<Tells<R>>,
}

/// What a cell reads and how it is toned, for the row and the column it is
/// in.
type Read<L, C> = Rc<dyn Fn(Listed<'_, L>, C) -> (String, Tone)>;

/// What makes a column's title.
type Head<C> = Box<dyn Fn(C) -> View>;

/// What the cells of a table are made from.
struct Cells<L: Rows, C> {
    table: Signal<Shared<Table<L>>>,
    /// The columns shown, in order.
    columns: Memo<Vec<C>>,
    /// The name's column's width.
    name_width: Memo<f32>,
    read: Read<L, C>,
    extra: Box<dyn Fn(C, Position) -> Extra<L::Row>>,
    press: Option<Rc<RowPress<L::Row>>>,
}

/// A widget's table as its view shows it: what names it, and what it
/// lists.
pub(crate) struct Shown<L: Rows> {
    /// What its test ids start with (`defi-protocols`): the table is
    /// `{id}-table` and a column's title `{id}-title-{column}`.
    pub id: &'static str,
    /// What its rows are called (`Protocols`), and its scrollbar (`Scroll
    /// protocols`).
    pub label: &'static str,
    pub scrollbar: &'static str,
    /// The rows, in order.
    pub table: Signal<Shared<Table<L>>>,
    /// How the list stands, and what the rows' place says of it with no
    /// row to show, one of `[loading, unavailable, empty]`
    /// ([`Standing::said`]); the widget's strips say the rest.
    pub standing: Memo<Standing>,
    pub says: [&'static str; 3],
    /// What a press on a row does; `None` where it does nothing.
    pub press: Option<RowPress<L::Row>>,
}

impl<L: Rows> Shown<L> {
    /// The table of a list that comes in its source's order, a page at a
    /// time: its titles neither order nor move anything, and `end` is called while the last
    /// of its rows shows, and again when more came and the last of those
    /// does. It starts at the top again when what `anew` reads changes.
    pub fn paged<C: Column<Row = L::Row>>(
        self,
        anew: impl Fn() + 'static,
        end: impl Fn() + 'static,
        read: impl Fn(Listed<'_, L>, C) -> (String, Tone) + 'static,
        extra: impl Fn(C, Position) -> Extra<L::Row> + 'static,
    ) -> View {
        let (id, columns) = (self.id, computed(|| C::ALL.to_vec()));
        self.laid(
            columns,
            anew,
            move |name_width| {
                Box::new(move |column: C| {
                    heading(
                        id,
                        column,
                        columns,
                        move || column.label().to_owned(),
                        column.hint().to_owned(),
                        name_width,
                    )
                })
            },
            Some(Box::new(end)),
            read,
            extra,
        )
    }

    /// The table, which fills the room its widget's view leaves, ordered
    /// as `tab`'s settings say. Another order starts the rows at the top,
    /// as does a change of whatever else `anew` reads (another category,
    /// another search). A cell reads what `read` gives for its row and
    /// its column (tracked), and has what `extra` gives besides.
    pub fn view<S>(
        self,
        tab: &TabContext<S>,
        anew: impl Fn() + 'static,
        read: impl Fn(Listed<'_, L>, S::Column) -> (String, Tone) + 'static,
        extra: impl Fn(S::Column, Position) -> Extra<L::Row> + 'static,
    ) -> View
    where
        S: TableSettings,
        S::Column: Column<Row = L::Row>,
    {
        let (id, saved, tab) = (self.id, tab.settings, tab.clone());
        let sorting =
            computed(move || saved.with(|settings| (settings.sort(), settings.descending())));
        let columns = match S::ARRANGING {
            Some(arranging) => arranging.columns(&tab),
            None => computed(|| S::Column::ALL.to_vec()),
        };
        self.laid(
            columns,
            move || {
                sorting.get();
                anew();
            },
            move |name_width| {
                let moves = S::ARRANGING.map(|arranging| {
                    let places = move || {
                        let columns = columns.get().into_iter();
                        Places::of(columns.map(|column| (column, laid_out(column, name_width))))
                    };
                    Moves::new(places, |_| 0.0, arranging.mover(&tab))
                });
                Box::new(move |column| {
                    title(id, tab.clone(), column, columns, name_width, moves.as_ref())
                })
            },
            None,
            read,
            extra,
        )
    }

    /// The table of `columns`: `heads` gives what makes a column's title,
    /// given the name's width.
    fn laid<C: Column<Row = L::Row>>(
        self,
        columns: Memo<Vec<C>>,
        anew: impl Fn() + 'static,
        heads: impl FnOnce(Memo<f32>) -> Head<C>,
        end: Option<Box<dyn Fn()>>,
        read: impl Fn(Listed<'_, L>, C) -> (String, Tone) + 'static,
        extra: impl Fn(C, Position) -> Extra<L::Row> + 'static,
    ) -> View {
        let Self {
            id,
            label,
            scrollbar,
            table,
            standing,
            says,
            press,
        } = self;
        let list = element_ref();
        let vertical = RowScroll::new(list, ROW_HEIGHT, move || table.with(|table| table.0.len()));

        let first = Cell::new(true);
        effect(move || {
            anew();
            if !first.replace(false) {
                vertical.to(0.0);
            }
        });
        if let Some(end) = end {
            effect(move || {
                // Rows that came leave the end where it was in a pane they
                // do not fill.
                let some = table.with(|table| table.0.len() > 0);
                if vertical.at_end() && some {
                    untracked(&end);
                }
            });
        }

        // The pane's size, which the table fills (and scrolls past
        // sideways).
        let viewport = signal(Size::new(px(0.0), px(0.0)));
        let name = C::NAME;
        let fixed = computed(move || {
            columns.with(|columns| {
                let others = columns.iter().filter(|column| **column != name);
                others.map(|column| column.width()).sum::<f32>()
            })
        });
        let name_width = computed(move || (viewport.get().width.0 - fixed.get()).max(name.width()));
        let cells = Cells {
            table,
            columns,
            name_width,
            read: Rc::new(read),
            extra: Box::new(extra),
            press: press.map(Rc::new),
        };
        // The strips say what is wrong; this, what is on its way or that
        // there is no row.
        let empty = move || standing.with(|standing| standing.said(false, says));
        let body = view()
            .test_id(&format!("{id}-table"))
            .w(move || px(fixed.get() + name_width.get()))
            .h(move || px(viewport.get().height.0))
            .flex_col()
            .child(titles(columns, heads(name_width)))
            .child(rows(cells, label, empty, list, vertical));
        pane(
            body,
            element_ref(),
            viewport,
            vertical,
            scrollbar,
            TITLE_HEIGHT,
        )
    }
}

/// A table's place in its widget: `body` (its titles and its rows) in what
/// room there is, which `viewport` is told, scrolled sideways past it. The
/// rows' scrollbar, called `scrollbar`, is `top` under the pane's top;
/// `sideways` is what scrolls the body across.
pub(super) fn pane(
    body: View,
    sideways: ElementRef,
    viewport: Signal<Size<Points>>,
    vertical: RowScroll,
    scrollbar: &'static str,
    top: f32,
) -> View {
    // The scroll keys are the table's while the pointer is over it, as the
    // platform's keyboard scrolling follows the pointer.
    let hovered = signal(false);
    vertical.bind_keys(move || hovered.get());
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(
            scroll()
                .horizontal()
                .element_ref(&sideways)
                .absolute()
                .inset_0()
                .child(body),
        )
        // Beside the rows, at the pane's edge whatever the sideways scroll.
        .child(
            vertical
                .scrollbar(scrollbar)
                .absolute()
                .top(px(top))
                .bottom(px(0.0))
                .right(px(0.0)),
        )
}

/// How wide `column` is (tracked).
fn laid_out<C: Column>(column: C, name_width: Memo<f32>) -> f32 {
    if column == C::NAME {
        name_width.get()
    } else {
        column.width()
    }
}

/// `cell` as a cell of `column`, in the titles or in a row: the column's
/// width and its row's height, with a line at its right unless it is the
/// `last`. Sized by its style, it is never measured.
fn placed<E: Styled, C: Column>(cell: E, column: C, name_width: Memo<f32>, last: bool) -> E {
    let cell = cell.w(move || px(laid_out(column, name_width)));
    let cell = cell.h_full().flex_none().border_color(theme::BORDER);
    if last { cell } else { cell.border_r_1() }
}

/// The titles, over the rows: a cell a column, made by `head`, as wide as
/// its cells.
fn titles<C: Column>(columns: Memo<Vec<C>>, head: Head<C>) -> View {
    let cells = each(
        columns,
        |column| column.id(),
        move |column, _| head(column.get_untracked()),
    );
    view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(cells)
}

/// A column's title, its test id `{id}-title-{column}`. A press orders
/// the rows by it, and again the other way round; while they are, it is
/// in the accent color and says which way they run.
fn title<S: TableSettings>(
    id: &'static str,
    tab: TabContext<S>,
    column: S::Column,
    columns: Memo<Vec<S::Column>>,
    name_width: Memo<f32>,
    moves: Option<&Moves<S::Column>>,
) -> View {
    let saved = tab.settings;
    let ordered = move || saved.with(|settings| settings.sort() == column);
    let says = move || {
        saved.with(
            |settings| match (settings.sort() == column, settings.descending()) {
                (false, _) => column.label().to_owned(),
                (true, true) => format!("{} ▾", column.label()),
                (true, false) => format!("{} ▴", column.label()),
            },
        )
    };
    let hint = match moves {
        Some(_) => format!("{} {HOW_TO_MOVE}", column.hint()),
        None => column.hint().to_owned(),
    };
    let cell = heading(id, column, columns, says, hint, name_width);
    let dragged = Dragged::default();
    let cell = match moves {
        Some(moves) => moves.title(cell, column, &dragged),
        None => cell,
    };
    if !column.sorts() {
        return cell;
    }
    let cell = cell
        .role(AccessibilityRole::Button)
        .label(format!("Sort by {}", column.label()))
        .accessibility_state(move || AccessibilityState {
            selected: ordered(),
            ..Default::default()
        })
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .style_when(ordered, |s| s.text_color(theme::ACCENT));
    undragged(cell, &dragged, move || {
        tab.save(&saved.get_untracked().sorted_by(column));
    })
}

/// A column's title as a cell that reads `says`, and `hint` on hover, its
/// test id `{id}-title-{column}`.
fn heading<C: Column>(
    id: &'static str,
    column: C,
    columns: Memo<Vec<C>>,
    says: impl Fn() -> String + 'static,
    hint: String,
    name_width: Memo<f32>,
) -> View {
    let cell = view()
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .tooltip(ui::hint(move || hint.clone()))
        .test_id(&format!("{id}-title-{}", column.id()))
        .child(
            text(says)
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    let last = move || columns.with(|columns| columns.last() == Some(&column));
    let cell =
        placed(cell, column, name_width, true).style_when(move || !last(), |s| s.border_r_1());
    if column.numeric() {
        cell.justify_end()
    } else {
        cell
    }
}

/// The rows, named `label`, virtualized. They scroll vertically only as
/// `vertical` says (the wheel over them sets it); sideways, with the
/// table. With no row to show, their place says `empty`.
fn rows<L, C>(
    cells: Cells<L, C>,
    label: &'static str,
    empty: impl Fn() -> &'static str + 'static,
    list: ElementRef,
    vertical: RowScroll,
) -> List
where
    L: Rows,
    C: Column<Row = L::Row>,
{
    let (table, cells) = (cells.table, Rc::new(cells));
    vertical
        .drive(nsh_core::element::list(
            move || table.with(|table| table.0.len()),
            move |at: Position| row(&cells, at),
        ))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0))
        .label(label)
        .empty(
            view()
                .p(px(CELL_PADDING))
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Text)
                .child(text(move || empty().to_owned())),
        )
}

/// One row: its cells, bound to the row of the list at its position.
fn row<L, C>(cells: &Rc<Cells<L, C>>, at: Position) -> View
where
    L: Rows,
    C: Column<Row = L::Row>,
{
    let made = cells.clone();
    let shown = dynamic(move || {
        let columns = made.columns.get();
        let last = columns.last().copied();
        let cells = columns.into_iter();
        cells
            .map(|column| cell(&made, column, at, Some(column) == last))
            .collect::<Vec<_>>()
    });
    let row = view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(shown);
    match &cells.press {
        Some(press) => {
            let row = match chosen(cells, at) {
                Some(chosen) => row.style_when(move || chosen.get(), |s| s.bg(theme::SURFACE)),
                None => row,
            };
            pressed(row, cells.table, at, press.clone())
        }
        None => row.hover(|s| s.bg(theme::ACCENT.opacity(0.06))),
    }
}

/// Whether the row at `at` is the one chosen, in a table that has one.
fn chosen<L: Rows, C>(cells: &Cells<L, C>, at: Position) -> Option<Memo<bool>> {
    let (table, press) = (cells.table, cells.press.clone()?);
    press.chosen.is_some().then(|| {
        computed(move || {
            table.with(|table| {
                let listed = table.0.row(at.index());
                let chosen = press.chosen.as_ref();
                listed
                    .zip(chosen)
                    .is_some_and(|(listed, chosen)| chosen(listed.row))
            })
        })
    })
}

/// `row` as the button `press` makes of it, while a press on the row at its
/// place does something.
fn pressed<L: Rows>(
    row: View,
    table: Signal<Shared<Table<L>>>,
    at: Position,
    press: Rc<RowPress<L::Row>>,
) -> View {
    let offered = press.clone();
    pressable(
        row,
        Ground::Rows,
        // The table and the place: they name the row when another order
        // shows another one there.
        move || {
            let shown = table.get();
            let row = shown.0.row(at.index())?.row;
            (offered.offered)(row).then_some((shown, at.index()))
        },
        move |(shown, at)| {
            if let Some(listed) = shown.0.row(at) {
                (press.press)(listed.row);
            }
        },
    )
}

/// A row's cell as one text: binding it to another row only typesets it.
/// What comes after it is a span of the same text, and only a cell with a
/// mark is a box around its text.
fn cell<L, C>(cells: &Cells<L, C>, column: C, at: Position, last: bool) -> AnyElement
where
    L: Rows,
    C: Column<Row = L::Row>,
{
    let (table, name_width, read) = (cells.table, cells.name_width, cells.read.clone());
    let shown = computed(move || {
        table.with(|table| {
            table.0.row(at.index()).map_or_else(
                || (String::new(), Tone::Plain),
                |listed| read(listed, column),
            )
        })
    });
    let figure = text(move || shown.with(|(text, _)| text.clone()))
        .px(px(CELL_PADDING))
        .number_of_lines(1)
        // A cell is as tall as its row.
        .inline_style(ui::middle())
        .text_color(move || shown.with(|(_, tone)| tone.color()));
    let figure = match chosen(cells, at).filter(|_| column == C::NAME) {
        Some(chosen) => figure.style_when(move || chosen.get(), |s| s.text_color(theme::ACCENT)),
        None => figure,
    };
    let figure = if column.numeric() {
        figure.text_right().tabular_nums()
    } else {
        figure
    };
    let figure = if column == C::NAME {
        figure.font_weight(FontWeight::MEDIUM)
    } else {
        figure
    };
    let ended = move |figure: Text, after: fn(&L::Row) -> Option<Cow<'_, str>>| {
        // Laid out with the text it is a span of: empty for a row with
        // nothing to say, so it takes no room. Its gap is an en space
        // at its size.
        let after = text(move || {
            table.with(|table| {
                table
                    .0
                    .row(at.index())
                    .and_then(|listed| after(listed.row))
                    .map(|after| format!("\u{2002}{after}"))
                    .unwrap_or_default()
            })
        })
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT);
        figure.child(after)
    };
    let led = |lead: View, figure: Text| {
        let cell = view().flex_row().items_center().child(lead);
        placed(cell, column, name_width, last)
            .child(figure.h_full().flex_1().min_w(px(0.0)))
            .into_element()
    };
    match (cells.extra)(column, at) {
        Extra::None => placed(figure, column, name_width, last).into_element(),
        Extra::After(after) => {
            placed(ended(figure, after), column, name_width, last).into_element()
        }
        Extra::Lead(lead) => led(lead, figure),
        Extra::Around(lead, after) => led(lead, ended(figure, after)),
        Extra::LeadSays(lead, says) => {
            let cell = view().flex_row().items_center().child(lead);
            placed(cell, column, name_width, last)
                .child(figure.h_full().flex_1().min_w(px(0.0)).truncate())
                .tooltip(ui::hint(move || {
                    table.with(|table| {
                        let listed = table.0.row(at.index());
                        listed.map_or_else(String::new, |listed| says(listed.row))
                    })
                }))
                .into_element()
        }
        Extra::Says(says) => placed(figure, column, name_width, last)
            .tooltip(ui::hint(move || {
                table.with(|table| {
                    let listed = table.0.row(at.index());
                    listed.map_or_else(String::new, |listed| says(listed.row))
                })
            }))
            .into_element(),
        Extra::Press(press, says) => {
            let block = view()
                .flex_row()
                .items_center()
                .child(figure.h_full().flex_1().min_w(px(0.0)).truncate());
            let block = placed(block, column, name_width, last);
            pressed(block, table, at, Rc::new(press))
                .label(move || {
                    let said = shown.with(|(text, _)| text.clone());
                    format!("{} {said}", column.label())
                })
                .tooltip(ui::hint(move || {
                    table.with(|table| {
                        let listed = table.0.row(at.index());
                        listed.map_or_else(String::new, |listed| says(listed.row))
                    })
                }))
                .into_element()
        }
        Extra::Mark(mark) => placed(view().relative(), column, name_width, last)
            .child(mark)
            .child(figure.size_full())
            .into_element(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nsh_engine::EngineConfig;
    use nsh_testing::{DragOptions, Headless};

    use super::*;
    use crate::widgets::common::table::{By, order_of};

    struct Names([&'static str; 3]);

    impl Rows for Names {
        type Row = &'static str;

        fn rows(&self) -> &[&'static str] {
            &self.0
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Name;

    impl Choice for Name {
        const ALL: &'static [Self] = &[Self];

        fn id(self) -> &'static str {
            "name"
        }

        fn label(self) -> &'static str {
            "Name"
        }
    }

    impl Column for Name {
        type Row = &'static str;

        const DEFAULT: Self = Self;
        const NAME: Self = Self;

        fn hint(self) -> &'static str {
            "Name"
        }

        fn width(self) -> f32 {
            100.0
        }

        fn numeric(self) -> bool {
            false
        }

        fn by(self) -> Option<By<&'static str>> {
            None
        }
    }

    fn table_of(names: [&'static str; 3]) -> Shared<Table<Names>> {
        let list = Rc::new(Names(names));
        let order = order_of(&*list, Name, true, |_| true);
        Shared::new(Table::listing(list, order))
    }

    /// Three rows, one of a market Lattice does not know, whose presses go
    /// to a color that can be taken away. The key S puts another market in
    /// the first row's place.
    #[component]
    fn Pressable() -> impl IntoElement {
        let table = signal(table_of(["BTC", "ETH", "unknown"]));
        let linked = signal(true);
        let heard = signal(Vec::<&'static str>::new());
        let list = element_ref();
        let vertical = RowScroll::new(list, ROW_HEIGHT, move || table.with(|table| table.0.len()));
        let cells = Cells::<Names, Name> {
            table,
            columns: computed(|| Name::ALL.to_vec()),
            name_width: computed(|| 200.0),
            read: Rc::new(|listed, _| ((*listed.row).to_owned(), Tone::Plain)),
            extra: Box::new(|_, _| Extra::None),
            press: Some(Rc::new(RowPress {
                chosen: None,
                offered: Box::new(move |name| linked.get() && *name != "unknown"),
                press: Box::new(move |name| heard.update(|heard| heard.push(*name))),
            })),
        };
        on_key("s", move |_| table.set(table_of(["SOL", "BTC", "ETH"])));
        view()
            .size_full()
            .flex_col()
            .child(text(move || format!("heard {}", heard.get().join(" "))))
            .child(
                view().h(px(24.0)).flex_none().child(
                    ui::button("Unlink", ui::Tone::Normal).on_press(move || linked.set(false)),
                ),
            )
            .child(rows(cells, "Names", || "", list, vertical))
    }

    #[test]
    fn a_row_press_gets_the_row_it_went_down_on_and_only_an_offered_row_is_a_button() {
        let root = nsh_testing::windowed_root::<Pressable>();
        let mut app = Headless::start(EngineConfig::new(root)).unwrap();
        app.wait_for("unknown").unwrap();
        assert_eq!(app.screen().count("role:button[ETH]"), Ok(1));
        assert_eq!(app.screen().count("role:button[unknown]"), Ok(0));
        app.press("role:button[ETH]").unwrap();
        app.wait_for("heard ETH").unwrap();

        // Another market takes the row's place under the pointer.
        app.drag_and_hold(
            "role:button[BTC]",
            point(px(0.0), px(0.0)),
            // Longer than a finger rests in a list before it presses.
            DragOptions::default().hold(Duration::from_millis(300)),
        )
        .unwrap();
        app.press_key("s").unwrap();
        app.wait_for("SOL").unwrap();
        app.drop_held().unwrap();
        app.wait_for("heard ETH BTC").unwrap();

        // With nothing to send to, no row is a button.
        app.press("Unlink").unwrap();
        app.wait_until("no row to press", nsh_testing::WAIT, |screen| {
            screen.count("role:button[ETH]") == Ok(0)
        })
        .unwrap();
    }
}
