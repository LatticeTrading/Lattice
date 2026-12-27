//! The indicators' badge and the menu it opens.
//!
//! The badge is the second beside the plot's header ([`badges`]), right
//! of the timeframe's: its icon and the word `INDICATORS`.
//!
//! A press opens the menu below it: a search field, which has the focus,
//! over a list the app scrolls ([`RowScroll`]) of the kinds of indicator
//! ([`Kind::ALL`]) in their groups ([`Group`]), each under its group's
//! name: a kind's whole name, and its short one at the row's far edge. The
//! field narrows the list to the kinds whose names, whole and short, have
//! every word typed. Up and Down move through it, as the pointer does, and
//! Enter adds the row they are on, which is the kind typed in full, else
//! the first.
//!
//! Adding one puts one of that kind on the chart as it starts
//! ([`Indicator::new`]) and closes the menu, as Escape and a press outside
//! it do. One of an anchored kind starts without its anchor: adding it arms
//! the pick of the bar it starts at ([`Pick`]), which the next click on the
//! plot is.

use std::rc::Rc;

use nsh_core::{
    keymap::When,
    overlay::{Align, Placement},
    prelude::*,
};

use super::{Group, Indicator, Kind, Pick, icon};
use crate::{
    theme,
    ui::{self, RowScroll},
    widgets::{
        TabContext,
        chart::{ChartSettings, badges},
    },
};

/// What the badge says, its icon's side and how far the icon is from the
/// word.
const WORD: &str = "INDICATORS";
const BADGE_ICON: f32 = 12.0;
const BADGE_SPACE: f32 = 4.0;
/// How wide the badge is; `short`, it is its icon alone.
pub(crate) const fn badge_width(short: bool) -> f32 {
    if short {
        badges::width(0, BADGE_ICON)
    } else {
        badges::width(WORD.len(), BADGE_ICON + BADGE_SPACE)
    }
}
/// The menu's width (its longest name and short name, and the scrollbar),
/// and a row's height (a select's).
const MENU_WIDTH: f32 = 330.0;
const ROW_HEIGHT: f32 = 30.0;
/// The list's tallest, in rows, and the window's height it leaves to what
/// is over it and a margin under it.
const LIST_ROWS: f32 = 12.0;
const AROUND_LIST: f32 = 160.0;
/// A row's inset at its right edge: clear of the list's scrollbar.
const BESIDE_BAR: f32 = 16.0;
/// The bar at the left edge of the row the keyboard is on.
const EDGE: f32 = 2.0;

/// What the badge and the menu are named.
const NAME: &str = "Indicators";

/// The badge that opens the menu of indicators for the chart in `tab`,
/// `left` points from the plot's view's left edge. Adding an anchored kind
/// arms `pick`. While `short` it says no word.
pub(crate) fn badge(
    tab: &TabContext<ChartSettings>,
    pick: Pick,
    short: Memo<bool>,
    left: impl Fn() -> f32 + 'static,
) -> View {
    let tab = tab.clone();
    let open = signal(false);
    let anchor = element_ref();
    let menu = dynamic(move || open.get().then(|| menu(&tab, &anchor, open, pick)));
    // The icon and the word in a row of their own: the menu is the
    // badge's child too, and is not spaced from them.
    let said = view()
        .flex_row()
        .items_center()
        .gap(px(BADGE_SPACE))
        .child(icon(
            || include_str!("../../../../assets/icons/indicators.svg"),
            BADGE_ICON,
        ))
        .child(
            text(WORD)
                .number_of_lines(1)
                .style_when(move || short.get(), |s| s.hidden()),
        );
    badges::floating(left, move || badge_width(short.get()), open)
        .element_ref(&anchor)
        .label(NAME)
        .test_id("chart-indicators")
        .child(said)
        .child(menu)
}

/// A row of the menu's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// The name of the group whose kinds are under it.
    Title(Group),
    Kind(Kind),
}

/// The rows for what is typed (`query`): the kinds whose names have every
/// word of it, whatever their case, each group's under its name.
fn rows(query: &str) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let found = |kind: &Kind| {
        let names = format!("{} {}", kind.name(), kind.label()).to_lowercase();
        words.iter().all(|word| names.contains(word.as_str()))
    };
    let mut rows = Vec::new();
    for group in Group::ALL {
        let kinds = Kind::ALL.into_iter().filter(|kind| kind.group() == group);
        let mut kinds = kinds.filter(found).map(Row::Kind).peekable();
        if kinds.peek().is_some() {
            rows.push(Row::Title(group));
            rows.extend(kinds);
        }
    }
    rows
}

/// Adds one of `kind` to the chart in `tab`, and arms `pick` for one of an
/// anchored kind. Of a kind a chart has one of, the one there shows again.
fn add(tab: &TabContext<ChartSettings>, kind: Kind, pick: Pick) {
    let settings = tab.settings.get_untracked();
    let mut indicators = settings.indicators().to_vec();
    let held = indicators.iter_mut().find(|held| held.kind() == kind);
    if let Some(held) = held.filter(|_| kind.single()) {
        *held = held.clone().with_hidden(false);
        tab.save(&settings.with_indicators(indicators));
        return;
    }
    indicators.push(Indicator::new(kind, &indicators));
    let added = indicators.len() - 1;
    tab.save(&settings.with_indicators(indicators));
    if kind.anchored() {
        pick.arm(added);
    }
}

/// The menu below `anchor` (the badge), which `open` says is open: in an
/// overlay, so it takes its presses wherever it hangs.
fn menu(
    tab: &TabContext<ChartSettings>,
    anchor: &ElementRef,
    open: Signal<bool>,
    pick: Pick,
) -> Overlay {
    let query = signal(String::new());
    let shown = computed(move || query.with(|query| rows(query)));
    let count = computed(move || shown.with(Vec::len));
    let list = element_ref();
    let scroll = RowScroll::new(list, ROW_HEIGHT, move || count.get());
    // The row the keyboard is on after every keystroke: the kind typed in
    // full, else the first.
    let first = move || {
        let typed = query.with(|query| query.trim().to_lowercase());
        shown.with(|rows| {
            let place = |wanted: &dyn Fn(Kind) -> bool| {
                let is = |row: &Row| matches!(row, Row::Kind(kind) if wanted(*kind));
                rows.iter().position(is)
            };
            let whole = place(&|kind| {
                [kind.name(), kind.label()]
                    .iter()
                    .any(|name| name.to_lowercase() == typed)
            });
            whole.or_else(|| place(&|_| true)).unwrap_or(0)
        })
    };
    let at = signal(untracked(first));
    effect(move || {
        let first = first();
        at.set(first);
        scroll.to(0.0);
        scroll.reveal(first);
    });
    let step = move |by: isize| {
        let next = shown.with_untracked(|rows| {
            let mut next = at.get_untracked();
            loop {
                next = next.checked_add_signed(by)?;
                match rows.get(next)? {
                    Row::Kind(_) => return Some(next),
                    Row::Title(_) => {}
                }
            }
        });
        match next {
            Some(next) => {
                at.set(next);
                scroll.reveal(next);
            }
            // Past the first kind is its group's name.
            None if by < 0 => scroll.to(0.0),
            None => {}
        }
    };
    let keys = KeyOptions {
        when: When::Always,
        repeat: true,
        ..KeyOptions::default()
    };
    on_key_with("down", keys, move |_| step(1));
    on_key_with("up", keys, move |_| step(-1));

    let choose: Rc<dyn Fn(Kind)> = {
        let tab = tab.clone();
        Rc::new(move |kind| {
            open.set(false);
            add(&tab, kind, pick);
        })
    };
    let field = {
        let choose = choose.clone();
        ui::text_field(query)
            .auto_focus(true)
            .placeholder("Search indicators…")
            .label("Search indicators")
            .test_id("chart-indicator-search")
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(theme::BORDER)
            .on_submit(move |_: &str| {
                let row = shown.with_untracked(|rows| rows.get(at.get_untracked()).copied());
                if let Some(Row::Kind(kind)) = row {
                    choose(kind);
                }
            })
    };
    let nothing = view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .text_color(theme::TEXT_MUTED)
        .style_when(move || count.get() > 0, |s| s.hidden())
        .child(text("No indicators match."));
    let kinds = scroll
        .drive(nsh_core::element::list(
            move || count.get(),
            move |place: Position| {
                let choose = choose.clone();
                let index = place.index();
                let row = computed(move || shown.with(|rows| rows.get(index).copied()));
                dynamic(move || {
                    Some(match row.get()? {
                        Row::Title(group) => title(group),
                        Row::Kind(kind) => entry(kind, index, at, choose.clone()),
                    })
                })
            },
        ))
        .estimated_item_size(px(ROW_HEIGHT))
        .element_ref(&list)
        .flex_1()
        .min_h(px(0.0));
    let height = move || {
        let most = (window().height.0 - AROUND_LIST).clamp(ROW_HEIGHT, LIST_ROWS * ROW_HEIGHT);
        (count.get() as f32 * ROW_HEIGHT).min(most)
    };
    let listed = view()
        .relative()
        .w_full()
        .flex_none()
        .h(move || px(height()))
        .flex_col()
        .child(kinds)
        .child(
            scroll
                .scrollbar("Scroll indicators")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .right(px(0.0)),
        );
    overlay()
        .anchor(anchor)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(2.0))
        .on_press_outside(move |_: &Point<Points>| open.set(false))
        .on_cancel(move || open.set(false))
        .child(
            view()
                .test_id("chart-indicator-menu")
                .w(px(MENU_WIDTH))
                .flex_col()
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT)
                .role(AccessibilityRole::Menu)
                .label(NAME)
                .child(field)
                .child(nothing)
                .child(listed),
        )
}

/// The name of `group` over its kinds, as a table's titles are.
fn title(group: Group) -> View {
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .px(px(10.0))
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            text(group.name())
                .number_of_lines(1)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::TEXT_MUTED),
        )
}

/// One kind of the menu, its row number `index`: its whole name, and its
/// short one at the row's far edge; filled, with a bar at its left edge,
/// while it is the row the keyboard or the pointer is on (`at`). A press
/// adds one (`choose`).
fn entry(kind: Kind, index: usize, at: Signal<usize>, choose: Rc<dyn Fn(Kind)>) -> View {
    let current = move || at.get() == index;
    view()
        .relative()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .pl(px(10.0))
        .pr(px(BESIDE_BAR))
        .role(AccessibilityRole::Menuitem)
        .label(format!("Add {}", kind.name()))
        .accessibility_state(move || AccessibilityState {
            selected: current(),
            ..Default::default()
        })
        .test_id(&format!("chart-indicator-add-{}", kind.id()))
        .style_when(current, |s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .on_mouse_enter(move |_: &MouseEvent| at.set(index))
        .on_press(move || choose(kind))
        .child(
            view()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .bottom(px(0.0))
                .w(px(EDGE))
                .bg(theme::ACCENT)
                .style_when(move || !current(), |s| s.hidden()),
        )
        .child(text(kind.name()).flex_1().min_w(px(0.0)).truncate())
        .child(
            text(kind.label())
                .flex_none()
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        )
}
