//! The Open Orders' settings panel: the rows the accounts it follows are
//! listed and added with (what every account widget's panel starts with:
//! [`account_panel`]), then a row per setting. The pane's gear opens it for
//! the active tab; every change is saved in the tab record at once.
//!
//! - Show My Wallet: whether the connected wallet's own orders are listed.
//! - Confirm Cancel All: whether the cell that cancels every order asks
//!   again before it does.

use nsh_core::prelude::*;

use super::settings::OpenOrdersSettings;
use crate::{
    data::Portfolio,
    ui,
    widgets::{TabContext, common::accounts::account_panel},
};

/// What the settings are named.
const WALLET: &str = "Show My Wallet";
const CONFIRM: &str = "Confirm Cancel All";

/// The settings panel of the Open Orders' tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<OpenOrdersSettings>, portfolio: &Portfolio) -> Overlay {
    let check = |name: &'static str,
                 id: &str,
                 is: fn(&OpenOrdersSettings) -> bool,
                 with: fn(OpenOrdersSettings, bool) -> OpenOrdersSettings| {
        let (saved, tab) = (tab.settings, tab.clone());
        let turn = move || {
            let settings = saved.get_untracked();
            let next = !is(&settings);
            tab.save(&with(settings, next));
        };
        ui::label_edge_row(name).child(
            ui::check_box(name, move || saved.with(is), turn).test_id(&format!("open-orders-{id}")),
        )
    };
    account_panel(
        tab,
        portfolio,
        "Open Orders settings",
        [
            check(
                WALLET,
                "show-wallet",
                OpenOrdersSettings::wallet,
                OpenOrdersSettings::with_wallet,
            ),
            check(
                CONFIRM,
                "confirm",
                OpenOrdersSettings::confirm,
                OpenOrdersSettings::with_confirm,
            ),
        ],
    )
}
