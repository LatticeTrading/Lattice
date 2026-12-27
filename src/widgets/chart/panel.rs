//! The chart's settings panel, laid out as the old app's `SettingsPanel`
//! drew the chart's schema (`SettingsPanel.css`, `chartSettingsSchema`): a
//! row per setting, its name on the left and its control on the right, as
//! the Trade Stream's. The pane's gear opens it for the active tab; every
//! change is saved in the tab record at once.
//!
//! - Link Color: the old first row, a compact select of None and the five
//!   link colors; the same choice as the pane header's link button
//!   ([`crate::link`]).
//! - Timeframe: the old compact select, of what the timeframe badge's menu
//!   lists ([`super::timeframe`]).
//! - Market: the market charted, in the old chooser box (logo, pair, type,
//!   detail) the Trade Stream's markets are in; pressing it opens the
//!   market picker, which offers the markets whose exchange can serve the
//!   timeframe: live trades for ticks and seconds, candle history and live
//!   candles (or the trades to make them of) otherwise. With a market
//!   picked, the picker's Clear goes back to the default one.
//! - Second Market: a market beside it, none at first, picked and cleared the
//!   same way; and with one, Shown As: what the chart makes of the two
//!   ([`super::settings::SecondAs`]).
//! - Show Grid, Show OHLC on Hover: the old square checkboxes; and Key
//!   Levels & Sessions ([`super::key_levels`]) as one.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    ChartSettings,
    settings::{EVENTS, Interval, SECOND_AS},
    timeframe,
};
use crate::{
    data::ferris::{Channel, MarketSelection, Requirement, Unit},
    link::LinkColor,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            MarketPicker, choice::choice_row, empty_market_chooser, market_chooser, market_name,
        },
    },
};

/// The old panel's width.
const PANEL_WIDTH: Points = px(340.0);
/// The market box's widest (the old `.settings-symbol-search-btn`).
const CHOOSER_WIDTH: f32 = 260.0;

/// The settings panel of the chart's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<ChartSettings>) -> Overlay {
    let saved = tab.settings;
    let picking = signal(None::<Which>);
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().map(|which| picker(&tab, which, picking)))
    };
    let paired = computed(move || saved.with(|settings| settings.second_market().is_some()));
    let toggle = |name: &'static str,
                  shown: fn(&ChartSettings) -> bool,
                  set: fn(ChartSettings, bool) -> ChartSettings| {
        let tab = tab.clone();
        let check = ui::check_box(
            name,
            move || saved.with(shown),
            move || {
                let settings = saved.get_untracked();
                let next = !shown(&settings);
                tab.save(&set(settings, next));
            },
        );
        ui::label_edge_row(name).child(check)
    };
    let body = view()
        .test_id("chart-settings")
        .flex_col()
        .py(px(4.0))
        .child(link_row(tab.clone()))
        .child(timeframe::row(&tab))
        .child(market_row(saved, Which::First, picking))
        .child(market_row(saved, Which::Second, picking))
        .child(choice_row(&tab, &SECOND_AS).style_when(move || !paired.get(), |s| s.hidden()))
        .child(toggle(
            "Show Grid",
            ChartSettings::grid,
            ChartSettings::with_grid,
        ))
        .child(toggle(
            "Show OHLC on Hover",
            ChartSettings::ohlc,
            ChartSettings::with_ohlc,
        ))
        .child(toggle(
            "Key Levels & Sessions",
            ChartSettings::key_levels,
            ChartSettings::with_key_levels,
        ))
        .child(choice_row(&tab, &EVENTS))
        .child(picker);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Chart settings",
        close,
        body,
    )
}

/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";

/// "Link Color": the link color whose picks the chart takes, or none.
fn link_row(tab: TabContext<ChartSettings>) -> View {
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

/// Which of a chart's markets a row and the market picker are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    First,
    Second,
}

impl Which {
    /// What the row is named.
    fn name(self) -> &'static str {
        match self {
            Self::First => "Market",
            Self::Second => "Second Market",
        }
    }

    /// What its box's test id is.
    fn id(self) -> &'static str {
        match self {
            Self::First => "chart-market",
            Self::Second => "chart-second-market",
        }
    }

    /// The market the settings have there.
    fn of(self, settings: &ChartSettings) -> Option<MarketSelection> {
        match self {
            Self::First => Some(settings.market()),
            Self::Second => settings.second_market(),
        }
    }

    /// `settings` with `market` there.
    fn set(self, settings: ChartSettings, market: Option<MarketSelection>) -> ChartSettings {
        match self {
            Self::First => settings.with_market(market),
            Self::Second => settings.with_second_market(market),
        }
    }

    /// What the picker's Clear says, while there is something to clear.
    fn clears(self, settings: &ChartSettings) -> Option<&'static str> {
        match self {
            Self::First => settings.has_market().then_some("Chart the default market"),
            Self::Second => settings
                .second_market()
                .map(|_| "Chart the first market alone"),
        }
    }
}

/// "Market" and "Second Market": the market there, in its box, which opens
/// the market picker for it.
fn market_row(saved: Memo<ChartSettings>, which: Which, picking: Signal<Option<Which>>) -> View {
    let market = computed(move || saved.with(|settings| which.of(settings)));
    let chooser = dynamic(move || {
        let (chooser, named) = match market.get() {
            Some(market) => (market_chooser(&market), market_name(&market)),
            None => (empty_market_chooser(), "none".to_owned()),
        };
        chooser
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .max_w(px(CHOOSER_WIDTH))
            .role(AccessibilityRole::Button)
            .label(format!("{} {named}", which.name()))
            .accessibility_state(move || AccessibilityState {
                expanded: Some(picking.get() == Some(which)),
                has_popup: true,
                ..Default::default()
            })
            .test_id(which.id())
            .on_press(move || picking.set(Some(which)))
    });
    ui::label_edge_row(which.name()).child(chooser)
}

/// The market picker for `which` of the chart's markets; a pick (or Clear) is
/// saved and closes it.
fn picker(tab: &TabContext<ChartSettings>, which: Which, picking: Signal<Option<Which>>) -> View {
    let saved = tab.settings;
    let settings = saved.get_untracked();
    let paired = settings.charted().second.is_some();
    let requirement = match settings.interval() {
        // Made of trades wherever the exchange has no such candles.
        Interval::Candles(timeframe) if timeframe.unit() != Unit::Second => Requirement::candles(),
        // Of two markets, made of their books' prices.
        _ if paired => Requirement::realtime(Channel::OrderBook),
        Interval::Tick | Interval::Candles(_) => Requirement::realtime(Channel::Trades),
    };
    let save = {
        let tab = tab.clone();
        move |market| tab.save(&which.set(saved.get_untracked(), market))
    };
    let pick = save.clone();
    let mut picker = MarketPicker::new(move |picked| pick(Some(picked)))
        .requires(requirement)
        .current(which.of(&settings));
    if let Some(label) = which.clears(&settings) {
        picker = picker.on_clear(label, move || save(None));
    }
    picker.view(move || picking.set(None))
}
