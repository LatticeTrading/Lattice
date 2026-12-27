//! One of a few things a widget's settings pick between (a period, a
//! measure, a style):
//!
//! - what settings save it as and what the controls call it ([`Choice`]),
//!   which are its own wherever it is offered;
//! - how settings save one, read it back and keep it ([`save`], [`read`],
//!   [`kept`]): by its id, the default left out, and anything they do not
//!   know read as the default;
//! - what a widget offers of one ([`Offer`]: which of them, in what order,
//!   and where its settings hold it), and the controls that pick it from
//!   that: a settings panel's row ([`choice_row`]), a select in a widget's
//!   own bar ([`choice_select`]), and over a plot a badge that opens a
//!   menu ([`choice_badge`]; [`choice_menu`] is the menu alone, for a
//!   badge of a widget's own: the Chart's).
//!
//! Which ones are offered and which one is held until told otherwise are
//! the widget's, not the choice's: two widgets may offer different ones of
//! the same choice (the Bitcoin widgets' periods).
//!
//! A widget's settings hold an `Option` of a choice, `None` for its
//! default, saved with [`save`] and read with [`read`], and state an
//! [`Offer`] of it, which the widget's panel and its plot's header both
//! take.

use nsh_base::SelectItem;
use nsh_core::{
    Checked,
    overlay::{Align, Placement},
    prelude::*,
};
use serde::Serializer;
use serde_json::Value;

use super::{accounts::menu_badge, books::fitted_select};
use crate::{
    theme, ui,
    widgets::{TabContext, host::KindSettings},
};

/// A badge's menu's narrowest, and a row's height.
pub(crate) const MENU_WIDTH: f32 = 96.0;
const MENU_ROW: f32 = 26.0;

/// One of a few things settings pick between: what they save it as, and
/// what the controls call it.
pub(crate) trait Choice: Copy + PartialEq + 'static {
    /// Every one there is, in the order the controls list them.
    const ALL: &'static [Self];

    /// What settings save for it, and what its row's test id ends in.
    fn id(self) -> &'static str;

    /// What the controls call it.
    fn label(self) -> &'static str;

    /// The one settings save as `id`.
    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|choice| choice.id() == id)
    }
}

/// Saves a choice as its id (a choice left out is not saved at all): what
/// a settings' member of one names in `serialize_with`.
pub(crate) fn save<C: Choice, S: Serializer>(
    choice: &Option<C>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match choice {
        Some(choice) => serializer.serialize_str(choice.id()),
        None => serializer.serialize_none(),
    }
}

/// The choice `record` saves as `name`; `default` for anything else.
pub(crate) fn read<C: Choice>(record: &Value, name: &str, default: C) -> C {
    record
        .get(name)
        .and_then(Value::as_str)
        .and_then(C::from_id)
        .unwrap_or(default)
}

/// `choice` as settings keep it: `None` for `default`, which is not saved.
pub(crate) fn kept<C: Choice>(choice: C, default: C) -> Option<C> {
    (choice != default).then_some(choice)
}

/// What a widget offers of a choice its settings `S` hold, as the controls
/// that pick it need it.
pub(crate) struct Offer<S, C: 'static> {
    /// What the controls are named (`Period`).
    pub name: &'static str,
    /// The ones offered, in the order the controls list them.
    pub choices: &'static [C],
    /// The one the settings hold.
    pub read: fn(&S) -> C,
    /// The settings holding another.
    pub write: fn(S, C) -> S,
}

/// `choices` as a select lists them.
fn items<C: Choice>(choices: &[C]) -> Vec<SelectItem> {
    choices
        .iter()
        .map(|choice| SelectItem::new(choice.id(), choice.label()))
        .collect()
}

/// The one of `choices` a select picked: it names it by its `id`.
fn picked<C: Choice>(choices: &[C], id: &str) -> Option<C> {
    choices.iter().copied().find(|choice| choice.id() == id)
}

/// A settings panel's row of what `offer` offers: its name at the row's
/// left edge and, at its right, the compact select of its choices, which
/// shows the one the settings of `tab` hold and saves the one picked.
pub(crate) fn choice_row<S: KindSettings, C: Choice>(
    tab: &TabContext<S>,
    offer: &Offer<S, C>,
) -> View {
    let &Offer {
        name,
        choices,
        read,
        write,
    } = offer;
    let (tab, saved) = (tab.clone(), tab.settings);
    let select = ui::compact_dropdown(
        move || items(choices),
        move || SharedString::from(saved.with(|settings| read(settings).id())),
        move || saved.with(|settings| read(settings).label().to_owned()),
        move |id| {
            if let Some(choice) = picked(choices, id) {
                tab.save(&write(saved.get_untracked(), choice));
            }
        },
        name,
    );
    ui::label_edge_row(name).child(select)
}

/// The select of what `offer` offers in a widget's own bar, `width` points
/// wide: its name in faint text, then the one the settings of `tab` hold,
/// which opens the list of them and saves the one picked.
pub(crate) fn choice_select<S: KindSettings, C: Choice>(
    tab: &TabContext<S>,
    offer: &Offer<S, C>,
    width: f32,
) -> impl IntoElement + use<S, C> {
    fitted_choice_select(tab, offer, move || width, || true)
}

/// [`choice_select`] in a bar that has not always room for it: as wide as
/// `width` says, and showing its name while `named` does (both tracked).
pub(crate) fn fitted_choice_select<S: KindSettings, C: Choice, W, N>(
    tab: &TabContext<S>,
    offer: &Offer<S, C>,
    width: W,
    named: N,
) -> impl IntoElement + use<S, C, W, N>
where
    W: Fn() -> f32 + 'static,
    N: Fn() -> bool + 'static,
{
    let &Offer {
        name,
        choices,
        read,
        write,
    } = offer;
    let (tab, saved) = (tab.clone(), tab.settings);
    let held = computed(move || saved.with(read));
    let shown = text(move || held.get().label().to_owned())
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .truncate()
        .tabular_nums();
    fitted_select(
        name,
        width,
        named,
        shown,
        move || items(choices),
        move || SharedString::from(held.get().id()),
        move |id| {
            if let Some(choice) = picked(choices, id) {
                tab.save(&write(saved.get_untracked(), choice));
            }
        },
    )
}

/// The badge over a plot that says which of `offer`'s choices the settings
/// of `tab` hold and opens the menu of them ([`choice_menu`]), as the
/// Chart's style badge does. `open` says whether the menu is open: a
/// new signal, unless the widget closes the menu for a reason of its own.
/// Its test id is `id`.
pub(crate) fn choice_badge<S: KindSettings, C: Choice>(
    tab: &TabContext<S>,
    id: &str,
    offer: &Offer<S, C>,
    open: Signal<bool>,
) -> View {
    let &Offer { name, read, .. } = offer;
    let saved = tab.settings;
    let held = computed(move || saved.with(read));
    let anchor = element_ref();
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("{name} {}", held.get().label()))
        .test_id(id)
        .tooltip(ui::hint(move || name.to_owned()))
        .child(
            text(move || held.get().label().to_owned())
                .number_of_lines(1)
                .tabular_nums(),
        )
        .child(choice_menu(tab, id, offer, MENU_WIDTH, &anchor, open))
}

/// The menu of `offer`'s choices below `anchor` (its badge, whose test id
/// is `id`) while `open` says it is open, `width` points wide at least: a
/// row a choice (`<id>-<its id>`), the one the settings of `tab` hold in
/// the accent. It is in an overlay (`<id>-menu`), so it takes its presses
/// wherever it hangs. A press on a row closes it, as Escape and a press
/// outside it do, and so does its tab being hidden.
pub(crate) fn choice_menu<S: KindSettings, C: Choice>(
    tab: &TabContext<S>,
    id: &str,
    offer: &Offer<S, C>,
    width: f32,
    anchor: &ElementRef,
    open: Signal<bool>,
) -> AnyElement {
    // A tab that is not shown has no menu open: one left open would be
    // open again when the tab shows.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && open.get_untracked() {
            open.set(false);
        }
    });
    let &Offer {
        name,
        choices,
        read,
        write,
    } = offer;
    let (tab, id, anchor) = (tab.clone(), id.to_owned(), *anchor);
    dynamic(move || {
        open.get().then(|| {
            let rows = choices
                .iter()
                .map(|&choice| menu_row(&tab, &id, choice, read, write, open));
            overlay()
                .anchor(&anchor)
                .placement(Placement::Bottom)
                .align(Align::Start)
                .offset(px(2.0))
                .on_press_outside(move |_: &Point<Points>| open.set(false))
                .on_cancel(move || open.set(false))
                .child(
                    view()
                        .test_id(&format!("{id}-menu"))
                        .min_w(px(width))
                        .flex_col()
                        .py(px(4.0))
                        .bg(theme::PANEL)
                        .border_1()
                        .border_color(theme::BORDER)
                        .text_size(px(11.0))
                        .text_color(theme::TEXT)
                        .role(AccessibilityRole::Menu)
                        .label(name)
                        .children(rows),
                )
        })
    })
}

/// One choice of the menu whose badge's test id is `id`, in the accent
/// while it is the one the settings hold. A press saves it, when it is
/// another, and closes the menu.
fn menu_row<S: KindSettings, C: Choice>(
    tab: &TabContext<S>,
    id: &str,
    choice: C,
    read: fn(&S) -> C,
    write: fn(S, C) -> S,
    open: Signal<bool>,
) -> View {
    let (tab, saved) = (tab.clone(), tab.settings);
    let held = move || saved.with(|settings| read(settings) == choice);
    view()
        .h(px(MENU_ROW))
        .w_full()
        .flex_row()
        .items_center()
        .px(px(10.0))
        .role(AccessibilityRole::Menuitem)
        .label(choice.label())
        .accessibility_state(move || AccessibilityState {
            checked: Some(if held() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .test_id(&format!("{id}-{}", choice.id()))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(held, |s| s.text_color(theme::ACCENT))
        .on_press(move || {
            open.set(false);
            let settings = saved.get_untracked();
            if read(&settings) != choice {
                tab.save(&write(settings, choice));
            }
        })
        .child(text(choice.label()).number_of_lines(1).tabular_nums())
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc, time::Duration};

    use nsh_core::prelude::*;

    use crate::{
        data::{DataServices, ferris::FerrisConfig},
        layout,
        shell::clock::Clock,
        storage::StoredWorkspace,
        widgets::{
            WidgetKind,
            common::{
                defillama,
                ferris_bench::{FERRIS, start},
            },
            picker::Picker,
        },
    };

    /// The window's width under which [`Tabbed`] shows its second tab.
    const NARROW: f32 = 1000.0;

    /// A Protocol TVL with a Bitcoin Fees behind it in its pane, which
    /// shows instead while the window is narrower than [`NARROW`]. That
    /// hides a tab without a press: any press that hides one in the app is
    /// outside an open menu, which closes it first.
    #[component]
    fn Tabbed() -> impl IntoElement {
        let services = DataServices::provide_with(FerrisConfig {
            http_base: FERRIS.to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        });
        provide_context(Clock::restore());
        let mut workspace = StoredWorkspace::default();
        layout::normalize(&mut workspace);
        layout::spawn(&mut workspace, WidgetKind::ProtocolTvl);
        layout::add_tab(&mut workspace, 1, WidgetKind::BitcoinFees);
        layout::activate_tab(&mut workspace, 1, 1);
        let workspace = signal(workspace);
        let picker = Picker::new();
        services
            .sessions
            .follow(move || layout::widget_ids(&workspace.get()));
        let narrow = Rc::new(Cell::new(false));
        view()
            .size_full()
            .flex_col()
            .on_layout(move |bounds: &Bounds<Points>| {
                let is = bounds.size.width.0 < NARROW;
                if narrow.replace(is) != is {
                    let shown = if is { 2 } else { 1 };
                    workspace.update(|workspace| layout::activate_tab(workspace, 1, shown));
                }
            })
            .child(layout::workspace(workspace, picker))
            .child(picker.view(workspace))
    }

    #[test]
    fn a_menu_is_closed_when_its_tab_is_hidden() {
        let (mut app, _network) =
            start(nsh_testing::windowed_root::<Tabbed>(), defillama::routes());
        let open = |app: &nsh_testing::Headless| {
            app.screen().matches("id:protocol-tvl-range-menu").unwrap()
        };
        app.wait_for("id:protocol-tvl-range").unwrap();
        app.press("id:protocol-tvl-range").unwrap();
        app.wait_for("id:protocol-tvl-range-menu").unwrap();
        // A resize alone leaves it open.
        app.set_viewport(Size::new(px(1100.0), px(800.0))).unwrap();
        app.wait(Duration::from_millis(200)).unwrap();
        assert!(open(&app));

        // Behind the other tab it is closed, and stays so when its own
        // shows again.
        app.set_viewport(Size::new(px(900.0), px(800.0))).unwrap();
        app.wait_for("id:bitcoin-fees").unwrap();
        app.set_viewport(Size::new(px(1280.0), px(800.0))).unwrap();
        app.wait_for("id:protocol-tvl-range").unwrap();
        app.wait(Duration::from_millis(200)).unwrap();
        assert!(!open(&app));
    }
}
