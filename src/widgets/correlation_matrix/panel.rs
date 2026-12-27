//! The Correlation Matrix's settings panel, which the pane's gear opens
//! for the active tab; every change is saved in the tab record at once.
//!
//! - The markets compared, as flush blocks at its top: a line each (its
//!   exchange's logo, its name, its tags, and × to take it out), then the
//!   row that adds one, which says how many of the most a matrix holds are
//!   set and takes no press once it is full.
//! - Interval: the candles the returns are taken from, in the compact
//!   select of the widgets' panels.
//! - Bars: how many bars back they are taken from, in the compact number
//!   field.
//! - Figure: what a cell says of its pair, its correlation or the row's beta
//!   to the column.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    controls::{Controls, Picking},
    session::CorrelationSession,
    settings::{BARS, BARS_STEP, CorrelationSettings, FIGURE, MAX_MARKETS},
};
use crate::{
    data::ferris::{MarketSelection, Timeframe},
    exchanges, theme,
    ui::{self, Side, Tone},
    widgets::{
        TabContext,
        common::{
            LogoStyle, choice::choice_row, exchange_logo, market_name, number_field, tag_text,
        },
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// A market's line.
const LINE_HEIGHT: Points = px(28.0);
/// How a market's line draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the matrix's tab, below the pane's gear.
pub(super) fn panel(session: &CorrelationSession, tab: TabContext<CorrelationSettings>) -> Overlay {
    let saved = tab.settings;
    let controls = Controls::new(session, &tab);
    let markets = computed(move || saved.with(CorrelationSettings::markets));
    let lines = {
        let controls = controls.clone();
        view()
            .flex_col()
            .role(AccessibilityRole::List)
            .label("Markets compared")
            .child(each(
                move || markets.get(),
                MarketSelection::identity,
                move |market, _| line(&market.get_untracked(), &controls),
            ))
    };
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(interval_row(tab.clone()))
        .child(bars_row(tab.clone()))
        .child(choice_row(&tab, &FIGURE));
    let body = view()
        .test_id("correlation-matrix-settings")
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
        "Correlation Matrix settings",
        close,
        body,
    )
}

/// One market compared: what it is, then × at the line's far edge, which
/// takes it out of the matrix.
fn line(market: &MarketSelection, controls: &Controls) -> View {
    let name = market_name(market);
    let (key, controls) = (market.identity(), controls.clone());
    let what = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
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
        );
    view()
        .h(LINE_HEIGHT)
        .w_full()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(what)
        .child(
            ui::button("×", Tone::Quiet)
                .flex_none()
                .border_l_1()
                .border_color(theme::BORDER)
                .label(format!("Remove {name} from the matrix"))
                .test_id(&format!(
                    "correlation-matrix-remove-{}-{}",
                    market.exchange, market.exchange_symbol
                ))
                .on_press(move || controls.remove(&key)),
        )
}

/// The row that adds a market: its name, and how many of the most a matrix
/// holds are set at its far edge.
fn add_row(controls: &Controls, markets: Memo<Vec<MarketSelection>>) -> View {
    let (full, open) = (controls.clone(), controls.clone());
    ui::button("Add market", Tone::Normal)
        // A row and the line under it.
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .justify_between()
        .border_b_1()
        .border_color(theme::BORDER)
        .label("Add market to the matrix")
        .test_id("correlation-matrix-settings-add")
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

/// "Interval": the candles the returns are taken from.
fn interval_row(tab: TabContext<CorrelationSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            Timeframe::ALL
                .iter()
                .map(|timeframe| SelectItem::new(timeframe.to_string(), timeframe.to_string()))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.timeframe().to_string())),
        move || saved.with(|settings| settings.timeframe().to_string()),
        move |id| {
            if let Some(timeframe) = Timeframe::parse(id) {
                tab.save(&saved.get_untracked().with_timeframe(timeframe));
            }
        },
        "Interval",
    );
    ui::label_edge_row("Interval").child(select)
}

/// "Bars": how many bars back the returns are taken from.
fn bars_row(tab: TabContext<CorrelationSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || saved.with(CorrelationSettings::bars),
        BARS,
        BARS_STEP,
        move |next| tab.save(&saved.get_untracked().with_bars(next)),
    )
    .label("Bars")
    .hint("30 to 500 bars")
    .test_id("correlation-matrix-bars");
    ui::label_edge_row("Bars").child(field)
}
