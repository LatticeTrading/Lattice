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
//!   over the bars, or in a pane of its own below them; for a kind that may
//!   be in either ([`super::Kind::single`]).
//! - Order, while another is drawn where it is: Up and Down change its place
//!   with the one before or after it, which moves its pane or its row, and
//!   the panel with them ([`Opened`]).
//! - What it is, for a kind that says so ([`super::Kind::about`]).

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{COLORS, Indicator, Input, Pick, Placement, beside, change, placed, shift};
use crate::{
    link::LinkColor,
    shell::clock::{self, Clock},
    theme,
    ui::{self, Side, Tone},
    widgets::{TabContext, chart::ChartSettings, common::number_field},
};

/// The panel's width.
const PANEL_WIDTH: Points = px(240.0);
/// The width of Up and Down together: a compact select's.
const ORDER: f32 = 90.0;

/// The indicator of a chart's view whose settings panel is open, by its
/// number.
#[derive(Clone, Copy)]
pub(crate) struct Opened(Signal<Option<usize>>);

impl Opened {
    /// None, under the view's owner.
    pub fn new() -> Self {
        Self(signal(None))
    }

    /// Whether it is that of the indicator `at` (tracked).
    pub fn is(self, at: usize) -> bool {
        self.0.get() == Some(at)
    }

    pub fn toggle(self, at: usize) {
        self.0
            .update(|open| *open = (*open != Some(at)).then_some(at));
    }

    pub fn close(self) {
        self.0.set(None);
    }
}

/// The settings panel of the indicator `at` of the chart in `tab`, below
/// `anchor` (its row's gear); none once the chart has no such indicator.
/// Its close button and Escape close it (`opened`), as picking its anchor
/// on the chart (`pick`) does.
pub(super) fn panel(
    tab: &TabContext<ChartSettings>,
    at: usize,
    pick: Pick,
    opened: Opened,
    anchor: &ElementRef,
) -> Option<Overlay> {
    let on_close = move || opened.close();
    let saved = tab.settings;
    let kind =
        saved.with_untracked(|settings| settings.indicators().get(at).map(Indicator::kind))?;
    let inputs = kind.inputs().iter().enumerate();
    let body = view()
        .test_id("chart-indicator-settings")
        .flex_col()
        .py(px(4.0))
        .children(inputs.map(|(number, input)| input_row(tab.clone(), at, number, *input)))
        .children(kind.anchored().then(|| anchor_row(tab, at, pick, on_close)))
        .children(kind.colored().then(|| color_row(tab.clone(), at)))
        .children((!kind.single()).then(|| placement_row(tab.clone(), at)))
        .child(order_row(tab, at, opened))
        .children(kind.about().map(about));
    Some(ui::settings_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        &format!("{} settings", kind.label()),
        on_close,
        body,
    ))
}

/// What the indicator is, in a sentence under its settings.
fn about(says: &'static str) -> Text {
    text(says)
        .px(px(10.0))
        .py(px(4.0))
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .test_id("chart-indicator-about")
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
        let prefs = clock.map(Clock::get).unwrap_or_default();
        clock::format_date_time(anchor as i64, prefs)
    };
    // Under the row at its right edge, as its control would be.
    let picks = ui::button("Pick on chart", Tone::Normal)
        .self_end()
        .mx(px(10.0))
        .mb(px(6.0))
        .py(px(3.0))
        .border_1()
        .border_color(theme::BORDER)
        .label("Pick the anchor on the chart")
        .test_id("chart-indicator-anchor-pick")
        .on_press(move || {
            pick.arm(at);
            on_close();
        });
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
        .child(picks)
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

/// "Order": where the indicator `at` is among those drawn where it is;
/// nothing while it is the only one. The panel goes with it (`opened`).
fn order_row(tab: &TabContext<ChartSettings>, at: usize, opened: Opened) -> View {
    let saved = tab.settings;
    let way = |up: bool, says: &'static str| {
        let tab = tab.clone();
        let there = computed(move || {
            saved.with(|settings| beside(settings.indicators(), at, up).is_some())
        });
        ui::button(says, Tone::Normal)
            .flex_1()
            .justify_center()
            .px(px(0.0))
            .label(format!("Move {}", says.to_lowercase()))
            .test_id(&format!("chart-indicator-{}", says.to_lowercase()))
            .disabled(move || !there.get())
            .on_press(move || {
                batch(|| {
                    if let Some(to) = shift(&tab, at, up) {
                        opened.0.set(Some(to));
                    }
                });
            })
    };
    let alone = move || {
        saved.with(|settings| {
            let listed = settings.indicators();
            let placement = listed.get(at).map(Indicator::placement);
            placement.is_none_or(|placement| placed(listed, placement).len() < 2)
        })
    };
    ui::label_edge_row("Order")
        .style_when(alone, |s| s.hidden())
        .child(
            view()
                .w(px(ORDER))
                .h(px(24.0))
                .flex_none()
                .flex_row()
                .bg(theme::SURFACE)
                .border_1()
                .border_color(theme::BORDER)
                .child(way(true, "Up"))
                .child(way(false, "Down").border_l_1().border_color(theme::BORDER)),
        )
}
