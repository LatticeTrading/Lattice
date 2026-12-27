//! The Positions' settings panel: the rows its accounts are listed and
//! added with (what every account widget's panel starts with:
//! [`account_panel`]), then Valued at, a select of the price the positions
//! are valued at between two reports of their account: the live price (the
//! fastest the exchange streams) or the exchange's mark; Notify, what the
//! accounts do that is told through the app's notifications; and while that
//! is something, Worth at least, how large a change is. The pane's gear
//! opens it for the active tab; every change is saved in the tab record at
//! once.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{LEASTS, Notify, PositionsSettings};
use crate::{
    data::{Portfolio, prices::PriceKind},
    format, ui,
    widgets::{TabContext, common::accounts::account_panel},
};

/// What the select is named.
const VALUED_AT: &str = "Valued at";
const NOTIFY: &str = "Notify";
const LEAST: &str = "Worth at least";
/// What the Notify row's tooltip says of when a change is seen.
const NOTIFY_HINT: &str = "Each wallet listed is checked about once a minute, builder markets \
     every 10 minutes, whether this widget is on screen or not. A position opened and closed \
     between two checks is missed. Changes under 10% of a position are left out until they add \
     up, and your own wallet is not included.";

/// What the select calls a price.
const fn described(price: PriceKind) -> &'static str {
    match price {
        PriceKind::Live => "Live price",
        PriceKind::Mark => "Mark price",
    }
}

/// The settings panel of the Positions' tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<PositionsSettings>, portfolio: &Portfolio) -> Overlay {
    let saved = tab.settings;
    let select = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                PriceKind::ALL
                    .iter()
                    .map(|price| SelectItem::new(price.id(), described(*price)))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.price().id())),
            move || saved.with(|settings| described(settings.price()).to_owned()),
            move |id| {
                if let Some(price) = PriceKind::from_id(id) {
                    tab.save(&saved.get_untracked().with_price(price));
                }
            },
            VALUED_AT,
        )
    };
    account_panel(
        tab,
        portfolio,
        "Positions settings",
        [
            ui::label_edge_row(VALUED_AT).child(select),
            notify_row(tab),
            least_row(tab),
        ],
    )
}

/// "Notify": what the accounts do that is told.
fn notify_row(tab: &TabContext<PositionsSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let select = ui::compact_dropdown(
        || {
            let items = Notify::ALL.iter();
            items
                .map(|notify| SelectItem::new(notify.id(), notify.label()))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.notify().id())),
        move || saved.with(|settings| settings.notify().label().to_owned()),
        move |id| {
            if let Some(notify) = Notify::from_id(id) {
                tab.save(&saved.get_untracked().with_notify(notify));
            }
        },
        NOTIFY,
    );
    ui::label_edge_row(NOTIFY)
        .test_id("positions-notify")
        .tooltip(ui::hint(|| NOTIFY_HINT.to_owned()))
        .child(select)
}

/// What the "Worth at least" select calls `least` dollars: `$100K`.
fn least_label(least: u64) -> String {
    match least {
        0 => "Any".to_owned(),
        _ if least.is_multiple_of(1_000_000) => format!("${}M", least / 1_000_000),
        _ if least.is_multiple_of(1_000) => format!("${}K", least / 1_000),
        // Sums of dollars are far below what a float counts exactly.
        #[expect(clippy::cast_precision_loss)]
        _ => format::usd(least as f64),
    }
}

/// "Worth at least": how large a change is told; hidden while none is.
fn least_row(tab: &TabContext<PositionsSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let select = ui::compact_dropdown(
        move || {
            let current = saved.with_untracked(PositionsSettings::least);
            let mut leasts = LEASTS.to_vec();
            if !leasts.contains(&current) {
                leasts.push(current);
                leasts.sort_unstable();
            }
            leasts
                .into_iter()
                .map(|least| SelectItem::new(least.to_string(), least_label(least)))
                .collect()
        },
        move || SharedString::from(saved.with(PositionsSettings::least).to_string()),
        move || least_label(saved.with(PositionsSettings::least)),
        move |picked| {
            if let Ok(least) = picked.parse::<u64>() {
                tab.save(&saved.get_untracked().with_least(least));
            }
        },
        LEAST,
    );
    ui::label_edge_row(LEAST)
        .test_id("positions-notify-min")
        .style_when(
            move || saved.with(|settings| settings.notify() == Notify::Off),
            |s| s.hidden(),
        )
        .tooltip(ui::hint(|| {
            "What was opened, added, taken off or closed, at its price".to_owned()
        }))
        .child(select)
}
