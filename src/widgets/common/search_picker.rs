//! The picker a widget's badge opens below itself to pick what the widget
//! shows (the Protocol TVL's protocol, the Ethos Score's person, the Ethos
//! Market's market), the badge ([`picker_badge`]), and the search that
//! fills it ([`Search`]).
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

use std::{cell::Cell, fmt::Display, future::Future, rc::Rc, time::Duration};

use nsh_core::prelude::*;

use super::{LogoStyle, accounts::menu_badge, exchange_logo};
use crate::{
    data::net::ApiError,
    theme,
    ui::{self, RowScroll, Side},
};

/// How long a search waits after a keystroke before it asks.
const DEBOUNCE: Duration = Duration::from_millis(250);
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

/// The badge over a plot that names the one a widget shows (`name`) and
/// opens the picker of them: `title` is what it picks (`Protocol`, which
/// its tooltip says), `label` what a press does (`Change protocol`), and
/// `panel` makes the panel below the badge ([`Picker::panel`]) while
/// `open` says it is open. Its test id is `id`. `shown` is whether its tab
/// shows: one that does not has no picker open, or it would be open again
/// when the tab shows.
pub(crate) fn picker_badge(
    shown: Memo<bool>,
    id: &str,
    title: &'static str,
    label: &'static str,
    open: Signal<bool>,
    name: Memo<String>,
    panel: impl Fn(&ElementRef) -> Overlay + 'static,
) -> View {
    effect(move || {
        if !shown.get() && open.get_untracked() {
            open.set(false);
        }
    });
    let anchor = element_ref();
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("{label}: {}", name.get()))
        .test_id(id)
        .tooltip(ui::hint(move || title.to_owned()))
        .child(text(move || name.get()).number_of_lines(1))
        .child(dynamic(move || open.get().then(|| panel(&anchor))))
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

/// What a searching picker lists.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Found<T> {
    /// Nothing typed, and what is offered then not here yet.
    Waiting,
    /// Nothing typed: what is offered then.
    Offered(Vec<T>),
    /// Too little typed to search by: what the picker says of it.
    Short(&'static str),
    /// Asked, not answered yet.
    Searching,
    Listed(Vec<T>),
    /// What was asked failed: what the picker says of it.
    Failed(String),
}

impl<T: Clone> Found<T> {
    /// What the picker's strip says of it, `nothing` of a search that
    /// found nothing; nothing while it lists something.
    pub fn said(&self, nothing: &str) -> Option<String> {
        match self {
            Self::Waiting => Some("Loading…".to_owned()),
            Self::Short(said) => Some((*said).to_owned()),
            Self::Searching => Some("Searching…".to_owned()),
            Self::Failed(said) => Some(said.clone()),
            Self::Listed(choices) if choices.is_empty() => Some(nothing.to_owned()),
            Self::Offered(_) | Self::Listed(_) => None,
        }
    }

    /// What it lists.
    pub fn choices(&self) -> Vec<T> {
        match self {
            Self::Offered(choices) | Self::Listed(choices) => choices.clone(),
            Self::Waiting | Self::Short(_) | Self::Searching | Self::Failed(_) => Vec::new(),
        }
    }
}

/// A picker's search, kept by its widget's session so it is as it was left
/// when the widget's page shows again.
pub(crate) struct Search<T: 'static> {
    /// Whether the picker is open: nothing is asked while it is not.
    pub open: Signal<bool>,
    /// What is typed.
    pub text: Signal<String>,
    /// What it lists for what is typed.
    pub found: Signal<Found<T>>,
}

impl<T: Clone + PartialEq + 'static> Search<T> {
    /// A search that asks `ask` for what is typed once typing has stopped
    /// for [`DEBOUNCE`], and lists the answer unless something else was
    /// typed meanwhile (what it listed before stays until then). With
    /// `short`, a text of fewer characters than it says asks nothing and
    /// says its text. With nothing typed it lists what `offered` gives, or
    /// says why it could not.
    pub fn new<Offer, Ask>(
        short: Option<(usize, &'static str)>,
        offered: impl Fn() -> Offer + 'static,
        ask: impl Fn(String) -> Ask + 'static,
    ) -> Self
    where
        Offer: Future<Output = Result<Vec<T>, String>> + 'static,
        Ask: Future<Output = Result<Vec<T>, ApiError>> + 'static,
    {
        let (open, text) = (signal(false), signal(String::new()));
        let found = signal(Found::Waiting);
        let asked = Rc::new(Cell::new(0_u64));
        effect(move || {
            let wanted = text.with(|text| text.trim().to_owned());
            let turn = asked.get().wrapping_add(1);
            asked.set(turn);
            if !open.get() {
                return;
            }
            let asked = asked.clone();
            if wanted.is_empty() {
                if !found.with_untracked(|found| matches!(found, Found::Offered(_))) {
                    found.try_set(Found::Waiting);
                }
                let offer = offered();
                spawn(async move {
                    let answer = offer.await;
                    if asked.get() != turn {
                        return;
                    }
                    found.try_set(match answer {
                        Ok(choices) => Found::Offered(choices),
                        Err(said) => Found::Failed(said),
                    });
                });
                return;
            }
            if let Some((least, said)) = short
                && wanted.chars().count() < least
            {
                found.try_set(Found::Short(said));
                return;
            }
            // What was found last stays until the next answer.
            if !found.with_untracked(|found| matches!(found, Found::Listed(_))) {
                found.try_set(Found::Searching);
            }
            let asking = ask(wanted);
            spawn(async move {
                timer(DEBOUNCE).await;
                if asked.get() != turn {
                    return;
                }
                let answer = asking.await;
                if asked.get() != turn {
                    return;
                }
                found.try_set(match answer {
                    Ok(choices) => Found::Listed(choices),
                    Err(error) => Found::Failed(format!("Could not search: {}", error.message)),
                });
            });
        });
        Self { open, text, found }
    }
}
