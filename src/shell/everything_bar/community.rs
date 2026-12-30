//! Community: the layouts people share, beside the default ones in the Layout
//! Manager's browser ([`super::layouts`]).
//!
//! Over the cards are the cells that say what they go by ([`ORDERS`]), the search
//! field, and while there is a reason to a strip that says why there are none. A card is a preview with what the layout says of itself; a press looks
//! it up ([`Manager::look_up`]), and nothing opens before the user has seen it.
//!
//! Ferris gives them [`PAGE`] at a time, and the next ones are asked for where
//! the cards end. Every page asked for is watched while the cards show, and
//! what goes by popularity moves between two pages meanwhile: [`merged`] is what
//! keeps a layout from showing twice, or from going because it left one page
//! before the other was asked again.
//!
//! [`Community`] outlives the panel, so that "Back" from a layout leads to the
//! very place it was pressed at. The cards are the rows of a `list`, all one
//! height ([`ROW`]): only those in view are made, and nothing a stranger wrote
//! can push another card.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use nsh_core::{LiveRegion, prelude::*, time::unix_ms};

use super::{
    Manager,
    layouts::{AROUND, PREVIEW_HEIGHT, Part, shared_preview},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            CommunityLayouts, CommunityQuery, Ferris, LayoutOrder, LayoutSummary,
            layouts::{PAGE, Period},
        },
        net::{ApiError, QueryState},
        portfolio::short_address,
    },
    theme,
    ui::{self, RowScroll, Tone},
    widgets::common::{
        access::{Voice, strip},
        accounts::WalletNames,
        bitcoin::counted,
        search_picker::DEBOUNCE,
    },
};

/// What the cards can go by, as the cells offer it.
const ORDERS: [(LayoutOrder, &str); 4] = [
    (LayoutOrder::Popular(Period::Day), "Today"),
    (LayoutOrder::Popular(Period::Week), "This Week"),
    (LayoutOrder::Popular(Period::All), "All Time"),
    (LayoutOrder::New, "New"),
];

/// Around the cards and between two of them.
const INSET: f32 = 10.0;
const GAP: f32 = 12.0;
/// A card's name with what is over it, and a line of what is under it.
const NAME: f32 = 26.0;
const LINE: f32 = 17.0;
/// The lines of a description that show.
const DESCRIPTION_LINES: u32 = 2;
/// A row of cards: the preview, the name, two facts and the description, with
/// what is over and under them.
const ROW: f32 =
    2.0 * INSET + PREVIEW_HEIGHT.0 + NAME + LINE * 2.0 + LINE * DESCRIPTION_LINES as f32;
/// The line over the cards.
const RULE: f32 = 1.0;
/// How what was asked for last stands.
#[derive(Clone, Default, PartialEq)]
enum Standing {
    #[default]
    Loading,
    Here,
    /// The server is older than shared layouts.
    Unserved,
    /// No answer came at all.
    Unreachable,
    /// The server answered with this instead.
    Failed(String),
}

impl Standing {
    fn of(error: &ApiError) -> Self {
        if error.is_unserved() {
            Self::Unserved
        } else if error.is_outage() {
            Self::Unreachable
        } else {
            Self::Failed(error.message.clone())
        }
    }
}

/// What the cards show: the answers to one question, so far.
#[derive(Clone, Default, PartialEq)]
struct Shown {
    /// The order and the search they answer, once there is an answer.
    asked: Option<(LayoutOrder, String)>,
    layouts: Vec<Rc<LayoutSummary>>,
    /// How many there are with those not loaded yet.
    total: usize,
    /// Whether there is a page to ask for after these.
    more: bool,
}

/// The browser's state. It is there as long as the bar: the part and the order
/// stay for this run, the rest until the browser is left ([`Self::leave`]).
#[derive(Clone, Copy)]
pub(super) struct Community {
    /// None for a bar rendered on its own, which can ask nobody.
    ferris: Stored<Option<Ferris>>,
    /// The part of the browser shown last.
    pub(super) part: Signal<Part>,
    order: Signal<LayoutOrder>,
    /// What is in the search field, and what of it is asked for: the same once
    /// typing has stopped for [`DEBOUNCE`].
    typed: Signal<String>,
    search: Signal<String>,
    /// How many pages are asked for.
    pages: Signal<usize>,
    /// How far the cards are scrolled.
    place: Signal<f32>,
    shown: Signal<Shown>,
    standing: Signal<Standing>,
}

impl Community {
    pub(super) fn new() -> Self {
        Self {
            ferris: stored(DataServices::try_get().map(|services| services.ferris)),
            part: signal(Part::default()),
            order: signal(ORDERS[0].0),
            typed: signal(String::new()),
            search: signal(String::new()),
            pages: signal(1),
            place: signal(0.0),
            shown: signal(Shown::default()),
            standing: signal(Standing::default()),
        }
    }

    /// The browser was left for the manager, or closed: it starts over the next
    /// time, with nothing searched.
    pub(super) fn leave(self) {
        batch(|| {
            self.typed.set(String::new());
            self.search.set(String::new());
            self.pages.set(1);
            self.place.set(0.0);
            self.shown.set(Shown::default());
            self.standing.set(Standing::default());
        });
    }

    fn order_by(self, order: LayoutOrder) {
        if order != self.order.get_untracked() {
            batch(|| {
                self.order.set(order);
                self.pages.set(1);
            });
        }
    }

    /// Asks for the page after those there are.
    fn load_more(self) {
        batch(|| {
            self.shown.update(|shown| shown.more = false);
            self.pages.update(|pages| *pages += 1);
        });
    }

    /// Searches for what is typed once typing stops, and watches the pages
    /// asked for, both while the current owner is there.
    fn follow(self) {
        effect(move || {
            let typed = self.typed.with(|typed| typed.trim().to_owned());
            if typed == self.search.get_untracked() {
                return;
            }
            // Ended by the next key.
            spawn(async move {
                timer(DEBOUNCE).await;
                batch(|| {
                    self.search.set(typed);
                    self.pages.set(1);
                });
            });
        });
        effect(move || {
            let asked = (self.order.get(), self.search.get());
            let pages = self.pages.get();
            let Some(ferris) = self.ferris.get() else {
                self.standing.set(Standing::Unreachable);
                return;
            };
            let watch = |page: usize| {
                let query = CommunityQuery {
                    order: asked.0,
                    search: asked.1.clone(),
                    offset: page * PAGE,
                };
                let watch = ferris
                    .queries()
                    .watch(ferris.community_layouts_query(&query));
                watch.release_on_cleanup()
            };
            let states: Vec<_> = untracked(|| (0..pages).map(watch).collect());
            effect(move || {
                let read: Vec<_> = states.iter().map(|state| state.get()).collect();
                untracked(|| self.take(&asked, &read));
            });
        });
    }

    /// Shows what the pages of `asked` hold by now.
    fn take(self, asked: &(LayoutOrder, String), pages: &[QueryState<CommunityLayouts>]) {
        let answers: Vec<_> = pages
            .iter()
            .map_while(|page| page.data.as_deref())
            .collect();
        let mut shown = self.shown.get();
        let same = shown.asked.as_ref() == Some(asked);
        let standing = match pages.iter().find_map(|page| page.error.as_ref()) {
            Some(error) => Standing::of(error),
            None if answers.is_empty() && !same => Standing::Loading,
            None => Standing::Here,
        };
        if let Some(last) = answers.last() {
            let before: &[_] = if same { &shown.layouts } else { &[] };
            shown = Shown {
                layouts: merged(before, &answers, self.place.get() > 0.0),
                total: usize::try_from(last.total).unwrap_or(usize::MAX),
                more: answers.len() == pages.len()
                    && !last.layouts.is_empty()
                    && ((pages.len() * PAGE) as u64) < last.total,
                asked: Some(asked.clone()),
            };
        } else if !same && standing != Standing::Loading {
            // What there was answers another question.
            shown = Shown::default();
        }
        batch(|| {
            self.shown.set(shown);
            self.standing.set(standing);
        });
    }
}

/// The layouts of `pages`, each once, joined to those shown `before`. While the
/// cards are `scrolled` those shown stay where they are, as the pages now have
/// them, and what is new comes after them; else they are in the pages' order.
///
/// One shown before that no page has now either moved to a page that is older
/// than the move, or was removed. Which it was shows when that page is asked
/// again, so it stays, last, unless there is only the first page: the next one
/// is then still to come, and brings it.
fn merged(
    before: &[Rc<LayoutSummary>],
    pages: &[&CommunityLayouts],
    scrolled: bool,
) -> Vec<Rc<LayoutSummary>> {
    let listed = pages.iter().flat_map(|page| &page.layouts);
    let mut fresh = HashMap::new();
    for layout in listed.clone() {
        fresh.entry(layout.code.as_str()).or_insert(layout);
    }
    let left: Vec<_> = before
        .iter()
        .filter(|layout| pages.len() > 1 && !fresh.contains_key(layout.code.as_str()))
        .collect();
    let mut all = Vec::with_capacity(before.len().max(fresh.len()));
    let mut add = |layout: &Rc<LayoutSummary>, known: bool| {
        // Taken out, so that whatever names it next adds nothing.
        match fresh.remove(layout.code.as_str()) {
            Some(fresh) => all.push(fresh.clone()),
            None if known => all.push(layout.clone()),
            None => {}
        }
    };
    if scrolled {
        before.iter().for_each(|layout| add(layout, true));
        listed.for_each(|layout| add(layout, false));
        return all;
    }
    listed.for_each(|layout| add(layout, false));
    left.into_iter().for_each(|layout| add(layout, true));
    all
}

/// Community's part of the browser: one card a row when `narrow`, else two.
pub(super) fn gallery(manager: Manager, narrow: bool) -> View {
    let community = manager.community;
    let columns = if narrow { 1 } else { 2 };
    let field = ui::text_field(community.typed)
        .auto_focus(true)
        .placeholder("Search layouts…")
        .label("Search layouts")
        .test_id("community-search")
        .flex_none()
        .w_full();
    let orders = choices(
        "Order of the layouts",
        &ORDERS,
        move || community.order.get(),
        move |order| community.order_by(order),
    );
    // Hidden with nothing to say, and then without room.
    let said = dynamic(move || {
        community.said().map(|(said, voice)| {
            strip(said, voice)
                .flex_none()
                .border_t_1()
                .border_color(theme::BORDER)
                .test_id("community-said")
        })
    });
    // How many there are, for who does not see the cards change.
    let count = view()
        .absolute()
        .size(px(1.0))
        .overflow_hidden()
        .opacity(0.0)
        .pointer_events(PointerEvents::None)
        .accessibility_live_region(|| LiveRegion::Polite)
        .test_id("community-count")
        .child(text(move || community.count().unwrap_or_default()).number_of_lines(1));
    view()
        .test_id("community-layouts")
        .max_h(move || px((window().height.0 - AROUND).max(160.0)))
        .relative()
        .flex_col()
        .child(orders)
        .child(field)
        .child(said)
        .child(cards(manager, columns))
        .child(count)
}

impl Community {
    /// How the cards stand, when they do not speak for themselves.
    fn said(self) -> Option<(String, Voice)> {
        let searched = || self.search.with(|search| !search.is_empty());
        let (said, voice) = match self.standing.get() {
            Standing::Loading if searched() => ("Searching…".to_owned(), Voice::Plain),
            Standing::Loading => ("Loading…".to_owned(), Voice::Plain),
            Standing::Unserved => (
                "Shared layouts are not available yet.".to_owned(),
                Voice::Plain,
            ),
            Standing::Unreachable => (
                "No connection to Lattice's server.".to_owned(),
                Voice::Failed,
            ),
            Standing::Failed(message) => (
                format!("The layouts did not load: {message}"),
                Voice::Failed,
            ),
            Standing::Here if self.shown.with(|shown| !shown.layouts.is_empty()) => return None,
            Standing::Here if searched() => ("No layouts match.".to_owned(), Voice::Plain),
            Standing::Here => (
                "Nobody has shared a layout here yet.".to_owned(),
                Voice::Plain,
            ),
        };
        Some((said, voice))
    }

    /// How many cards there are, while there are any.
    fn count(self) -> Option<String> {
        let (here, total) = self
            .shown
            .with(|shown| (shown.layouts.len(), shown.total.max(shown.layouts.len())));
        let all = counted(total as f64, "layout", "layouts");
        (self.standing.get() == Standing::Here && here > 0).then(|| {
            if here < total {
                format!("{here} of {all}")
            } else {
                all
            }
        })
    }
}

/// The cards, `columns` to a row, scrolled by the app, and what is asked for
/// while they show.
fn cards(manager: Manager, columns: usize) -> View {
    let community = manager.community;
    let rows = computed(move || {
        community
            .shown
            .with(|shown| shown.layouts.len().div_ceil(columns))
    });
    let list = element_ref();
    let scroll = RowScroll::new(list, ROW, move || rows.get());

    // Another question starts at the top. Before the answers are followed,
    // which may be here already.
    let first = Cell::new(true);
    effect(move || {
        community.order.get();
        community.search.with(|_| ());
        if !first.replace(false) {
            scroll.to(0.0);
        }
    });
    community.follow();
    // Back where it was left, once there is something to scroll; from then on
    // the place is wherever the cards are.
    let resumed = Cell::new(false);
    effect(move || {
        if !resumed.get() {
            if !scroll.is_laid_out() {
                return;
            }
            resumed.set(true);
            scroll.to(community.place.get_untracked());
        }
        community.place.set(scroll.offset());
    });
    effect(move || {
        if scroll.at_end() && community.shown.with(|shown| shown.more) {
            untracked(|| community.load_more());
        }
    });

    let cards = scroll
        .drive(nsh_core::element::list(
            move || rows.get(),
            move |at: Position| {
                let cell = |column: usize| {
                    let layout = computed(move || {
                        let index = at.index() * columns + column;
                        community.shown.with(|shown| {
                            let order = shown.asked.as_ref()?.0;
                            Some((shown.layouts.get(index)?.clone(), order))
                        })
                    });
                    view().flex_1().min_w(px(0.0)).child(dynamic(move || {
                        let (layout, order) = layout.get()?;
                        Some(card(manager, &layout, order))
                    }))
                };
                view()
                    .h(px(ROW))
                    .w_full()
                    .flex_row()
                    .gap(px(GAP))
                    .p(px(INSET))
                    .children((0..columns).map(cell))
            },
        ))
        .estimated_item_size(px(ROW))
        .element_ref(&list)
        .label("Community layouts")
        .flex_1()
        .min_h(px(0.0));
    // The scroll keys are the cards' while the pointer is over them, as the
    // platform's keyboard scrolling follows the pointer.
    let hovered = signal(false);
    scroll.bind_keys(move || hovered.get());
    view()
        .w_full()
        .h(move || px(rows.get() as f32 * ROW + RULE))
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .relative()
        .flex_col()
        .border_t_1()
        .border_color(theme::BORDER)
        .style_when(move || rows.get() == 0, |style| style.hidden())
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(cards)
        .child(
            scroll
                .scrollbar("Scroll layouts")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .right(px(0.0)),
        )
}

/// One layout: where its widgets are, and what it says of itself, every line
/// cut where the card ends. The whole card is the button, and lights its
/// preview's edge under the pointer, as a default layout's does.
fn card(manager: Manager, layout: &LayoutSummary, order: LayoutOrder) -> View {
    let hovered = signal(false);
    let names = WalletNames::get();
    let code = layout.code.clone();
    let line = |said: String| {
        text(said)
            .h(px(LINE))
            .line_height(px(LINE))
            .min_w(px(0.0))
            .number_of_lines(1)
    };
    let signed = layout.signed_by.map(|address| {
        let address = format!("{address:#x}");
        let called = names.name_of(&address);
        let called = called.unwrap_or_else(|| short_address(&address));
        line(format!("Signed by {called}")).flex_1()
    });
    view()
        .w_full()
        .flex_col()
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label(format!("Look at {}", layout.name))
        .test_id(&format!("community-{code}"))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(move || manager.look_up(code.clone()))
        .child(shared_preview(
            &format!("community-{}-preview", layout.code),
            PREVIEW_HEIGHT,
            &layout.preview,
            move || hovered.get(),
        ))
        .child(
            view().h(px(NAME)).pt(px(8.0)).child(
                text(layout.name.clone())
                    .h(px(NAME - 8.0))
                    .line_height(px(NAME - 8.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::TEXT)
                    .number_of_lines(1),
            ),
        )
        .child(
            view()
                .h(px(LINE))
                .flex_row()
                .gap(px(8.0))
                .children(signed)
                .child(line(held(layout)).flex_none()),
        )
        .child(line(opened(layout, order, unix_ms())))
        .children(layout.description.clone().map(|description| {
            text(description)
                .h(px(LINE * DESCRIPTION_LINES as f32))
                .line_height(px(LINE))
                .number_of_lines(DESCRIPTION_LINES)
        }))
}

/// How much is in it; one page goes without saying.
fn held(layout: &LayoutSummary) -> String {
    let widgets = counted(layout.widget_count as f64, "widget", "widgets");
    match layout.pages {
        0 | 1 => widgets,
        pages => format!("{pages} pages, {widgets}"),
    }
}

/// How often it was opened, in the time `order` goes by; when it was shared
/// for one that was not opened then, and among the newest.
fn opened(layout: &LayoutSummary, order: LayoutOrder, now_ms: f64) -> String {
    let (uses, when) = match order {
        LayoutOrder::Popular(Period::Day) => (layout.uses_in_period.unwrap_or(0), " today"),
        LayoutOrder::Popular(Period::Week) => (layout.uses_in_period.unwrap_or(0), " this week"),
        LayoutOrder::Popular(_) | LayoutOrder::New => (layout.uses, ""),
    };
    let times = (uses > 0).then(|| format!("{}{when}", counted(uses as f64, "time", "times")));
    let shared = layout
        .created_ms
        .filter(|_| uses == 0 || order == LayoutOrder::New)
        .map(|made_ms| format!("Shared {}", ago(now_ms - made_ms)));
    match (shared, times) {
        (Some(shared), Some(times)) => format!("{shared}, opened {times}"),
        (Some(shared), None) => shared,
        (None, Some(times)) => format!("Opened {times}"),
        (None, None) => "Not opened yet".to_owned(),
    }
}

/// How long ago `since_ms` is, in the largest unit there is a whole one of. A
/// server's clock may run ahead of this one.
fn ago(since_ms: f64) -> String {
    let minutes = (since_ms / 60_000.0).floor();
    let (count, one, many) = match minutes {
        _ if minutes < 1.0 => return "just now".to_owned(),
        _ if minutes < 60.0 => (minutes, "minute", "minutes"),
        _ if minutes < 1440.0 => (minutes / 60.0, "hour", "hours"),
        _ => (minutes / 1440.0, "day", "days"),
    };
    format!("{} ago", counted(count.floor(), one, many))
}

/// A row of equal cells called `label` that picks one of `all`: the picked one
/// is filled, and its name in the accent color.
pub(super) fn choices<T: Copy + PartialEq + 'static>(
    label: &'static str,
    all: &[(T, &'static str)],
    picked: impl Fn() -> T + Copy + 'static,
    pick: impl Fn(T) + Copy + 'static,
) -> View {
    let cell = |(index, &(choice, name)): (usize, &(T, &'static str))| {
        let cell = ui::button(name, Tone::Normal)
            .flex_1()
            .justify_center()
            .text_color(theme::TEXT_MUTED)
            .role(AccessibilityRole::Tab)
            .label(name)
            .accessibility_state(move || AccessibilityState {
                selected: picked() == choice,
                ..Default::default()
            })
            .style_when(
                move || picked() == choice,
                |style| style.bg(theme::SURFACE).text_color(theme::ACCENT),
            )
            .on_press(move || pick(choice));
        if index == 0 {
            cell
        } else {
            cell.border_l_1().border_color(theme::BORDER)
        }
    };
    view()
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Tablist)
        .label(label)
        .children(all.iter().enumerate().map(cell))
}

#[cfg(test)]
mod tests;
