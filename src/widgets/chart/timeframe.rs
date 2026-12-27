//! The timeframe's badge, the menu it opens, and the settings panel's row of
//! the same.
//!
//! The badge is the first beside the plot's header ([`badges`]) and says
//! the interval charted (`1m`, `Tick`), which the header leaves to it.
//!
//! A press opens the menu below it: a grid with a line for each unit
//! ([`lines`]: ticks; seconds; minutes; hours; days, weeks and months), the
//! interval charted in the accent, and under it a field for one of the
//! user's own (`45m`), which joins its unit's line on every chart
//! ([`CustomIntervals`]) with an × that takes it away again. Pressing an
//! interval charts it, as the settings panel's select does, and closes the
//! menu, as Escape and a press outside it do.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::{
    Checked,
    overlay::{Align, Placement},
    prelude::*,
};

use super::{ChartSettings, badges, settings::Interval};
use crate::{
    data::ferris::{Timeframe, Unit},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when},
            intervals::{CustomIntervals, MOST_CUSTOM, STANDARD},
        },
    },
};

/// What the controls are named.
const NAME: &str = "Timeframe";
/// A cell of the menu's grid (its row 26 and its line), and how many are in a
/// row: a line with more goes on in another.
const CELL: f32 = 48.0;
const ROW: f32 = 27.0;
const COLUMNS: usize = 5;
/// The × of the user's own, inside its cell.
const REMOVE: f32 = 16.0;
/// The button after the field.
const ADD: f32 = 60.0;

/// What the menu says of what it cannot add.
const NO_INTERVAL: &str = "Not an interval. Try 45m, 10s, 2h, 3d, 2w or 1M.";

/// How wide the badge is while it says `interval`.
pub(super) fn badge_width(interval: Interval) -> f32 {
    badges::width(interval.label().len(), 0.0)
}

/// The menu's lines: ticks, then each unit's intervals from the shortest to
/// the longest (days, weeks and months are one), the `custom` ones among them
/// and the one `charted`, wherever it came from.
pub(super) fn lines(custom: &[Timeframe], charted: Interval) -> [Vec<Interval>; 5] {
    let mut all = STANDARD.to_vec();
    let more = custom.iter().copied().chain(match charted {
        Interval::Candles(timeframe) => Some(timeframe),
        Interval::Tick => None,
    });
    for timeframe in more {
        if !all.contains(&timeframe) {
            all.push(timeframe);
        }
    }
    all.sort_by(|a, b| a.seconds().total_cmp(&b.seconds()));
    let of = |units: &[Unit]| -> Vec<Interval> {
        let theirs = all.iter().filter(|kept| units.contains(&kept.unit()));
        theirs.copied().map(Interval::Candles).collect()
    };
    [
        vec![Interval::Tick],
        of(&[Unit::Second]),
        of(&[Unit::Minute]),
        of(&[Unit::Hour]),
        of(&[Unit::Day, Unit::Week, Unit::Month]),
    ]
}

/// Charts `interval` in `tab`, unless it does.
fn chart(tab: &TabContext<ChartSettings>, interval: Interval) {
    let settings = tab.settings.get_untracked();
    if settings.interval() != interval {
        tab.save(&settings.with_interval(interval));
    }
}

/// The badge that says the interval the chart in `tab` charts and opens
/// the menu of them, `left` points from the plot's view's left edge.
pub(super) fn badge(tab: &TabContext<ChartSettings>, left: impl Fn() -> f32 + 'static) -> View {
    let saved = tab.settings;
    let interval = computed(move || saved.with(ChartSettings::interval));
    let open = signal(false);
    let anchor = element_ref();
    // A tab that is not shown has no menu open: one left open would be
    // open again when the tab shows.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && open.get_untracked() {
            open.set(false);
        }
    });
    let custom = CustomIntervals::get();
    let menu = {
        let tab = tab.clone();
        dynamic(move || open.get().then(|| menu(&tab, custom, &anchor, open)))
    };
    badges::floating(left, move || badge_width(interval.get()), open)
        .element_ref(&anchor)
        .label(move || format!("{NAME} {}", interval.get().label()))
        .test_id("chart-timeframe")
        .tooltip(ui::hint(|| NAME.to_owned()))
        .child(text(move || interval.get().label()).number_of_lines(1))
        .child(menu)
}

/// The menu below `anchor` (the badge), which `open` says is open.
fn menu(
    tab: &TabContext<ChartSettings>,
    custom: CustomIntervals,
    anchor: &ElementRef,
    open: Signal<bool>,
) -> Overlay {
    let saved = tab.settings;
    let grid = {
        let tab = tab.clone();
        let interval = computed(move || saved.with(ChartSettings::interval));
        dynamic(move || {
            let own = custom.list();
            let rows: Vec<View> = lines(&own, interval.get())
                .iter()
                .flat_map(|line| line.chunks(COLUMNS))
                .map(|row| {
                    let cells = row.iter().enumerate().map(|(column, &interval)| {
                        let removes = match interval {
                            Interval::Candles(timeframe) if own.contains(&timeframe) => {
                                Some((custom, timeframe))
                            }
                            _ => None,
                        };
                        cell(&tab, interval, removes, open)
                            .style_when(move || column + 1 < COLUMNS, |s| s.border_r_1())
                    });
                    view()
                        .h(px(ROW))
                        .w_full()
                        .flex_row()
                        .border_b_1()
                        .border_color(theme::BORDER)
                        .children(cells.collect::<Vec<_>>())
                })
                .collect();
            view().w_full().flex_col().children(rows)
        })
    };

    let (draft, problem) = (signal(String::new()), signal(None::<String>));
    let add: Rc<dyn Fn()> = {
        let tab = tab.clone();
        Rc::new(move || {
            let typed = draft.get_untracked();
            if typed.trim().is_empty() {
                return problem.set(None);
            }
            let Some(timeframe) = Interval::typed(&typed) else {
                return problem.set(Some(NO_INTERVAL.to_owned()));
            };
            if !custom.add(timeframe) {
                return problem.set(Some(format!(
                    "{MOST_CUSTOM} intervals of your own at most: remove one first."
                )));
            }
            open.set(false);
            chart(&tab, Interval::Candles(timeframe));
        })
    };
    let submit = add.clone();
    let field = view()
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_row()
        .child(
            ui::text_field(draft)
                .auto_focus(true)
                .flex_1()
                .placeholder("Custom, e.g. 45m")
                .label("Custom interval")
                .test_id("chart-timeframe-custom")
                .on_submit(move |_: &str| submit()),
        )
        .child(
            ui::button("Add", ui::Tone::Normal)
                .w(px(ADD))
                .flex_none()
                .justify_center()
                .border_l_1()
                .border_color(theme::BORDER)
                .label("Add interval")
                .test_id("chart-timeframe-add")
                .on_press(move || add()),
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
                .test_id("chart-timeframe-menu")
                // The cells, and the menu's own edges.
                .w(px(COLUMNS as f32 * CELL + 2.0))
                .flex_col()
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT)
                .role(AccessibilityRole::Menu)
                .label(NAME)
                .child(grid)
                .child(
                    strip_when(move || problem.get(), Voice::Waiting)
                        .test_id("chart-timeframe-problem"),
                )
                .child(field),
        )
}

/// One interval of the menu, in the accent while it is the one charted. A
/// press charts it and closes the menu; the × of one the user added, where
/// `own` says which, takes it off every chart's menu.
fn cell(
    tab: &TabContext<ChartSettings>,
    interval: Interval,
    own: Option<(CustomIntervals, Timeframe)>,
    open: Signal<bool>,
) -> View {
    let (tab, saved) = (tab.clone(), tab.settings);
    let held = move || saved.with(|settings| settings.interval() == interval);
    let name = view()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .role(AccessibilityRole::Menuitem)
        .label(interval.label())
        .accessibility_state(move || AccessibilityState {
            checked: Some(if held() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .test_id(&format!("chart-timeframe-{}", interval.id()))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(held, |s| s.text_color(theme::ACCENT))
        .on_press(move || {
            open.set(false);
            chart(&tab, interval);
        })
        .child(text(interval.label()).number_of_lines(1).tabular_nums());
    let remove = own.map(|(custom, timeframe)| {
        ui::button("×", ui::Tone::Quiet)
            .w(px(REMOVE))
            .px(px(0.0))
            .flex_none()
            .justify_center()
            .label(format!("Remove {timeframe}"))
            .test_id(&format!("chart-timeframe-remove-{timeframe}"))
            .on_press(move || custom.remove(timeframe))
    });
    view()
        .w(px(CELL))
        .h_full()
        .flex_none()
        .flex_row()
        .border_color(theme::BORDER)
        .child(name)
        .child(remove)
}

/// The settings panel's row: a compact select of what the menu lists.
pub(super) fn row(tab: &TabContext<ChartSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let custom = CustomIntervals::get();
    let interval = computed(move || saved.with(ChartSettings::interval));
    let select = ui::compact_dropdown(
        move || {
            lines(&custom.list(), interval.get())
                .iter()
                .flatten()
                .map(|interval| SelectItem::new(interval.id(), interval.label()))
                .collect()
        },
        move || SharedString::from(interval.get().id()),
        move || interval.get().label(),
        move |id| chart(&tab, Interval::read(id)),
        NAME,
    );
    ui::label_edge_row(NAME).child(select)
}
