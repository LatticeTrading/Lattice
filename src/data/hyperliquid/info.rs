//! The info endpoint: `POST /info` with a JSON body whose `type` names
//! what is asked. Every request here reads public data.
//!
//! A request has a weight, which Hyperliquid counts against the address's
//! limit ([`super::WEIGHT_LIMIT`] a minute): 2 for the two account states
//! and the mid prices, 20 for every other documented request. A request spends its weight from
//! the client's budget before it is sent, waiting while the minute is
//! spent unless an order needs it ([`Urgency::Now`]); Hyperliquid refusing one all the same (`429`) spends what is left
//! of the minute and fails the request as `RATE_LIMITED`, which its query
//! retries once the budget has room.
//!
//! [`Urgency::Now`]: crate::data::net::Urgency::Now

use std::{rc::Rc, time::Duration};

use serde::{Serialize, de::DeserializeOwned};

use super::{Api, Hyperliquid};
use crate::data::net::{ApiError, Pace, QuerySpec, Subject, canonical_json};

/// The endpoint every [`Info`] request is posted to.
const PATH: &str = "/info";
/// What [`Info::FrontendOpenOrders`] names as its dex to be answered for
/// all of them at once. Hyperliquid does not document it (checked
/// 2026-12-27; it answers a dex it does not know with a `500`).
pub(super) const ALL_DEXS: &str = "ALL_DEXS";
/// The most fills a request for them is answered with.
pub(super) const MOST_FILLS: usize = 2000;

/// One request of the info endpoint, which serializes as its body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Info {
    /// A user's perpetuals account: its margin summary and open positions.
    ClearinghouseState {
        user: String,
        /// The perpetuals dex asked about; the first one (Hyperliquid's
        /// own) when left out.
        #[serde(skip_serializing_if = "Option::is_none")]
        dex: Option<String>,
    },
    /// A user's token balances.
    SpotClearinghouseState { user: String },
    /// What a user's account was worth and made over a day, a week, a
    /// month and all time, for the whole account and for its perpetuals.
    Portfolio { user: String },
    /// The spot markets and their tokens, with each market's prices now.
    SpotMetaAndAssetCtxs,
    /// The spot markets and their tokens alone.
    SpotMeta,
    /// What a user has staked.
    DelegatorSummary { user: String },
    /// The vaults a user has a share of.
    UserVaultEquities { user: String },
    /// What a user pays to trade: its rates, the fee schedule and its
    /// daily volume.
    UserFees { user: String },
    /// A user's latest fills, newest first ([`MOST_FILLS`] at most).
    UserFills {
        user: String,
        /// Whether the fills one order made at one time come as one.
        #[serde(rename = "aggregateByTime")]
        aggregate_by_time: bool,
    },
    /// A user's fills from a time on, oldest first ([`MOST_FILLS`] at most,
    /// the oldest).
    UserFillsByTime {
        user: String,
        #[serde(rename = "aggregateByTime")]
        aggregate_by_time: bool,
        /// Inclusive, in Unix milliseconds.
        #[serde(rename = "startTime")]
        start_time: u64,
    },
    /// The perpetuals of Hyperliquid's own dex: each one's name, the
    /// decimal places of its sizes and its most leverage, in the order
    /// that numbers them.
    Meta,
    /// The mid price of everything traded, by its name.
    AllMids,
    /// The perpetuals dexes, Hyperliquid's own among them.
    PerpDexs,
    /// A user's open orders, with what each is (its kind, its trigger,
    /// whether it only reduces).
    FrontendOpenOrders {
        user: String,
        /// The perpetuals dex asked about; Hyperliquid's own and spot when
        /// left out, every one of them and spot for [`ALL_DEXS`].
        #[serde(skip_serializing_if = "Option::is_none")]
        dex: Option<String>,
    },
    /// The agents a user has approved by name, each with when it runs
    /// out.
    ExtraAgents { user: String },
    /// The sub-accounts a user has, each with its perpetuals account.
    SubAccounts { user: String },
    /// What an address is: a user, a sub-account or an agent (with whose),
    /// or a vault.
    UserRole { user: String },
    /// How a user's account is margined: its perpetuals by themselves, or
    /// with its tokens.
    UserAbstraction { user: String },
    /// How a user is set to trade a perpetual, whether it holds any or
    /// not: its leverage and margin mode there, and how much it could
    /// trade of it now.
    ActiveAssetData { user: String, coin: String },
}

impl Info {
    /// What the request costs of the address's limit, before any weight
    /// Hyperliquid adds per item returned (none of these has one).
    pub fn weight(&self) -> u32 {
        match self {
            Self::ClearinghouseState { .. }
            | Self::SpotClearinghouseState { .. }
            | Self::AllMids => 2,
            Self::Portfolio { .. }
            | Self::SpotMetaAndAssetCtxs
            | Self::SpotMeta
            | Self::DelegatorSummary { .. }
            | Self::UserVaultEquities { .. }
            | Self::UserFees { .. }
            | Self::UserFills { .. }
            | Self::UserFillsByTime { .. }
            | Self::Meta
            | Self::PerpDexs
            | Self::FrontendOpenOrders { .. }
            | Self::ExtraAgents { .. }
            | Self::SubAccounts { .. }
            | Self::UserAbstraction { .. }
            | Self::ActiveAssetData { .. } => 20,
            Self::UserRole { .. } => 60,
        }
    }

    /// What Hyperliquid adds to [`Self::weight`] for a reply of `items`
    /// items: 1 for every 20 a list request returns, nothing for the rest.
    pub fn item_weight(&self, items: usize) -> u32 {
        match self {
            Self::UserFills { .. } | Self::UserFillsByTime { .. } => {
                u32::try_from(items / 20).unwrap_or(u32::MAX)
            }
            _ => 0,
        }
    }

    /// The most [`Self::item_weight`] can be: a list request answered with
    /// as many items as it returns.
    pub fn most_item_weight(&self) -> u32 {
        match self {
            Self::UserFills { .. } | Self::UserFillsByTime { .. } => self.item_weight(MOST_FILLS),
            _ => 0,
        }
    }

    /// What tells the request apart in the query hub: the endpoint and its
    /// body, members in one order.
    pub fn key(&self) -> String {
        let body = serde_json::to_value(self).unwrap_or_default();
        format!("info {}", canonical_json(&body))
    }
}

impl Api {
    /// Posts `request` once the budget has room for its weight, which it
    /// waits for as long as `pace` says, and reads the reply as `T`.
    pub(super) async fn info<T: DeserializeOwned>(
        &self,
        request: &Info,
        pace: &Pace,
    ) -> Result<T, ApiError> {
        self.info_list(request, pace, |_| 0).await
    }

    /// [`Self::info`] for a request Hyperliquid also charges per item
    /// returned ([`Info::item_weight`]): `items` counts a reply's. The most
    /// they may weigh is held from before the request is sent, so that many
    /// sent at once cannot come to more than the budget together.
    pub(super) async fn info_list<T: DeserializeOwned>(
        &self,
        request: &Info,
        pace: &Pace,
        items: impl Fn(&T) -> usize,
    ) -> Result<T, ApiError> {
        let (weight, most) = (request.weight(), request.most_item_weight());
        let held = self.budget.spend_holding(weight, most, pace).await?;
        let reply = self.http.post(PATH, request).await;
        // One that failed returned nothing to charge for.
        held.settle(
            reply
                .as_ref()
                .map_or(0, |reply| request.item_weight(items(reply))),
        );
        self.limited(reply)
    }
}

impl Hyperliquid {
    /// A shared `request`, its reply read as `R` and turned into the value
    /// by `decode`, refetched every `refresh` while watched and named
    /// `subject` in the connection panel: what every polled service's
    /// query is.
    pub(super) fn info_query<R, T>(
        &self,
        request: Info,
        refresh: Duration,
        subject: Subject,
        decode: impl Fn(R) -> T + 'static,
    ) -> QuerySpec<T>
    where
        R: DeserializeOwned + 'static,
        T: 'static,
    {
        let api = self.api.clone();
        let key = request.key();
        let decode = Rc::new(decode);
        QuerySpec::paced(key, move |pace| {
            let (api, request, decode) = (api.clone(), request.clone(), decode.clone());
            async move { Ok(decode(api.info::<R>(&request, &pace).await?)) }
        })
        .refresh_every(refresh)
        .subject(subject)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const USER: &str = "0x0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn requests_serialize_as_their_bodies_and_weigh_what_the_api_charges() {
        let state = Info::ClearinghouseState {
            user: USER.to_owned(),
            dex: None,
        };
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({ "type": "clearinghouseState", "user": USER })
        );
        assert_eq!(state.weight(), 2);
        assert_eq!(
            state.key(),
            format!(r#"info {{"type":"clearinghouseState","user":"{USER}"}}"#)
        );

        // Another dex is another request.
        let dex = Info::ClearinghouseState {
            user: USER.to_owned(),
            dex: Some("xyz".to_owned()),
        };
        assert_eq!(
            serde_json::to_value(&dex).unwrap(),
            json!({ "type": "clearinghouseState", "user": USER, "dex": "xyz" })
        );
        assert_ne!(dex.key(), state.key());

        let spot = Info::SpotClearinghouseState {
            user: USER.to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&spot).unwrap(),
            json!({ "type": "spotClearinghouseState", "user": USER })
        );
        assert_eq!(spot.weight(), 2);

        let portfolio = Info::Portfolio {
            user: USER.to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&portfolio).unwrap(),
            json!({ "type": "portfolio", "user": USER })
        );
        assert_eq!(portfolio.weight(), 20);

        // What trading reads: the universe, the mid prices, the open orders.
        assert_eq!(
            serde_json::to_value(Info::Meta).unwrap(),
            json!({ "type": "meta" })
        );
        assert_eq!(Info::Meta.weight(), 20);
        assert_eq!(
            serde_json::to_value(Info::AllMids).unwrap(),
            json!({ "type": "allMids" })
        );
        assert_eq!(Info::AllMids.weight(), 2);
        let orders = Info::FrontendOpenOrders {
            user: USER.to_owned(),
            dex: None,
        };
        assert_eq!(
            serde_json::to_value(&orders).unwrap(),
            json!({ "type": "frontendOpenOrders", "user": USER })
        );
        assert_eq!(orders.weight(), 20);
        let everywhere = Info::FrontendOpenOrders {
            user: USER.to_owned(),
            dex: Some(ALL_DEXS.to_owned()),
        };
        assert_eq!(
            serde_json::to_value(&everywhere).unwrap(),
            json!({ "type": "frontendOpenOrders", "user": USER, "dex": "ALL_DEXS" })
        );
        assert_ne!(everywhere.key(), orders.key());
        assert_eq!(
            serde_json::to_value(Info::PerpDexs).unwrap(),
            json!({ "type": "perpDexs" })
        );
        let agents = Info::ExtraAgents {
            user: USER.to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&agents).unwrap(),
            json!({ "type": "extraAgents", "user": USER })
        );
        assert_eq!(agents.weight(), 20);
        let setting = Info::ActiveAssetData {
            user: USER.to_owned(),
            coin: "kPEPE".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&setting).unwrap(),
            json!({ "type": "activeAssetData", "user": USER, "coin": "kPEPE" })
        );
        assert_eq!(setting.weight(), 20);
    }
}
