//! What an account has on the exchanges others run on Hyperliquid
//! (builder-deployed perpetuals, HIP-3), whose markets are named after them
//! (`xyz:SILVER`).
//!
//! - **Its positions there** ([`Hyperliquid::builder_positions_query`]) are
//!   a request per exchange ([`Info::ClearinghouseState`], weight 2) of the
//!   exchanges [`Info::PerpDexs`] lists, which is asked every hour. They are
//!   one report, apart from that of Hyperliquid's own exchange, which an
//!   account's stream overwrites ([`super::live`]). It says the positions
//!   alone, asked again every ten minutes: ten exchanges are 20 of the
//!   weight an account, so fifty accounts are 100 a minute. Each exchange has a margin account of its own, and what they add up to is
//!   no account's.
//! - **Its open orders** ([`Hyperliquid::all_orders_query`]) are one request
//!   for every exchange and spot together ([`ALL_DEXS`], weight 20), which
//!   Hyperliquid does not document. Should it come to refuse it, each
//!   exchange is asked. It is asked again every two minutes; of many
//!   accounts, all of them together may spend [`ORDERS_WEIGHT`] a minute on
//!   that, which is six seconds an account: fifty are each asked about every
//!   five minutes. The first time an account is asked about waits for no
//!   more than any poll does.
//!
//! Checked 2026-12-27 against the live API: ten such exchanges, whose
//! positions are worth dollars whichever stablecoin backs them (USDC, USDH,
//! USDe, USDT).

use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
    time::Duration,
};

use serde::Deserialize;

use super::{
    Hyperliquid, Info,
    accounts::{VENUE, subject},
    info::ALL_DEXS,
    orders::FrontendOpenOrders,
    perps::ClearinghouseState,
};
use crate::data::{
    net::{ApiError, ErrorKind, Pace, QuerySpec, Subject, WeakQueries},
    portfolio::MarginAccount,
    trading::OpenOrders,
};

/// The weight a minute that asking again for the open orders of every
/// account watched may come to: a third of what polls may spend.
pub(super) const ORDERS_WEIGHT: u32 = 200;
/// How often an account's open orders are asked for again.
const ORDERS_REFRESH: Duration = Duration::from_secs(2 * 60);
/// How often an account's positions on others' exchanges are.
const POSITIONS_REFRESH: Duration = Duration::from_secs(10 * 60);
/// How often the exchanges are asked for again.
const EXCHANGES_REFRESH: Duration = Duration::from_secs(60 * 60);

/// Whether the market `coin` is one of an exchange somebody else runs:
/// Hyperliquid names those after their exchange.
pub(super) fn is_builders(coin: &str) -> bool {
    coin.contains(':')
}

/// The reply to [`Info::PerpDexs`]: `null` for Hyperliquid's own exchange.
#[derive(Debug, Deserialize)]
struct PerpDexs(Vec<Option<PerpDex>>);

#[derive(Debug, Deserialize)]
struct PerpDex {
    name: String,
}

impl PerpDexs {
    /// The names of the exchanges others run.
    fn names(self) -> Vec<String> {
        self.0.into_iter().flatten().map(|dex| dex.name).collect()
    }
}

/// What each of `asked` came to, in their order and all asked at once; the
/// first error ends them all.
async fn every<T>(
    asked: impl IntoIterator<Item = impl Future<Output = Result<T, ApiError>>>,
) -> Result<Vec<T>, ApiError> {
    let mut asked: Vec<Pin<Box<_>>> = asked.into_iter().map(Box::pin).collect();
    let mut came: Vec<Option<T>> = asked.iter().map(|_| None).collect();
    poll_fn(|cx| {
        for (asked, came) in asked.iter_mut().zip(&mut came) {
            if came.is_none()
                && let Poll::Ready(reply) = asked.as_mut().poll(cx)
            {
                match reply {
                    Ok(reply) => *came = Some(reply),
                    Err(error) => return Poll::Ready(Err(error)),
                }
            }
        }
        if came.iter().any(Option::is_none) {
            return Poll::Pending;
        }
        Poll::Ready(Ok(came.iter_mut().filter_map(Option::take).collect()))
    })
    .await
}

/// Whether Hyperliquid answered, and refused what was asked: not for its
/// request limit, nor for being away.
fn refused(error: &ApiError) -> bool {
    error.kind == ErrorKind::Api && error.code != "RATE_LIMITED" && !error.is_outage()
}

impl Hyperliquid {
    /// The names of the exchanges others run.
    fn exchanges_query(&self) -> QuerySpec<Vec<String>> {
        let subject = Subject {
            exchange: VENUE.to_owned(),
            name: "Perpetuals".to_owned(),
            detail: "Builder exchanges".to_owned(),
        };
        self.info_query(
            Info::PerpDexs,
            EXCHANGES_REFRESH,
            subject,
            |reply: PerpDexs| reply.names(),
        )
        .keep_for(EXCHANGES_REFRESH)
    }

    /// `user`'s open positions on the exchanges others run, and nothing else
    /// of its accounts there.
    pub(super) fn builder_positions_query(&self, user: &str) -> QuerySpec<MarginAccount> {
        let (api, queries) = (self.api.clone(), self.queries.downgrade());
        let (exchanges, asked) = (self.exchanges_query(), user.to_owned());
        QuerySpec::paced(format!("builder positions {user}"), move |pace| {
            let (api, queries) = (api.clone(), queries.clone());
            let (exchanges, user) = (exchanges.clone(), asked.clone());
            async move {
                let names = named(&queries, exchanges, &pace).await?;
                let states = names.into_iter().map(|name| {
                    let request = Info::ClearinghouseState {
                        user: user.clone(),
                        dex: Some(name),
                    };
                    let (api, pace) = (&api, &pace);
                    async move { api.info::<ClearinghouseState>(&request, pace).await }
                });
                let accounts: Vec<MarginAccount> =
                    every(states).await?.into_iter().map(Into::into).collect();
                Ok(MarginAccount {
                    // As old as the oldest of them.
                    time_ms: accounts
                        .iter()
                        .filter_map(|account| account.time_ms)
                        .min_by(f64::total_cmp),
                    positions: accounts
                        .into_iter()
                        .flat_map(|account| account.positions)
                        .collect(),
                    ..MarginAccount::default()
                })
            }
        })
        .refresh_every(POSITIONS_REFRESH)
        .subject(subject(user, "Builder market positions"))
    }

    /// `user`'s open orders on every exchange and in spot.
    pub(super) fn all_orders_query(&self, user: &str) -> QuerySpec<OpenOrders> {
        let of = |user: String, dex: Option<&str>| Info::FrontendOpenOrders {
            user,
            dex: dex.map(str::to_owned),
        };
        let key = of(user.to_owned(), Some(ALL_DEXS)).key();
        let (api, queries) = (self.api.clone(), self.queries.downgrade());
        let (budget, exchanges) = (self.orders.clone(), self.exchanges_query());
        let (held, asked) = (key.clone(), user.to_owned());
        QuerySpec::paced(key, move |pace| {
            let (api, queries, budget) = (api.clone(), queries.clone(), budget.clone());
            let (exchanges, user) = (exchanges.clone(), asked.clone());
            // Asked before: it waits for its turn among all those asked again.
            let again = queries
                .upgrade()
                .is_some_and(|queries| queries.cached::<OpenOrders>(&held).is_some());
            async move {
                let ask = async |dex: Option<&str>| {
                    let request = of(user.clone(), dex);
                    if again {
                        budget.spend_at(request.weight(), &pace).await?;
                    } else {
                        budget.charge(request.weight());
                    }
                    api.info::<FrontendOpenOrders>(&request, &pace).await
                };
                let mut orders = match ask(Some(ALL_DEXS)).await {
                    Err(error) if refused(&error) => ask(None).await?,
                    all => return Ok(all?.into()),
                };
                for name in named(&queries, exchanges, &pace).await? {
                    orders = orders.and(ask(Some(&name)).await?);
                }
                Ok(orders.into())
            }
        })
        .refresh_every(ORDERS_REFRESH)
        .subject(subject(user, "Open orders everywhere"))
    }
}

/// The exchanges `exchanges` asks for, as the hub holds them or brings them.
async fn named(
    queries: &WeakQueries,
    exchanges: QuerySpec<Vec<String>>,
    pace: &Pace,
) -> Result<Vec<String>, ApiError> {
    let hub = queries
        .upgrade()
        .ok_or_else(|| ApiError::network("the data services shut down"))?;
    Ok(hub.get_at(exchanges, pace).await?.to_vec())
}

#[cfg(test)]
mod tests;
