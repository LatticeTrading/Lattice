//! The Risk Monitor's settings panel: the rows its accounts are listed and
//! added with (what every account widget's panel starts with:
//! [`account_panel`]), then its own, a name at the left edge and its control
//! at the right:
//!
//! - Warn at and Danger at: a select each of the distance to liquidation
//!   its band starts at. Danger is never above the warning: choosing one
//!   past the other brings the other along.
//! - Notify: whether a position that crosses into a tighter band is told
//!   through the app's notifications.
//! - Link Color: the link color whose picks the widget takes, or none; the
//!   same choice as the pane header's link button ([`crate::link`]).
//! - Linked market, while one was sent: its name, and Clear, which lets it
//!   go.
//!
//! The pane's gear opens it for the active tab, and so does the accounts'
//! strip; every change is saved in the tab record at once.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{LEVELS, RiskMonitorSettings, level_label};
use crate::{
    data::Portfolio,
    link::LinkColor,
    theme,
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{accounts::account_panel, market_name},
    },
};

/// What the rows are named.
const WARN_AT: &str = "Warn at";
const DANGER_AT: &str = "Danger at";
const NOTIFY: &str = "Notify on a crossing";
const LINK_COLOR: &str = "Link Color";
const LINKED_MARKET: &str = "Linked market";
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";

/// The settings panel of the Risk Monitor's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<RiskMonitorSettings>, portfolio: &Portfolio) -> Overlay {
    account_panel(
        tab,
        portfolio,
        "Risk Monitor settings",
        [
            level_row(
                tab,
                WARN_AT,
                RiskMonitorSettings::warn_at,
                RiskMonitorSettings::with_warn,
            ),
            level_row(
                tab,
                DANGER_AT,
                RiskMonitorSettings::danger_at,
                RiskMonitorSettings::with_danger,
            ),
            notify_row(tab),
            link_row(tab),
            linked_row(tab),
        ],
    )
}

/// The thresholds a select offers: the panel's, and the one saved when it
/// is none of them (a save edited by hand), in order.
pub(super) fn levels(current: u32) -> Vec<u32> {
    let mut levels = LEVELS.to_vec();
    if !levels.contains(&current) {
        levels.push(current);
        levels.sort_unstable();
    }
    levels
}

/// A threshold's row: its name and a select of where its band starts.
fn level_row(
    tab: &TabContext<RiskMonitorSettings>,
    name: &'static str,
    read: fn(&RiskMonitorSettings) -> u32,
    write: fn(RiskMonitorSettings, u32) -> RiskMonitorSettings,
) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let select = ui::compact_dropdown(
        move || {
            levels(saved.with_untracked(read))
                .into_iter()
                .map(|level| SelectItem::new(level.to_string(), level_label(level)))
                .collect()
        },
        move || SharedString::from(saved.with(read).to_string()),
        move || level_label(saved.with(read)),
        move |picked| {
            if let Ok(level) = picked.parse::<u32>() {
                tab.save(&write(saved.get_untracked(), level));
            }
        },
        name,
    );
    ui::label_edge_row(name).child(select)
}

/// "Notify on a crossing": its checkbox.
fn notify_row(tab: &TabContext<RiskMonitorSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let check = ui::check_box(
        NOTIFY,
        move || saved.with(RiskMonitorSettings::notifies),
        move || {
            let settings = saved.get_untracked();
            let on = !settings.notifies();
            tab.save(&settings.with_notify(on));
        },
    );
    ui::label_edge_row(NOTIFY).child(check)
}

/// "Link Color": the link color whose picks the widget takes, or none.
fn link_row(tab: &TabContext<RiskMonitorSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let select = ui::compact_dropdown(
        || {
            std::iter::once(SelectItem::new(UNLINKED, "None"))
                .chain(
                    LinkColor::ALL
                        .iter()
                        .map(|color| SelectItem::new(color.id(), color.label())),
                )
                .collect()
        },
        move || {
            SharedString::from(
                saved.with(|settings| settings.link().map_or(UNLINKED, LinkColor::id)),
            )
        },
        move || saved.with(|settings| settings.link().map_or("None", LinkColor::label).to_owned()),
        move |id| {
            let color = LinkColor::from_id(id);
            if color.is_some() || id == UNLINKED {
                tab.save(&saved.get_untracked().with_link(color));
            }
        },
        LINK_COLOR,
    );
    ui::label_edge_row(LINK_COLOR).child(select)
}

/// "Linked market": the market the widget's link color was last sent, and
/// Clear, which lets it go; hidden with none.
fn linked_row(tab: &TabContext<RiskMonitorSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let linked = computed(move || saved.with(|settings| settings.linked().map(market_name)));
    let clear = ui::button("Clear", Tone::Quiet)
        .flex_none()
        .label("Clear the linked market")
        .test_id("risk-monitor-settings-unlink")
        .on_press(move || tab.save(&saved.get_untracked().without_linked_market()));
    ui::label_edge_row(LINKED_MARKET)
        .test_id("risk-monitor-settings-linked")
        .style_when(move || linked.with(Option::is_none), |s| s.hidden())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w(px(0.0))
                .child(
                    text(move || linked.get().unwrap_or_default())
                        .min_w(px(0.0))
                        .truncate()
                        .text_color(theme::TEXT),
                )
                .child(clear),
        )
}
