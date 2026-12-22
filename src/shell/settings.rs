//! The Settings panel, which the Everything Bar's gear opens: the user's
//! preferences, which are the theme, how the bar's clock reads, and
//! whether and where notifications pop up.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::clock::{self, Clock};
use crate::{
    notify::{Corner, Notifications},
    theme::{self, ActiveTheme},
    ui::{self, Side, Tone},
};

/// How wide the panel is, where the window has room.
const PANEL_WIDTH: f32 = 450.0;
/// The width of the rows' name column.
const NAME_WIDTH: Points = px(120.0);

/// The Settings panel, below the right end of `anchor`. The popups' rows
/// show where there are `notifications` to pop up (under the shell).
pub(super) fn panel(
    active: ActiveTheme,
    clock: Clock,
    notifications: Option<Notifications>,
    anchor: &ElementRef,
    on_close: impl Fn() + Clone + 'static,
) -> Overlay {
    let rows = [hour_cycle_row(clock), time_zone_row(clock)]
        .into_iter()
        .chain(
            notifications
                .into_iter()
                .flat_map(|center| [popups_row(center), corner_row(center)]),
        );
    let body = view()
        .test_id("settings")
        .flex_col()
        .child(theme_row(active))
        .children(rows.map(|row| row.border_t_1().border_color(theme::BORDER)));
    // Computed, so a resize makes the panel again (back at its anchor) only
    // where the window is too narrow for all of it.
    let width = computed(|| (window().width.0 - 16.0).clamp(0.0, PANEL_WIDTH));
    ui::floating_panel(
        anchor,
        Side::Right,
        px(width.get()),
        "Settings",
        on_close,
        body,
    )
}

/// A row of the panel: its name, then the controls the caller adds.
fn row(name: &'static str) -> View {
    ui::sized_label_column_row(name, NAME_WIDTH)
}

/// "Theme", then the previous theme button, a dropdown of every theme
/// showing the current one, and the next theme button. The buttons wrap
/// around at either end of the list.
fn theme_row(active: ActiveTheme) -> View {
    let items: Vec<SelectItem> = theme::all()
        .iter()
        .map(|theme| SelectItem::new(theme.id, theme.name.clone()))
        .collect();
    let picker = ui::dropdown(
        move || items.clone(),
        move || SharedString::from(active.get().id),
        move || active.get().name.clone(),
        move |id| active.select(id),
        "Theme",
    );
    row("Theme")
        .child(step(active, -1, "‹", "Previous theme"))
        .child(picker)
        .child(step(active, 1, "›", "Next theme"))
}

/// One of the equal halves of a row that chooses between two: `says`,
/// called `label`, in the accent color while `selected`.
fn half(
    says: &'static str,
    label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    ui::button(says, Tone::Normal)
        .flex_1()
        .justify_center()
        .border_l_1()
        .border_color(theme::BORDER)
        .label(label)
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            ..Default::default()
        })
        .text_color(move || {
            if selected() {
                theme::ACCENT.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        })
        .on_press(on_press)
}

/// "Clock", then a choice of 24- or 12-hour time.
fn hour_cycle_row(clock: Clock) -> View {
    let choice = |says: &'static str, label: &'static str, hour12: bool| {
        half(
            says,
            label,
            move || clock.get().hour12 == hour12,
            move || clock.update(|prefs| prefs.hour12 = hour12),
        )
    };
    row("Clock")
        .child(choice("24h", "24-hour clock", false))
        .child(choice("12h", "12-hour clock", true))
}

/// "Popups", then whether a notification pops up as it arrives. Turned
/// on, one shows where they will.
fn popups_row(center: Notifications) -> View {
    let choice = |says: &'static str, label: &'static str, popups: bool| {
        half(
            says,
            label,
            move || center.prefs().popups == popups,
            move || {
                center.update(|prefs| prefs.popups = popups);
                center.preview();
            },
        )
    };
    row("Popups")
        .child(choice("On", "Notification popups on", true))
        .child(choice("Off", "Notification popups off", false))
}

/// "Popups at", then a dropdown of the window's corners. A pick shows one
/// there.
fn corner_row(center: Notifications) -> View {
    let items: Vec<SelectItem> = Corner::ALL
        .into_iter()
        .map(|corner| SelectItem::new(corner.id(), corner.label()))
        .collect();
    let picker = ui::dropdown(
        move || items.clone(),
        move || SharedString::from(center.prefs().corner.id()),
        move || center.prefs().corner.label().to_owned(),
        move |id| {
            if let Some(corner) = Corner::from_id(id) {
                center.update(|prefs| prefs.corner = corner);
                center.preview();
            }
        },
        "Popup corner",
    );
    row("Popups at").child(picker)
}

/// "Time zone", then a dropdown of the clock's UTC offsets.
fn time_zone_row(clock: Clock) -> View {
    let items: Vec<SelectItem> = clock::OFFSETS
        .iter()
        .map(|&offset| SelectItem::new(offset.to_string(), clock::offset_label(offset)))
        .collect();
    let picker = ui::dropdown(
        move || items.clone(),
        move || SharedString::from(clock.get().offset.to_string()),
        move || clock::offset_label(clock.get().offset),
        move |id| {
            if let Ok(offset) = id.parse::<i16>() {
                clock.update(|prefs| prefs.offset = offset);
            }
        },
        "Clock time zone",
    );
    row("Time zone").child(picker)
}

/// A square button that switches `by` themes along the list.
fn step(active: ActiveTheme, by: isize, glyph: &str, label: &'static str) -> View {
    ui::button(glyph, Tone::Normal)
        .w(ui::ROW_HEIGHT)
        .flex_none()
        .justify_center()
        .border_l_1()
        .border_color(theme::BORDER)
        .label(label)
        .on_press(move || active.step(by))
}
