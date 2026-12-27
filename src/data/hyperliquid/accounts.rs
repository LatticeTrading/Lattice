//! Hyperliquid's accounts as the portfolio asks for them
//! ([`AccountSource`]): how an address reads, and one shared request per
//! report.
//!
//! - An account is an address: `0x` and forty hexadecimal digits, written
//!   in lower case so one account is one request however it was typed. It
//!   must be the account's own (a master or sub-account): an agent wallet's
//!   address reads as an empty account.
//! - Margin is the perpetuals account ([`super::perps`]) of Hyperliquid's
//!   own perpetuals dex; positions on builder-deployed dexes are a report of
//!   their own, and open orders one over all of them ([`super::builders`]).
//! - Every other report is refetched every five minutes ([`REFRESH`]) while
//!   watched, so an account costs Hyperliquid little however many widgets
//!   show it: the two account states weigh 2 each, the others 20, so one
//!   account's reports spend 84 every five minutes (about 17 a minute), and
//!   the token prices, one request for every account, 20 more. Its trades
//!   weigh 20 and 1 more for every 20 returned: up to 120 for the 2000
//!   Hyperliquid returns at most, once, and then what is new
//!   ([`super::history`]).
//! - What a position's instrument is priced at between two reports is
//!   followed over the WebSocket ([`super::pricing`]), which costs none of
//!   that weight.

use std::time::Duration;

use nsh_core::time::unix_ms;

use super::{
    Hyperliquid, Info, builders,
    fees::UserFees,
    performance::PortfolioReply,
    perps::ClearinghouseState,
    prices::{SpotMeta, SpotMetaAndAssetCtxs, is_spot_code},
    spot::SpotClearinghouseState,
    staking::{DelegatorSummary, UserVaultEquities},
};
use crate::data::{
    net::{Queries, QuerySpec, Subject, Urgency},
    portfolio::{
        ALERT_REFRESH, AccountSource, AddressError, Balances, Fees, Fills, Links, MarginAccount,
        MarketNames, Performance, Prices, Staking, Vaults, evm_address, short_address,
    },
    trading::OpenOrders,
};

/// The venue's id: the exchange id Hyperliquid's name and logo are filed
/// under.
pub(super) const VENUE: &str = "hyperliquid";

/// How often every report is asked for again while it is watched: the
/// account's perpetuals, balances, history, staking, vaults and fees, and
/// the tokens' prices.
const REFRESH: Duration = Duration::from_secs(5 * 60);

/// `input` as a Hyperliquid address: `0x` and forty hexadecimal digits, in
/// lower case.
pub(super) fn parse_address(input: &str) -> Result<String, AddressError> {
    const INVALID: AddressError =
        AddressError("Enter the account's address: 0x followed by 40 hexadecimal characters.");
    evm_address(input).ok_or(INVALID)
}

/// What the connection panel calls a request about `address`.
pub(super) fn subject(address: &str, detail: &str) -> Subject {
    Subject {
        exchange: VENUE.to_owned(),
        name: short_address(address),
        detail: detail.to_owned(),
    }
}

impl AccountSource for Hyperliquid {
    fn venue(&self) -> &'static str {
        VENUE
    }

    fn name(&self) -> &'static str {
        "Hyperliquid"
    }

    fn address_hint(&self) -> &'static str {
        "0x… account address"
    }

    fn parse_address(&self, input: &str) -> Result<String, AddressError> {
        parse_address(input)
    }

    fn queries(&self) -> &Queries {
        self.queries()
    }

    fn margin_query(&self, address: &str) -> Option<QuerySpec<MarginAccount>> {
        let request = Info::ClearinghouseState {
            user: address.to_owned(),
            dex: None,
        };
        let api = self.api.clone();
        let query = QuerySpec::paced(request.key(), move |pace| {
            let (api, request) = (api.clone(), request.clone());
            async move {
                let asked_at_ms = Some(unix_ms());
                let state: ClearinghouseState = api.info(&request, &pace).await?;
                Ok(MarginAccount {
                    asked_at_ms,
                    ..state.into()
                })
            }
        });
        Some(
            query
                .refresh_every(REFRESH)
                .subject(subject(address, "Perpetuals account")),
        )
    }

    /// A position of an account costs 2: fifty accounts are asked about every
    /// minute for 100 of the 600 polls may spend, and more no more often than
    /// that comes to.
    fn alert_every(&self, accounts: usize) -> Duration {
        const EACH: Duration = Duration::from_millis(1_200);
        ALERT_REFRESH.max(EACH * u32::try_from(accounts).unwrap_or(u32::MAX))
    }

    fn fills_since_query(&self, address: &str, since_ms: u64) -> Option<QuerySpec<Fills>> {
        let query = self.fills_since(address, since_ms);
        Some(query.subject(subject(address, "Trades since")))
    }

    fn builder_margin_query(&self, address: &str) -> Option<QuerySpec<MarginAccount>> {
        Some(self.builder_positions_query(address))
    }

    fn links_query(&self, address: &str) -> Option<QuerySpec<Links>> {
        Some(self.linked_query(address))
    }

    fn open_orders_query(&self, address: &str) -> Option<QuerySpec<OpenOrders>> {
        Some(self.all_orders_query(address))
    }

    fn market_names_query(&self) -> Option<QuerySpec<MarketNames>> {
        const REFRESH: Duration = Duration::from_secs(60 * 60);
        let subject = Subject {
            exchange: VENUE.to_owned(),
            name: "Spot".to_owned(),
            detail: "Market names".to_owned(),
        };
        let names = |meta: SpotMeta| meta.into();
        Some(self.info_query(Info::SpotMeta, REFRESH, subject, names))
    }

    fn is_market_code(&self, instrument: &str) -> bool {
        is_spot_code(instrument)
    }

    fn market_note(&self, instrument: &str) -> Option<&'static str> {
        instrument.starts_with('#').then_some("Outcome market")
    }

    fn is_builder_market(&self, instrument: &str) -> bool {
        builders::is_builders(instrument)
    }

    fn balances_query(&self, address: &str) -> Option<QuerySpec<Balances>> {
        let request = Info::SpotClearinghouseState {
            user: address.to_owned(),
        };
        Some(self.info_query(
            request,
            REFRESH,
            subject(address, "Token balances"),
            |state: SpotClearinghouseState| state.into(),
        ))
    }

    fn performance_query(&self, address: &str) -> Option<QuerySpec<Performance>> {
        let request = Info::Portfolio {
            user: address.to_owned(),
        };
        let query = self.info_query(
            request,
            REFRESH,
            subject(address, "Account history"),
            |reply: PortfolioReply| reply.into(),
        );
        Some(query.urgency(Urgency::History))
    }

    fn prices_query(&self) -> Option<QuerySpec<Prices>> {
        let subject = Subject {
            exchange: VENUE.to_owned(),
            name: "Spot".to_owned(),
            detail: "Token prices".to_owned(),
        };
        Some(self.info_query(
            Info::SpotMetaAndAssetCtxs,
            REFRESH,
            subject,
            |reply: SpotMetaAndAssetCtxs| reply.into(),
        ))
    }

    fn staking_query(&self, address: &str) -> Option<QuerySpec<Staking>> {
        let request = Info::DelegatorSummary {
            user: address.to_owned(),
        };
        Some(self.info_query(
            request,
            REFRESH,
            subject(address, "Staking"),
            |reply: DelegatorSummary| reply.into(),
        ))
    }

    fn vaults_query(&self, address: &str) -> Option<QuerySpec<Vaults>> {
        let request = Info::UserVaultEquities {
            user: address.to_owned(),
        };
        Some(self.info_query(
            request,
            REFRESH,
            subject(address, "Vault shares"),
            |reply: UserVaultEquities| reply.into(),
        ))
    }

    fn fees_query(&self, address: &str) -> Option<QuerySpec<Fees>> {
        let request = Info::UserFees {
            user: address.to_owned(),
        };
        Some(self.info_query(
            request,
            REFRESH,
            subject(address, "Trading fees"),
            |reply: UserFees| reply.into(),
        ))
    }

    fn fills_query(&self, address: &str) -> Option<QuerySpec<Fills>> {
        let query = self.history_query(address).refresh_every(REFRESH);
        Some(query.subject(subject(address, "Trades")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_0x_and_forty_hex_digits_in_lower_case() {
        let address = "0x0123456789abcdef0123456789abcdef01234567";
        assert_eq!(parse_address(address).as_deref(), Ok(address));
        assert_eq!(
            parse_address("  0X0123456789ABCDEF0123456789abcdef01234567 ").as_deref(),
            Ok(address)
        );
        for invalid in [
            "",
            "0x",
            "0123456789abcdef0123456789abcdef01234567",
            "0x0123456789abcdef0123456789abcdef0123456",
            "0x0123456789abcdef0123456789abcdef012345678",
            "0x0123456789abcdef0123456789abcdef0123456g",
            "vitalik.eth",
        ] {
            assert!(parse_address(invalid).is_err(), "{invalid}");
        }
    }
}
