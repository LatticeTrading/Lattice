//! The Data Chart's settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - The lines, as flush blocks at its top, in their order: a stroke of the
//!   line's color and its name, then a cell each for the side its values are
//!   read on (a press moves it to the other), the days it is averaged over, a
//!   place further up, and × to take it out. The last line stays, as does the
//!   last one read on the right, whose values the plot's axis has. As change,
//!   all are read on the right.
//! - Range, Scale, Style: compact selects; Show Grid: the square checkbox.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::{DataChartSession, Shown, ink},
    settings::{DataChartSettings, RANGE, SCALE, STYLE, Scale, Side as Axis, Smooth},
};
use crate::{
    theme,
    ui::{self, Side, Tone},
    widgets::{
        TabContext,
        common::{
            Shared,
            choice::{Choice, choice_row},
        },
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// A line's height, and its cells' widths: `Right`, `Raw ▾`, a glyph.
const LINE_HEIGHT: Points = px(28.0);
const AXIS_WIDTH: Points = px(52.0);
const SMOOTH_WIDTH: Points = px(62.0);
const GLYPH_WIDTH: Points = px(28.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(
    session: &Rc<DataChartSession>,
    tab: &TabContext<DataChartSettings>,
) -> Overlay {
    let (saved, shown) = (tab.settings, session.shown);
    let ids = computed(move || {
        saved.with(|settings| {
            let lines = settings.lines().into_iter();
            lines.map(|line| line.id).collect::<Vec<_>>()
        })
    });
    let list = {
        let tab = tab.clone();
        view()
            .flex_col()
            .role(AccessibilityRole::List)
            .label("Lines charted")
            .child(each(
                move || ids.get(),
                |id: &String| id.clone(),
                move |id, _| line(id.get_untracked(), ids, shown, &tab),
            ))
    };
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(DataChartSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &RANGE))
        .child(choice_row(tab, &SCALE))
        .child(choice_row(tab, &STYLE))
        .child(ui::label_edge_row("Show Grid").child(grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Data Chart settings",
        close,
        view()
            .test_id("data-chart-settings")
            .flex_col()
            .child(list)
            .child(options),
    )
}

/// The line `id` names, one of `ids`.
fn line(
    id: String,
    ids: Memo<Vec<String>>,
    shown: Signal<Shared<Shown>>,
    tab: &TabContext<DataChartSettings>,
) -> View {
    let saved = tab.settings;
    // Its place, and it as the chart last had it.
    let place = {
        let id = id.clone();
        computed(move || ids.with(|ids| ids.iter().position(|held| *held == id)))
    };
    let charted = {
        let id = id.clone();
        computed(move || {
            shown.with(|shown| {
                let lines = &shown.0.chart.lines;
                let line = lines.iter().find(|line| line.id == id)?;
                let alone = lines
                    .iter()
                    .filter(|line| line.is_drawn() && line.side == Axis::Right)
                    .count()
                    == 1;
                Some((
                    line.name.clone(),
                    line.side,
                    line.usual,
                    // What the axis cannot be moved from.
                    !line.is_drawn() || (alone && line.side == Axis::Right),
                ))
            })
        })
    };
    let name = {
        let id = id.clone();
        computed(move || {
            let name = charted.with(|charted| charted.as_ref().map(|(name, ..)| name.clone()));
            name.unwrap_or_else(|| id.clone())
        })
    };
    let first = move || place.get().is_none_or(|at| at == 0);

    let what = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .tooltip(ui::hint(move || name.get()))
        .child(
            view()
                .w(px(12.0))
                .h(px(2.0))
                .flex_none()
                .bg(move || ink(place.get().unwrap_or_default()).get()),
        )
        .child(text(move || name.get()).flex_1().min_w(px(0.0)).truncate());
    let cell = |view: View, width: Points| {
        view.w(width)
            .flex_none()
            .justify_center()
            .px(px(0.0))
            .border_l_1()
            .border_color(theme::BORDER)
    };

    let side = move || charted.with(|charted| charted.as_ref().map(|(_, side, ..)| *side));
    let axis = {
        let (tab, id) = (tab.clone(), id.clone());
        let fixed = move || {
            let held = charted.with(|charted| charted.as_ref().is_none_or(|(.., held)| *held));
            held || saved.with(|settings| settings.scale() == Scale::Change)
        };
        let read = move || side().map_or("–", Axis::label).to_owned();
        let cell_view = view()
            .h_full()
            .flex()
            .items_center()
            .role(AccessibilityRole::Button)
            .label(move || format!("Axis of {}: {}", name.get(), read()))
            .tooltip(ui::hint(|| "The side its values are read on".to_owned()))
            .test_id(&format!("data-chart-axis-{id}"))
            .hover(|s| s.bg(theme::SURFACE))
            .active(|s| s.bg(theme::BORDER))
            .disabled(fixed)
            .disabled_style(|s| s.opacity(0.5))
            .on_press(move || {
                let moved = charted.with_untracked(|charted| {
                    let (_, side, usual, _) = charted.as_ref()?;
                    let next = side.other();
                    Some((next != *usual).then_some(next))
                });
                if let Some(axis) = moved {
                    tab.save(&saved.get_untracked().with_axis(&id, axis));
                }
            })
            .child(text(read).number_of_lines(1));
        cell(cell_view, AXIS_WIDTH)
    };
    let smooth = {
        let (tab, of) = (tab.clone(), id.clone());
        let held = computed(move || {
            saved.with(|settings| {
                let line = settings.lines().into_iter().find(|line| line.id == of);
                line.map_or(Smooth::Raw, |line| line.smooth())
            })
        });
        let of = id.clone();
        let select = ui::dropdown(
            || {
                let choices = Smooth::ALL.iter();
                choices
                    .map(|choice| SelectItem::new(choice.id(), choice.label()))
                    .collect()
            },
            move || SharedString::from(held.get().id()),
            move || held.get().label().to_owned(),
            move |picked| {
                if let Some(smooth) = Smooth::from_id(picked) {
                    tab.save(&saved.get_untracked().with_smooth(&of, smooth));
                }
            },
            "Days averaged",
        );
        view()
            .w(SMOOTH_WIDTH)
            .h_full()
            .flex_none()
            .flex_row()
            .test_id(&format!("data-chart-smooth-{id}"))
            .tooltip(ui::hint(|| {
                "The mean of the last 7 or 30 days, once there are as many".to_owned()
            }))
            .child(select)
    };
    let raise = {
        let (tab, id) = (tab.clone(), id.clone());
        let button = ui::button("↑", Tone::Normal)
            .label(move || format!("Move {} up", name.get()))
            .test_id(&format!("data-chart-raise-{id}"))
            .disabled(first)
            .on_press(move || tab.save(&saved.get_untracked().raising(&id)));
        cell(button, GLYPH_WIDTH)
    };
    let remove = {
        let tab = tab.clone();
        let button = ui::button("×", Tone::Quiet)
            .label(move || format!("Remove {}", name.get()))
            .test_id(&format!("data-chart-remove-{id}"))
            .disabled(move || ids.with(|ids| ids.len() <= 1))
            .on_press(move || tab.save(&saved.get_untracked().without(&id)));
        cell(button, GLYPH_WIDTH)
    };
    view()
        .h(LINE_HEIGHT + px(1.0))
        .w_full()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(what)
        .child(axis)
        .child(smooth)
        .child(raise)
        .child(remove)
}
