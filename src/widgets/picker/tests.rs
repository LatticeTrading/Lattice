use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::*;

/// The picker opened to make a new pane, over a line naming the workspace's
/// widgets.
#[component]
fn Harness() -> impl IntoElement {
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    let workspace = signal(saved);
    let picker = Picker::new();
    picker.toggle(Target::NewPane);
    view()
        .size_full()
        .flex_col()
        .child(text(move || {
            let mut titles: Vec<_> = workspace
                .with(layout::widget_titles)
                .into_values()
                .collect();
            titles.sort_unstable();
            format!("Widgets: {}", titles.join(", "))
        }))
        .child(picker.view(workspace))
}

fn start(height: f32) -> Headless {
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(px(1280.0), px(height)),
        ..EngineConfig::new(nsh_testing::windowed_root::<Harness>())
    })
    .unwrap();
    app.wait_for("id:widget-picker-chart").unwrap();
    app
}

/// The bounds of the view with `test_id`: top, height.
fn bounds(app: &Headless, test_id: &str) -> (f32, f32) {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    (node.bounds.origin.y.0, node.bounds.size.height.0)
}

#[test]
fn the_list_scrolls_inside_the_window() {
    // Tall enough: the list stops at its own height.
    let app = start(900.0);
    assert_eq!(bounds(&app, "widget-picker-list").1, LIST_HEIGHT);

    // Short: the list leaves the window room for the rest of the panel,
    // which ends inside it.
    let app = start(500.0);
    let (top, height) = bounds(&app, "widget-picker-list");
    assert_eq!(height, 500.0 - AROUND_LIST);
    assert!(top + height <= 500.0, "the list ends at {}", top + height);
}

#[test]
fn searching_narrows_the_widgets_and_enter_picks_the_first() {
    let mut app = start(900.0);
    app.type_text("id:widget-picker-search", "  RATES fund ")
        .unwrap();
    app.wait_for_gone("id:widget-picker-chart", std::time::Duration::from_secs(2))
        .unwrap();
    assert!(
        app.screen()
            .matches("id:widget-picker-funding-rates")
            .unwrap()
    );
    assert!(
        !app.screen()
            .matches("id:widget-picker-funding-arb")
            .unwrap()
    );
    assert!(!app.shows("No widgets match."));

    // What only a description says is found too, after the titles.
    let kinds = |query: &str| -> Vec<&str> {
        let kinds = matching(None, query).into_iter();
        kinds.map(WidgetKind::title).collect()
    };
    assert!(kinds("hashrate").contains(&"Bitcoin Mining"));
    assert!(kinds("stocks").contains(&"Market Screener"));
    let mining = kinds("mining");
    let titled = mining.iter().filter(|title| title.contains("Mining"));
    assert_eq!(
        mining
            .iter()
            .position(|t| !t.contains("Mining"))
            .unwrap_or(mining.len()),
        titled.count()
    );

    app.clear("id:widget-picker-search").unwrap();
    app.type_text("id:widget-picker-search", "zzz").unwrap();
    app.wait_for("No widgets match.").unwrap();

    app.clear("id:widget-picker-search").unwrap();
    app.type_text("id:widget-picker-search", "fund\n").unwrap();
    app.wait_for("Widgets: Funding Arb Finder").unwrap();
    assert!(!app.screen().matches("id:widget-picker").unwrap());
}
