//! The picker a widget's badge opens below itself to pick what the widget
//! shows (the Protocol TVL's protocol, the Ethos Score's person, the Ethos
//! Market's market).
//!
//! The panel ([`Picker::panel`]) is flush blocks, top to bottom:
//!
//! - the search field;
//! - what is to be said of the list, as a strip: that it is loading or
//!   asking, that it found nothing, or why it failed;
//! - the choices, a line each ([`Line`]): an exchange's logo for one that
//!   is an exchange, the name, a note beside it in faint text and a figure
//!   at the far edge. The one shown is in the accent color. They are a
//!   `list` the app scrolls ([`RowScroll`]), so only the lines in view are
//!   made, however many there are.
//!
//! A press on a line picks it, closes the panel and empties the search.

use std::{fmt::Display, rc::Rc};

use nsh_core::prelude::*;

use super::{LogoStyle, exchange_logo};
use crate::{
    theme,
    ui::{self, RowScroll, Side},
};

/// The panel's width: the widgets' settings panels'.
const PANEL_WIDTH: Points = px(340.0);
/// A line of the list, with the line under it.
const LINE: f32 = 28.0;
/// The list's tallest, its top line included: ten lines show before it
/// scrolls.
const LIST_HEIGHT: f32 = LINE * 10.0;
/// The line over the list.
const RULE: f32 = 1.0;
/// How a line draws an exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// One choice as its line shows it.
pub(crate) struct Line<K> {
    /// What picking it saves.
    pub key: K,
    pub name: String,
    /// Beside the name, in faint text; nothing when empty.
    pub note: String,
    /// At the far edge, in muted text.
    pub figure: Option<String>,
    /// The exchange it is, whose logo leads the line.
    pub exchange: Option<&'static str>,
}

/// A widget's picker: what names it, its state, and what it lists.
pub(crate) struct Picker<K: 'static, T: 'static> {
    /// What its test ids start with (`protocol-tvl`): the panel is
    /// `{id}-picker`, its strip `{id}-picker-said` and a line
    /// `{id}-pick-{key}`.
    pub id: &'static str,
    /// What it picks: the panel's title.
    pub title: &'static str,
    /// The field's placeholder, and its accessible name.
    pub placeholder: &'static str,
    pub label: &'static str,
    /// Whether it is open.
    pub open: Signal<bool>,
    /// What is typed in its field.
    pub text: Signal<String>,
    /// The key of the one the widget shows.
    pub current: Memo<K>,
    /// What it lists.
    pub choices: Memo<Vec<T>>,
}

impl<K, T> Picker<K, T>
where
    K: Clone + PartialEq + Display + 'static,
    T: Clone + PartialEq + Into<Line<K>> + 'static,
{
    /// The panel below `anchor` (the widget's badge), whose strip says
    /// `said` (hidden while it says nothing). A pick closes it, empties
    /// its field and gives `save` the key picked.
    pub fn panel(
        self,
        anchor: &ElementRef,
        said: impl Fn() -> Option<String> + 'static,
        save: impl Fn(&K) + 'static,
    ) -> Overlay {
        let Self {
            id,
            title,
            placeholder,
            label,
            open,
            text,
            current,
            choices,
        } = self;
        let pick: Rc<dyn Fn(&K)> = Rc::new(move |key: &K| {
            open.set(false);
            text.set(String::new());
            save(key);
        });
        let field = ui::text_field(text)
            .auto_focus(true)
            .placeholder(placeholder)
            .label(label)
            .flex_none()
            .w_full();
        let body = view()
            .test_id(&format!("{id}-picker"))
            .flex_col()
            .child(field)
            .child(strip(id, said))
            .child(lines(id, choices, current, pick));
        ui::settings_panel(
            anchor,
            Side::Left,
            PANEL_WIDTH,
            title,
            move || open.set(false),
            body,
        )
    }
}

/// A strip under the field saying `content` in small muted text, with the
/// stack's line over it; hidden while there is nothing to say.
fn strip(id: &str, content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .test_id(&format!("{id}-picker-said"))
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(text(move || content.get().unwrap_or_default()))
}

/// The lines of `choices`, as tall as they are up to [`LIST_HEIGHT`] and
/// scrolled by the app past it. A line is made once its row shows, and
/// again only when the choice in that row changes (its test id names the
/// choice, so it is not rebound in place).
fn lines<K, T>(
    id: &'static str,
    choices: Memo<Vec<T>>,
    current: Memo<K>,
    pick: Rc<dyn Fn(&K)>,
) -> View
where
    K: Clone + PartialEq + Display + 'static,
    T: Clone + PartialEq + Into<Line<K>> + 'static,
{
    let list = element_ref();
    let count = computed(move || choices.with(Vec::len));
    let scroll = RowScroll::new(list, LINE, move || count.get());
    let rows = scroll
        .drive(nsh_core::element::list(
            move || count.get(),
            move |at: Position| {
                let choice = computed(move || choices.with(|all| all.get(at.index()).cloned()));
                let pick = pick.clone();
                dynamic(move || {
                    choice
                        .get()
                        .map(|choice| line(id, choice.into(), current, pick.clone()))
                })
            },
        ))
        .estimated_item_size(px(LINE))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0));
    // The scroll keys are the list's while the pointer is over it, as the
    // platform's keyboard scrolling follows the pointer.
    let hovered = signal(false);
    scroll.bind_keys(move || hovered.get());
    view()
        .w_full()
        .h(move || px((count.get() as f32 * LINE + RULE).min(LIST_HEIGHT)))
        .flex_none()
        .relative()
        .flex_col()
        .border_t_1()
        .border_color(theme::BORDER)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(rows)
        .child(
            scroll
                .scrollbar("Scroll choices")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .right(px(0.0)),
        )
}

/// One choice's line, its test id `{id}-pick-{key}`: the exchange's logo,
/// the name, the note and the figure; in the accent color while it is
/// `current`. A press picks it.
fn line<K>(id: &str, line: Line<K>, current: Memo<K>, pick: Rc<dyn Fn(&K)>) -> View
where
    K: Clone + PartialEq + Display + 'static,
{
    let Line {
        key,
        name,
        note,
        figure,
        exchange,
    } = line;
    let charted = {
        let key = key.clone();
        move || current.with(|current| *current == key)
    };
    let selected = charted.clone();
    let row = view()
        .h(px(LINE))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Button)
        .label(format!("Chart {name}"))
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            ..Default::default()
        })
        .test_id(&format!("{id}-pick-{key}"))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(charted, |s| s.text_color(theme::ACCENT))
        .on_press(move || pick(&key));
    let row = match exchange {
        Some(exchange) => row.child(exchange_logo(exchange, LOGO)),
        None => row,
    };
    let row = row.child(text(name).flex_1().min_w(px(0.0)).truncate());
    let row = if note.is_empty() {
        row
    } else {
        row.child(
            text(note)
                .flex_none()
                .number_of_lines(1)
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        )
    };
    match figure {
        Some(figure) => row.child(
            text(figure)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        ),
        None => row,
    }
}
