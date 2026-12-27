//! What a user's cross margin can lose before its positions are liquidated:
//! what a new cross position on Hyperliquid would be backed by.
//!
//! How that reads depends on how the account is margined
//! ([`Info::UserAbstraction`]):
//!
//! - by its perpetuals alone (`disabled`, and `default`, which is the same
//!   until the user picks one): the cross account value less the cross
//!   maintenance margin, of its perpetuals account;
//! - with its tokens (`unifiedAccount`): what Hyperliquid says is left of
//!   USDC after maintenance, in its token balances
//!   (`tokenToAvailableAfterMaintenance`). The perpetuals account alone is
//!   wrong there;
//! - in any other way (`portfolioMargin`), nobody has checked how: none is
//!   given. Nor when the balances say another way than the account does, as
//!   they may just after the user changed it.
//!
//! Each was held against the liquidation prices Hyperliquid gave of live
//! positions on 2026-12-27 ([`crate::data::margin`]).

use std::time::Duration;

use nsh_core::time::unix_ms;
use serde::Deserialize;

use super::{Hyperliquid, Info, accounts::subject};
use crate::data::{
    net::{ApiError, Figure, QuerySpec, Urgency},
    trading::Surplus,
};

/// How often it is asked for again while watched (4 of weight each): it moves
/// with the market.
const REFRESH: Duration = Duration::from_secs(10);
/// How soon it may be asked for again once the account changed.
const AGAIN: Duration = Duration::from_secs(2);
/// How old the way an account is margined may be (20 of weight): it changes
/// when its user changes it.
const MODE_FRESH: Duration = Duration::from_secs(60);
/// USDC's index among the tokens.
const USDC: u32 = 0;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Perpetuals {
    cross_margin_summary: Option<Summary>,
    cross_maintenance_margin_used: Option<Figure>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    account_value: Figure,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    /// Only of an account margined with its tokens.
    token_to_available_after_maintenance: Option<Vec<(u32, Figure)>>,
}

/// What an account margined as `mode` says can lose; `None` when that is not
/// known.
fn surplus(mode: &str, perpetuals: &Perpetuals, tokens: &Tokens) -> Option<f64> {
    let left = tokens.token_to_available_after_maintenance.as_ref();
    match (mode, left) {
        ("disabled" | "default", None) => {
            let worth = perpetuals.cross_margin_summary.as_ref()?.account_value.0;
            Some(worth - perpetuals.cross_maintenance_margin_used?.0)
        }
        ("unifiedAccount", Some(left)) => {
            let usdc = left.iter().find(|(token, _)| *token == USDC);
            usdc.map(|(_, Figure(left))| *left)
        }
        _ => None,
    }
}

impl Hyperliquid {
    /// What the cross margin of `address` can lose.
    pub(super) fn surplus_of(&self, address: &str) -> QuerySpec<Surplus> {
        let user = address.to_owned();
        let mode = self
            .info_query(
                Info::UserAbstraction { user: user.clone() },
                MODE_FRESH,
                subject(address, "Margin mode"),
                |mode: String| mode,
            )
            .fresh_for(MODE_FRESH);
        let (api, hub) = (self.api.clone(), self.queries.downgrade());
        QuerySpec::paced(format!("surplus {address}"), move |pace| {
            let (api, hub, mode, user) = (api.clone(), hub.clone(), mode.clone(), user.clone());
            async move {
                let hub = hub
                    .upgrade()
                    .ok_or_else(|| ApiError::network("the data services shut down"))?;
                let mode = hub.get_at(mode, &pace).await?;
                let asked_at_ms = unix_ms();
                let tokens = Info::SpotClearinghouseState { user: user.clone() };
                let tokens: Tokens = api.info(&tokens, &pace).await?;
                let perpetuals = Info::ClearinghouseState { user, dex: None };
                let perpetuals: Perpetuals = api.info(&perpetuals, &pace).await?;
                Ok(Surplus {
                    left: surplus(&mode, &perpetuals, &tokens),
                    asked_at_ms,
                    every: REFRESH,
                    again: AGAIN,
                })
            }
        })
        .refresh_every(REFRESH)
        .urgency(Urgency::Trading)
        .subject(subject(address, "Free cross margin"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn it_reads_as_the_account_is_margined() {
        // Two accounts on 2026-12-27: 0xecb63caa…2b00, margined by its
        // perpetuals, and 0x45d26f28…4029, with its tokens.
        let perpetuals = |value: &str, kept: &str| -> Perpetuals {
            serde_json::from_value(json!({
                "crossMarginSummary": { "accountValue": value },
                "crossMaintenanceMarginUsed": kept,
            }))
            .unwrap()
        };
        let tokens = |left: Value| -> Tokens {
            let mut reply = json!({ "balances": [] });
            if !left.is_null() {
                reply["tokenToAvailableAfterMaintenance"] = left;
            }
            serde_json::from_value(reply).unwrap()
        };
        let own = perpetuals("29219725.5514260009", "2934623.0148009998");
        let alone = tokens(Value::Null);
        for mode in ["disabled", "default"] {
            let left = surplus(mode, &own, &alone).unwrap();
            assert!((left - 26_285_102.536_625).abs() < 1e-5, "{left}");
        }
        let unified = perpetuals("10107231.2167290002", "3877758.6242979998");
        let left = tokens(json!([[0, "25170420.8485643901"]]));
        assert_eq!(
            surplus("unifiedAccount", &unified, &left),
            Some(25_170_420.848_564_39)
        );

        // Any other way, and two replies that do not agree on it.
        assert_eq!(surplus("portfolioMargin", &unified, &left), None);
        assert_eq!(surplus("unifiedAccount", &unified, &alone), None);
        assert_eq!(surplus("disabled", &own, &left), None);
        // One margined by another token, and one that never traded.
        let other = tokens(json!([[360, "12.0"]]));
        assert_eq!(surplus("unifiedAccount", &unified, &other), None);
        let never: Perpetuals =
            serde_json::from_value(json!({ "crossMaintenanceMarginUsed": "0.0" })).unwrap();
        assert_eq!(surplus("default", &never, &alone), None);
    }
}
