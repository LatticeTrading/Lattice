//! The accounts linked to a user's ([`Links`]). On Hyperliquid a
//! sub-account and an agent are addresses of their own, so whoever holds one
//! address of a trader does not see the others.
//!
//! - A master names its sub-accounts, each with its perpetuals account
//!   ([`Info::SubAccounts`]), and the agents it approved by name
//!   ([`Info::ExtraAgents`]): 20 of the budget each.
//! - An address with neither may be a sub-account or an agent itself, which
//!   only [`Info::UserRole`] tells, with whose it is: 60 more, asked of those
//!   alone. An agent's address holds nothing, so without it its card would
//!   read as an empty account.
//!
//! The three are one report, asked for by an open wallet card alone and
//! again every ten minutes while it stays open.

use std::time::Duration;

use nsh_core::time::unix_ms;
use serde::Deserialize;

use super::{Hyperliquid, Info, accounts::subject, agent::ExtraAgents, perps::ClearinghouseState};
use crate::data::{
    net::QuerySpec,
    portfolio::{Link, LinkKind, Links, MarginAccount, evm_address},
};

/// How often they are asked for again while watched.
const REFRESH: Duration = Duration::from_secs(10 * 60);

/// One of the reply to [`Info::SubAccounts`], which is `null` for a user
/// with none.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubAccount {
    name: Option<String>,
    sub_account_user: String,
    clearinghouse_state: Option<ClearinghouseState>,
}

/// The reply to [`Info::UserRole`].
#[derive(Debug, Default, Deserialize)]
struct UserRole {
    role: String,
    #[serde(default)]
    data: Owner,
}

/// Whose a sub-account (`master`) or an agent (`user`) is.
#[derive(Debug, Default, Deserialize)]
struct Owner {
    master: Option<String>,
    user: Option<String>,
}

impl UserRole {
    /// The links of an address that has this role and none of its own.
    fn links(self) -> Links {
        let is_agent = self.role == "agent";
        let owner = match self.role.as_str() {
            "agent" => self.data.user,
            "subAccount" => self.data.master,
            _ => None,
        };
        let master = owner.as_deref().and_then(evm_address);
        Links {
            is_agent,
            linked: master
                .map(|address| Link {
                    address,
                    kind: LinkKind::Master,
                    name: None,
                    value: None,
                    until_ms: None,
                })
                .into_iter()
                .collect(),
        }
    }
}

/// The links of a master with `subs` and `agents` at `now_ms`: its
/// sub-accounts, then its agents that have not run out.
fn links_of(subs: Vec<SubAccount>, agents: &ExtraAgents, now_ms: f64) -> Links {
    let subs = subs.into_iter().filter_map(|sub| {
        Some(Link {
            address: evm_address(&sub.sub_account_user)?,
            kind: LinkKind::SubAccount,
            name: sub.name,
            value: sub
                .clearinghouse_state
                .and_then(|state| MarginAccount::from(state).equity),
            until_ms: None,
        })
    });
    let agents = agents.valid(now_ms).filter_map(|agent| {
        Some(Link {
            address: evm_address(&agent.address)?,
            kind: LinkKind::Agent,
            name: agent.name.clone(),
            value: None,
            until_ms: agent.valid_until,
        })
    });
    Links {
        is_agent: false,
        linked: subs.chain(agents).collect(),
    }
}

impl Hyperliquid {
    /// The accounts linked to `user`'s.
    pub(super) fn linked_query(&self, user: &str) -> QuerySpec<Links> {
        let (api, asked) = (self.api.clone(), user.to_owned());
        QuerySpec::paced(format!("links {user}"), move |pace| {
            let (api, user) = (api.clone(), asked.clone());
            async move {
                let subs = Info::SubAccounts { user: user.clone() };
                let subs: Option<Vec<SubAccount>> = api.info(&subs, &pace).await?;
                let agents = Info::ExtraAgents { user: user.clone() };
                let agents: ExtraAgents = api.info(&agents, &pace).await?;
                let links = links_of(subs.unwrap_or_default(), &agents, unix_ms());
                if !links.linked.is_empty() {
                    return Ok(links);
                }
                let role: UserRole = api.info(&Info::UserRole { user }, &pace).await?;
                Ok(role.links())
            }
        })
        .refresh_every(REFRESH)
        .subject(subject(user, "Linked accounts"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MASTER: &str = "0xecb63caa47c7c4e77f60f1ce858cf28dc2b82b00";

    #[test]
    fn a_masters_sub_accounts_come_first_then_the_agents_still_approved() {
        let subs: Option<Vec<SubAccount>> = serde_json::from_value(json!([
            { "name": "test", "subAccountUser": "0x82578861165B62466f8e11e51efe74455ed0e1a6",
              "master": MASTER, "spotState": { "balances": [] },
              "clearinghouseState": { "marginSummary": { "accountValue": "0.0" } } },
            { "name": "sub1", "subAccountUser": "0x8185204d31602595fadbb9305155e8981762e60c",
              "master": MASTER },
        ]))
        .unwrap();
        let agents: ExtraAgents = serde_json::from_value(json!([
            { "name": "spot1", "address": "0x57ea93cf8e94a4673c9774e607a4c2f962d2caae",
              "validUntil": 2_000.0 },
            { "name": "old", "address": "0xcab81d4a7594749046bfa36ca5ea74b11a3f4ae7",
              "validUntil": 900.0 },
        ]))
        .unwrap();
        let links = links_of(subs.unwrap(), &agents, 1_000.0);
        let listed: Vec<_> = links
            .linked
            .iter()
            .map(|link| (link.kind, link.name.as_deref(), link.value, link.until_ms))
            .collect();
        // What is not reported is not zero.
        assert_eq!(
            listed,
            [
                (LinkKind::SubAccount, Some("test"), Some(0.0), None),
                (LinkKind::SubAccount, Some("sub1"), None, None),
                (LinkKind::Agent, Some("spot1"), None, Some(2_000.0)),
            ]
        );
        assert_eq!(
            links.linked[0].address,
            "0x82578861165b62466f8e11e51efe74455ed0e1a6"
        );
        // A user with none is answered `null`.
        let none: Option<Vec<SubAccount>> = serde_json::from_value(json!(null)).unwrap();
        assert!(none.is_none());
    }

    #[test]
    fn an_agent_and_a_sub_account_name_their_master_and_nobody_else_has_one() {
        let role = |value| serde_json::from_value::<UserRole>(value).unwrap().links();
        let agent = role(json!({ "role": "agent", "data": { "user": MASTER } }));
        assert!(agent.is_agent);
        assert_eq!(agent.linked[0].address, MASTER);
        let sub = role(json!({ "role": "subAccount", "data": { "master": MASTER } }));
        assert!(!sub.is_agent);
        assert_eq!(sub.linked[0].kind, LinkKind::Master);
        for role_of in ["user", "vault", "missing"] {
            assert_eq!(role(json!({ "role": role_of })), Links::default());
        }
    }
}
