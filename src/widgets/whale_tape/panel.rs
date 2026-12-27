//! The Whale Tape's settings panel, below the pane's gear for the active
//! tab; every change is saved in the tab record at once.
//!
//! - Link Color: a compact select of None and the five link colors; the
//!   same choice as the pane header's link button ([`crate::link`]).
//! - The markets watched, as blocks that meet edge to edge: a line each
//!   (its exchange's logo, its pair and its tags), which opens the market
//!   picker to put another in its place; then the minimum of its own (or
//!   `Default`: the tape's), and × at its far edge, which stops watching it
//!   (the last one too: the tape then asks for a market); then "Add
//!   market", which opens the picker to add one. A market already watched
//!   is not added twice.
//! - A strip saying what a link does to the list.
//! - Minimum notional and Alert above: a row each, its name on the left
//!   and its select on the right, as every widget's panel has them. The
//!   tape's bar has both too, while the pane is wide enough for them.
//! - Only wallets I follow: a checkbox, off until it is checked.
//!
//! The picker ([`picker`], the tape's own "Add a market" opens it too)
//! offers the markets whose exchange streams `trades`.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{MINIMUMS, Watched, WhaleTapeSettings, alerts_above, level_label};
use crate::{
    data::ferris::{Channel, MarketKey, MarketSelection, Requirement},
    link::LinkColor,
    theme,
    ui::{self, Side, Tone},
    widgets::{
        TabContext,
        common::{
            LogoStyle, MarketPicker,
            access::{Voice, strip},
            exchange_logo, market_name, tag_text,
        },
    },
};

/// The width of a widget's settings panel.
const PANEL_WIDTH: Points = px(340.0);
/// The height of a watched market's line.
const LISTED_HEIGHT: f32 = 28.0;
/// The width of a watched market's own minimum.
const OWN_WIDTH: f32 = 76.0;
/// How a watched market's line draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};
/// What the panel calls the setting that shows followed wallets alone.
const FOLLOWED: &str = "Only wallets I follow";
/// What the panel says of its markets.
const LINKED_FIRST: &str = "A market sent to the tape's link color takes the first market's \
                            place; the others stay.";
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";
/// What the Alert select calls no alert, and a market's select the tape's
/// minimum.
pub(super) const OFF: &str = "off";
const TAPES: &str = "default";

/// What the market picker is open for.
#[derive(Clone, Debug, PartialEq)]
enum Picking {
    /// A market to add.
    Add,
    /// A market to put in place of this one (shared: a selection is
    /// several times the size of the rest).
    Replace(Rc<MarketSelection>),
}

/// The settings panel of the tape's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<WhaleTapeSettings>) -> Overlay {
    let picking = signal(None::<Picking>);
    let open = {
        let tab = tab.clone();
        dynamic(move || {
            picking.get().map(|picking_for| {
                let replaced = match picking_for {
                    Picking::Add => None,
                    Picking::Replace(market) => Some(MarketSelection::clone(&market)),
                };
                picker(&tab, replaced, move || picking.set(None))
            })
        })
    };
    let options = view()
        .w_full()
        .flex_col()
        .py(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .child(minimum(tab.clone()))
        .child(alert(tab.clone()))
        .child(followed(tab.clone()));
    let body = view()
        .test_id("whale-tape-settings")
        .flex_col()
        .child(
            view()
                .w_full()
                .py(px(4.0))
                .border_b_1()
                .border_color(theme::BORDER)
                .child(link_row(tab.clone())),
        )
        .child(markets(&tab, picking))
        .child(
            strip(LINKED_FIRST, Voice::Plain)
                .border_t_1()
                .border_color(theme::BORDER),
        )
        .child(options)
        .child(open);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Whale Tape settings",
        close,
        body,
    )
}

/// The market picker: a pick is saved in `tab`'s settings, in place of
/// `replaced` or, with none, after the markets watched. A pick, Escape, its
/// close button and a press beside it call `on_close`.
pub(super) fn picker(
    tab: &TabContext<WhaleTapeSettings>,
    replaced: Option<MarketSelection>,
    on_close: impl Fn() + Clone + 'static,
) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let current = replaced.clone();
    MarketPicker::new(move |picked| {
        let settings = saved.get_untracked();
        tab.save(&match &replaced {
            Some(replaced) => settings.replacing(&replaced.identity(), picked),
            None => settings.adding(picked),
        });
    })
    .requires(Requirement::realtime(Channel::Trades))
    .current(current)
    .view(on_close)
}

/// "Link Color": the link color whose picks the tape takes, or none.
fn link_row(tab: TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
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
        "Link Color",
    );
    ui::label_edge_row("Link Color").child(select)
}

/// The markets watched, a line each, then "Add market".
fn markets(tab: &TabContext<WhaleTapeSettings>, picking: Signal<Option<Picking>>) -> View {
    let saved = tab.settings;
    let watched = computed(move || saved.with(WhaleTapeSettings::watched));
    let lines = {
        let tab = tab.clone();
        dynamic(move || {
            let lines = watched
                .get()
                .into_iter()
                .enumerate()
                .map(|(at, watched)| listed(&tab, watched, at, picking));
            view()
                .w_full()
                .flex_col()
                .role(AccessibilityRole::List)
                .label("Watched markets")
                .children(lines.collect::<Vec<_>>())
        })
    };
    let add = ui::button("Add market", Tone::Normal)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .label("Add a market to watch")
        .test_id("whale-tape-settings-add")
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.with(|picking| *picking == Some(Picking::Add))),
            ..Default::default()
        })
        .on_press(move || picking.set(Some(Picking::Add)));
    view().w_full().flex_col().child(lines).child(add)
}

/// The line of `watched`, the `at`th of those watched: its exchange's
/// logo, its pair and its tags, which open the picker to replace it, the
/// minimum of its own, and × which stops watching it.
fn listed(
    tab: &TabContext<WhaleTapeSettings>,
    watched: Watched,
    at: usize,
    picking: Signal<Option<Picking>>,
) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let own = watched.minimum();
    let market = watched.into_market();
    let name = market_name(&market);
    let key = market.identity();
    let replacing = {
        let key = key.clone();
        move || {
            picking.with(
                |picking| matches!(picking, Some(Picking::Replace(held)) if held.identity() == key),
            )
        }
    };
    let hint = name.clone();
    let replace = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .role(AccessibilityRole::Button)
        .label(format!("Replace {name}"))
        .test_id(&format!("whale-tape-settings-market-{at}"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(replacing()),
            ..Default::default()
        })
        .tooltip(ui::hint(move || format!("Replace {hint}")))
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .on_press({
            let market = Rc::new(market.clone());
            move || picking.set(Some(Picking::Replace(market.clone())))
        })
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT),
        )
        .child(
            tag_text(text(market.tags()))
                .flex_none()
                .text_color(theme::TEXT_FAINT),
        );
    let remove = {
        let (tab, key) = (tab.clone(), key.clone());
        ui::button("×", Tone::Quiet)
            .flex_none()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(format!("Remove {name}"))
            .test_id(&format!("whale-tape-settings-remove-{at}"))
            .on_press(move || tab.save(&saved.get_untracked().without(&key)))
    };
    view()
        .h(px(LISTED_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(replace)
        .child(own_minimum(tab, key, own, at))
        .child(remove)
}

/// The minimum of the `at`th market's own, between its name and its ×:
/// `Default` while it shows what the tape's minimum lets in.
fn own_minimum(
    tab: TabContext<WhaleTapeSettings>,
    key: MarketKey,
    own: Option<u32>,
    at: usize,
) -> impl IntoElement {
    let saved = tab.settings;
    let shown = own.map_or_else(|| "Default".to_owned(), level_label);
    let trigger = view()
        .size_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .px(px(8.0))
        .text_color(if own.is_some() {
            theme::TEXT
        } else {
            theme::TEXT_MUTED
        })
        .test_id(&format!("whale-tape-settings-min-{at}"))
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .child(text(shown).number_of_lines(1).tabular_nums())
        .child(text("▾").text_color(theme::TEXT_FAINT));
    ui::select_from(
        move || {
            let tapes = level_label(saved.get_untracked().minimum());
            std::iter::once(SelectItem::new(TAPES, format!("Default ({tapes})")))
                .chain(minimum_items())
                .collect()
        },
        move || SharedString::from(own.map_or_else(|| TAPES.to_owned(), |own| own.to_string())),
        move |picked| {
            let minimum = picked.parse::<u32>().ok();
            if minimum.is_some() || picked == TAPES {
                tab.save(&saved.get_untracked().with_market_minimum(&key, minimum));
            }
        },
        "Market minimum",
        trigger,
    )
    .w(px(OWN_WIDTH))
    .h_full()
    .flex_none()
    .border_l_1()
    .border_color(theme::BORDER)
}

/// "Minimum notional": the least a print is worth to show, for the markets
/// with no minimum of their own.
fn minimum(tab: TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(WhaleTapeSettings::minimum));
    ui::label_edge_row("Minimum notional").child(ui::compact_dropdown(
        minimum_items,
        move || SharedString::from(chosen.get().to_string()),
        move || level_label(chosen.get()),
        move |picked| pick_minimum(&tab, picked),
        "Minimum notional",
    ))
}

/// "Alert above": what a print is worth to be told of through the
/// notifications, or `Off`.
fn alert(tab: TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(WhaleTapeSettings::alert));
    ui::label_edge_row("Alert above").child(ui::compact_dropdown(
        move || alert_items(saved.get_untracked().minimum()),
        move || SharedString::from(alert_id(chosen.get())),
        move || alert_label(chosen.get()),
        move |picked| pick_alert(&tab, picked),
        "Alert above",
    ))
}

/// "Only wallets I follow": whether the tape shows the prints of the
/// wallets the user named or grouped alone.
fn followed(tab: TabContext<WhaleTapeSettings>) -> View {
    let saved = tab.settings;
    let only = move || saved.with(WhaleTapeSettings::followed_only);
    ui::label_edge_row(FOLLOWED)
        .tooltip(ui::hint(|| {
            "Shows and tells only of trades taken by a wallet you named or put in an address \
             group, on the exchanges that say who trades: Hyperliquid and Lighter"
                .to_owned()
        }))
        .child(ui::check_box(FOLLOWED, only, move || {
            tab.save(&saved.get_untracked().with_followed_only(!untracked(only)));
        }))
}

/// The minimums a select offers, each under its number.
pub(super) fn minimum_items() -> Vec<SelectItem> {
    MINIMUMS
        .into_iter()
        .map(|level| SelectItem::new(level.to_string(), level_label(level)))
        .collect()
}

/// Saves the tape's minimum a select's item names.
pub(super) fn pick_minimum(tab: &TabContext<WhaleTapeSettings>, picked: &str) {
    if let Ok(minimum) = picked.parse::<u32>() {
        tab.save(&tab.settings.get_untracked().with_minimum(minimum));
    }
}

/// What a select offers for the alert of a tape whose minimum is
/// `minimum`: `Off`, then the levels above it.
pub(super) fn alert_items(minimum: u32) -> Vec<SelectItem> {
    std::iter::once(SelectItem::new(OFF, "Off"))
        .chain(
            alerts_above(minimum)
                .map(|level| SelectItem::new(level.to_string(), level_label(level))),
        )
        .collect()
}

/// The id of the select's item for `alert`.
pub(super) fn alert_id(alert: Option<u32>) -> String {
    alert.map_or_else(|| OFF.to_owned(), |level| level.to_string())
}

/// What a select shows for `alert`: `Off`, `1M`.
pub(super) fn alert_label(alert: Option<u32>) -> String {
    alert.map_or_else(|| "Off".to_owned(), level_label)
}

/// Saves the alert a select's item names.
pub(super) fn pick_alert(tab: &TabContext<WhaleTapeSettings>, picked: &str) {
    let level = picked.parse::<u32>().ok();
    if level.is_some() || picked == OFF {
        tab.save(&tab.settings.get_untracked().with_alert(level));
    }
}
