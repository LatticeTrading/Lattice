//! The Layout Manager's browser of layouts, in two parts ([`Part`]): what
//! people share ([`super::community`]), and the default layouts (the old app's
//! Community Layouts panel): a gallery of the templates ([`templates::ALL`]),
//! each a preview of where its widgets go, its name and what it is for.
//! Pressing one starts a page from it ([`templates::apply`]) and closes the
//! panel: the active page when it has no widget, a new page otherwise, so no
//! page loses what it had.
//!
//! It takes the Layout Manager's place below the bar; "Back" in its title bar
//! returns to the manager.
//!
//! [`preview`] is how any layout is drawn small, a shared one too
//! ([`shared_preview`]).

use nsh_core::{LineHeight, prelude::*};

use super::{AROUND_PANEL, BAR_HEIGHT, Manager, back_button, community, persist};
use crate::{
    data::ferris::LayoutPreview,
    layout::templates::{self, Template},
    storage::StoredWorkspace,
    theme,
    ui::{self, Side},
    widgets::WidgetKind,
};

/// The old panel's width: two previews side by side.
const PANEL_WIDTH: Points = px(620.0);
/// Windows narrower than this get one preview a row, in a panel as wide as
/// the Layout Manager.
pub(super) const NARROW_BELOW: f32 = 640.0;
pub(super) const PREVIEW_HEIGHT: Points = px(112.0);
/// What is above and below either part when the panel is where it opens: what is
/// around any panel's body, and the cells of the two parts.
pub(super) const AROUND: f32 = AROUND_PANEL + ui::ROW_HEIGHT.0;

/// The two parts of the browser.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Part {
    #[default]
    Default,
    Community,
}

/// The browser at the part shown last, below `anchor`; `narrow` for a window
/// with room for one preview a row.
pub(super) fn panel(
    workspace: Signal<StoredWorkspace>,
    manager: Manager,
    narrow: bool,
    anchor: &ElementRef,
) -> Overlay {
    let part = manager.community.part;
    let parts = community::choices(
        "Layouts",
        &[(Part::Default, "Default"), (Part::Community, "Community")],
        move || part.get(),
        move |picked| {
            manager.feedback.set(None);
            part.set(picked);
        },
    );
    let body = view()
        .flex_col()
        .child(parts)
        .child(dynamic(move || match part.get() {
            Part::Default => defaults(workspace, manager, narrow),
            Part::Community => community::gallery(manager, narrow),
        }));
    ui::floating_panel(
        anchor,
        Side::Left,
        if narrow {
            super::PANEL_WIDTH
        } else {
            PANEL_WIDTH
        },
        "Browse Layouts",
        Some(back_button(manager)),
        move || manager.close(),
        body,
    )
}

/// The default layouts' gallery.
fn defaults(workspace: Signal<StoredWorkspace>, manager: Manager, narrow: bool) -> View {
    let intro = view().p(px(10.0)).text_color(theme::TEXT_MUTED).child(
        text(
            "Choose a layout to open on a new page, or on the current page if it has no \
                 widgets. Your other pages stay unchanged.",
        )
        .line_height(LineHeight::Multiple(1.5)),
    );

    // Only a layout that could not be saved has anything to say: one that
    // was closes the panel.
    let error = dynamic(move || {
        let feedback = manager.feedback.get().filter(|feedback| feedback.error)?;
        Some(
            view()
                .px(px(10.0))
                .pb(px(10.0))
                .text_color(theme::DANGER)
                .role(AccessibilityRole::Alert)
                .child(text(feedback.message)),
        )
    });

    let apply = move |template: &'static Template| {
        let mut state = workspace.get_untracked();
        templates::apply(&mut state, template, workspace_height());
        match persist(&state) {
            Ok(()) => batch(|| {
                workspace.set(state);
                manager.close();
            }),
            Err(error) => manager.report(true, error),
        }
    };

    let mut gallery = view()
        .grid()
        .grid_cols(if narrow { 1 } else { 2 })
        .gap(px(12.0))
        .px(px(10.0))
        .pb(px(12.0))
        .role(AccessibilityRole::List)
        .label("Default layouts");
    for template in templates::ALL {
        gallery = gallery.child(card(template, apply));
    }

    view()
        .test_id("default-layouts")
        .flex_col()
        .text_size(px(11.0))
        .child(
            scroll()
                .max_h(move || px((window().height.0 - AROUND).max(160.0)))
                .child(view().flex_col().child(intro).child(error).child(gallery)),
        )
}

/// The workspace's height: the window's, less the shell's padding around
/// it and the bar above it.
fn workspace_height() -> f32 {
    window().height.0 - 16.0 - BAR_HEIGHT.0
}

/// One template: its preview, its name and what it is for. The whole card
/// is the button, and lights its preview's edge under the pointer.
fn card(template: &'static Template, on_apply: impl Fn(&'static Template) + 'static) -> View {
    let hovered = signal(false);
    view()
        .min_w(px(0.0))
        .flex_col()
        .role(AccessibilityRole::Button)
        .label(format!("Apply {} layout", template.name))
        .hint(template.description)
        .test_id(&format!("default-layout-{}", template.id))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(move || on_apply(template))
        .child(preview(
            &format!("default-layout-{}-preview", template.id),
            PREVIEW_HEIGHT,
            [templates::COLUMNS, templates::ROWS],
            template
                .panels
                .iter()
                .map(|panel| ([panel.x, panel.y, panel.w, panel.h], panel.label)),
            move || hovered.get(),
        ))
        .child(
            view()
                .pt(px(8.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .child(text(template.name)),
        )
        .child(
            view()
                .pt(px(4.0))
                .text_color(theme::TEXT_MUTED)
                .child(text(template.description).line_height(LineHeight::Multiple(1.5))),
        )
}

/// A layout drawn small: a box for each of `panes`, `[x, y, w, h]` on the
/// design's columns and rows, called what stands beside it. The panes lie
/// within the design. It is `height` high, and its edge lights while `lit`; `id` is its test id.
pub(super) fn preview<'a>(
    id: &str,
    height: Points,
    [columns, rows]: [u32; 2],
    panes: impl IntoIterator<Item = ([u32; 4], &'a str)>,
    lit: impl Fn() -> bool + 'static,
) -> View {
    /// Between two boxes, and half as much again around them all.
    const GAP: f32 = 4.0;
    const AROUND: f32 = 6.0;
    // A box ends a gap before its cells do, so what holds them reaches a gap
    // further than they show. Shares of its size and no grid tracks: a design
    // can have more rows than the preview has points.
    let share = |edge: u32, of: u32| relative(edge as f32 / of.max(1) as f32);
    let boxes = panes.into_iter().map(|([x, y, w, h], label)| {
        view()
            .absolute()
            .left(share(x, columns))
            .right(share(columns.saturating_sub(x + w), columns))
            .top(share(y, rows))
            .bottom(share(rows.saturating_sub(y + h), rows))
            .mr(px(GAP))
            .mb(px(GAP))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .border_1()
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .text_size(px(10.0))
            .text_color(theme::TEXT_MUTED)
            .child(
                text(label.to_owned())
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .px(px(2.0))
                    .number_of_lines(1),
            )
    });
    view()
        .test_id(id)
        .relative()
        .w_full()
        .h(height)
        .border_1()
        .border_color(theme::BORDER)
        .style_when(lit, |style| style.border_color(theme::ACCENT))
        .bg(theme::BACKGROUND)
        .child(
            view()
                .absolute()
                .left(px(AROUND))
                .top(px(AROUND))
                .right(px(AROUND - GAP))
                .bottom(px(AROUND - GAP))
                .children(boxes),
        )
}

/// The [`preview`] of a shared layout, its widgets called by their names.
pub(super) fn shared_preview(
    id: &str,
    height: Points,
    design: &LayoutPreview,
    lit: impl Fn() -> bool + 'static,
) -> View {
    let panes = design
        .panes
        .iter()
        .map(|pane| ([pane.x, pane.y, pane.w, pane.h], kind_label(&pane.kind)));
    preview(id, height, [design.columns, design.rows], panes, lit)
}

/// What the widget a shared layout names `kind` is called: a dash for one this
/// build does not know.
pub(super) fn kind_label(kind: &str) -> &'static str {
    WidgetKind::from_id(kind).map_or("–", WidgetKind::title)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nsh_engine::EngineConfig;
    use nsh_testing::{Headless, MemoryStorage, WAIT};

    use super::*;
    use crate::{
        layout,
        shell::{clock::Clock, everything_bar::bar},
        theme::ActiveTheme,
        widgets::picker::Picker,
    };

    const MANAGER: &str = "id:layout-manager";
    const GALLERY: &str = "id:default-layouts";

    /// The bar over the saved workspace (one blank page when nothing is
    /// saved), with a line reporting the committed workspace.
    #[component]
    fn Harness() -> impl IntoElement {
        let mut saved = crate::storage::load();
        layout::normalize(&mut saved);
        let workspace = signal(saved);
        view()
            .size_full()
            .flex_col()
            .child(bar(
                workspace,
                ActiveTheme::restore(),
                Clock::restore(),
                Picker::new(),
            ))
            .child(text(move || {
                let state = workspace.get();
                format!(
                    "Pages {} active {} widgets {}",
                    state.pages.len(),
                    state.active_page_id,
                    layout::widget_ids(&state).len()
                )
            }))
    }

    fn start(width: f32) -> Headless {
        launch(MemoryStorage::new([]), width, "Pages 1 active 1 widgets 0")
    }

    /// The bar over what `storage` holds, once it reports `workspace`.
    fn launch(storage: Arc<MemoryStorage>, width: f32, workspace: &str) -> Headless {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(width), px(800.0)),
            storage: Some(storage),
            ..EngineConfig::new(nsh_testing::windowed_root::<Harness>())
        })
        .unwrap();
        app.wait_for(workspace).unwrap();
        app
    }

    fn browse(app: &mut Headless) {
        app.press("Layout manager").unwrap();
        app.wait_for(MANAGER).unwrap();
        app.press("Browse layouts").unwrap();
        app.wait_for(GALLERY).unwrap();
        assert!(!app.screen().matches(MANAGER).unwrap());
    }

    #[test]
    fn the_gallery_offers_every_default_layout_at_any_width() {
        for width in [1280.0, 480.0] {
            let mut app = start(width);
            browse(&mut app);
            for template in templates::ALL {
                let card = format!("label:Apply {} layout", template.name);
                assert!(app.screen().matches(&card).unwrap(), "{card} at {width}");
                assert!(app.shows(template.description), "{card} at {width}");
            }
            // Two to a row where the window has room, one where it has
            // not; either way the panel is inside the window.
            let card = |at: usize| {
                let id = format!("default-layout-{}", templates::ALL[at].id);
                placed(&app, &id)
            };
            let (first, second) = (card(0), card(1));
            if width < NARROW_BELOW {
                assert_eq!(second.origin.x, first.origin.x);
                assert!(second.origin.y >= first.bottom());
            } else {
                assert_eq!(second.origin.y, first.origin.y);
                assert!(second.origin.x >= first.right());
            }
            let gallery = placed(&app, "default-layouts");
            assert!(gallery.origin.x.0 >= 0.0 && gallery.right().0 <= width);
        }
    }

    #[test]
    fn a_default_layout_opens_on_a_blank_page_and_on_a_new_one_after_it() {
        let storage = MemoryStorage::new([]);
        let mut app = launch(storage.clone(), 1280.0, "Pages 1 active 1 widgets 0");
        let (first, second) = (&templates::ALL[0], &templates::ALL[2]);

        browse(&mut app);
        app.press(&format!("Apply {} layout", first.name)).unwrap();
        app.wait_for(&format!("Pages 1 active 1 widgets {}", first.panels.len()))
            .unwrap();
        // Applying closes the panel, and the next opening is the manager's.
        app.wait_for_gone(GALLERY, WAIT).unwrap();

        browse(&mut app);
        app.press(&format!("Apply {} layout", second.name)).unwrap();
        let both = format!(
            "Pages 2 active 2 widgets {}",
            first.panels.len() + second.panels.len()
        );
        app.wait_for(&both).unwrap();

        // Both pages are saved: the next launch opens with them.
        drop(app);
        launch(storage, 1280.0, &both);
    }

    #[test]
    fn back_returns_to_the_manager_and_closing_the_gallery_closes_both() {
        let mut app = start(1280.0);
        browse(&mut app);
        app.press("Back to Layout Manager").unwrap();
        app.wait_for(MANAGER).unwrap();
        assert!(!app.screen().matches(GALLERY).unwrap());

        browse_again(&mut app);
        app.press("Close Browse Layouts").unwrap();
        app.wait_for_gone(GALLERY, WAIT).unwrap();
        assert!(!app.screen().matches(MANAGER).unwrap());

        // The bar's button opens the manager, not the gallery it left.
        app.press("Layout manager").unwrap();
        app.wait_for(MANAGER).unwrap();
        assert!(!app.screen().matches(GALLERY).unwrap());

        browse_again(&mut app);
        app.press_key("Escape").unwrap();
        app.wait_for_gone(GALLERY, WAIT).unwrap();
        assert!(app.shows("Pages 1 active 1 widgets 0"));
    }

    /// Where layout put the view whose test id is `id`.
    fn placed(app: &Headless, id: &str) -> Bounds<Points> {
        let nodes = app.screen().layout_nodes().into_iter();
        nodes
            .filter(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.bounds)
            .next()
            .unwrap_or_else(|| panic!("{id} is not on screen"))
    }

    #[test]
    fn a_preview_draws_each_widget_where_its_template_puts_it() {
        let mut app = start(1280.0);
        browse(&mut app);
        let nodes = app.screen().layout_nodes();
        // A box's edge, to the point layout rounds it to.
        let near = |at: Points, expected: f32| (at.0 - expected).abs() <= 1.0;
        for template in templates::ALL {
            let id = format!("default-layout-{}-preview", template.id);
            let preview = nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(id.as_str()))
                .unwrap_or_else(|| panic!("{id} is not on screen"));
            // Inside its border and padding, a gap between the cells.
            let (left, top) = (
                preview.bounds.origin.x.0 + 7.0,
                preview.bounds.origin.y.0 + 7.0,
            );
            let column = (preview.bounds.size.width.0 - 14.0 + 4.0) / templates::COLUMNS as f32;
            let row = (preview.bounds.size.height.0 - 14.0 + 4.0) / templates::ROWS as f32;
            let within = nodes.iter().find(|node| node.parent == preview.id);
            let within = within.expect("the preview holds its boxes").id;
            let boxes: Vec<_> = nodes
                .iter()
                .filter(|node| node.parent == within)
                .map(|node| node.bounds)
                .collect();
            assert_eq!(boxes.len(), template.panels.len(), "{id}");
            for (panel, placed) in template.panels.iter().zip(boxes) {
                assert!(
                    near(placed.origin.x, left + panel.x as f32 * column)
                        && near(placed.origin.y, top + panel.y as f32 * row)
                        && near(placed.size.width, panel.w as f32 * column - 4.0)
                        && near(placed.size.height, panel.h as f32 * row - 4.0),
                    "{} of {id} at {placed:?}",
                    panel.label
                );
            }
        }
    }

    /// From the open manager to the gallery.
    fn browse_again(app: &mut Headless) {
        app.press("Browse layouts").unwrap();
        app.wait_for(GALLERY).unwrap();
    }
}
