//! The shared Everything Bar.
//!
//! On Windows it is the window's title bar too: the window has no system
//! frame, the bar's empty stretches drag it, and the bar ends in the window
//! buttons ([`window_button`]). macOS and Linux keep the system's title bar,
//! and the web build gets none because the browser owns that chrome.
//!
//! Left to right: the wordmark, the wallet ([`wallet`]), the Layout
//! Manager's button (its panel also leads to the default layouts,
//! [`layouts`], and to those people share, [`community`], shows a shared
//! layout looked up by its code or link, [`found`], which a link leads the
//! web's page to, [`links`], and shares one, [`share`]) and the pages;
//! in the middle the link button, the symbol search ([`search`]) and New
//! Widget; then a newer version's button while there is one ([`update`]),
//! the clock, the connection status ([`connections`]), the notifications'
//! bell ([`bell`]), Settings and, on Windows, minimize, maximize/restore
//! and close.

use nsh_base::tooltip;
use nsh_core::{
    desktop::{TitleBarOptions, WindowAttributes, WindowControl, WindowFrameStyle, WindowMode},
    element::{ImageSrc, desktop::current_window},
    platform::Os,
    prelude::*,
};

use self::connections::Connections;
use super::{
    clock::{self, Clock},
    settings,
};
use crate::{
    data::DataServices,
    layout::{self, shared::Asked},
    notify::Notifications,
    storage,
    storage::StoredWorkspace,
    theme::{self, ActiveTheme},
    ui::{self, Side, Tone},
    updates::Updates,
    widgets::picker::{Picker, Target},
};

mod bell;
mod community;
mod connections;
mod found;
mod layouts;
mod links;
mod search;
mod share;
#[cfg(test)]
mod tests;
mod update;
mod wallet;

pub const BAR_HEIGHT: Points = px(40.0);

const PANEL_WIDTH: Points = px(340.0);

/// What is above and below the body of a panel that hangs from the bar: the
/// shell's padding, the bar, the panel's title bar and its lower edge, and as
/// much again as the padding under the panel.
const AROUND_PANEL: f32 = 8.0 + BAR_HEIGHT.0 + 40.0 + 1.0 + 11.0;

/// A page's cell in a panel, as wide as in a roomy bar.
const CELL_WIDTH: f32 = 32.0;

/// A destructive Layout Manager action waiting for the user to confirm it.
#[derive(Clone, PartialEq)]
enum Pending {
    /// Delete (or, for the last page, empty) the page with this id.
    Clear(usize),
    /// Replace every page with an imported, already validated workspace.
    Import(Box<StoredWorkspace>),
}

#[derive(Clone, PartialEq)]
struct Feedback {
    error: bool,
    message: String,
}

/// What the Layout Manager's open panel shows. One more is a line here and its
/// panel in [`bar`]; what it shows it of is in its variant, or in a state of
/// its own beside [`Manager::found`].
#[derive(Clone, Copy, Default, PartialEq)]
enum Face {
    /// The manager itself, at which every opening starts.
    #[default]
    Manager,
    /// The default layouts and Community's ([`layouts`]).
    Layouts,
    /// A shared layout that was looked up ([`found`]).
    Found,
    /// The form that shares a layout, and then what it shared ([`share`]).
    Share,
    /// What this device shared ([`share`]).
    Shares,
}

/// The Layout Manager's state. It lives as long as the bar, so a pasted or
/// generated code survives closing and reopening the panel.
#[derive(Clone, Copy)]
struct Manager {
    open: Signal<bool>,
    face: Signal<Face>,
    /// The shared layout looked up last.
    found: found::Lookup,
    /// The form that shares, and what this device shared.
    share: share::Share,
    /// The layouts browsed.
    community: community::Community,
    code: Signal<String>,
    pending: Signal<Option<Pending>>,
    feedback: Signal<Option<Feedback>>,
}

impl Manager {
    fn new() -> Self {
        Self {
            open: signal(false),
            face: signal(Face::default()),
            found: found::Lookup::new(),
            share: share::Share::new(),
            community: community::Community::new(),
            code: signal(String::new()),
            pending: signal(None),
            feedback: signal(None),
        }
    }

    fn close(self) {
        self.open.set(false);
        self.show(Face::default());
    }

    /// Shows `face` in the panel. What the one before it was asking, saying or
    /// waiting for goes with it.
    fn show(self, face: Face) {
        self.pending.set(None);
        self.feedback.set(None);
        self.found.forget();
        self.share.leave();
        self.face.set(face);
        if face == Face::Manager {
            self.community.leave();
        }
    }

    fn toggle(self) {
        if self.open.get_untracked() {
            self.close();
        } else {
            self.open.set(true);
        }
    }

    fn report(self, error: bool, message: impl Into<String>) {
        self.feedback.set(Some(Feedback {
            error,
            message: message.into(),
        }));
    }

    fn ask(self, pending: Pending) {
        self.feedback.set(None);
        self.pending.set(Some(pending));
    }

    /// Reads what was pasted: a backup is asked about before it replaces
    /// anything, a shared layout's code or link looked up.
    fn request_import(self) {
        match Asked::read(&self.code.get_untracked()) {
            Ok(Asked::Backup(imported)) => self.ask(Pending::Import(imported)),
            Ok(Asked::Layout(id)) => self.look_up(id),
            Err(error) => {
                self.pending.set(None);
                self.report(true, error);
            }
        }
    }

    fn confirm(self, workspace: Signal<StoredWorkspace>) {
        let Some(pending) = self.pending.get_untracked() else {
            return;
        };
        self.pending.set(None);
        match pending {
            Pending::Clear(id) => {
                let mut state = workspace.get_untracked();
                let Some(number) = page_number(&state, id) else {
                    return;
                };
                layout::clear_page(&mut state, id);
                match persist(&state) {
                    Ok(()) => {
                        workspace.set(state);
                        self.report(false, format!("Layout {number} cleared."));
                    }
                    Err(error) => self.report(true, error),
                }
            }
            Pending::Import(imported) => match persist(&imported) {
                Ok(()) => {
                    workspace.set(*imported);
                    self.report(false, "Layout imported.");
                }
                Err(error) => self.report(true, error),
            },
        }
    }
}

pub fn bar(
    workspace: Signal<StoredWorkspace>,
    active_theme: ActiveTheme,
    clock: Clock,
    picker: Picker,
) -> impl IntoElement {
    let manager = Manager::new();
    links::follow(manager);
    let now = clock::ticking_seconds();
    let settings_open = signal(false);
    // None for a bar rendered on its own, as some tests do: the indicator
    // then has nothing to say.
    let services = DataServices::try_get();
    let status = services.as_ref().map(|services| services.status);
    let connections = Connections::new();
    // None for a bar rendered on its own: there is then nothing to be told,
    // so no bell, and Settings has no popups to place.
    let notifications = Notifications::try_get();
    let bell = notifications.map(bell::Bell::new);
    // None for a bar rendered on its own: Settings then says nothing of
    // updates either.
    let updates = Updates::try_get();
    let bar_ref = element_ref();
    // On Windows the bar is the title bar: the window drops the system's
    // frame (it keeps its resize borders, shadow and snapping) and the bar
    // draws minimize, maximize/restore and close. macOS and Linux keep them
    // in the system's title bar. Off desktops (the browser owns the chrome
    // on web) this does nothing.
    let own_chrome = os() == Os::Windows;
    let main_window = current_window();
    let mut window_attributes = WindowAttributes::default();
    window_attributes.title = Some("Lattice".to_owned());
    if own_chrome {
        window_attributes.frame = Some(WindowFrameStyle::None);
    } else {
        window_attributes.title_bar = Some(TitleBarOptions::default());
    }
    main_window.set(window_attributes);
    // The window's state changes with every move and resize; the bar only
    // redraws its middle button when the mode does.
    let maximized = computed(move || {
        main_window
            .state()
            .is_some_and(|state| state.mode == WindowMode::Maximized)
    });

    // The old app's breakpoint for compact controls.
    let compact = computed(|| window().width.0 <= 768.0);
    // Whether the browser of layouts has room for one preview a row only.
    let narrow = computed(|| window().width.0 < layouts::NARROW_BELOW);
    // The pages and the active one are all the bar shows of the workspace:
    // a widget's settings being saved rebuilds nothing here.
    let pages = computed(move || {
        workspace.with(|state| {
            let ids: Vec<usize> = state.pages.iter().map(|page| page.id).collect();
            (ids, state.active_page_id)
        })
    });

    let wordmark = dynamic(move || {
        let compact = compact.get();
        view()
            .test_id("wordmark")
            .h_full()
            .flex()
            .items_center()
            .flex_shrink_0()
            .px(px(if compact { 12.0 } else { 16.0 }))
            .text_size(px(if compact { 12.0 } else { 14.0 }))
            .font_weight(FontWeight::BOLD)
            .child(text("LATTICE"))
    });

    // Made once, outside every `dynamic`: its panel hangs from it. None for
    // a bar rendered on its own, which has no wallet to show.
    let wallet = services.as_ref().map(|services| {
        let (wallet, trading) = (services.wallet.clone(), services.trading.clone());
        wallet::WalletCell::new(wallet, trading, manager.share.wallet_open)
    });
    let wallet_button = wallet.as_ref().map(wallet::WalletCell::button);

    let layouts = dynamic(move || {
        let (ids, active) = pages.get();
        let compact = compact.get();
        let page_width = if compact { 28.0 } else { 32.0 };

        let layout_button = fitted_segment("Layout")
            .test_id("layout-button")
            .label("Layout manager")
            .on_press(move || manager.toggle());

        let pages = ids
            .iter()
            .enumerate()
            .map(|(index, &id)| {
                let selected = id == active;
                page_cell(index + 1, page_width, move || selected)
                    .accessibility_state(move || AccessibilityState {
                        selected,
                        ..Default::default()
                    })
                    .on_press(move || {
                        workspace.update(|state| {
                            layout::select_page(state, id);
                            let _ = persist(state);
                        });
                    })
            })
            .collect::<Vec<_>>();

        let add_page = segment("+", page_width)
            .border_r_1()
            .label("Add layout page")
            .on_press(move || {
                workspace.update(|state| {
                    layout::add_page(state);
                    let _ = persist(state);
                });
            });

        view()
            .h_full()
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(layout_button)
            .children(pages)
            .child(add_page)
    });
    // What the sides hold, measured: a side is never narrower than that, so
    // in a narrow window the middle gives way instead of being drawn over
    // the Layout button and the pages (or the clock over New Widget).
    let left_width = signal(0.0_f32);
    let right_width = signal(0.0_f32);
    let left = view()
        .h_full()
        .flex()
        .items_center()
        .flex_shrink_0()
        .on_layout(move |bounds: &Bounds<Points>| fit(left_width, bounds))
        .child(wordmark)
        .children(wallet_button)
        .child(layouts);

    let new_widget = dynamic(move || {
        view()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(if compact.get() { 12.0 } else { 16.0 }))
            .border_l_1()
            .border_r_1()
            .border_color(theme::BORDER)
            .text_color(move || {
                if picker.is_open_for(Target::NewPane) {
                    theme::ACCENT.get()
                } else {
                    theme::TEXT_MUTED.get()
                }
            })
            .role(AccessibilityRole::Button)
            .label("New Widget")
            .test_id("new-widget")
            .accessibility_state(move || AccessibilityState {
                expanded: Some(picker.is_open_for(Target::NewPane)),
                has_popup: true,
                ..Default::default()
            })
            .on_press(move || picker.toggle(Target::NewPane))
            .child(text("+"))
            .child(text("New Widget").text_size(px(12.0)))
    });

    // Made once, outside every `dynamic`: the search field keeps its text,
    // focus and caret whatever changes around it. Wider than the old app's
    // 400pt where there is room, for the link button beside the field; in a
    // window too narrow for the sides and all of it, the field narrows and
    // what still does not fit is cut off at its right edge.
    let center_width = computed(|| match window().width.0 {
        width if width <= 768.0 => 320.0,
        width if width <= 1100.0 => 400.0,
        _ => 520.0,
    });
    let center = view()
        .w(move || px(center_width.get()))
        .min_w(px(0.0))
        .h_full()
        .flex_shrink(1.0)
        .overflow_hidden()
        .flex()
        .items_center()
        .child(search::search(workspace))
        .child(new_widget);

    let right = dynamic(move || {
        let compact = compact.get();
        let control_width = if compact { 36.0 } else { 40.0 };

        let zone = move || clock::offset_label(clock.get().offset);
        let time = view()
            .test_id("clock")
            .h_full()
            .flex()
            .items_center()
            .flex_shrink_0()
            .px(px(if compact { 12.0 } else { 16.0 }))
            .text_size(px(if compact { 11.0 } else { 12.0 }))
            .font_weight(FontWeight::MEDIUM)
            .border_l_1()
            .border_color(theme::BORDER)
            .label(move || format!("Time, {}", zone()))
            .tooltip(
                tooltip()
                    .placement(Placement::Bottom)
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(theme::PANEL)
                    .border_1()
                    .border_color(theme::BORDER)
                    .text_color(theme::TEXT)
                    .text_size(px(11.0))
                    .child(text(zone)),
            )
            .child(text(move || clock::format_time(now.get(), clock.get())));

        let connection = connections.indicator(control_width, status);
        let bell = bell.map(|bell| bell.button(control_width));
        let settings = icon_segment(control_width)
            .label("Application settings")
            .on_press(move || settings_open.update(|open| *open = !*open))
            .child(
                svg(ImageSrc::svg_markup(include_str!(
                    "../../assets/icons/settings.svg"
                )))
                .size(px(12.0)),
            );

        view()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .child(time)
            .child(connection)
            .children(bell)
            .child(settings)
    });

    let update_button = updates.map(|updates| update::button(updates, compact));

    // Apart from `right`, which maximizing must not rebuild.
    let window_buttons = dynamic(move || {
        own_chrome.then(|| {
            let width = if compact.get() { 36.0 } else { 40.0 };
            let (zoom_label, zoom_icon) = if maximized.get() {
                (
                    "Restore window",
                    include_str!("../../assets/icons/window-restore.svg"),
                )
            } else {
                (
                    "Maximize window",
                    include_str!("../../assets/icons/window-maximize.svg"),
                )
            };
            view()
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .child(window_button(
                    width,
                    WindowControl::Minimize,
                    "Minimize window",
                    include_str!("../../assets/icons/window-minimize.svg"),
                    theme::WARNING,
                ))
                .child(window_button(
                    width,
                    WindowControl::Maximize,
                    zoom_label,
                    zoom_icon,
                    theme::SUCCESS,
                ))
                .child(window_button(
                    width,
                    WindowControl::Close,
                    "Close window",
                    include_str!("../../assets/icons/window-close.svg"),
                    theme::DANGER,
                ))
        })
    });

    // The slots either side of the search are what there is to take the
    // window by: their empty stretches, the wordmark and the clock drag it,
    // and a double click maximizes it. The buttons in them still press.
    let left_slot = view()
        .flex_1()
        .min_w(move || px(left_width.get()))
        .h_full()
        .flex()
        .items_center()
        .window_drag(own_chrome)
        .child(left);
    let right_slot = view()
        .flex_1()
        .min_w(move || px(right_width.get()))
        .h_full()
        .flex()
        .items_center()
        .justify_end()
        .window_drag(own_chrome)
        .child(
            view()
                .h_full()
                .flex()
                .items_center()
                .flex_shrink_0()
                .on_layout(move |bounds: &Bounds<Points>| fit(right_width, bounds))
                .children(update_button)
                .child(right)
                .child(window_buttons),
        );
    let controls = view()
        .size_full()
        .flex_row()
        .items_center()
        .child(left_slot)
        .child(center)
        .child(right_slot);

    view()
        .element_ref(&bar_ref)
        .test_id("everything-bar")
        .role(AccessibilityRole::Toolbar)
        .label("Everything Bar")
        .h(BAR_HEIGHT)
        .w_full()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .border_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(controls)
        // Outside the bar's `dynamic`s so the panel, and the field's focus and
        // caret, survive workspace changes such as clearing a page.
        .child(dynamic(move || {
            if !manager.open.get() {
                return None;
            }
            Some(match manager.face.get() {
                Face::Manager => layout_manager(workspace, manager, &bar_ref),
                Face::Layouts => layouts::panel(workspace, manager, narrow.get(), &bar_ref),
                Face::Found => found::panel(workspace, manager),
                Face::Share => share::panel(workspace, manager, &bar_ref),
                Face::Shares => share::list(manager, &bar_ref),
            })
        }))
        .child(dynamic(move || {
            wallet
                .as_ref()
                .filter(|wallet| wallet.is_open())
                .map(wallet::WalletCell::panel)
        }))
        .child(dynamic(move || {
            bell.filter(|bell| bell.is_open())
                .map(|bell| bell.panel(clock))
        }))
        .child(dynamic(move || {
            settings_open.get().then(|| {
                settings::panel(
                    active_theme,
                    clock,
                    notifications,
                    updates,
                    &bar_ref,
                    move || settings_open.set(false),
                )
            })
        }))
        // Made when it opens and gone when it closes: nothing is read for
        // it meanwhile.
        .child(dynamic(move || {
            let services = services.clone().filter(|_| connections.is_open())?;
            Some(connections.panel(services, workspace, clock, now))
        }))
}

fn layout_manager(
    workspace: Signal<StoredWorkspace>,
    manager: Manager,
    anchor: &ElementRef,
) -> Overlay {
    let pages = dynamic(move || {
        let saved = workspace.get();
        saved
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let (number, id) = (index + 1, page.id);
                let active = id == saved.active_page_id;
                let line = if index == 0 { 0.0 } else { 1.0 };
                view()
                    .h(px(32.0 + line))
                    .w_full()
                    .flex()
                    .items_center()
                    .pl(px(10.0))
                    .border_t(px(line))
                    .border_color(theme::BORDER)
                    .text_size(px(11.0))
                    .text_color(theme::TEXT)
                    .child(text(format!("Layout {number}")))
                    .child(text(if active { " · active" } else { "" }).text_color(theme::ACCENT))
                    .child(view().flex_1())
                    .child(
                        ui::button("Clear", Tone::Quiet)
                            .border_l_1()
                            .border_color(theme::BORDER)
                            .label(format!("Clear layout {number}"))
                            .on_press(move || manager.ask(Pending::Clear(id))),
                    )
            })
            .collect::<Vec<_>>()
    });

    let share = ui::button("Share layouts", Tone::Normal)
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Share layouts")
        .on_press(move || manager.begin_sharing(workspace))
        .child(view().flex_1())
        .child(text("›").text_color(theme::TEXT_FAINT));
    let any_shared = computed(move || manager.share.count() > 0);
    let shares = dynamic(move || any_shared.get().then(|| share::shares_row(manager)));

    const BACKUP: &str = "Holds all your layouts, watched wallets included: for your own devices \
                          only. To give a layout to others, use Share layouts.";
    let generate = ui::button("Generate backup code", Tone::Normal)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .hint(BACKUP)
        .tooltip(ui::hint(|| BACKUP.to_owned()))
        .on_press(
            move || match layout::export_code(&workspace.get_untracked()) {
                Ok(code) => {
                    let copied = set_clipboard_text(code.clone());
                    manager.code.set(code);
                    manager.pending.set(None);
                    manager.report(false, "Backup code generated.");
                    // Since NSH 0.7 the clipboard says whether it took the
                    // code; a refusal (another app holding it) is not a copy.
                    spawn(async move {
                        if copied.await == ClipboardWrite::Failed {
                            manager.report(true, "Backup code generated; copy it from the field.");
                        } else {
                            manager.report(false, "Backup code generated and copied.");
                        }
                    });
                }
                Err(error) => manager.report(true, error),
            },
        );

    let code_input = ui::text_field(manager.code)
        .test_id("layout-code")
        .flex_1()
        .placeholder("Layout code, link or LATTICE1. code")
        .label("Layout code")
        .on_change(move |_: &str| {
            manager.pending.set(None);
            manager.feedback.set(None);
        })
        .on_submit(move |_: &str| manager.request_import());

    let import = ui::button("Import", Tone::Normal)
        .flex_none()
        .px(px(12.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .label("Import layout")
        .disabled(move || manager.code.get().trim().is_empty())
        .on_press(move || manager.request_import());

    let confirmation = dynamic(move || {
        let pending = manager.pending.get()?;
        let (question, action) = match &pending {
            Pending::Clear(id) => {
                let saved = workspace.get();
                let number = page_number(&saved, *id)?;
                let question = if saved.pages.len() == 1 {
                    format!("Remove every widget from layout {number}? This cannot be undone.")
                } else {
                    format!("Delete layout {number} and its widgets? This cannot be undone.")
                };
                (question, "Delete layout")
            }
            Pending::Import(_) => (
                "Replace all current layouts with this code? This cannot be undone.".to_owned(),
                "Replace layouts",
            ),
        };
        Some(
            view()
                .w_full()
                .flex_col()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(
                    view()
                        .p(px(10.0))
                        .text_size(px(11.0))
                        .role(AccessibilityRole::Alert)
                        .child(text(question)),
                )
                .child(
                    view()
                        .h(ui::ROW_HEIGHT)
                        .flex_row()
                        .border_t_1()
                        .border_color(theme::BORDER)
                        .child(
                            ui::button("Cancel", Tone::Normal)
                                .flex_1()
                                .justify_center()
                                .on_press(move || manager.pending.set(None)),
                        )
                        .child(
                            ui::button(action, Tone::Danger)
                                .flex_1()
                                .justify_center()
                                .border_l_1()
                                .border_color(theme::BORDER)
                                .on_press(move || manager.confirm(workspace)),
                        ),
                ),
        )
    });

    let feedback = dynamic(move || {
        manager.feedback.get().map(|feedback| {
            view()
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(if feedback.error {
                    theme::DANGER
                } else {
                    theme::SUCCESS
                })
                .role(AccessibilityRole::Alert)
                .child(text(feedback.message))
        })
    });

    let browse = ui::button("Browse Layouts", Tone::Normal)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .label("Browse layouts")
        .on_press(move || manager.show(Face::Layouts))
        .child(view().flex_1())
        .child(text("›").text_color(theme::TEXT_FAINT));

    // What is under the pages keeps its room, and in a low window they give
    // some of theirs.
    let below = view()
        .flex_none()
        .flex_col()
        .child(share)
        .child(shares)
        .child(
            view()
                .w_full()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(generate),
        )
        .child(
            view()
                // The field's full height plus the row's top border.
                .h(ui::ROW_HEIGHT + px(1.0))
                .flex_none()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(code_input)
                .child(import),
        )
        .child(confirmation)
        .child(feedback)
        .child(
            view()
                .w_full()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(browse),
        );
    let body = view()
        .test_id("layout-manager")
        .max_h(move || px(window().height.0 - AROUND_PANEL))
        .flex_col()
        .child(
            scroll()
                .max_h(px(240.0))
                .flex_shrink(1.0)
                .min_h(px(0.0))
                .role(AccessibilityRole::List)
                .label("Layout pages")
                .child(pages),
        )
        .child(below);

    ui::floating_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        "Layout Manager",
        None,
        move || manager.close(),
        body,
    )
}

/// The cell of a panel's title bar that leads back to the Layout Manager, which
/// led there.
fn back_button(manager: Manager) -> View {
    ui::button("‹ Back", Tone::Normal)
        .flex_none()
        .px(px(12.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .font_weight(FontWeight::NORMAL)
        .label("Back to Layout Manager")
        .on_press(move || manager.show(Face::Manager))
}

/// A row called `name` in a panel `width` wide with `cells`, each [`CELL_WIDTH`]
/// wide, for the pages of a layout ([`page_cell`]). Those that do not fit
/// beside the name are on lines under it. The group of them is `group`, for
/// assistive tech.
fn page_cells(name: &'static str, group: &'static str, width: Points, cells: Vec<View>) -> View {
    // Inside the panel's border and beside the name.
    let fit = (((width.0 - 2.0 - 78.0) / CELL_WIDTH) as usize).max(1);
    let lines = cells.len().div_ceil(fit);
    let mut cells = cells.into_iter();
    let rows = (0..lines).map(|line| {
        // The lines under the first own the edge between them.
        let edge = if line == 0 { 0.0 } else { 1.0 };
        let mut row: Vec<_> = cells.by_ref().take(fit).collect();
        if let Some(last) = row.pop() {
            row.push(last.border_r_1());
        }
        view()
            .h(ui::ROW_HEIGHT + px(edge))
            .w_full()
            .flex_row()
            .border_t(px(edge))
            .border_color(theme::BORDER)
            .children(row)
    });
    let rows: Vec<_> = rows.collect();
    let height = ui::ROW_HEIGHT.0 * lines as f32 + lines.saturating_sub(1) as f32;
    ui::label_column_row(name).h(px(height)).child(
        view()
            .flex_1()
            .min_w(px(0.0))
            .flex_col()
            .role(AccessibilityRole::Group)
            .label(group)
            .children(rows),
    )
}

/// The 1-based number the bar shows for a page.
fn page_number(state: &StoredWorkspace, id: usize) -> Option<usize> {
    state
        .pages
        .iter()
        .position(|page| page.id == id)
        .map(|index| index + 1)
}

fn persist(state: &StoredWorkspace) -> Result<(), String> {
    storage::save(state).map_err(|error| error.to_string())
}

/// Keeps `width` at what a side of the bar measures, written only when it
/// changes: the side's slot is laid out again with it.
fn fit(width: Signal<f32>, bounds: &Bounds<Points>) {
    let measured = bounds.size.width.0;
    if width.get_untracked() != measured {
        width.set(measured);
    }
}

fn segment(label: &str, width: f32) -> View {
    icon_segment(width).child(text(label.to_owned()))
}

/// A page by its `number`, pressed in while `selected`: in the bar the page that
/// shows, in the form that shares those that go.
fn page_cell(number: usize, width: f32, selected: impl Fn() -> bool + Copy + 'static) -> View {
    segment(&number.to_string(), width)
        .text_color(move || {
            if selected() {
                theme::ACCENT.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        })
        .bg(move || {
            if selected() {
                theme::ACCENT.opacity(0.10).get()
            } else {
                theme::SURFACE.get()
            }
        })
}

fn fitted_segment(label: &str) -> View {
    view()
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .px(px(12.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .text_size(px(12.0))
        .child(text(label.to_owned()))
}

/// One of the window's buttons, in the old app's colors: amber, green and
/// red under the pointer. It has no press handler: the platform hit-tests
/// the view as the system's own button (Windows 11's snap layouts open over
/// maximize) and carries its press out.
fn window_button(
    width: f32,
    control: WindowControl,
    label: &'static str,
    icon: &'static str,
    hovered: theme::Role,
) -> View {
    icon_segment(width)
        .role(AccessibilityRole::Button)
        .label(label)
        .window_control(control)
        .transition_colors()
        .hover(move |style| style.bg(theme::BACKGROUND).text_color(hovered))
        .child(svg(ImageSrc::svg_markup(icon)).size(px(12.0)))
}

fn icon_segment(width: f32) -> View {
    view()
        .h_full()
        .w(px(width))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .px(px(8.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .text_size(px(12.0))
}
