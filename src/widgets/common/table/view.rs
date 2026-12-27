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

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{Column, Listed, Rows, Table, TableSettings, Tone};
use crate::{
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{Shared, choice::Choice, request::Standing},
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
// One is made to be read where it is given and never kept, so the view a
// mark is costs no room a box would save.
#[expect(clippy::large_enum_variant)]
pub(crate) enum Extra<R> {
    None,
    /// What its row has to say after its text, in small faint text (a
    /// token's symbol, a handle).
    After(fn(&R) -> Option<Cow<'_, str>>),
    /// A mark its widget places in its box (a share's bar).
    Mark(View),
}

/// What a press on a row does, as its widget says: sends its market to the
/// widget's link color, opens what the row names.
pub(crate) struct RowPress<R> {
    /// Whether a press on the row does anything now (tracked): one it does
    /// nothing on is no button.
    pub offered: Box<dyn Fn(&R) -> bool>,
    /// Hears the row a press went down on, whatever its place shows by the
    /// release.
    pub press: Box<dyn Fn(&R)>,
}

/// What a cell reads and how it is toned, for the row and the column it is
/// in.
type Read<L, C> = Rc<dyn Fn(Listed<'_, L>, C) -> (String, Tone)>;

/// What the cells of a table are made from.
struct Cells<L: Rows, C> {
    table: Signal<Shared<Table<L>>>,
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
    /// time: its titles order nothing, and `end` is called while the last
    /// of its rows shows, and again when more came and the last of those
    /// does. It starts at the top again when what `anew` reads changes.
    pub fn paged<C: Column<Row = L::Row>>(
        self,
        anew: impl Fn() + 'static,
        end: impl Fn() + 'static,
        read: impl Fn(Listed<'_, L>, C) -> (String, Tone) + 'static,
        extra: impl Fn(C, Position) -> Extra<L::Row> + 'static,
    ) -> View {
        let id = self.id;
        self.laid(
            anew,
            move |column, name_width, last| {
                heading(
                    id,
                    column,
                    move || column.label().to_owned(),
                    name_width,
                    last,
                )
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
        self.laid(
            move || {
                sorting.get();
                anew();
            },
            move |column, name_width, last| title(id, tab.clone(), column, name_width, last),
            None,
            read,
            extra,
        )
    }

    /// The table: `head` makes a column's title, given the name's width and
    /// whether it is the last.
    fn laid<C: Column<Row = L::Row>>(
        self,
        anew: impl Fn() + 'static,
        head: impl Fn(C, Memo<f32>, bool) -> View,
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
        let fixed: f32 = C::ALL
            .iter()
            .filter(|column| **column != name)
            .map(|column| column.width())
            .sum();
        let name_width = computed(move || (viewport.get().width.0 - fixed).max(name.width()));
        let cells = Cells {
            table,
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
            .w(move || px(fixed + name_width.get()))
            .h(move || px(viewport.get().height.0))
            .flex_col()
            .child(titles(head, name_width))
            .child(rows(cells, label, empty, list, vertical));
        pane(body, viewport, vertical, scrollbar, TITLE_HEIGHT)
    }
}

/// A table's place in its widget: `body` (its titles and its rows) in what
/// room there is, which `viewport` is told, scrolled sideways past it. The
/// rows' scrollbar, called `scrollbar`, is `top` under the pane's top.
pub(super) fn pane(
    body: View,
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
        .child(scroll().horizontal().absolute().inset_0().child(body))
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

/// `cell` as a cell of `column`, in the titles or in a row: the column's
/// width and its row's height, with a line at its right unless it is the
/// `last`. Sized by its style, it is never measured.
fn placed<E: Styled, C: Column>(cell: E, column: C, name_width: Memo<f32>, last: bool) -> E {
    let cell = if column == C::NAME {
        cell.w(move || px(name_width.get()))
    } else {
        cell.w(px(column.width()))
    };
    let cell = cell.h_full().flex_none().border_color(theme::BORDER);
    if last { cell } else { cell.border_r_1() }
}

/// The titles, over the rows: a cell a column, made by `head`, as wide as
/// its cells.
fn titles<C: Column>(head: impl Fn(C, Memo<f32>, bool) -> View, name_width: Memo<f32>) -> View {
    let last = C::ALL.len() - 1;
    let cells = C::ALL
        .iter()
        .enumerate()
        .map(|(at, column)| head(*column, name_width, at == last));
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

/// A column's title, its test id `{id}-title-{column}`. A press orders
/// the rows by it, and again the other way round; while they are, it is
/// in the accent color and says which way they run.
fn title<S: TableSettings>(
    id: &'static str,
    tab: TabContext<S>,
    column: S::Column,
    name_width: Memo<f32>,
    last: bool,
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
    let cell = heading(id, column, says, name_width, last);
    if !column.sorts() {
        return cell;
    }
    cell.role(AccessibilityRole::Button)
        .label(format!("Sort by {}", column.label()))
        .accessibility_state(move || AccessibilityState {
            selected: ordered(),
            ..Default::default()
        })
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .style_when(ordered, |s| s.text_color(theme::ACCENT))
        .on_press(move || tab.save(&saved.get_untracked().sorted_by(column)))
}

/// A column's title as a cell that reads `says`, its test id
/// `{id}-title-{column}`.
fn heading<C: Column>(
    id: &'static str,
    column: C,
    says: impl Fn() -> String + 'static,
    name_width: Memo<f32>,
    last: bool,
) -> View {
    let cell = view()
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .tooltip(ui::hint(move || column.hint().to_owned()))
        .test_id(&format!("{id}-title-{}", column.id()))
        .child(
            text(says)
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    let cell = placed(cell, column, name_width, last);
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
    let table = cells.table;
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
fn row<L, C>(cells: &Cells<L, C>, at: Position) -> View
where
    L: Rows,
    C: Column<Row = L::Row>,
{
    let last = C::ALL.len() - 1;
    let shown = C::ALL
        .iter()
        .enumerate()
        .map(|(index, column)| cell(cells, *column, at, index == last));
    let row = view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .children(shown);
    match &cells.press {
        Some(press) => pressed(row, cells.table, at, press.clone()),
        None => row,
    }
}

/// `row` as the button `press` makes of it, while a press on the row at its
/// place does something. While it does nothing the row takes no press and
/// does not change under the pointer.
fn pressed<L: Rows>(
    row: View,
    table: Signal<Shared<Table<L>>>,
    at: Position,
    press: Rc<RowPress<L::Row>>,
) -> View {
    let offered = {
        let press = press.clone();
        computed(move || {
            table.with(|table| {
                table
                    .0
                    .row(at.index())
                    .is_some_and(|listed| (press.offered)(listed.row))
            })
        })
    };
    // The table and the place a press went down on: another order, or a
    // scroll, may show another row there by its release.
    let aimed = Rc::new(RefCell::new(None::<(Shared<Table<L>>, usize)>));
    let aim = aimed.clone();
    row.role(move || {
        if offered.get() {
            AccessibilityRole::Button
        } else {
            AccessibilityRole::None
        }
    })
    .disabled(move || !offered.get())
    .active(|s| s.bg(theme::BORDER))
    .disabled_style(|s| s.bg(theme::BACKGROUND))
    .on_press_down(move |_: &PressEvent| {
        *aim.borrow_mut() = Some((table.get_untracked(), at.index()));
    })
    .on_press(move || {
        // An assistive technology presses without a pointer going down.
        let aimed = aimed.borrow_mut().take();
        let (table, at) = aimed.unwrap_or_else(|| (table.get_untracked(), at.index()));
        if let Some(listed) = table.0.row(at) {
            (press.press)(listed.row);
        }
    })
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
    match (cells.extra)(column, at) {
        Extra::None => placed(figure, column, name_width, last).into_element(),
        Extra::After(after) => {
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
            placed(figure.child(after), column, name_width, last).into_element()
        }
        Extra::Mark(mark) => placed(view().relative(), column, name_width, last)
            .child(figure.size_full())
            .child(mark)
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
            name_width: computed(|| 200.0),
            read: Rc::new(|listed, _| ((*listed.row).to_owned(), Tone::Plain)),
            extra: Box::new(|_, _| Extra::None),
            press: Some(Rc::new(RowPress {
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
