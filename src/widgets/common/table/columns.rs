//! Which columns a table shows and in what order, as its widget's settings
//! save it, and the titles that change it:
//!
//! - [`ColumnOrder`] (`columnOrder`): every column's place, hidden ones
//!   included, so showing one again puts it back where it was. A column a
//!   saved order does not know (it is newer) goes after the one it follows
//!   by default;
//! - [`ColumnChoice`] (`columns`): the columns shown, of those that can be
//!   hidden ([`Arranged`]). A widget with a switch per column has its own;
//! - [`Moves`]: a title dragged sideways goes to the half of the title it is
//!   dropped on, with a bar where that is; the title with the keyboard's
//!   focus goes a place at a time with Shift and an arrow, and an assistive
//!   technology has an action for each way. The settings change once, when
//!   the title is there.
//!
//! A widget's settings hold the parts it needs with `#[serde(flatten)]`,
//! left out while they are the default, and it says where in an
//! [`Arranging`], which the tables here take.

use std::{cell::Cell, rc::Rc};

use nsh_core::{
    AccessibilityActionDef, PanActivation,
    element::{KeyOptions, on_key_with},
    keymap::When,
    prelude::*,
};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::{
    theme, ui,
    widgets::{TabContext, common::choice::Choice, host::KindSettings},
};

/// How far a title is dragged sideways before it moves its column instead
/// of being pressed, and how far up or down gives it up.
const SLOP: f32 = 6.0;
const GIVE_UP: f32 = 30.0;
/// The bar where a dragged title would go.
const DROP_BAR: f32 = 3.0;
/// What a title says of how to move it.
pub(crate) const HOW_TO_MOVE: &str = "Drag, or Shift + ← →, to move.";

/// A column whose place settings save: [`Choice::ALL`] is every one of them
/// in the order they start in. A table may have others besides (a row's ×),
/// which keep their place.
pub(crate) trait Arranged: Choice {
    /// Whether it always shows: nothing hides it.
    fn always(self) -> bool {
        false
    }

    /// Whether it shows until it is hidden.
    fn starts(self) -> bool {
        true
    }
}

fn save<C: Choice, S: Serializer>(columns: &Option<Vec<C>>, to: S) -> Result<S::Ok, S::Error> {
    to.collect_seq(columns.iter().flatten().map(|column| column.id()))
}

/// The columns `saved` names as `name`, each once, if it is a list.
fn named<C: Choice>(saved: &Map<String, Value>, name: &str) -> Option<Vec<C>> {
    let ids = saved.get(name)?.as_array()?;
    let mut columns = Vec::new();
    for column in ids.iter().filter_map(|id| C::from_id(id.as_str()?)) {
        if !columns.contains(&column) {
            columns.push(column);
        }
    }
    Some(columns)
}

/// Which side of a column another one goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Before,
    After,
}

/// Every column's place, as settings save it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(bound = "C: Choice")]
pub(crate) struct ColumnOrder<C> {
    /// `None` is the order they start in.
    #[serde(
        rename = "columnOrder",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    order: Option<Vec<C>>,
}

impl<C> Default for ColumnOrder<C> {
    fn default() -> Self {
        Self { order: None }
    }
}

impl<C: Choice> ColumnOrder<C> {
    /// The order saved in `saved`, a widget's settings, read leniently.
    pub fn read(saved: &Map<String, Value>) -> Self {
        let mut order = named::<C>(saved, "columnOrder").unwrap_or_default();
        if order.is_empty() {
            return Self::default();
        }
        for (at, column) in C::ALL.iter().enumerate() {
            if !order.contains(column) {
                let before = at.checked_sub(1).map(|at| C::ALL[at]);
                let place = order.iter().position(|kept| Some(*kept) == before);
                order.insert(place.map_or(0, |place| place + 1), *column);
            }
        }
        Self::of(order)
    }

    fn of(order: Vec<C>) -> Self {
        Self {
            order: (order != C::ALL).then_some(order),
        }
    }

    /// The columns that `show`, in order.
    pub fn arranged(&self, show: impl Fn(C) -> bool) -> Vec<C> {
        let order = self.order.as_deref().unwrap_or(C::ALL);
        order
            .iter()
            .copied()
            .filter(|column| show(*column))
            .collect()
    }

    /// `source` moved to `side` of `target`; `None` when nothing moves.
    pub fn moved(&self, source: C, target: C, side: Side) -> Option<Self> {
        let mut order = self.arranged(|column| column != source);
        let at = order.iter().position(|column| *column == target)?;
        order.insert(at + usize::from(side == Side::After), source);
        let next = Self::of(order);
        (next != *self).then_some(next)
    }
}

/// The columns shown, as settings save them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(bound = "C: Choice")]
pub(crate) struct ColumnChoice<C> {
    /// Of those that can be hidden, never none; `None` is those that start
    /// shown.
    #[serde(
        rename = "columns",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    shown: Option<Vec<C>>,
}

impl<C> Default for ColumnChoice<C> {
    fn default() -> Self {
        Self { shown: None }
    }
}

impl<C: Arranged> ColumnChoice<C> {
    /// The columns that can be hidden, as a settings panel lists them.
    pub fn offered() -> impl Iterator<Item = C> {
        C::ALL.iter().copied().filter(|column| !column.always())
    }

    /// The choice saved in `saved`, a widget's settings, read leniently: one
    /// that names nothing known is the default.
    pub fn read(saved: &Map<String, Value>) -> Self {
        named::<C>(saved, "columns")
            .and_then(Self::of)
            .unwrap_or_default()
    }

    /// `shown`, unless that is none.
    fn of(shown: Vec<C>) -> Option<Self> {
        let shown: Vec<C> = Self::offered().filter(|c| shown.contains(c)).collect();
        (!shown.is_empty()).then(|| Self {
            shown: (!shown.iter().copied().eq(Self::starting())).then_some(shown),
        })
    }

    fn starting() -> impl Iterator<Item = C> {
        Self::offered().filter(|column| column.starts())
    }

    /// The ones shown of those that can be hidden.
    pub fn chosen(&self) -> Vec<C> {
        let shown = self.shown.clone();
        shown.unwrap_or_else(|| Self::starting().collect())
    }

    /// Whether `column` shows.
    pub fn shows(&self, column: C) -> bool {
        column.always()
            || match &self.shown {
                Some(shown) => shown.contains(&column),
                None => column.starts(),
            }
    }

    /// `column` shown or hidden; `None` when it always shows, or is the last
    /// one that can be hidden.
    pub fn toggled(&self, column: C) -> Option<Self> {
        if column.always() {
            return None;
        }
        let mut shown = self.chosen();
        if shown.contains(&column) {
            shown.retain(|kept| *kept != column);
        } else {
            shown.push(column);
        }
        Self::of(shown)
    }
}

/// A settings panel's list of `offered` columns under a header, each checked
/// while it `shows`; one that is `kept` cannot be unchecked. A press calls
/// `toggle`.
pub(crate) fn column_list<C: Choice>(
    offered: impl IntoIterator<Item = C>,
    shows: impl Fn(C) -> bool + Copy + 'static,
    kept: impl Fn(C) -> bool + Copy + 'static,
    toggle: impl Fn(C) + 'static,
) -> View {
    let toggle = Rc::new(toggle);
    let rows = offered.into_iter().map(|column| {
        let toggle = toggle.clone();
        ui::check_row(
            column.label(),
            move || shows(column),
            move || kept(column),
            move || toggle(column),
        )
    });
    view()
        .flex_col()
        .child(
            view()
                .h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Header)
                .child(text("Columns")),
        )
        .child(
            scroll()
                .max_h(px(360.0))
                .label("Columns")
                .child(view().flex_col().pb(px(4.0)).children(rows)),
        )
}

/// Moves a column to a side of another, for good.
pub(crate) type Move<C> = Rc<dyn Fn(C, C, Side)>;

/// Where a widget's settings `S` hold the order of its table's columns, and
/// which of them show.
pub(crate) struct Arranging<S, C> {
    /// The columns shown, in order.
    pub shown: fn(&S) -> Vec<C>,
    pub order: fn(&S) -> &ColumnOrder<C>,
    pub with_order: fn(S, ColumnOrder<C>) -> S,
}

impl<S: KindSettings, C: Choice> Arranging<S, C> {
    /// The columns `tab` shows, in order.
    pub fn columns(self, tab: &TabContext<S>) -> Memo<Vec<C>> {
        let saved = tab.settings;
        computed(move || saved.with(self.shown))
    }

    /// What saves a move in `tab`.
    pub fn mover(self, tab: &TabContext<S>) -> Move<C> {
        let tab = tab.clone();
        Rc::new(move |source, target, side| {
            let settings = tab.settings.get_untracked();
            if let Some(order) = (self.order)(&settings).moved(source, target, side) {
                tab.save(&(self.with_order)(settings, order));
            }
        })
    }
}

/// Columns side by side as laid out: each with its left edge and its width.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Places<C>(pub Vec<(C, f32, f32)>);

impl<C> Default for Places<C> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<C: Copy + PartialEq> Places<C> {
    /// `columns`, each as wide as it says, from the left edge on.
    pub fn of(columns: impl IntoIterator<Item = (C, f32)>) -> Self {
        let mut left = 0.0;
        let placed = columns.into_iter().map(|(column, width)| {
            let at = left;
            left += width;
            (column, at, width)
        });
        Self(placed.collect())
    }

    fn at(&self, column: C) -> Option<usize> {
        self.0.iter().position(|(shown, ..)| *shown == column)
    }

    pub fn left(&self, column: C) -> f32 {
        self.at(column).map_or(0.0, |at| self.0[at].1)
    }

    pub fn width(&self, column: C) -> f32 {
        self.at(column).map_or(0.0, |at| self.0[at].2)
    }

    /// The column under `x` (past either end, the end one) and which half of
    /// it `x` is in.
    fn drop_at(&self, x: f32) -> Option<(C, Side)> {
        let under = self.0.iter().find(|(_, left, width)| x < left + width);
        let &(column, left, width) = under.or(self.0.last())?;
        let side = if x < left + width / 2.0 {
            Side::Before
        } else {
            Side::After
        };
        Some((column, side))
    }

    /// Where `column` goes to be a place further left, or right.
    fn beside(&self, column: C, side: Side) -> Option<C> {
        let by = if side == Side::Before { -1 } else { 1 };
        let to = self.at(column)?.checked_add_signed(by)?;
        self.0.get(to).map(|(column, ..)| *column)
    }
}

/// A title being dragged onto another column's place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dragging<C> {
    source: C,
    /// Where it would go if dropped now.
    target: Option<(C, Side)>,
}

/// Whether a title's last press turned into a drag, of it or of a part of it.
pub(crate) type Dragged = Rc<Cell<bool>>;

/// `title`, which hears a press that was no drag.
pub(crate) fn undragged(title: View, dragged: &Dragged, press: impl Fn() + 'static) -> View {
    let (down, dragged) = (dragged.clone(), dragged.clone());
    title
        .on_press_down(move || down.set(false))
        .on_press(move || {
            if !dragged.replace(false) {
                press();
            }
        })
}

/// What moves a table's columns by their titles.
pub(crate) struct Moves<C: 'static> {
    /// Where the columns are that can be moved.
    places: Rc<dyn Fn() -> Places<C>>,
    /// How far right of its place a title is drawn.
    shift: Rc<dyn Fn(C) -> f32>,
    moves: Move<C>,
    dragging: Signal<Option<Dragging<C>>>,
    /// The title with the keyboard's focus.
    focused: Signal<Option<C>>,
}

impl<C> Clone for Moves<C> {
    fn clone(&self) -> Self {
        Self {
            places: self.places.clone(),
            shift: self.shift.clone(),
            moves: self.moves.clone(),
            dragging: self.dragging,
            focused: self.focused,
        }
    }
}

impl<C: Copy + PartialEq + 'static> Moves<C> {
    /// Moves, saved by `moves`, among columns that are where `places` says.
    /// `shift` is how far right of its place a title is drawn (one that
    /// stays while the table scrolls under it).
    pub fn new(
        places: impl Fn() -> Places<C> + 'static,
        shift: impl Fn(C) -> f32 + 'static,
        moves: Move<C>,
    ) -> Self {
        let all = Self {
            places: Rc::new(places),
            shift: Rc::new(shift),
            moves,
            dragging: signal(None),
            focused: signal(None),
        };
        let keyed = all.clone();
        effect(move || {
            let Some(column) = keyed.focused.get() else {
                return;
            };
            let options = KeyOptions {
                when: When::NotEditing,
                repeat: true,
                ..KeyOptions::default()
            };
            for (key, side) in [("shift+left", Side::Before), ("shift+right", Side::After)] {
                let moves = keyed.clone();
                on_key_with(key, options, move |_| moves.step(column, side));
            }
        });
        all
    }

    /// Moves `column` one place.
    fn step(&self, column: C, side: Side) {
        let beside = untracked(|| (self.places)()).beside(column, side);
        if let Some(target) = beside {
            (self.moves)(column, target, side);
        }
    }

    /// The bar at `side` of `column`'s title while a dragged one would go
    /// there.
    fn bar(&self, column: C, side: Side) -> View {
        let dragging = self.dragging;
        let here =
            move || dragging.with(|drag| drag.and_then(|drag| drag.target)) == Some((column, side));
        let bar = view()
            .absolute()
            .top(px(0.0))
            .bottom(px(0.0))
            .w(px(DROP_BAR))
            .bg(theme::ACCENT)
            .pointer_events(PointerEvents::None)
            .style_when(move || !here(), |s| s.hidden());
        match side {
            Side::Before => bar.left(px(0.0)),
            Side::After => bar.right(px(0.0)),
        }
    }

    /// `title`, which moves `column`. A press that turns into a drag is
    /// `dragged` ([`undragged`]).
    pub fn title(&self, title: View, column: C, dragged: &Dragged) -> View {
        let action = |name: &str, label: &str| AccessibilityActionDef {
            name: name.to_owned().into(),
            label: Some(label.to_owned().into()),
        };
        let whole = element_ref();
        let focused = self.focused;
        whole.on_focus_in(move || focused.set(Some(column)));
        whole.on_focus_out(move || {
            if focused.get_untracked() == Some(column) {
                focused.set(None);
            }
        });
        let dragging = self.dragging;
        let held = move || dragging.with(|drag| drag.is_some_and(|drag| drag.source == column));
        // Where the pointer was among the columns when it was picked up.
        let start = Rc::new(Cell::new(0.0_f32));
        let (picked, acted, moved, dropped) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        let (from, dragged) = (start.clone(), dragged.clone());
        title
            .element_ref(&whole)
            .focusable(true)
            .accessibility_actions(vec![
                action("moveLeft", "Move column left"),
                action("moveRight", "Move column right"),
            ])
            .on_accessibility_action(move |name: &str| match name {
                "moveLeft" => acted.step(column, Side::Before),
                "moveRight" => acted.step(column, Side::After),
                _ => {}
            })
            .opacity(move || if held() { 0.5_f32 } else { 1.0 })
            .claim_touches(TouchClaim::on_pan(PanActivation::horizontal(
                px(SLOP),
                px(GIVE_UP),
            )))
            .keep_touches(true)
            .on_responder_grant(move |event: &ResponderEvent| {
                dragged.set(true);
                let left = untracked(|| (picked.places)()).left(column);
                start.set(left + (picked.shift)(column) + event.location.x.0);
                dragging.set(Some(Dragging {
                    source: column,
                    target: None,
                }));
            })
            .on_responder_move(move |event: &ResponderEvent| {
                let x = from.get() + event.gesture.delta.x.0;
                let target = untracked(|| (moved.places)()).drop_at(x);
                // Signal::set compares values: moves within a half redraw
                // nothing.
                dragging.set(Some(Dragging {
                    source: column,
                    target: target.filter(|(target, _)| *target != column),
                }));
            })
            .on_responder_release(move |_: &ResponderEvent| {
                let ended = dragging.get_untracked();
                dragging.set(None);
                if let Some((target, side)) = ended.and_then(|drag| drag.target) {
                    (dropped.moves)(column, target, side);
                }
            })
            .on_responder_terminate(move |_: &ResponderEvent| dragging.set(None))
            .child(self.bar(column, Side::Before))
            .child(self.bar(column, Side::After))
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::platform::{Idiom, Os};
    use nsh_engine::EngineConfig;
    use nsh_testing::{DragOptions, Headless};
    use serde_json::json;

    use super::*;
    use crate::widgets::{
        WidgetSettings,
        common::{
            Shared,
            request::Standing,
            table::{By, Column, Extra, Listed, Rows, Shown, Sort, Table, TableSettings, Tone},
        },
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Of {
        Name,
        Price,
        Volume,
        Change,
    }

    impl Choice for Of {
        const ALL: &'static [Self] = &[Self::Name, Self::Price, Self::Volume, Self::Change];

        fn id(self) -> &'static str {
            match self {
                Self::Name => "name",
                Self::Price => "price",
                Self::Volume => "volume",
                Self::Change => "change",
            }
        }

        fn label(self) -> &'static str {
            self.id()
        }
    }

    impl Arranged for Of {
        fn always(self) -> bool {
            self == Self::Name
        }

        fn starts(self) -> bool {
            self != Self::Change
        }
    }

    #[test]
    fn an_order_is_saved_when_it_is_another_and_takes_in_newer_columns() {
        let read = |saved: Value| ColumnOrder::<Of>::read(saved.as_object().unwrap());
        let start = ColumnOrder::<Of>::default();
        assert_eq!(serde_json::to_value(&start).unwrap(), json!({}));
        assert_eq!(start.arranged(|_| true), Of::ALL);
        assert_eq!(start.moved(Of::Price, Of::Price, Side::After), None);
        assert_eq!(start.moved(Of::Price, Of::Name, Side::After), None);

        let moved = start.moved(Of::Change, Of::Name, Side::Before).unwrap();
        let saved = json!({ "columnOrder": ["change", "name", "price", "volume"] });
        assert_eq!(serde_json::to_value(&moved).unwrap(), saved);
        assert_eq!(read(saved), moved);
        // Back where they started: nothing to save.
        let back = moved.moved(Of::Change, Of::Volume, Side::After).unwrap();
        assert_eq!(back, start);

        // A hidden column keeps its place among the ones shown.
        let shown = moved.arranged(|column| column != Of::Name);
        assert_eq!(shown, [Of::Change, Of::Price, Of::Volume]);
        // One the saved order lacks follows the one it does by default, and
        // what names nothing is passed over.
        let newer = read(json!({ "columnOrder": ["change", "price", "gone", "price", "name"] }));
        let order = [Of::Change, Of::Price, Of::Volume, Of::Name];
        assert_eq!(newer.arranged(|_| true), order);
        assert_eq!(read(json!({ "columnOrder": "price" })), start);
        assert_eq!(read(json!({ "columnOrder": ["gone"] })), start);
    }

    #[test]
    fn a_choice_of_columns_never_hides_the_last() {
        let read = |saved: Value| ColumnChoice::<Of>::read(saved.as_object().unwrap());
        let start = ColumnChoice::<Of>::default();
        assert_eq!(start.chosen(), [Of::Price, Of::Volume]);
        assert!(start.shows(Of::Name) && !start.shows(Of::Change));
        assert_eq!(start.toggled(Of::Name), None);

        let more = start.toggled(Of::Change).unwrap();
        let saved = json!({ "columns": ["price", "volume", "change"] });
        assert_eq!(serde_json::to_value(&more).unwrap(), saved);
        assert_eq!(read(saved), more);
        assert_eq!(more.toggled(Of::Change), Some(start.clone()));

        let one = read(json!({ "columns": ["volume", "name"] }));
        assert_eq!(one.chosen(), [Of::Volume]);
        assert_eq!(one.toggled(Of::Volume), None);
        assert_eq!(read(json!({ "columns": [] })), start);
        assert_eq!(read(json!({ "columns": ["gone"] })), start);
    }

    #[test]
    fn a_column_is_dropped_on_the_half_it_is_over() {
        let places = Places::of([(Of::Name, 100.0), (Of::Price, 50.0), (Of::Volume, 50.0)]);
        assert_eq!(places.drop_at(-5.0), Some((Of::Name, Side::Before)));
        assert_eq!(places.drop_at(60.0), Some((Of::Name, Side::After)));
        assert_eq!(places.drop_at(110.0), Some((Of::Price, Side::Before)));
        assert_eq!(places.drop_at(900.0), Some((Of::Volume, Side::After)));
        assert_eq!(places.beside(Of::Name, Side::Before), None);
        assert_eq!(places.beside(Of::Name, Side::After), Some(Of::Price));
    }

    /// A list of one row, which reads each column's id.
    struct One;

    impl Rows for One {
        type Row = ();

        fn rows(&self) -> &[()] {
            &[()]
        }
    }

    impl Column for Of {
        type Row = ();

        const DEFAULT: Self = Self::Name;
        const NAME: Self = Self::Name;

        fn hint(self) -> &'static str {
            "A column."
        }

        fn width(self) -> f32 {
            100.0
        }

        fn numeric(self) -> bool {
            false
        }

        fn by(self) -> Option<By<()>> {
            Some(By::Text(|()| None))
        }
    }

    #[derive(Clone, Default, PartialEq)]
    struct Settings {
        sort: Sort<Of>,
        order: ColumnOrder<Of>,
        shown: ColumnChoice<Of>,
    }

    impl KindSettings for Settings {
        fn of(_: &WidgetSettings) -> Option<&Self> {
            None
        }

        fn wrap(self) -> WidgetSettings {
            unreachable!("no widget has it")
        }
    }

    impl TableSettings for Settings {
        type Column = Of;

        const ARRANGING: Option<Arranging<Self, Of>> = Some(Arranging {
            shown: |settings| settings.order.arranged(|c| settings.shown.shows(c)),
            order: |settings| &settings.order,
            with_order: |settings, order| Self { order, ..settings },
        });

        fn sorting(&self) -> Sort<Of> {
            self.sort
        }

        fn with_sorting(self, sort: Sort<Of>) -> Self {
            Self { sort, ..self }
        }
    }

    /// A table of the shared kind, and what its settings are.
    #[component]
    fn Arrangeable() -> impl IntoElement {
        let settings = signal(Settings::default());
        let tab = TabContext::holding(settings);
        let list = Rc::new(One);
        let table = signal(Shared::new(Table::listing(list, vec![0])));
        let shown = Shown {
            id: "test",
            label: "Rows",
            scrollbar: "Scroll rows",
            table,
            standing: computed(|| Standing::Ready),
            says: [""; 3],
            press: None,
        };
        let read = |_: Listed<'_, One>, column: Of| (format!("a {}", column.id()), Tone::Plain);
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                settings.with(|settings| {
                    let shown = settings.order.arranged(|c| settings.shown.shows(c));
                    let shown: Vec<&str> = shown.into_iter().map(Choice::id).collect();
                    format!("{} by {}", shown.join(" "), settings.sort().id())
                })
            }))
            .child(view().h(px(24.0)).flex_none().child(
                ui::button("Hide or show change", ui::Tone::Normal).on_press(move || {
                    settings.update(|settings| {
                        settings.shown = settings.shown.toggled(Of::Change).unwrap();
                    });
                }),
            ))
            .child(shown.view(&tab, || {}, read, |_, _| Extra::None))
    }

    /// The left edge and the width of what shows `text`.
    fn span(app: &Headless, text: &str) -> (f32, f32) {
        let bounds = app.screen().layout(text).unwrap().unwrap().bounds;
        (bounds.origin.x.0, bounds.size.width.0)
    }

    #[test]
    fn titles_move_their_columns_by_a_drag_and_by_the_keyboard() {
        let root = nsh_testing::windowed_root::<Arrangeable>();
        let mut config = EngineConfig::new(root);
        config.environment.os = Os::Windows;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("name price volume by name").unwrap();
        app.wait_for("a volume").unwrap();

        // Onto the far half of the next title: a drag, and no press.
        app.drag(
            "id:test-title-price",
            point(px(130.0), px(0.0)),
            DragOptions::default(),
        )
        .unwrap();
        app.wait_for("name volume price by name").unwrap();
        // The cells are under their titles.
        for column in ["name", "price", "volume"] {
            let title = span(&app, &format!("id:test-title-{column}"));
            assert_eq!(span(&app, &format!("a {column}")).0, title.0, "{column}");
        }
        app.press("id:test-title-price").unwrap();
        app.wait_for("name volume price by price").unwrap();

        // The title the keyboard is on (past the button and two more) keeps
        // its focus as its column moves: a place at a time, to the end and no
        // further.
        for _ in 0..4 {
            app.press_key("tab").unwrap();
        }
        for (key, order) in [
            ("shift+left", "name price volume"),
            ("shift+left", "price name volume"),
            ("shift+left", "price name volume"),
            ("shift+right", "name price volume"),
        ] {
            app.press_key(key).unwrap();
            app.wait_for(&format!("{order} by price")).unwrap();
        }

        // A column that is shown again is where it was.
        app.press("Hide or show change").unwrap();
        app.wait_for("name price volume change by price").unwrap();
        app.drag(
            "id:test-title-change",
            point(px(-5000.0), px(0.0)),
            DragOptions::default(),
        )
        .unwrap();
        app.wait_for("change name price volume by price").unwrap();
        app.press("Hide or show change").unwrap();
        app.wait_for("name price volume by price").unwrap();
        app.press("Hide or show change").unwrap();
        app.wait_for("change name price volume by price").unwrap();
    }
}
