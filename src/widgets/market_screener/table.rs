//! The screener's view: a search field, the scopes' status lines, and the
//! table (titles that sort, move and resize their columns, then a
//! virtualized list of rows).
//!
//! Only the rows near the viewport exist. Each row's cells are made once
//! per column layout and bound to the row at their position, so scrolling
//! and new data rewrite text in place instead of making views; showing,
//! hiding or moving a column remakes the cells of the rows on screen, not
//! the list, which keeps its scroll position.
//!
//! A list binds every row near the viewport in one frame, so a row is kept
//! cheap to bind: each cell is one text, sized by its column, which is
//! typeset when its row changes but never measured (the exchange cell is
//! its logo or initials in a box). The table has one tooltip, made when it
//! shows: the cells only hear the pointer come and go, and the cell it
//! rests on says what its own tooltip would (its exact value, unit and
//! source), so binding a row writes no tooltip.
//!
//! Columns keep their widths in proportion as the table grows to fill the
//! pane, until the user sets a width: from then on the widths are as set
//! (the old app froze them at the first resize). A pane narrower than the
//! columns scrolls sideways, and the symbol column then stays at its left
//! edge: it is moved by the scroll offset natively (`scroll_value`), with
//! no engine work per frame, and NSH hit-tests it where it is drawn.
//!
//! The rows scroll vertically only as the table tells them to ([`scroll`]):
//! the list does not scroll natively, and the table has its own scrollbar
//! at the pane's right edge, outside the sideways scroll.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::{
    AccessibilityActionDef, AccessibilityValue, NodeId, TouchEvent, TouchPhase,
    element::Spawned,
    overlay::{HINT_DELAY, Placement},
    prelude::*,
};

use super::{
    columns::{self, Column, NumberCell, Tone},
    session::{Screener, Table, WatchKey},
    settings::{self, MAX_WIDTH, MIN_WIDTH, ScreenerSettings},
};
use crate::{
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared, bound_exchange_logo,
            choice::Choice,
            sends,
            table::columns::{Dragged, HOW_TO_MOVE, Moves, Places, undragged},
        },
    },
};

/// A row's height, and the title row's: the old app's Trade Stream density
/// plus half again.
const ROW_HEIGHT: f32 = 30.0;
/// Cells' side padding.
const CELL_PADDING: f32 = 8.0;
/// How the exchange column draws logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};
/// Panes narrower than this scroll the symbol column with the others (the
/// old app's container query): pinned, it would cover most of the table.
const PIN_MIN_WIDTH: f32 = 420.0;
/// Where the symbol column is "pinned" from when it is not: past any offset.
const NEVER: f32 = 1.0e7;
/// The resize grip at a title's trailing edge.
const GRIP: f32 = 6.0;
/// One step of resizing a column from an assistive technology.
const RESIZE_STEP: f32 = 10.0;
/// A watchlist row's × cell: square, as wide as the row is tall.
const REMOVE_WIDTH: f32 = ROW_HEIGHT;
/// The gap between the plus and "Add pair", and their side padding.
const ADD_GAP: f32 = 6.0;

/// What a watchlist's table has besides a screener's: its bar in place of
/// the search (the lists' tabs), strips under it, a × at the end of each
/// row that stops watching its market, and "Add pair" after the last row
/// (it opens the market picker).
pub(super) struct Editing {
    pub bar: View,
    pub notes: View,
    pub add: Rc<dyn Fn()>,
    pub remove: Rc<dyn Fn(WatchKey)>,
    /// The list shown: a new one starts at the top.
    pub list: Memo<usize>,
}

/// The columns shown and where each is, as laid out.
#[derive(Clone, Debug, Default, PartialEq)]
struct Geometry {
    places: Places<Column>,
    total: f32,
}

impl Geometry {
    /// `visible` side by side, each `width_of` wide, all grown in
    /// proportion to `fill` when that is wider.
    fn lay_out(visible: &[Column], width_of: impl Fn(Column) -> f32, fill: Option<f32>) -> Self {
        let widths = visible.iter().map(|&column| (column, width_of(column)));
        let natural: f32 = widths.clone().map(|(_, width)| width).sum();
        let scale = match fill {
            Some(fill) if natural > 0.0 && fill > natural => fill / natural,
            _ => 1.0,
        };
        Self {
            places: Places::of(widths.map(|(column, width)| (column, width * scale))),
            total: natural * scale,
        }
    }

    fn width(&self, column: Column) -> f32 {
        self.places.width(column)
    }

    fn left(&self, column: Column) -> f32 {
        self.places.left(column)
    }

    /// Every column's width as laid out.
    fn widths(&self) -> Vec<(Column, f32)> {
        let places = self.places.0.iter();
        places.map(|&(column, _, width)| (column, width)).collect()
    }
}

/// What the table's parts share about its columns. Everything here is
/// view-only: a drag changes the settings once, when it ends.
#[derive(Clone, Copy)]
struct Columns {
    /// The columns shown, in order.
    visible: Memo<Vec<Column>>,
    geometry: Memo<Geometry>,
    /// The widths while a divider is dragged.
    preview: Signal<Option<Vec<(Column, f32)>>>,
    /// The table's horizontal scroll offset, as last reported.
    offset: Signal<f32>,
    /// Where the symbol column starts staying put (its left edge), or
    /// [`NEVER`].
    pin_from: Memo<f32>,
    /// How far the symbol column is moved right to stay at the left edge:
    /// the scroll offset past `pin_from`, natively.
    pin: AnimatedNode,
    /// The width of the cells after the columns (a watchlist's ×), or 0.
    trailing: f32,
}

impl Columns {
    /// How far `column` is moved right of its place right now.
    fn shift(&self, column: Column) -> f32 {
        if column != Column::Symbol {
            return 0.0;
        }
        (self.offset.get_untracked() - self.pin_from.get_untracked()).max(0.0)
    }
}

pub(super) fn table_view(
    screener: Rc<Screener>,
    tab: TabContext<ScreenerSettings>,
    editing: Option<Editing>,
) -> View {
    let list = element_ref();
    let table = screener.table;
    let saved = tab.settings;
    let vertical = RowScroll::new(list, ROW_HEIGHT, move || {
        table.with(|table| table.0.order.len())
    });

    let (search, notes, add, remove) = match editing {
        None => (
            ui::text_field(screener.search)
                .placeholder("Search markets…")
                .label("Search markets")
                .on_change(move |_: &str| vertical.to(0.0))
                .flex_none()
                .w_full()
                .border_b_1()
                .border_color(theme::BORDER)
                .into_element(),
            None,
            None,
            None,
        ),
        Some(Editing {
            bar,
            notes,
            add,
            remove,
            list,
        }) => {
            let first = Cell::new(true);
            effect(move || {
                list.with(|_| ());
                if !first.replace(false) {
                    vertical.to(0.0);
                }
            });
            (bar.into_element(), Some(notes), Some(add), Some(remove))
        }
    };
    let trailing = if remove.is_some() { REMOVE_WIDTH } else { 0.0 };

    // The pane's size, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let preview = signal(None::<Vec<(Column, f32)>>);
    let visible = settings::ARRANGING.columns(&tab);
    let geometry = computed(move || {
        let width = viewport.get().width.0;
        preview.with(|preview| {
            saved.with(|settings| {
                let width_of = |column: Column| {
                    preview
                        .as_ref()
                        .and_then(|preview| preview.iter().find(|(c, _)| *c == column))
                        .map(|&(_, width)| width)
                        .or_else(|| settings.width(column))
                        .unwrap_or_else(|| column.width())
                };
                let fill = (preview.is_none() && !settings.sized()).then_some(width - trailing);
                visible.with(|visible| Geometry::lay_out(visible, width_of, fill))
            })
        })
    });
    let pin_from = computed(move || {
        if viewport.get().width.0 < PIN_MIN_WIDTH {
            NEVER
        } else {
            geometry.with(|geometry| geometry.left(Column::Symbol))
        }
    });
    let scrolled = animated_value(0.0);
    let pinned_at = animated_value(NEVER);
    effect(move || pinned_at.set(pin_from.get()));
    let layout = Columns {
        visible,
        geometry,
        preview,
        offset: signal(0.0),
        pin_from,
        pin: scrolled
            .sub(&pinned_at)
            .interpolate(&[0.0, NEVER], &[0.0, NEVER]),
        trailing,
    };

    // A new choice of scope, products or classes starts at the top, as a new search does.
    let demand = computed(move || {
        saved.with(|s| {
            let classes = s.classes().map(<[_]>::to_vec);
            (s.products(), classes, s.scope().map(str::to_owned))
        })
    });
    let first = Cell::new(true);
    effect(move || {
        demand.with(|_| ());
        if !first.replace(false) {
            vertical.to(0.0);
        }
    });

    let tips = Tips::new();
    // Remade cells hear no leaving: their tooltip goes with them.
    {
        let tips = tips.clone();
        effect(move || {
            visible.with(|_| ());
            tips.hide();
        });
    }

    let body = view()
        .w(move || {
            px(viewport
                .get()
                .width
                .0
                .max(geometry.with(|g| g.total) + trailing))
        })
        .h(move || px(viewport.get().height.0))
        .flex_col()
        .child(header(screener.clone(), tab.clone(), layout, vertical));
    let lines = rows(
        layout,
        list,
        vertical,
        screener.clone(),
        tab.clone(),
        tips.clone(),
        remove,
    )
    .min_h(px(0.0));
    let fitted = add.is_some();
    // A watchlist's rows are as tall as they are, up to the room left
    // above "Add pair", which follows the last of them.
    let body = match add {
        None => body.child(lines.flex_1()),
        Some(add) => body
            .child(
                lines
                    .h(move || {
                        let count = table.with(|table| table.0.order.len()).max(1);
                        px(count as f32 * ROW_HEIGHT)
                    })
                    .flex_shrink(1.0),
            )
            .child(add_pair(add, viewport, *scrolled.node())),
    };
    let body = body.child(tips.tooltip(table));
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
        .child(
            scroll()
                .horizontal()
                .absolute()
                .inset_0()
                .scroll_value(&scrolled)
                .on_scroll(move |event: &ScrollEvent| layout.offset.set(event.offset.x.0))
                .child(body),
        )
        // Beside the rows, at the pane's edge whatever the sideways scroll.
        .child(
            vertical
                .scrollbar("Scroll markets")
                .absolute()
                .top(px(ROW_HEIGHT))
                .bottom(px(if fitted { ROW_HEIGHT } else { 0.0 }))
                .right(px(0.0)),
        );

    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(11.0))
        .child(search)
        .children(notes)
        .child(status(screener, tab))
        .child(area)
}

/// "Add pair", after a watchlist's last row: as wide as the pane, and kept
/// in it while the columns scroll sideways (moved by the scroll offset,
/// `scrolled`, natively, as the pinned symbol column is). It opens the
/// market picker.
fn add_pair(add: Rc<dyn Fn()>, viewport: Signal<Size<Points>>, scrolled: AnimatedNode) -> View {
    view()
        .h(px(ROW_HEIGHT))
        .w(move || px(viewport.get().width.0))
        .flex_none()
        .bind_translate_x(&scrolled)
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(ADD_GAP))
        .px(px(ADD_GAP))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label("Add pair")
        .test_id("watchlist-add-pair")
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)).text_color(theme::TEXT))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || add())
        .child(
            svg(nsh_core::element::ImageSrc::svg_markup(include_str!(
                "../../../assets/icons/plus.svg"
            )))
            .size(px(14.0)),
        )
        .child(text("Add pair").number_of_lines(1))
}

/// A small bordered button in a status line.
fn line_button(label: &'static str, on_press: impl Fn() + 'static) -> View {
    view()
        .px(px(6.0))
        .border_1()
        .border_color(theme::BORDER)
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Button)
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .on_press(on_press)
        .child(text(label))
}

/// Discovery's state, a saved scope no longer offered, the markets hidden
/// for want of a class, and each scope's report, one line each, above the table.
fn status(screener: Rc<Screener>, tab: TabContext<ScreenerSettings>) -> View {
    let discovery = screener.discovery();
    let table = screener.table;
    let discovering = computed(move || discovery.with(|state| state.is_loading()));
    let failure = computed(move || {
        discovery.with(|state| state.error.as_ref().map(|error| error.message.clone()))
    });
    let unknown = {
        let screener = screener.clone();
        computed(move || screener.scope_unknown())
    };
    let messages = computed(move || table.with(|table| table.0.data.universe.messages.clone()));
    let unfiled = computed(move || table.with(|table| table.0.unfiled()));
    let line = |content: View| {
        content
            .flex_none()
            .px(px(CELL_PADDING))
            .py(px(3.0))
            .text_size(px(10.0))
    };
    let retry = screener.clone();
    let saved = tab.settings;
    view()
        .flex_none()
        .flex_col()
        .child(
            line(view().text_color(theme::TEXT_MUTED))
                .style_when(move || !discovering.get(), |s| s.hidden())
                .child(text("Discovering statistics…")),
        )
        .child(
            line(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(theme::DANGER),
            )
            .style_when(move || failure.with(Option::is_none), |s| s.hidden())
            .role(AccessibilityRole::Alert)
            .child(text(move || failure.get().unwrap_or_default()))
            .child(line_button("Retry discovery", move || {
                retry.retry_discovery()
            })),
        )
        .child(
            line(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(theme::TEXT_MUTED),
            )
            .style_when(move || !unknown.get(), |s| s.hidden())
            .child(text("This saved scope is no longer advertised."))
            .child(line_button("Show all exchanges", move || {
                tab.save(&saved.get_untracked().with_scope(None))
            })),
        )
        .child(
            line(view().text_color(theme::TEXT_MUTED))
                .test_id("screener-unfiled")
                .style_when(move || unfiled.with(Option::is_none), |s| s.hidden())
                .child(text(move || unfiled.get().unwrap_or_default())),
        )
        .child(dynamic(move || {
            messages.with(|messages| {
                messages
                    .iter()
                    .map(|message| {
                        line(view().text_color(theme::DANGER)).child(text(message.clone()))
                    })
                    .collect::<Vec<_>>()
            })
        }))
}

/// A title's box: `column`'s laid-out width, with a divider on its trailing
/// edge unless it is the last column (the rows' cells are texts sized the
/// same way, [`cell_text`]). The symbol column's stays at the table's left
/// edge while the table scrolls past it, above the titles it passes over
/// (its background is what hides them).
fn title_box(column: Column, layout: Columns) -> View {
    let geometry = layout.geometry;
    let last = move || {
        let visible = layout.visible;
        visible.with(|visible| visible.last() == Some(&column))
    };
    let cell = view()
        .h_full()
        .w(move || px(geometry.with(|g| g.width(column))))
        .flex_none()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .overflow_hidden()
        .px(px(if column == Column::Exchange {
            4.0
        } else {
            CELL_PADDING
        }))
        .border_color(theme::BORDER);
    let cell = cell.style_when(move || !last(), |s| s.border_r_1());
    let cell = match column {
        Column::Exchange => cell.justify_center(),
        _ if column.numeric() => cell.justify_end(),
        _ => cell,
    };
    if column == Column::Symbol {
        cell.bind_translate_x(&layout.pin)
            .z_index(1)
            .bg(theme::SURFACE)
    } else {
        cell
    }
}

/// The title row: each title sorts by its column, moves it when dragged
/// sideways, and resizes it from its trailing edge.
fn header(
    screener: Rc<Screener>,
    tab: TabContext<ScreenerSettings>,
    layout: Columns,
    vertical: RowScroll,
) -> View {
    let moves = Moves::new(
        move || layout.geometry.with(|geometry| geometry.places.clone()),
        move |column| layout.shift(column),
        settings::ARRANGING.mover(&tab),
    );
    view()
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(each(
            layout.visible,
            |column| *column,
            move |column, _| {
                let column = column.get_untracked();
                title(
                    column,
                    screener.clone(),
                    tab.clone(),
                    layout,
                    &moves,
                    vertical,
                )
            },
        ))
        // Over a watchlist's × column.
        .children((layout.trailing > 0.0).then(|| {
            view()
                .h_full()
                .w(px(layout.trailing))
                .flex_none()
                .border_l_1()
                .border_color(theme::BORDER)
        }))
}

/// One title.
fn title(
    column: Column,
    screener: Rc<Screener>,
    tab: TabContext<ScreenerSettings>,
    layout: Columns,
    moves: &Moves<Column>,
    vertical: RowScroll,
) -> View {
    let current = {
        let screener = screener.clone();
        move || screener.current_sort()
    };
    let label = {
        let current = current.clone();
        move || {
            let sort = current();
            match (sort.column == column, sort.descending) {
                (false, _) => column.label().to_owned(),
                (true, false) => format!("{} ↑", column.label()),
                (true, true) => format!("{} ↓", column.label()),
            }
        }
    };
    let state = move || {
        let sort = current();
        match (sort.column == column, sort.descending) {
            (false, _) => "",
            (true, false) => "sorted ascending",
            (true, true) => "sorted descending",
        }
        .to_owned()
    };
    // A press that ends a drag (of this title, or of its grip) does not sort.
    let dragged = Dragged::default();
    let tip = if column.denominated() {
        format!(
            "{} · native units depend on market family; see cell tooltip. Click to sort. {HOW_TO_MOVE}",
            column.name()
        )
    } else {
        format!(
            "{}. Click to sort. {HOW_TO_MOVE}",
            column.explained().unwrap_or(column.name())
        )
    };
    let sort_by = move || {
        let next = untracked(|| screener.current_sort()).pressed(column);
        screener.sort.set(Some(next));
        vertical.to(0.0);
    };
    let grip = grip(column, tab, layout, dragged.clone());
    let title = title_box(column, layout)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .letter_spacing(px(0.3))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label(format!("Sort by {}", column.name()))
        .hint(state)
        .tooltip(ui::hint(move || tip.clone()))
        .hover(|s| s.bg(theme::ACCENT.opacity(0.08)))
        .active(|s| s.bg(theme::ACCENT.opacity(0.16)))
        .child(
            text(label)
                .number_of_lines(1)
                .pointer_events(PointerEvents::None),
        );
    let title = moves.title(title, column, &dragged).child(grip);
    undragged(title, &dragged, sort_by)
}

/// `widths` with `column`'s grown by `by` (within the limits).
fn resized(widths: &[(Column, f32)], column: Column, by: f32) -> Vec<(Column, f32)> {
    widths
        .iter()
        .map(|&(shown, width)| {
            if shown == column {
                (shown, settings::clamped(width + by))
            } else {
                (shown, width)
            }
        })
        .collect()
}

/// Saves `widths` over the widths already set (those of hidden columns
/// stay).
fn save_widths(tab: &TabContext<ScreenerSettings>, widths: &[(Column, f32)]) {
    let settings = tab.settings.get_untracked();
    let next = settings.with_widths(settings.widths().chain(widths.iter().copied()));
    tab.save(&next);
}

/// The grip on a title's trailing edge that resizes its column. The first
/// resize keeps every shown column at the width it has then, so the table
/// stops growing to fill the pane (the old app's behavior).
fn grip(
    column: Column,
    tab: TabContext<ScreenerSettings>,
    layout: Columns,
    dragging: Dragged,
) -> View {
    // The widths when the drag began.
    let start = Rc::new(std::cell::RefCell::new(None::<Vec<(Column, f32)>>));
    let preview = layout.preview;
    let geometry = layout.geometry;
    let on_action = {
        let tab = tab.clone();
        move |name: &str| {
            let by = match name {
                "increment" => RESIZE_STEP,
                "decrement" => -RESIZE_STEP,
                _ => return,
            };
            let widths = geometry.with_untracked(Geometry::widths);
            save_widths(&tab, &resized(&widths, column, by));
        }
    };
    let (grant_start, move_start, release_start, end_start) =
        (start.clone(), start.clone(), start.clone(), start);
    view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .right(px(0.0))
        .w(px(GRIP))
        .cursor(Cursor::ColResize)
        .role(AccessibilityRole::Adjustable)
        .label(format!("Resize {} column", column.name()))
        .accessibility_value(move || {
            Some(AccessibilityValue {
                min: Some(MIN_WIDTH),
                max: Some(MAX_WIDTH),
                now: Some(geometry.with(|g| g.width(column)).round()),
                ..Default::default()
            })
        })
        .accessibility_actions(vec![
            AccessibilityActionDef {
                name: "increment".into(),
                label: None,
            },
            AccessibilityActionDef {
                name: "decrement".into(),
                label: None,
            },
        ])
        .on_accessibility_action(on_action)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.35)))
        .claim_touches(TouchClaim::on_start())
        .keep_touches(true)
        .on_responder_grant(move |_: &ResponderEvent| {
            dragging.set(true);
            let widths = geometry.with_untracked(Geometry::widths);
            preview.set(Some(widths.clone()));
            *grant_start.borrow_mut() = Some(widths);
        })
        .on_responder_move(move |event: &ResponderEvent| {
            let start = move_start.borrow();
            let Some(widths) = start.as_ref() else {
                return;
            };
            preview.set(Some(resized(widths, column, event.gesture.delta.x.0)));
        })
        .on_responder_release(move |event: &ResponderEvent| {
            let Some(widths) = release_start.borrow_mut().take() else {
                return;
            };
            let by = event.gesture.delta.x.0;
            batch(|| {
                if by != 0.0 {
                    save_widths(&tab, &resized(&widths, column, by));
                }
                preview.set(None);
            });
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            end_start.borrow_mut().take();
            preview.set(None);
        })
}

/// The rows, virtualized. They scroll vertically only as `vertical` says
/// (the wheel over them sets it); sideways, with the table.
fn rows(
    layout: Columns,
    list: ElementRef,
    vertical: RowScroll,
    screener: Rc<Screener>,
    tab: TabContext<ScreenerSettings>,
    tips: Tips,
    remove: Option<Rc<dyn Fn(WatchKey)>>,
) -> List {
    let (discovery, table) = (screener.discovery(), screener.table);
    let (saved, watched, search) = (screener.settings, screener.watched, screener.search);
    let empty = move || {
        let discovering = discovery.with(|state| state.is_loading());
        let (none_shown, unclassed, some) = saved.with(|s| {
            let classes = s.classes();
            (
                s.products().is_empty(),
                classes == Some(&[]),
                classes.is_some(),
            )
        });
        let unwatched = watched.is_some_and(|watched| watched.with(Vec::is_empty));
        let searching = search.with(|search| !search.trim().is_empty());
        table.with(|table| {
            let universe = &table.0.data.universe;
            if unwatched {
                "No pairs in this list yet."
            } else if none_shown {
                "No products selected in settings."
            } else if unclassed && watched.is_none() {
                "No classes selected in settings."
            } else if discovering || universe.waiting {
                "Waiting for statistics; sources load independently…"
            } else if watched.is_some() && !searching {
                "No statistics for the watched markets."
            } else if !universe.answered {
                "No supported product scopes."
            } else if some && !searching {
                "No markets of the classes selected in settings."
            } else {
                "No markets match your search."
            }
        })
    };
    let pressed = tips.clone();
    vertical
        .drive(nsh_core::element::list(
            move || table.with(|table| table.0.order.len()),
            move |at: Position| row(&screener, &tab, layout, at, tips.clone(), remove.clone()),
        ))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .label("Market statistics")
        // A press anywhere in the rows hides the tooltip, as a press hides an
        // element's; it shows again once the pointer comes over a cell.
        .on_touch(move |event: &TouchEvent| {
            if event.phase == TouchPhase::Start {
                pressed.hide();
            }
        })
        .empty(
            view()
                .p(px(CELL_PADDING))
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Text)
                .child(text(move || empty().to_owned())),
        )
}

/// One row: its cells, bound to the market at its position, made again
/// when the columns shown change, then a watchlist's ×. A press on the cells
/// sends the market to the link color.
fn row(
    screener: &Rc<Screener>,
    tab: &TabContext<ScreenerSettings>,
    layout: Columns,
    at: Position,
    tips: Tips,
    remove: Option<Rc<dyn Fn(WatchKey)>>,
) -> View {
    let table = screener.table;
    let cells = view().h_full().flex_1().flex_row().child(dynamic(move || {
        let visible = layout.visible.get();
        let count = visible.len();
        visible
            .into_iter()
            .enumerate()
            .map(|(index, column)| {
                let last = index + 1 == count;
                match column {
                    Column::Exchange => exchange_cell(table, layout, at, last, &tips),
                    _ if column.numeric() => {
                        number_cell(table, layout, column, at, last, &tips).into_element()
                    }
                    _ => text_cell(table, layout, column, at, last, &tips).into_element(),
                }
            })
            .collect::<Vec<_>>()
    }));
    let screener = screener.clone();
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(sends(cells, Ground::Rows, tab, move || {
            screener.market(at.index())
        }))
        .children(remove.map(|remove| remove_cell(table, at, remove)))
}

/// A watchlist row's ×: stops watching the market at its position.
fn remove_cell(table: Memo<Shared<Table>>, at: Position, remove: Rc<dyn Fn(WatchKey)>) -> View {
    let label = move || {
        table.with(|table| {
            let table = &table.0;
            table.row(at.index()).map_or_else(String::new, |row| {
                let market = table.data.universe.market(row);
                format!(
                    "Remove {} {} from the watchlist",
                    market.exchange, market.symbol
                )
            })
        })
    };
    ui::button("×", ui::Tone::Quiet)
        .w(px(REMOVE_WIDTH))
        .flex_none()
        .justify_center()
        .border_l_1()
        .border_color(theme::BORDER)
        .label(label)
        .on_press(move || {
            if let Some(key) = table.with_untracked(|table| table.0.key(at.index())) {
                remove(key);
            }
        })
}

/// A row's cell as one text showing `content`: `column`'s laid-out width
/// and the row's height, with a divider on its trailing edge unless it is
/// the last column. Sized by its style, it is never measured: binding it
/// to another row only typesets it. The symbol column's stays at the
/// table's left edge while the table scrolls past it, above the cells it
/// passes over (its background is what hides them).
fn cell_text(
    column: Column,
    last: bool,
    layout: Columns,
    content: impl Fn() -> String + 'static,
) -> Text {
    let geometry = layout.geometry;
    let cell = text(content)
        .w(move || px(geometry.with(|g| g.width(column))))
        .h_full()
        .flex_none()
        .px(px(CELL_PADDING))
        .number_of_lines(1)
        // A cell is as tall as its row.
        .inline_style(ui::middle())
        .border_color(theme::BORDER);
    let cell = if last { cell } else { cell.border_r_1() };
    let cell = if column.numeric() {
        cell.text_right().tabular_nums()
    } else {
        cell
    };
    if column == Column::Symbol {
        cell.bind_translate_x(&layout.pin)
            .z_index(1)
            .bg(theme::BACKGROUND)
    } else {
        cell
    }
}

/// The exchange's logo (or its initials), named for screen readers and
/// in the tooltip by its scope (`Bybit · Linear perpetuals`). Rows show
/// other exchanges as they are bound, so both stay and one is hidden.
fn exchange_cell(
    table: Memo<Shared<Table>>,
    layout: Columns,
    at: Position,
    last: bool,
    tips: &Tips,
) -> AnyElement {
    let shown = computed(move || {
        table.with(|table| {
            let table = &table.0;
            table.row(at.index()).map(|row| {
                let feed = table.data.universe.feed(row);
                (feed.scope.exchange.clone(), feed.label.clone())
            })
        })
    });
    let exchange = move || shown.with(|shown| shown.as_ref().map(|(id, _)| id.clone()));
    let label = move || shown.with(|shown| shown.as_ref().map(|(_, label)| label.clone()));
    let (logo, initials) = bound_exchange_logo(exchange, LOGO);
    let geometry = layout.geometry;
    let cell = view()
        .h_full()
        .w(move || px(geometry.with(|g| g.width(Column::Exchange))))
        .flex_none()
        .flex_row()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .px(px(4.0))
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Image)
        .label(move || label().unwrap_or_default())
        .child(logo)
        .child(initials);
    let cell = if last { cell } else { cell.border_r_1() };
    tips.watch(cell, Column::Exchange, at).into_element()
}

/// A text column's cell: the symbol (with its market id in the tooltip),
/// the quote asset, the family, the class (which says in its tooltip why it
/// is not known).
fn text_cell(
    table: Memo<Shared<Table>>,
    layout: Columns,
    column: Column,
    at: Position,
    last: bool,
    tips: &Tips,
) -> Text {
    let value = move || {
        table.with(|table| {
            let table = &table.0;
            table
                .row(at.index())
                .map(|row| {
                    let said = columns::text_of(&table.data.universe, row, column);
                    let missing = said.is_empty() && column == Column::Class;
                    if missing { "-" } else { said }.to_owned()
                })
                .unwrap_or_default()
        })
    };
    let cell = cell_text(column, last, layout, value);
    match column {
        Column::Symbol => tips.watch(
            cell.font_weight(FontWeight::MEDIUM).text_color(theme::TEXT),
            column,
            at,
        ),
        Column::Class => tips.watch(cell.text_color(theme::TEXT), column, at),
        Column::Quote => cell.text_size(px(10.0)).text_color(theme::TEXT_MUTED),
        _ => cell.text_color(theme::TEXT),
    }
}

/// A number cell: the value (green or red for funding), a small `%` after
/// a funding rate, and a badge when the value is stale, all in one text;
/// the tooltip says the exact value, its unit, and where it came from.
fn number_cell(
    table: Memo<Shared<Table>>,
    layout: Columns,
    column: Column,
    at: Position,
    last: bool,
    tips: &Tips,
) -> Text {
    let shown = computed(move || {
        table.with(|table| {
            let table = &table.0;
            table.row(at.index()).map_or(NumberCell::BLANK, |row| {
                columns::number_cell(&table.data, row, column)
            })
        })
    });
    let tone = move || match shown.with(|cell| cell.tone) {
        Tone::Plain => theme::TEXT.get(),
        Tone::Positive => theme::POSITIVE.get(),
        Tone::Negative => theme::NEGATIVE.get(),
    };
    // Spans of the one text, laid out with it: empty while they show
    // nothing, so they take no room. The badge's gap is an en space at its
    // size (4.5pt).
    let stale = text(move || {
        if shown.with(|cell| cell.stale) {
            "\u{2002}STALE"
        } else {
            ""
        }
    })
    .text_size(px(9.0))
    .font_weight(FontWeight::MEDIUM)
    .letter_spacing(px(0.3))
    .text_color(theme::WARNING);
    let cell = cell_text(column, last, layout, move || {
        shown.with(|cell| cell.text.clone())
    })
    .text_color(tone);
    // Only funding columns have the `%`.
    let cell = if column.percent() {
        cell.child(
            text(move || {
                if shown.with(|cell| cell.percent) {
                    "%"
                } else {
                    ""
                }
            })
            .text_size(px(10.0)),
        )
    } else {
        cell
    };
    tips.watch(cell.child(stale), column, at)
}

/// The cell the pointer rests on, for the table's tooltip.
#[derive(Clone, Copy)]
struct Tip {
    column: Column,
    at: Position,
    /// The cell, which the tooltip is placed against.
    cell: ElementRef,
}

/// A [`Tip`] that showed, told apart from the others by when it did.
#[derive(Clone, Copy)]
struct Shown {
    serial: u64,
    tip: Tip,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial
    }
}

/// What the table's tooltip follows.
struct TipState {
    /// The tooltip showing, if one is.
    shown: Signal<Option<Shown>>,
    /// The pointer's wait on a cell before its tooltip shows.
    waiting: RefCell<Option<Spawned<()>>>,
    /// The cell the pointer is on.
    over: Cell<Option<NodeId>>,
    serial: Cell<u64>,
    /// The table's owner, which the waits run under.
    owner: Owner,
}

/// The table's one tooltip, which shows what a cell's own would: the
/// pointer resting on a cell for the desktops' hint delay shows it above
/// the cell, until the pointer leaves the cell or presses, or Escape. Only
/// the cells that have something to say hear the pointer
/// ([`Tips::watch`]); a listener adds no view, and the tooltip's view and
/// text are made only while it shows.
#[derive(Clone)]
struct Tips(Rc<TipState>);

impl Tips {
    fn new() -> Self {
        Self(Rc::new(TipState {
            shown: signal(None),
            waiting: RefCell::new(None),
            over: Cell::new(None),
            serial: Cell::new(0),
            owner: Owner::current(),
        }))
    }

    /// Makes `cell` show the tooltip of `column` for the row at `at`.
    fn watch<E: Interactive>(&self, cell: E, column: Column, at: Position) -> E {
        let anchor = element_ref();
        let (enter, leave) = (self.clone(), self.clone());
        cell.element_ref(&anchor)
            .on_mouse_enter(move |_: &MouseEvent| {
                enter.enter(Tip {
                    column,
                    at,
                    cell: anchor,
                })
            })
            .on_mouse_leave(move |_: &MouseEvent| {
                if leave.0.over.get() == anchor.node() {
                    leave.hide();
                }
            })
    }

    /// The pointer came over a cell: its tooltip shows once it rests there.
    fn enter(&self, tip: Tip) {
        self.hide();
        let state = &self.0;
        state.over.set(tip.cell.node());
        let serial = state.serial.get() + 1;
        state.serial.set(serial);
        let shown = state.shown;
        let wait = state.owner.run(|| {
            spawn(async move {
                timer(HINT_DELAY).await;
                shown.set(Some(Shown { serial, tip }));
            })
        });
        *state.waiting.borrow_mut() = Some(wait);
    }

    /// Hides the tooltip, and stops waiting to show one.
    fn hide(&self) {
        let state = &self.0;
        state.over.set(None);
        let wait = state.waiting.borrow_mut().take();
        if let Some(wait) = wait {
            wait.cancel();
        }
        if state.shown.with_untracked(Option::is_some) {
            state.shown.set(None);
        }
    }

    /// The tooltip, while one shows: an overlay above its cell, which says
    /// what [`columns::tooltip`] does for the row the cell shows now.
    fn tooltip(&self, table: Memo<Shared<Table>>) -> impl IntoElement + use<> {
        let shown = self.0.shown;
        let tips = self.clone();
        dynamic(move || {
            let Shown { tip, .. } = shown.get()?;
            // A cell no longer there has no tooltip.
            tip.cell.node()?;
            let says = move || {
                table.with(|table| {
                    let table = &table.0;
                    table
                        .row(tip.at.index())
                        .map(|row| columns::tooltip(&table.data, row, tip.column))
                        .unwrap_or_default()
                })
            };
            let cancel = tips.clone();
            Some(
                overlay()
                    .anchor(&tip.cell)
                    .placement(Placement::Top)
                    .offset(px(4.0))
                    .margin(px(4.0))
                    .pointer_events(PointerEvents::None)
                    .on_cancel(move || cancel.hide())
                    .child(ui::hint(says)),
            )
        })
    }
}
