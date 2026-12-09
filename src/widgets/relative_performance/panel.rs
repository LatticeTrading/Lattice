//! The Relative Performance's settings panel, which the pane's gear opens
//! for the active tab; every change is saved in the tab record at once.
//!
//! - The markets compared, as flush blocks at its top: a line each (its
//!   link button, a stroke of its line's color, its exchange's logo, its
//!   name, its tags, and × to take it out, which takes no press while only
//!   as few as can be are compared), then the row that adds one, which
//!   says how many of the most are set and takes no press once it is full.
//!   A market's name opens the market picker to change it.
//! - A market's link button gives it a link color, which its line is drawn
//!   in, or none: a color is one market's, and the widget's own color (the
//!   pane header's) is the one whose picks take that market's place.
//! - Range: how far back the lines reach, in the compact select of the
//!   widgets' panels; Custom days: how many days the custom range does, in
//!   the compact number field.
//! - Show Grid: the square checkbox.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    controls::{Controls, Picking},
    session::{RelativePerformanceSession, Tint},
    settings::{DAYS, MAX_MARKETS, Range, RelativePerformanceSettings},
};
use crate::{
    data::ferris::{MarketKey, MarketSelection},
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side, Tone},
    widgets::{
        TabContext,
        common::{LogoStyle, exchange_logo, market_name, number_field, tag_text},
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// A market's line, and its link button's width.
const LINE_HEIGHT: Points = px(28.0);
const LINK_WIDTH: Points = px(28.0);
/// How a market's line draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(
    session: &RelativePerformanceSession,
    tab: TabContext<RelativePerformanceSettings>,
) -> Overlay {
    let saved = tab.settings;
    let controls = Controls::new(session, &tab);
    let markets = computed(move || saved.with(RelativePerformanceSettings::markets));
    let tints = session.tints;
    let lines = {
        let (controls, tab) = (controls.clone(), tab.clone());
        view()
            .flex_col()
            .role(AccessibilityRole::List)
            .label("Markets compared")
            .child(each(
                move || markets.get(),
                MarketSelection::identity,
                move |market, _| line(&market.get_untracked(), &controls, &tab, tints),
            ))
    };
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(RelativePerformanceSettings::grid),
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
        .child(range_row(tab.clone()))
        .child(days_row(tab.clone()))
        .child(ui::label_edge_row("Show Grid").child(grid));
    let body = view()
        .test_id("relative-performance-settings")
        .flex_col()
        .child(lines)
        .child(add_row(&controls, markets))
        .child(options)
        .child(controls.picker());
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Relative Performance settings",
        close,
        body,
    )
}

/// One market compared: its link button, a stroke of its line's color,
/// what it is (which opens the market picker to change it), then × at the
/// line's far edge, which takes it out.
fn line(
    market: &MarketSelection,
    controls: &Controls,
    tab: &TabContext<RelativePerformanceSettings>,
    tints: Memo<Vec<(MarketKey, Tint)>>,
) -> View {
    let saved = tab.settings;
    let name = market_name(market);
    let key = market.identity();
    let id = format!("{}-{}", market.exchange, market.exchange_symbol);

    // The market's link color, and the button that changes it.
    let tag = {
        let key = key.clone();
        computed(move || saved.with(|settings| settings.line_link(&key)))
    };
    let link = {
        let (tab, key) = (tab.clone(), key.clone());
        ui::link_button(
            "Line link color",
            move || tag.get(),
            true,
            // The market that has a color already, which picking it here
            // would take it from.
            move |choice: Option<LinkColor>| {
                choice
                    .and_then(|color| saved.with(|settings| settings.linked(color)))
                    .map_or_else(String::new, |market| market.base)
            },
            move |color| tab.save(&saved.get_untracked().with_line_link(&key, color)),
            Side::Left,
            8.0,
        )
        .w(LINK_WIDTH)
        .h_full()
        .border_r_1()
        .border_color(theme::BORDER)
        .test_id(&format!("relative-performance-link-{id}"))
    };
    let stroke = {
        let key = key.clone();
        let tint = computed(move || {
            tints.with(|tints| {
                tints
                    .iter()
                    .find(|(tinted, _)| *tinted == key)
                    .map(|(_, tint)| *tint)
            })
        });
        view()
            .w(px(12.0))
            .h(px(2.0))
            .flex_none()
            .bg(move || match tint.get() {
                Some(tint) => tint.role().get(),
                None => theme::TEXT_FAINT.get(),
            })
    };
    let what = {
        let (controls, key) = (controls.clone(), key.clone());
        view()
            .h_full()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .role(AccessibilityRole::Button)
            .label(format!("Change {name}"))
            .accessibility_state(move || AccessibilityState {
                has_popup: true,
                ..Default::default()
            })
            .hover(|s| s.bg(theme::SURFACE))
            .test_id(&format!("relative-performance-market-{id}"))
            .on_press(move || controls.open(Picking::Change(key.clone())))
            .child(stroke)
            .child(exchange_logo(&market.exchange, LOGO))
            .child(
                text(format!(
                    "{} {}",
                    exchanges::display_name(&market.exchange),
                    market.symbol
                ))
                .flex_1()
                .min_w(px(0.0))
                .truncate(),
            )
            .child(
                tag_text(text(market.tags()))
                    .flex_none()
                    .text_color(theme::TEXT_FAINT),
            )
    };
    let (least, controls) = (controls.clone(), controls.clone());
    view()
        .h(LINE_HEIGHT)
        .w_full()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(link)
        .child(what)
        .child(
            ui::button("×", Tone::Quiet)
                .flex_none()
                .border_l_1()
                .border_color(theme::BORDER)
                .label(format!("Remove {name}"))
                .test_id(&format!("relative-performance-remove-{id}"))
                .disabled(move || least.least())
                .on_press(move || controls.remove(&key)),
        )
}

/// The row that adds a market: its name, and how many of the most are set
/// at its far edge.
fn add_row(controls: &Controls, markets: Memo<Vec<MarketSelection>>) -> View {
    let (full, open) = (controls.clone(), controls.clone());
    ui::button("Add market", Tone::Normal)
        // A row and the line under it.
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .justify_between()
        .border_b_1()
        .border_color(theme::BORDER)
        .label("Add market to compare")
        .test_id("relative-performance-settings-add")
        .accessibility_state(move || AccessibilityState {
            has_popup: true,
            ..Default::default()
        })
        .disabled(move || full.full())
        .on_press(move || open.open(Picking::Add))
        .child(
            text(move || format!("{} of {MAX_MARKETS}", markets.with(Vec::len)))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        )
}

/// "Range": how far back the lines reach.
fn range_row(tab: TabContext<RelativePerformanceSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            Range::ALL
                .iter()
                .map(|range| SelectItem::new(range.id(), range.label()))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.range().id())),
        move || saved.with(|settings| settings.range().label().to_owned()),
        move |id| {
            if let Some(range) = Range::from_id(id) {
                tab.save(&saved.get_untracked().with_range(range));
            }
        },
        "Range",
    );
    ui::label_edge_row("Range").child(select)
}

/// "Custom days": how many days the custom range reaches back.
fn days_row(tab: TabContext<RelativePerformanceSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || saved.with(RelativePerformanceSettings::days),
        DAYS,
        1,
        move |next| tab.save(&saved.get_untracked().with_days(next)),
    )
    .label("Custom days")
    .hint("1 to 365 days, for the Custom range")
    .test_id("relative-performance-days");
    ui::label_edge_row("Custom days").child(field)
}
