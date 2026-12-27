//! Whom an Ethos Score charts: the person its settings name or, once its
//! link color was sent a market, an account of the market's coin
//! ([`Coin`]), as Ferris's table of them has it.

use std::cell::OnceCell;

use nsh_core::prelude::*;

use super::{session::PersonChoice, settings::EthosScoreSettings};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Ferris, Filed, MarketSelection,
            coin::coin_of,
            ethos::{NOT_MAPPED, Role, TokenAccount, TokenAccounts},
        },
        markets::MarketId,
        net::ApiError,
    },
    widgets::common::{
        Shared,
        choice::Choice,
        ethos::score_text,
        figures::NONE,
        request::{self, Standing, unserved},
    },
};

/// What is said of a server from before it had coins' accounts.
pub(super) const UNSERVED: &str =
    "Ethos accounts by coin are not available from Lattice's server yet.";

/// Whom a widget charts.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Charted {
    /// The person of this userkey.
    Person(String),
    /// Nobody, and why, for the plot to say.
    Nobody(String),
}

impl Charted {
    /// The first of `accounts` in `role` that Ethos answered for, or in
    /// whatever role the first has when none is in it; `coin` has them.
    pub(super) fn first(coin: &str, accounts: &[TokenAccount], role: Role) -> Self {
        let Some(role) = accounts
            .iter()
            .find(|account| account.role == role)
            .or(accounts.first())
            .map(|account| account.role)
        else {
            return Self::unmapped(coin);
        };
        accounts
            .iter()
            .filter(|account| account.role == role)
            .find_map(|account| account.person.as_ref()?.userkey.clone())
            .map_or_else(
                || {
                    let role = role.label().to_lowercase();
                    Self::Nobody(format!(
                        "Ethos did not answer for the {role} account of {coin}."
                    ))
                },
                Self::Person,
            )
    }

    fn unmapped(coin: &str) -> Self {
        Self::Nobody(format!("No Ethos account is mapped to {coin}."))
    }

    /// What `error` leaves to say of the accounts of `coin`.
    fn failed(coin: &str, error: &ApiError) -> Self {
        if error.code == NOT_MAPPED {
            Self::unmapped(coin)
        } else if unserved(error) {
            Self::Nobody(UNSERVED.to_owned())
        } else {
            Self::Nobody(format!("The Ethos accounts of {coin} are unavailable."))
        }
    }
}

/// What a coin's accounts are asked for by.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Ask {
        coin: String,
        market_id: String,
    },
    /// Nothing is asked: what is said instead.
    Says(String),
}

/// The coin a widget follows, while it follows one.
pub(super) struct Coin {
    /// What it is called (`PEPE`, whatever its market counts it in).
    pub name: Memo<Option<String>>,
    /// Whom the widget charts, of its accounts or by hand.
    pub charted: Memo<Charted>,
    /// Its accounts as they last came; none without a coin.
    pub accounts: Memo<Option<Shared<TokenAccounts>>>,
    /// How they stand; ready without a coin.
    pub standing: Memo<Standing>,
}

/// What `market` is of.
fn named(market: &MarketSelection) -> String {
    let native = market.exchange_market_id.as_deref();
    coin_of(&market.exchange, native, &market.base, Filed::Unsaid).coin
}

impl Coin {
    pub(super) fn new(
        scope: SessionScope,
        ferris: &Ferris,
        markets: &Markets,
        settings: Signal<EthosScoreSettings>,
    ) -> Self {
        let token = computed(move || settings.with(|settings| settings.token().cloned()));
        let name = computed(move || token.with(|token| token.as_ref().map(named)));
        let wanted = {
            // The directory is held only once a market needs its id found.
            let (markets, finder) = (markets.clone(), OnceCell::new());
            computed(move || {
                let market = token.get()?;
                let coin = name.get()?;
                // A builder's market is of a stock, an index or a coin of
                // its own naming.
                if market.dex.as_deref().is_some_and(|dex| !dex.is_empty()) {
                    return Some(Wanted::Says(format!(
                        "No Ethos account is mapped to {coin}."
                    )));
                }
                let id = match &market.market_id {
                    Some(id) => MarketId::Known(id.clone()),
                    None => finder
                        .get_or_init(|| scope.run(|| markets.finder()))
                        .market_id(&market),
                };
                Some(match id {
                    MarketId::Known(market_id) => Wanted::Ask { coin, market_id },
                    MarketId::Awaited => Wanted::Says(looking(&coin)),
                    MarketId::Failed => Wanted::Says(format!(
                        "The markets could not be loaded, so {coin} could not be looked up."
                    )),
                    MarketId::Unlisted => {
                        Wanted::Says("Its exchange no longer lists this market.".to_owned())
                    }
                })
            })
        };
        let asked = computed(move || match wanted.get()? {
            Wanted::Ask { coin, market_id } => Some((coin, market_id)),
            Wanted::Says(_) => None,
        });
        let feed = {
            let ferris = ferris.clone();
            request::follow_some(scope, asked, move |(coin, market_id)| {
                ferris.watch_ethos_token(coin, market_id)
            })
        };
        let accounts = computed(move || request::data_of(feed.get()).map(Shared));
        let standing = computed(move || {
            if asked.with(Option::is_none) {
                return Standing::Ready;
            }
            Standing::read_or_missing(
                feed.get(),
                |coin: &TokenAccounts| coin.stale,
                // The plot says so.
                |error| unserved(error).then_some(Standing::Missing),
            )
        });
        let charted = computed(move || {
            let picked = settings.with(|settings| settings.user().map(str::to_owned));
            if let Some(userkey) = picked {
                return Charted::Person(userkey);
            }
            let (coin, role) = (
                name.get().unwrap_or_default(),
                settings.with(EthosScoreSettings::role),
            );
            if let Some(Wanted::Says(said)) = wanted.get() {
                return Charted::Nobody(said);
            }
            if let Some(accounts) = accounts.get() {
                return Charted::first(&coin, &accounts.0.accounts, role);
            }
            let error = feed
                .get()
                .and_then(|state| state.with(|state| state.error.clone()));
            match error {
                Some(error) => Charted::failed(&coin, &error),
                None => Charted::Nobody(looking(&coin)),
            }
        });
        Self {
            name,
            charted,
            accounts,
            standing,
        }
    }
}

fn looking(coin: &str) -> String {
    format!("Looking up the Ethos accounts of {coin}…")
}

/// What `account` is to its coin, in words.
fn role_of(account: &TokenAccount) -> &str {
    account
        .role_name
        .as_deref()
        .unwrap_or_else(|| account.role.label())
}

/// The accounts of a coin as the picker offers them; one Ethos did not
/// answer for cannot be charted.
pub(super) fn offered(accounts: &[TokenAccount]) -> Vec<PersonChoice> {
    accounts
        .iter()
        .filter_map(|account| {
            let choice = PersonChoice::of(account.person.as_ref()?)?;
            Some(PersonChoice {
                role: Some((account.role, role_of(account).to_owned())),
                ..choice
            })
        })
        .collect()
}

/// `account` as the strip names it: `Co-founder jeff 1,997`.
fn told(account: &TokenAccount) -> String {
    let role = role_of(account);
    let Some(person) = &account.person else {
        return format!("{role} {NONE}");
    };
    let score = person.score.map_or_else(|| NONE.to_owned(), score_text);
    let unreviewed = if person.is_unreviewed() {
        " (no reviews)"
    } else {
        ""
    };
    format!("{role} {} {score}{unreviewed}", person.name)
}

/// What the strip says of the accounts of a coin but the one charted, of
/// `userkey`.
pub(super) fn others(accounts: &[TokenAccount], userkey: Option<&str>) -> Vec<String> {
    accounts
        .iter()
        .filter(|account| {
            let person = account.person.as_ref();
            let key = person.and_then(|person| person.userkey.as_deref());
            key.is_none() || key != userkey
        })
        .map(told)
        .collect()
}

/// Everything the strip's tooltip says of the accounts of `coin`, a line
/// each.
pub(super) fn detail(coin: &str, accounts: &[TokenAccount]) -> String {
    let mut lines = vec![format!("Ethos accounts of {coin}")];
    lines.extend(accounts.iter().map(|account| {
        let handle = account.person.as_ref().and_then(|person| person.handle());
        match (&account.person, handle) {
            (None, _) => format!("{}: Ethos did not answer", role_of(account)),
            (Some(_), Some(handle)) => format!("{} · {handle}", told(account)),
            (Some(_), None) => told(account),
        }
    }));
    lines.join("\n")
}
