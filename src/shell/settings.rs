//! The Settings panel, which the Everything Bar's gear opens: the user's
//! preferences, which are the theme, how the bar's clock reads, and
//! whether and where notifications pop up; then the app's version and its
//! updates.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    clock::{self, Clock},
    update_prompt,
};
use crate::{
    notify::{Corner, Notifications},
    theme::{self, ActiveTheme},
    ui::{self, Side, Tone},
    updates::{IN_PAGE, Interval, Origin, State, Step, Updates},
    widgets::common::access::{Voice, strip},
};

/// How wide the panel is, where the window has room.
const PANEL_WIDTH: f32 = 450.0;
/// The width of the rows' name column.
const NAME_WIDTH: Points = px(120.0);

/// The Settings panel, below the right end of `anchor`. The popups' rows
/// show where there are `notifications` to pop up, and the version's where
/// there are `updates` (under the shell).
pub(super) fn panel(
    active: ActiveTheme,
    clock: Clock,
    notifications: Option<Notifications>,
    updates: Option<Updates>,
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
        .children(rows.map(|row| row.border_t_1().border_color(theme::BORDER)))
        .children(updates.map(updates_rows));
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

/// One of the equal cells of a row that chooses between a few: `says`,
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

/// The version and its updates: the row that checks for a newer one, what
/// came of it, what to do with it, then how often the app checks by itself
/// and whether it installs what it finds.
fn updates_rows(updates: Updates) -> View {
    let lined = |row: View| {
        row.h(ui::ROW_HEIGHT + px(1.0))
            .border_t_1()
            .border_color(theme::BORDER)
    };
    // On the web the version's row has the one thing there is to do.
    let answers = computed(move || {
        !IN_PAGE
            && updates
                .state
                .with(|state| state.release.is_some() && state.step != Step::Checking)
    });
    view()
        .w_full()
        .flex_col()
        .child(lined(version_row(updates)))
        .child(update_status(updates))
        .child(dynamic(move || {
            answers
                .get()
                .then(|| update_prompt::cells(updates, update_prompt::Place::Settings))
        }))
        .child(lined(check_row(updates)))
        .children((!IN_PAGE).then(|| lined(install_row(updates))))
}

/// The version that runs: as `nsh package` built it, else this crate's (a
/// development build).
fn version() -> String {
    nsh_core::element::app_info()
        .and_then(|info| info.version)
        .unwrap_or_else(|| format!("{} (development)", env!("CARGO_PKG_VERSION")))
}

/// What the cell of the version's row does, as the update has it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VersionAction {
    Check {
        waits: bool,
    },
    /// Opens the prompt, which says what changed.
    View,
    /// Refreshes the page (the web).
    Refresh,
}

impl VersionAction {
    fn of(state: &State) -> Self {
        match state.step {
            Step::Checking | Step::Installing => Self::Check { waits: true },
            _ if state.release.is_none() => Self::Check { waits: false },
            _ if IN_PAGE => Self::Refresh,
            _ => Self::View,
        }
    }
}

/// "Version", the one that runs, and the cell that checks for a newer one,
/// shows what the one found changes, or refreshes the page.
fn version_row(updates: Updates) -> View {
    let action = computed(move || updates.state.with(VersionAction::of));
    let cell = |says: &'static str, tone: Tone| {
        ui::button(says, tone)
            .flex_none()
            .border_l_1()
            .border_color(theme::BORDER)
    };
    row("Version")
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .border_l_1()
                .border_color(theme::BORDER)
                .child(text(version()).number_of_lines(1)),
        )
        .child(dynamic(move || match action.get() {
            VersionAction::Check { waits } => cell("Check now", Tone::Normal)
                .label("Check for updates")
                .test_id("update-check")
                .disabled(waits)
                .on_press(move || updates.check(Origin::User)),
            VersionAction::View => cell("What's new", Tone::Accent)
                .label("See what the new version changes")
                .test_id("update-view")
                .on_press(move || updates.show()),
            VersionAction::Refresh => cell("Refresh", Tone::Accent)
                .label("Refresh the page to update")
                .test_id("update-refresh")
                .on_press(move || updates.install_now()),
        }))
}

/// What the last check, or the update it found, has to say; a download
/// fills it.
fn update_status(updates: Updates) -> impl IntoElement {
    let state = updates.state;
    let downloading =
        computed(move || state.with(|state| matches!(state.step, Step::Downloading { .. })));
    let said = computed(move || state.with(update_said));
    dynamic(move || {
        let status = if downloading.get() {
            download_status(state)
        } else {
            let (voice, says) = said.get()?;
            strip(says, voice)
        };
        // The strip's own left edge keeps its color.
        Some(
            view()
                .test_id("update-status")
                .w_full()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(status),
        )
    })
}

/// A download: what of it is here, over how much of the row it fills.
fn download_status(state: Signal<State>) -> View {
    let line = |what: Text, figure: Text| {
        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(what.number_of_lines(1))
            .child(figure.flex_none().number_of_lines(1).tabular_nums())
    };
    let of = move |figure: fn(&Step) -> String| move || state.with(|state| figure(&state.step));
    view()
        .relative()
        .w_full()
        .role(AccessibilityRole::Progressbar)
        .child(ui::progress_fill(move || {
            state.with(|state| update_prompt::fraction(&state.step))
        }))
        .child(
            view()
                .w_full()
                .flex_col()
                .gap(px(2.0))
                .px(px(10.0))
                .py(px(5.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .child(line(
                    text(move || state.with(|state| format!("Downloading {}", state.version())))
                        .text_color(theme::TEXT),
                    text(of(update_prompt::share)).text_color(theme::TEXT),
                ))
                .child(line(text("Received"), text(of(update_prompt::figures)))),
        )
}

/// What there is to say of an update that is not downloading.
fn update_said(state: &State) -> Option<(Voice, String)> {
    let version = state.version();
    Some(match &state.step {
        Step::Idle | Step::Downloading { .. } => return None,
        Step::Checking => (Voice::Plain, "Checking for updates…".to_owned()),
        Step::Newest => (Voice::Passed, "Lattice is up to date.".to_owned()),
        Step::Unavailable => (
            Voice::Plain,
            "A development build does not update itself.".to_owned(),
        ),
        Step::Failed(error) if state.release.is_none() => (
            Voice::Failed,
            format!("Could not check for updates: {error}"),
        ),
        Step::Failed(error) => (Voice::Failed, format!("The update failed: {error}")),
        Step::Found => (Voice::Waiting, format!("{version} is available.")),
        Step::Ready if IN_PAGE => (
            Voice::Waiting,
            "A new version is ready. Refresh the page to use it.".to_owned(),
        ),
        Step::Ready => (
            Voice::Passed,
            format!("{version} installs when you quit Lattice."),
        ),
        Step::Installing if IN_PAGE => (Voice::Plain, "Refreshing…".to_owned()),
        Step::Installing => (Voice::Plain, format!("Installing {version}…")),
    })
}

/// "Check updates", then how often the app checks for a newer version by itself.
fn check_row(updates: Updates) -> View {
    let choices = Interval::ALL.map(|every| {
        let (says, label) = match every {
            Interval::Off => ("Off", "Do not check for updates automatically"),
            Interval::Hourly => ("1 h", "Check for updates every hour"),
            Interval::SixHours => ("6 h", "Check for updates every 6 hours"),
            Interval::TwelveHours => ("12 h", "Check for updates every 12 hours"),
            Interval::Daily => ("24 h", "Check for updates every 24 hours"),
        };
        half(
            says,
            label,
            move || updates.interval.get() == every,
            move || updates.choose_interval(every),
        )
        .tooltip(ui::hint(move || label.to_owned()))
    });
    row("Check updates").children(choices)
}

/// "Install updates", then whether a version found waits for the user's word or
/// installs as the app quits.
fn install_row(updates: Updates) -> View {
    let choice = |says: &'static str, label: &'static str, on_quit: bool| {
        half(
            says,
            label,
            move || updates.on_quit.get() == on_quit,
            move || updates.choose_on_quit(on_quit),
        )
        .tooltip(ui::hint(move || label.to_owned()))
    };
    row("Install updates")
        .child(choice(
            "When asked",
            "Nothing downloads until you say so",
            false,
        ))
        .child(choice(
            "On quit",
            "Updates download in the background and install when you quit",
            true,
        ))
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
