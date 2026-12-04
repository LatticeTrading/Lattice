//! The Liquidation Feed's settings panel, below the pane's gear for the
//! active tab; every change is saved in the tab record at once.
//!
//! - The markets watched, as blocks that meet edge to edge: a line each
//!   (its exchange's logo, its pair and its tags), which opens the market
//!   picker to put another in its place, with × at its far edge, which
//!   stops watching it (the last one too: the feed then asks for a market);
//!   then "Add market", which opens the picker to add one. A market already
//!   watched is not added twice
//!   ([`LiquidationFeedSettings::with_markets`]).
//! - A strip saying what the list means: liquidations show for these
//!   markets only.
//! - Minimum size and Totals window: a row each, its name on the left and
//!   its select on the right, as every widget's panel has them. The feed's
//!   bar has both too, while the pane is wide enough for them.
//!
//! The picker ([`picker`], the feed's own "Add a market" opens it too)
//! offers the perpetuals and futures whose exchange streams `trades`: a
//! liquidation is a print of a market that has positions.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{LiquidationFeedSettings, MIN_SIZES, Window, size_label};
use crate::{
    data::ferris::{Channel, MarketSelection, Product, Requirement},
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
/// How a watched market's line draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};
/// What the panel says of its markets.
const ONLY_THESE: &str = "Liquidations show for these markets only: there is no feed of every \
                          market's.";

/// What the market picker is open for.
#[derive(Clone, Debug, PartialEq)]
enum Picking {
    /// A market to add.
    Add,
    /// A market to put in place of this one (shared: a selection is
    /// several times the size of the rest).
    Replace(Rc<MarketSelection>),
}

/// The settings panel of the feed's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<LiquidationFeedSettings>) -> Overlay {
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
        .child(min_size(tab.clone()))
        .child(window(tab.clone()));
    let body = view()
        .test_id("liquidation-feed-settings")
        .flex_col()
        .child(markets(&tab, picking))
        .child(
            strip(ONLY_THESE, Voice::Plain)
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
        "Liquidation Feed settings",
        close,
        body,
    )
}

/// The market picker: a pick is saved in `tab`'s settings, in place of
/// `replaced` or, with none, after the markets watched. A pick, Escape, its
/// close button and a press beside it call `on_close`.
pub(super) fn picker(
    tab: &TabContext<LiquidationFeedSettings>,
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
    .products(&[Product::Perp, Product::Future])
    .current(current)
    .view(on_close)
}

/// The markets watched, a line each, then "Add market".
fn markets(tab: &TabContext<LiquidationFeedSettings>, picking: Signal<Option<Picking>>) -> View {
    let saved = tab.settings;
    let watched = computed(move || saved.with(LiquidationFeedSettings::markets));
    let lines = {
        let tab = tab.clone();
        dynamic(move || {
            let lines = watched
                .get()
                .into_iter()
                .enumerate()
                .map(|(at, market)| listed(&tab, market, at, picking));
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
        .test_id("liquidation-feed-settings-add")
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.with(|picking| *picking == Some(Picking::Add))),
            ..Default::default()
        })
        .on_press(move || picking.set(Some(Picking::Add)));
    view().w_full().flex_col().child(lines).child(add)
}

/// The line of `market`, the `at`th of those watched: its exchange's logo,
/// its pair and its tags, which open the picker to replace it, and × which
/// stops watching it.
fn listed(
    tab: &TabContext<LiquidationFeedSettings>,
    market: MarketSelection,
    at: usize,
    picking: Signal<Option<Picking>>,
) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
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
        .test_id(&format!("liquidation-feed-settings-market-{at}"))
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
    let remove = ui::button("×", Tone::Quiet)
        .flex_none()
        .border_l_1()
        .border_color(theme::BORDER)
        .label(format!("Remove {name}"))
        .test_id(&format!("liquidation-feed-settings-remove-{at}"))
        .on_press(move || tab.save(&saved.get_untracked().without(&key)));
    view()
        .h(px(LISTED_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(replace)
        .child(remove)
}

/// "Minimum size": the least a liquidation is worth to be shown and
/// counted.
fn min_size(tab: TabContext<LiquidationFeedSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(LiquidationFeedSettings::min_size));
    ui::label_edge_row("Minimum size").child(ui::compact_dropdown(
        size_items,
        move || SharedString::from(chosen.get().to_string()),
        move || size_label(chosen.get()),
        move |picked| pick_size(&tab, picked),
        "Minimum size",
    ))
}

/// "Totals window": how far back the totals reach.
fn window(tab: TabContext<LiquidationFeedSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(LiquidationFeedSettings::window));
    ui::label_edge_row("Totals window").child(ui::compact_dropdown(
        window_items,
        move || SharedString::from(chosen.get().id()),
        move || chosen.get().id().to_owned(),
        move |picked| pick_window(&tab, picked),
        "Totals window",
    ))
}

/// The minimum sizes a select offers, each under its number.
pub(super) fn size_items() -> Vec<SelectItem> {
    MIN_SIZES
        .into_iter()
        .map(|size| SelectItem::new(size.to_string(), size_label(size)))
        .collect()
}

/// Saves the minimum size a select's item names.
pub(super) fn pick_size(tab: &TabContext<LiquidationFeedSettings>, picked: &str) {
    if let Ok(size) = picked.parse::<u32>() {
        tab.save(&tab.settings.get_untracked().with_min_size(size));
    }
}

/// The windows a select offers.
pub(super) fn window_items() -> Vec<SelectItem> {
    Window::ALL
        .into_iter()
        .map(|window| SelectItem::new(window.id(), window.id()))
        .collect()
}

/// Saves the window a select's item names.
pub(super) fn pick_window(tab: &TabContext<LiquidationFeedSettings>, picked: &str) {
    if let Some(window) = Window::from_id(picked) {
        tab.save(&tab.settings.get_untracked().with_window(window));
    }
}
