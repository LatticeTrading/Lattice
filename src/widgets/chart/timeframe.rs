//! The timeframe's badge and the menu it opens.
//!
//! The badge is the first beside the plot's header ([`badges`]) and says
//! the interval charted (`1m`, `Tick`), which the header leaves to it.
//!
//! A press opens the menu below it ([`choice_menu`]): a row an interval
//! ([`Interval::ALL`]), the one charted in the accent. Pressing a row
//! charts that interval, as the settings panel's Timeframe select does,
//! and closes the menu, as Escape and a press outside it do.

use nsh_core::prelude::*;

use super::{ChartSettings, badges, settings::Interval};
use crate::{
    ui,
    widgets::{
        TabContext,
        common::choice::{Choice, MENU_WIDTH, Offer, choice_menu},
    },
};

/// What the badge and the menu are named.
const NAME: &str = "Timeframe";
/// The interval as the menu picks it.
const TIMEFRAME: Offer<ChartSettings, Interval> = Offer {
    name: NAME,
    choices: &Interval::ALL,
    read: ChartSettings::interval,
    write: ChartSettings::with_interval,
};

impl Choice for Interval {
    const ALL: &'static [Self] = &Interval::ALL;

    fn id(self) -> &'static str {
        Interval::id(self)
    }

    fn label(self) -> &'static str {
        Interval::label(self)
    }
}

/// How wide the badge is while it says `interval`.
pub(super) fn badge_width(interval: Interval) -> f32 {
    badges::width(interval.label().len(), 0.0)
}

/// The badge that says the interval the chart in `tab` charts and opens
/// the menu of them, `left` points from the plot's view's left edge.
pub(super) fn badge(tab: &TabContext<ChartSettings>, left: impl Fn() -> f32 + 'static) -> View {
    let saved = tab.settings;
    let interval = computed(move || saved.with(ChartSettings::interval));
    let open = signal(false);
    let anchor = element_ref();
    let menu = choice_menu(
        tab,
        "chart-timeframe",
        &TIMEFRAME,
        MENU_WIDTH,
        &anchor,
        open,
    );
    badges::floating(left, move || badge_width(interval.get()), open)
        .element_ref(&anchor)
        .label(move || format!("{NAME} {}", interval.get().label()))
        .test_id("chart-timeframe")
        .tooltip(ui::hint(|| NAME.to_owned()))
        .child(text(move || interval.get().label().to_owned()).number_of_lines(1))
        .child(menu)
}
