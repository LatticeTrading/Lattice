//! A table whose columns are as wide as what they hold and share the room
//! left over ([`Fitted`]), of rows that are views of their own (a logo, a
//! control, a field), however many there are: only those near the viewport
//! exist.
//!
//! - The widths come from every row, though few of them exist: a grid no
//!   one sees, with no height ([`Columns::ruler`]), holds each column's title
//!   and the widest of its cells, which [`Fitted::breadth`] picks. The
//!   layout sizes its columns as it would those of a grid of every row, and
//!   the titles and the rows are as wide as they come out. So scrolling
//!   changes no width, and the widest cell changing does.
//! - A row is made for what it shows, known by its key, and goes with it: a
//!   control in it acts on what it was made for, and never on what takes
//!   its place in the list. A row that stays keeps its views, and what is
//!   typed in them, wherever it goes. Rows that come or go above the ones in
//!   view leave those where they are ([`RowScroll::keep_up`]).
//! - The rows scroll as every list here does ([`RowScroll`]), under titles
//!   that stay, or with what else the table scrolls ([`Above`],
//!   [`Fitted::below`]). The keyboard
//!   focus moving to a row that is not in view brings it there.
//!
//! One grid holding every row's cells is what this must not be. NSH makes
//! an `each`'s rows past the first 32 as they come near the viewport of a
//! desktop's window, and until then one view, as wide as the cells made are
//! on average, stands for each. In a grid whose columns share the room by
//! what they hold, that one view takes one column's place, not a row's: the
//! narrowest column grows to the average, every other with it, and so the
//! average, without end. The table then never lays out, and shows nothing.

use std::{cell::Cell, hash::Hash, rc::Rc};

use nsh_core::{TouchEvent, TouchPhase, prelude::*};

use super::{
    columns::{Dragged, Move, Moves, Places},
    view::pane,
};
use crate::{ui::RowScroll, widgets::common::Shared};

/// How wide `text` is in the app's monospace font, in characters of
/// `size` points: what [`Fitted::breadth`] adds up. A character of the East
/// Asian scripts is two wide.
pub(crate) fn breadth(text: &str, size: f32) -> f32 {
    let wide = |c: char| if c < '\u{2e80}' { 1.0 } else { 2.0 };
    size * text.chars().map(wide).sum::<f32>()
}

/// The columns of a table and the rows it lists, of which each cell of a
/// column `C` is made from a row `R`.
pub(crate) struct Columns<C: 'static, R: 'static> {
    /// The columns shown, in order: as many as the template has.
    pub columns: Memo<Vec<C>>,
    /// Which columns their titles move, and what saves it.
    pub moved: Option<Moved<C>>,
    pub rows: Memo<Shared<Vec<R>>>,
    /// What tells a row apart.
    pub key: fn(&R) -> Rc<str>,
    /// The columns' sizes, as a grid's template (tracked).
    pub template: Rc<dyn Fn() -> String>,
    /// A column's title, as high as it is.
    pub title: Rc<dyn Fn(C) -> View>,
    /// A row's cell of a column, as high as the row.
    pub cell: Rc<dyn Fn(C, ReadSignal<R>) -> View>,
    /// How wide what a row's cell of a column holds is, against the other
    /// rows' ([`breadth`]); nothing for a column as wide whatever it holds,
    /// of which no cell is made to size it.
    pub breadth: fn(C, &R) -> Option<f32>,
}

/// How a table's columns are moved by their titles.
pub(crate) struct Moved<C: 'static> {
    /// Whether a column's title moves it: a row's × has its place.
    pub movable: fn(C) -> bool,
    pub save: Move<C>,
}

impl<C> Clone for Moved<C> {
    fn clone(&self) -> Self {
        Self {
            movable: self.movable,
            save: self.save.clone(),
        }
    }
}

/// The columns of a table that always shows `all` of them.
pub(crate) fn every<C: Clone + PartialEq>(all: &'static [C]) -> Memo<Vec<C>> {
    computed(move || all.to_vec())
}

impl<C, R> Clone for Columns<C, R> {
    fn clone(&self) -> Self {
        Self {
            columns: self.columns,
            moved: self.moved.clone(),
            rows: self.rows,
            key: self.key,
            template: self.template.clone(),
            title: self.title.clone(),
            cell: self.cell.clone(),
            breadth: self.breadth,
        }
    }
}

/// The columns' widths, as laid out.
pub(crate) struct Widths<C: Clone + 'static>(Signal<Vec<(C, f32)>>);

impl<C: Clone> Clone for Widths<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: Clone> Copy for Widths<C> {}

impl<C: Clone + PartialEq> Widths<C> {
    fn of(self, column: &C) -> f32 {
        self.0.with(|widths| {
            let laid = widths.iter().find(|(laid, _)| laid == column);
            laid.map_or(0.0, |(_, width)| *width)
        })
    }

    fn set(self, column: C, width: f32) {
        if untracked(|| self.of(&column)) == width {
            return;
        }
        self.0.update(|widths| {
            widths.retain(|(laid, _)| *laid != column);
            widths.push((column, width));
        });
    }
}

/// `row`, made anew when it becomes another one (another key).
fn one<R: Clone + PartialEq + 'static>(
    row: impl Fn() -> Option<R> + 'static,
    key: fn(&R) -> Rc<str>,
    made: impl Fn(ReadSignal<R>) -> View + 'static,
) -> AnyElement {
    each(
        move || row().into_iter().collect::<Vec<_>>(),
        key,
        move |row, _| made(row),
    )
}

impl<C: Copy + Hash + Eq + 'static, R: Clone + PartialEq + 'static> Columns<C, R> {
    /// What sizes the columns, to be placed where the table's width comes
    /// from, and the widths they come to.
    pub fn ruler(&self) -> (View, Widths<C>) {
        let widths = Widths(signal(Vec::new()));
        let all = self.clone();
        let cells = self.each(move |column| {
            let (rows, breadth, cell) = (all.rows, all.breadth, all.cell.clone());
            // The first of the widest.
            let widest = computed(move || {
                rows.with(|rows| {
                    let mut widest = None::<(f32, &R)>;
                    for row in rows.0.iter() {
                        let breadth = breadth(column, row)?;
                        if widest.is_none_or(|(most, _)| breadth > most) {
                            widest = Some((breadth, row));
                        }
                    }
                    widest.map(|(_, row)| row.clone())
                })
            });
            view()
                .h(px(0.0))
                .overflow_hidden()
                .flex_col()
                .on_layout(move |bounds: &Bounds<Points>| {
                    widths.set(column, bounds.size.width.0);
                })
                .child((all.title)(column))
                .child(one(
                    move || widest.get(),
                    all.key,
                    move |row| cell(column, row),
                ))
        });
        let template = self.template.clone();
        let ruler = view()
            .w_full()
            .h(px(0.0))
            .flex_none()
            .grid()
            .grid_template_columns(move || template())
            .invisible()
            .accessibility_elements_hidden(true)
            .child(cells);
        (ruler, widths)
    }

    /// What `made` makes of each column shown, in order. A column moved
    /// keeps its views.
    fn each(&self, made: impl Fn(C) -> View + 'static) -> AnyElement {
        each(
            self.columns,
            |column| *column,
            move |column, _| made(column.get_untracked()),
        )
    }

    /// The titles, side by side.
    pub fn titles(&self, widths: Widths<C>) -> View {
        let title = self.title.clone();
        let columns = self.columns;
        let moves = self.moved.clone().map(|Moved { movable, save }| {
            let places = move || {
                let columns = columns.get().into_iter();
                let laid = columns.map(|column| (column, widths.of(&column)));
                Places::of(laid.filter(|(column, _)| movable(*column)))
            };
            (movable, Moves::new(places, |_| 0.0, save))
        });
        view()
            .flex_none()
            .flex_row()
            .child(self.each(move |column| {
                let title = placed(title(column), column, widths);
                match &moves {
                    Some((movable, moves)) if movable(column) => {
                        moves.title(title, column, &Dragged::default())
                    }
                    _ => title,
                }
            }))
    }

    /// `row`'s cells, side by side.
    pub fn line(&self, row: ReadSignal<R>, widths: Widths<C>) -> View {
        let cell = self.cell.clone();
        view()
            .flex_row()
            .child(self.each(move |column| placed(cell(column, row), column, widths)))
    }
}

/// `cell` as wide as its `column`.
fn placed<C: Copy + PartialEq + 'static>(cell: View, column: C, widths: Widths<C>) -> View {
    cell.flex_none().w(move || px(widths.of(&column)))
}

/// What a table has over its titles, which then scroll with the rows.
pub(crate) struct Above {
    /// What sizes its parts, as wide as the rows are.
    pub ruler: View,
    pub parts: View,
}

/// Where a table opens ([`Fitted::opened_at`]): with the top of a row in the
/// middle of its height and a column in the middle of its width.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Start<C> {
    /// What the table is of: it goes to the row again when that is another.
    pub of: String,
    pub row: usize,
    /// Gone to once: how far sideways a table is stays as it is left.
    pub column: C,
}

/// A table as its view shows it.
pub(crate) struct Fitted<C: 'static, R: 'static> {
    /// The test id of its titles and rows.
    pub id: String,
    /// What its rows are called (`Positions`), and its scrollbar (`Scroll
    /// positions`).
    pub label: &'static str,
    pub scrollbar: &'static str,
    pub columns: Columns<C, R>,
    /// A row's test id, for a widget whose tests ask for one.
    pub row_id: Option<fn(&R) -> String>,
    /// Every row's height, and the titles', each with the line under it.
    pub row_height: f32,
    pub title_height: f32,
    /// What the rows' place says with no row to show; with something
    /// `below` them, what is always between the two, and hides itself.
    pub empty: View,
    pub above: Option<Above>,
    /// What scrolls under the rows.
    pub below: Option<View>,
    /// Whether the titles go while there is no row.
    pub untitled: bool,
}

impl<C: Copy + Hash + Eq + 'static, R: Clone + PartialEq + 'static> Fitted<C, R> {
    /// The table, which fills the room its widget's view leaves.
    pub fn view(self) -> View {
        self.made(None)
    }

    /// [`Self::view`], opened where `start` says once there are rows, and
    /// again each time it is of something else.
    pub fn opened_at(self, start: Memo<Option<Start<C>>>) -> View {
        self.made(Some(start))
    }

    fn made(self, start: Option<Memo<Option<Start<C>>>>) -> View {
        let Self {
            id,
            label,
            scrollbar,
            columns,
            row_id,
            row_height,
            title_height,
            empty,
            above,
            below,
            untitled,
        } = self;
        let (rows, key) = (columns.rows, columns.key);
        let list = element_ref();
        let vertical = RowScroll::new(list, row_height, move || rows.with(|rows| rows.0.len()));
        let first = Cell::new(true);
        effect(move || {
            rows.with(|_| ());
            if !first.replace(false) {
                vertical.keep_up(list);
            }
        });

        let (ruler, widths) = columns.ruler();
        // A press that starts on a row that shows in part must not move it
        // from under the pointer.
        let pressed = Rc::new(Cell::new(false));
        let row = {
            let (columns, pressed) = (columns.clone(), pressed.clone());
            move |at: Position| {
                let (columns, pressed) = (columns.clone(), pressed.clone());
                let line = move |row| {
                    let (whole, pressed) = (element_ref(), pressed.clone());
                    whole.on_focus_in(move || {
                        if !pressed.get() {
                            vertical.reveal(untracked(|| at.index()));
                        }
                    });
                    let line = columns.line(row, widths).element_ref(&whole);
                    match row_id {
                        Some(id) => line.test_id(&row.with_untracked(id)),
                        None => line,
                    }
                };
                view().child(one(
                    move || rows.with(|rows| rows.0.get(at.index()).cloned()),
                    key,
                    line,
                ))
            }
        };
        let lines = vertical
            .drive(nsh_core::element::list(
                move || rows.with(|rows| rows.0.len()),
                row,
            ))
            .key_at(move |at| rows.with(|rows| rows.0.get(at).map(key)))
            .estimated_item_size(px(row_height))
            .element_ref(&list)
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .label(label);
        let titles = columns.titles(widths).style_when(
            move || untitled && rows.with(|rows| rows.0.is_empty()),
            |s| s.hidden(),
        );
        let lines = match below {
            None => lines.empty(empty),
            Some(below) => lines.footer(
                view()
                    .flex_col()
                    .on_layout(move |bounds: &Bounds<Points>| {
                        vertical.footer(bounds.size.height.0);
                    })
                    .child(empty)
                    .child(below),
            ),
        };
        let viewport = signal(Size::new(px(0.0), px(0.0)));
        let sideways = element_ref();
        if let Some(start) = start {
            let shown = columns.columns;
            let at = Rc::new(Cell::new(None::<String>));
            effect(move || {
                let Some(Start { of, row, .. }) = start.get() else {
                    return;
                };
                let last = at.take();
                if last.as_ref() == Some(&of) || vertical.center(row) {
                    at.set(Some(of));
                } else {
                    at.set(last);
                }
            });
            let there = Cell::new(false);
            effect(move || {
                let room = viewport.get().width.0;
                let Some(Start { column, .. }) = start.get().filter(|_| !there.get()) else {
                    return;
                };
                let laid: Vec<(C, f32)> = shown.with(|shown| {
                    let laid = shown.iter().map(|column| (*column, widths.of(column)));
                    laid.collect()
                });
                if room <= 0.0 || laid.iter().any(|(_, width)| *width <= 0.0) {
                    return;
                }
                there.set(true);
                let places = Places::of(laid);
                let middle = places.left(column) + places.width(column) / 2.0;
                if middle > room / 2.0 {
                    sideways.scroll_to(point(px(middle - room / 2.0), px(0.0)), false);
                }
            });
        }
        // The rulers alone say how wide the table is: what is as wide as they
        // came to be lies over them, or it would hold them at that when the
        // pane narrows or the widest cell goes.
        let body = view()
            .relative()
            .flex_none()
            .min_w(move || px(viewport.get().width.0))
            .h(move || px(viewport.get().height.0))
            .flex_col()
            .on_touch(move |event: &TouchEvent| {
                pressed.set(matches!(event.phase, TouchPhase::Start | TouchPhase::Move));
            })
            .child(ruler);
        let content = view().absolute().inset_0().flex_col();
        let (body, top) = match above {
            None => {
                let content = content.test_id(&id).child(titles).child(lines);
                (body.child(content), title_height)
            }
            Some(above) => {
                let header = view()
                    .flex_col()
                    .on_layout(move |bounds: &Bounds<Points>| {
                        vertical.header(bounds.size.height.0);
                    })
                    .child(above.parts)
                    .child(titles);
                let lines = lines.test_id(&id).header(header);
                (body.child(above.ruler).child(content.child(lines)), 0.0)
            }
        };
        pane(body, sideways, viewport, vertical, scrollbar, top)
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::platform::{Idiom, Os};
    use nsh_engine::EngineConfig;
    use nsh_testing::{Headless, WAIT};

    use super::*;
    use crate::ui::{self, Tone};

    const HEIGHT: f32 = 30.0;

    /// A row numbered `id`, called `name`.
    #[derive(Clone, PartialEq)]
    struct Line {
        id: usize,
        name: String,
    }

    fn line(id: usize) -> Line {
        Line {
            id,
            name: format!("line {id}"),
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Of {
        Name,
        Note,
        Cancel,
    }

    /// A table of a thousand lines, each with a field and a control that
    /// cancels it, which says what was cancelled; and controls for what
    /// happens to the lines meanwhile.
    #[component]
    fn Listing() -> impl IntoElement {
        let lines = signal(Shared::new((0..1000).map(line).collect::<Vec<_>>()));
        let cancelled = signal(Vec::<usize>::new());
        // Whether pressing a control has a line arrive before it is let go.
        let hasty = signal(false);
        let next = Rc::new(Cell::new(1000));
        let arrive: Rc<dyn Fn()> = Rc::new(move || {
            let mut now = Vec::clone(&lines.get_untracked().0);
            now.insert(0, line(next.replace(next.get() + 1)));
            lines.set(Shared::new(now));
        });
        let change = move |change: fn(&mut Vec<Line>)| {
            let mut now = Vec::clone(&lines.get_untracked().0);
            change(&mut now);
            lines.set(Shared::new(now));
        };
        let presses = arrive.clone();
        let columns = Columns {
            columns: every(&[Of::Name, Of::Note, Of::Cancel]),
            moved: None,
            rows: computed(move || lines.get()),
            key: |line: &Line| line.id.to_string().into(),
            template: Rc::new(|| "minmax(max-content,2fr) minmax(max-content,1fr) 30px".to_owned()),
            title: Rc::new(|column| {
                view().h(px(HEIGHT)).test_id(match column {
                    Of::Name => "title-name",
                    Of::Note => "title-note",
                    Of::Cancel => "title-cancel",
                })
            }),
            cell: Rc::new(move |column, row: ReadSignal<Line>| {
                let id = row.with_untracked(|row| row.id);
                let cell = view().h(px(HEIGHT)).flex_row();
                match column {
                    Of::Name => cell
                        .test_id(&format!("name-{id}"))
                        .child(text(move || row.with(|row| row.name.clone()))),
                    Of::Note => cell.child(
                        ui::text_field(signal(String::new())).test_id(&format!("note-{id}")),
                    ),
                    Of::Cancel => {
                        let presses = presses.clone();
                        cell.child(
                            ui::button("×", Tone::Quiet)
                                .flex_1()
                                .test_id(&format!("cancel-{id}"))
                                .on_press_down(move || {
                                    if hasty.get_untracked() {
                                        presses();
                                    }
                                })
                                .on_press(move || cancelled.update(|all| all.push(id))),
                        )
                    }
                }
            }),
            breadth: |column, line| match column {
                Of::Name => Some(breadth(&line.name, 1.0)),
                Of::Note | Of::Cancel => None,
            },
        };
        let table = Fitted {
            id: "table".to_owned(),
            label: "Lines",
            scrollbar: "Scroll lines",
            columns,
            row_id: None,
            row_height: HEIGHT,
            title_height: HEIGHT,
            empty: view().child(text("No lines")),
            above: None,
            below: None,
            untitled: false,
        };
        let does = |name: &'static str, act: Rc<dyn Fn()>| {
            ui::button(name, Tone::Normal).on_press(move || act())
        };
        view().size_full().flex_col().child(table.view()).child(
            view()
                .h(px(HEIGHT))
                .flex_none()
                .flex_row()
                .child(does(
                    "rename",
                    Rc::new(move || {
                        change(|lines| {
                            let short = line(900).name;
                            let long = "a long name ".repeat(8);
                            let name = &mut lines[900].name;
                            *name = if *name == short { long } else { short };
                        })
                    }),
                ))
                .child(does("one arrives", arrive))
                .child(does(
                    "ten leave",
                    Rc::new(move || change(|lines| drop(lines.drain(..10)))),
                ))
                .child(does("all leave", Rc::new(move || change(Vec::clear))))
                .child(does(
                    "they arrive in haste",
                    Rc::new(move || hasty.set(true)),
                ))
                .child(text(move || format!("cancelled {:?}", cancelled.get()))),
        )
    }

    fn start() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Listing>());
        config.viewport = Size::new(px(800.0), px(700.0));
        config.environment.os = Os::Windows;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("line 0").unwrap();
        app
    }

    /// Where the view whose test id is `id` is, if it exists.
    fn found(app: &Headless, id: &str) -> Option<Bounds<Points>> {
        let nodes = app.screen().layout_nodes().into_iter();
        let mut named = nodes.filter(|node| node.test_id.as_deref() == Some(id));
        named.next().map(|node| node.bounds)
    }

    fn placed(app: &Headless, id: &str) -> Bounds<Points> {
        found(app, id).unwrap_or_else(|| panic!("{id} is there"))
    }

    /// Turns the wheel over the rows by `by`.
    fn wheel(app: &mut Headless, by: f32) {
        app.wheel("id:table", point(px(0.0), px(by))).unwrap();
        app.settle();
    }

    #[test]
    fn only_the_rows_near_the_viewport_exist_and_scrolling_shows_the_rest() {
        let mut app = start();
        let made = |app: &Headless| {
            let nodes = app.screen().layout_nodes().into_iter();
            let names = nodes.filter(|node| {
                let id = node.test_id.as_deref();
                id.is_some_and(|id| id.starts_with("cancel-"))
            });
            names.count()
        };
        assert!(made(&app) < 80, "{}", made(&app));
        assert!(found(&app, "name-999").is_none());

        wheel(&mut app, 1.0e6);
        app.wait_for("line 999").unwrap();
        assert!(made(&app) < 80, "{}", made(&app));
        // The last row ends where the pane does, under titles that stayed.
        let (table, last) = (placed(&app, "table"), placed(&app, "name-999"));
        let bottom = |of: Bounds<Points>| of.origin.y.0 + of.size.height.0;
        assert!(
            (bottom(last) - bottom(table)).abs() < 0.5,
            "{last:?} {table:?}"
        );
        assert_eq!(placed(&app, "title-name").origin.y, table.origin.y);

        app.press("all leave").unwrap();
        app.wait_for("No lines").unwrap();
    }

    #[test]
    fn the_columns_are_the_widest_cells_of_every_row_wherever_it_is_scrolled() {
        let mut app = start();
        let columns = |app: &Headless, row: usize| {
            let across = |id: &str| {
                let cell = placed(app, id);
                (cell.origin.x, cell.size.width)
            };
            let titles = ["title-name", "title-cancel"].map(across);
            // A row's cells are under their titles.
            let cells = [format!("name-{row}"), format!("cancel-{row}")];
            assert_eq!(cells.map(|id| across(&id)), titles);
            titles
        };
        let before = columns(&app, 0);
        wheel(&mut app, 1.0e6);
        app.wait_for("line 999").unwrap();
        assert_eq!(columns(&app, 999), before);
        // Together they are as wide as the pane.
        let (first, last) = (before[0], before[1]);
        assert!((last.0.0 + last.1.0 - first.0.0 - 800.0).abs() < 0.5);

        // They follow the pane as it narrows and widens.
        let whole = |app: &Headless| {
            let [first, last] = [0, 1].map(|at| columns(app, 999)[at]);
            last.0.0 + last.1.0 - first.0.0
        };
        let resize = |app: &mut Headless, width: f32| {
            app.set_viewport(Size::new(px(width), px(700.0))).unwrap();
            app.settle();
        };
        for width in [500.0, 1000.0, 500.0] {
            resize(&mut app, width);
            assert!((whole(&app) - width).abs() < 0.5, "{width}");
        }

        // A row that is not made has a say: one wider than the room it would
        // be given makes the table wider than the pane.
        let narrow = columns(&app, 999);
        app.press("rename").unwrap();
        app.settle();
        assert!(found(&app, "cancel-900").is_none());
        let wide = whole(&app);
        assert!(wide > 600.0, "{wide}");
        // A pane with room for all of it is filled, and one without scrolls.
        resize(&mut app, 1600.0);
        assert!((whole(&app) - 1600.0).abs() < 0.5);
        resize(&mut app, 500.0);
        assert!((whole(&app) - wide).abs() < 0.5);
        // The widest cell goes: the table is the pane's again.
        app.press("rename").unwrap();
        app.settle();
        assert_eq!(columns(&app, 999), narrow);
    }

    #[test]
    fn a_control_acts_on_its_own_row_whatever_arrives_above_it() {
        let mut app = start();
        // At the start, a line that arrives shows and moves the rest down.
        let was = placed(&app, "name-3").origin.y;
        app.press("one arrives").unwrap();
        app.wait_for("line 1000").unwrap();
        assert_eq!(placed(&app, "name-3").origin.y, was + px(HEIGHT));
        app.press("id:cancel-3").unwrap();
        app.wait_for("cancelled [3]").unwrap();

        // Scrolled, the lines in view stay where they are when others come
        // and go above them, and scrolling goes on from there.
        wheel(&mut app, 6_010.0);
        app.wait_for("line 205").unwrap();
        let was = placed(&app, "name-205").origin.y;
        app.press("one arrives").unwrap();
        app.settle();
        assert_eq!(placed(&app, "name-205").origin.y, was);
        app.press("ten leave").unwrap();
        app.settle();
        assert_eq!(placed(&app, "name-205").origin.y, was);
        wheel(&mut app, HEIGHT);
        assert_eq!(placed(&app, "name-205").origin.y, was - px(HEIGHT));

        // One that arrives while a control is held down: that control's row
        // is the one cancelled, not the one that took its place.
        app.press("they arrive in haste").unwrap();
        for (at, row) in [(6_010.0, 210), (-1.0e6, 12)] {
            if at < 0.0 {
                wheel(&mut app, at);
                app.wait_for(&format!("line {row}")).unwrap();
            }
            app.press(&format!("id:cancel-{row}")).unwrap();
            app.settle();
        }
        app.wait_for("cancelled [3, 210, 12]").unwrap();
    }

    #[test]
    fn what_is_typed_in_a_row_stays_with_it_as_rows_come_and_go() {
        let mut app = start();
        app.type_text("id:note-4", "mine").unwrap();
        for change in ["one arrives", "one arrives"] {
            app.press(change).unwrap();
            app.settle();
        }
        assert_eq!(app.screen().input_text("id:note-4"), Ok(Some("mine")));
        assert_eq!(app.screen().input_text("id:note-3"), Ok(Some("")));
    }

    #[test]
    fn the_keyboard_goes_through_every_row_and_brings_it_into_view() {
        let mut app = start();
        app.type_text("id:note-0", "").unwrap();
        // A row's field, then its control, then the next row's: forty rows
        // on, past what was made at first.
        for _ in 0..80 {
            app.press_key("tab").unwrap();
        }
        app.type_text("id:note-40", "").unwrap();
        app.settle();
        app.wait_for_within("line 40", WAIT).unwrap();
        let (table, row) = (placed(&app, "table"), placed(&app, "name-40"));
        let bottom = |of: Bounds<Points>| of.origin.y.0 + of.size.height.0;
        assert!(row.origin.y.0 >= table.origin.y.0 + HEIGHT - 0.5);
        assert!(bottom(row) <= bottom(table) + 0.5, "{row:?} {table:?}");
    }
}
