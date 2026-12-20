//! An indicator's settings panel, below its row's gear in the legend and
//! laid out as the chart's own ([`crate::widgets::chart::panel`]): a row a
//! setting, its name on the left and its control on the right, every
//! change saved in the chart's settings at once.
//!
//! - A row an input of the indicator's kind ([`Input`]): the compact
//!   number field for one of whole numbers (a length), a compact select of
//!   the values it takes for another (a multiplier, a period).
//! - Anchor, for a kind that is anchored ([`super::Kind::anchored`]): the
//!   time its anchor is at on the clock, and "Pick on chart", which closes
//!   the panel and arms the pick of another bar ([`Pick`]).
//! - Color: a compact select of the colors an indicator can be drawn in
//!   ([`COLORS`]), for a kind that is drawn in one of its own
//!   ([`super::Kind::colored`]).
//! - Placement: a compact select of where it is drawn ([`Placement`]):
//!   over the bars, or in a pane of its own below them.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{COLORS, Indicator, Input, Pick, Placement, change};
use crate::{
    link::LinkColor,
    shell::clock::{self, Clock},
    theme,
    ui::{self, Side},
    widgets::{TabContext, chart::ChartSettings, common::number_field},
};

/// The panel's width.
const PANEL_WIDTH: Points = px(240.0);

/// The settings panel of the indicator `at` of the chart in `tab`, below
/// `anchor` (its row's gear); none once the chart has no such indicator.
/// Its close button and Escape call `on_close`, as picking its anchor on
/// the chart (`pick`) does.
pub(super) fn panel(
    tab: &TabContext<ChartSettings>,
    at: usize,
    pick: Pick,
    anchor: &ElementRef,
    on_close: impl Fn() + Clone + 'static,
) -> Option<Overlay> {
    let saved = tab.settings;
    let kind =
        saved.with_untracked(|settings| settings.indicators().get(at).map(Indicator::kind))?;
    let inputs = kind.inputs().iter().enumerate();
    let body = view()
        .test_id("chart-indicator-settings")
        .flex_col()
        .py(px(4.0))
        .children(inputs.map(|(number, input)| input_row(tab.clone(), at, number, *input)))
        .children(
            kind.anchored()
                .then(|| anchor_row(tab, at, pick, on_close.clone())),
        )
        .children(kind.colored().then(|| color_row(tab.clone(), at)))
        .child(placement_row(tab.clone(), at));
    Some(ui::settings_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        &format!("{} settings", kind.label()),
        on_close,
        body,
    ))
}

/// The row of `input`, the `number`th of the indicator `at`'s kind.
fn input_row(tab: TabContext<ChartSettings>, at: usize, number: usize, input: Input) -> View {
    let saved = tab.settings;
    let value = move || {
        saved.with(|settings| {
            let indicator = settings.indicators().get(at);
            let value = indicator.and_then(|indicator| indicator.inputs().get(number));
            value.copied().unwrap_or(input.default)
        })
    };
    let set = move |next: f64| {
        change(&tab, at, |indicator| {
            Some(indicator.with_input(number, next))
        });
    };
    let row = ui::label_edge_row(input.label);
    if input.whole() {
        let field = number_field(
            move || value() as u16,
            input.least as u16..=input.most as u16,
            input.step as u16,
            move |next| set(f64::from(next)),
        )
        .label(input.label)
        .hint(format!(
            "{} to {}",
            input.text(input.least),
            input.text(input.most)
        ))
        .test_id(&format!("chart-indicator-{}", input.id));
        row.child(field)
    } else {
        let select = ui::compact_dropdown(
            move || {
                input
                    .values()
                    .map(|value| {
                        let text = input.text(value);
                        SelectItem::new(text.clone(), text)
                    })
                    .collect()
            },
            move || SharedString::from(input.text(value())),
            move || input.text(value()),
            move |picked| {
                let next = input.values().find(|value| input.text(*value) == picked);
                if let Some(next) = next {
                    set(next);
                }
            },
            input.label,
        );
        row.child(select)
    }
}

/// "Anchor": when the indicator `at` is computed from, and the button that
/// has another bar picked on the chart (`pick`), closing the panel
/// (`on_close`).
fn anchor_row(
    tab: &TabContext<ChartSettings>,
    at: usize,
    pick: Pick,
    on_close: impl Fn() + 'static,
) -> View {
    let saved = tab.settings;
    let clock = use_context::<Clock>();
    let time = move || {
        let anchor = saved.with(|settings| settings.indicators().get(at)?.anchor());
        let Some(anchor) = anchor else {
            return "Not set".to_owned();
        };
        // The day with its year, then the time of day: `Nov 14 2026 14:05`.
        let prefs = clock.map(Clock::get).unwrap_or_default();
        let date = clock::format_date(anchor as i64, prefs);
        let day_time = clock::format_day_time(anchor as i64, prefs);
        let (day, year) = date.rsplit_once(' ').unwrap_or((&date, ""));
        let time = day_time.strip_prefix(day).unwrap_or(&day_time);
        format!("{day} {year}{time}")
    };
    let picks = view()
        .flex_none()
        .px(px(8.0))
        .py(px(3.0))
        .border_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Button)
        .label("Pick the anchor on the chart")
        .test_id("chart-indicator-anchor-pick")
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || {
            pick.arm(at);
            on_close();
        })
        .child(text("Pick on chart").number_of_lines(1));
    view()
        .flex_col()
        .child(
            ui::label_edge_row("Anchor").child(
                text(time)
                    .number_of_lines(1)
                    .text_color(theme::TEXT_MUTED)
                    .test_id("chart-indicator-anchor"),
            ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .justify_end()
                .px(px(10.0))
                .pb(px(6.0))
                .text_size(px(11.0))
                .child(picks),
        )
}

/// "Color": the color the indicator `at` is drawn in.
fn color_row(tab: TabContext<ChartSettings>, at: usize) -> View {
    let saved = tab.settings;
    let color = move || {
        saved.with(|settings| {
            let indicator = settings.indicators().get(at);
            indicator.map_or(COLORS[0], Indicator::color)
        })
    };
    let select = ui::compact_dropdown(
        || {
            COLORS
                .iter()
                .map(|color| SelectItem::new(color.id(), color.label()))
                .collect()
        },
        move || SharedString::from(color().id()),
        move || color().label().to_owned(),
        move |id| {
            if let Some(color) = LinkColor::from_id(id) {
                change(&tab, at, |indicator| Some(indicator.with_color(color)));
            }
        },
        "Color",
    );
    ui::label_edge_row("Color").child(select)
}

/// "Placement": where the indicator `at` is drawn.
fn placement_row(tab: TabContext<ChartSettings>, at: usize) -> View {
    let saved = tab.settings;
    let placement = move || {
        saved.with(|settings| {
            let indicator = settings.indicators().get(at);
            indicator.map_or(Placement::Over, Indicator::placement)
        })
    };
    let select = ui::compact_dropdown(
        || {
            Placement::ALL
                .iter()
                .map(|placement| SelectItem::new(placement.id(), placement.label()))
                .collect()
        },
        move || SharedString::from(placement().id()),
        move || placement().label().to_owned(),
        move |id| {
            if let Some(placement) = Placement::from_id(id) {
                change(&tab, at, |indicator| {
                    Some(indicator.with_placement(placement))
                });
            }
        },
        "Placement",
    );
    ui::label_edge_row("Placement").child(select)
}
