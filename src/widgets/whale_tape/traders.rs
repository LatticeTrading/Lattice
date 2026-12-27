//! Who the tape's prints are of ([`Traders`], which the Large Positions takes
//! its wallets from too): what the wallet that took one is called, whose card a press on it opens, and which wallets the user
//! follows ([`Followed`]).
//!
//! Hyperliquid's prints name a wallet by its address, Lighter's by an
//! account number, while names and groups hold addresses. So for each
//! address that is named, or in a group on such an exchange, its numbers are
//! asked for once and kept while the tape is there; an address may have
//! several (its sub-accounts). A number of anybody else's stays a number
//! until it is pressed, which asks whose it is.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use alloy::primitives::Address;
use nsh_core::prelude::*;

use crate::{
    data::{
        Portfolio, SessionScope,
        ferris::{Party, names_traders},
        net::TaskHandle,
        portfolio::{Account, short_address},
    },
    exchanges,
    widgets::common::{
        Shared,
        access::{Said, Voice},
        accounts::{AddressGroups, Called, WalletCard, WalletNames, follow_all},
    },
};

/// Whose the numbered accounts known so far are.
type Owners = HashMap<u64, Account>;

/// The wallets the user follows: those named, and those in a group.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::widgets) struct Followed {
    wallets: HashSet<Address>,
    /// Their accounts, on an exchange whose prints number them.
    accounts: HashSet<u64>,
}

impl Followed {
    /// `addresses`' wallets, with those of `owners`' accounts that are
    /// theirs. An address that is no `0x` one is on no tape.
    pub fn of<'a>(addresses: impl IntoIterator<Item = &'a str>, owners: &Owners) -> Self {
        let wallets: HashSet<Address> = addresses
            .into_iter()
            .filter_map(|address| address.parse().ok())
            .collect();
        let theirs = |account: &Account| {
            let address: Result<Address, _> = account.address.parse();
            address.is_ok_and(|address| wallets.contains(&address))
        };
        let accounts = owners
            .iter()
            .filter(|(_, account)| theirs(account))
            .map(|(number, _)| *number)
            .collect();
        Self { wallets, accounts }
    }

    pub fn has(&self, party: Party) -> bool {
        match party {
            Party::Wallet(address) => self.wallets.contains(&address),
            Party::Account(number) => self.accounts.contains(&number),
        }
    }

    /// How many wallets they are.
    pub fn count(&self) -> usize {
        self.wallets.len()
    }
}

/// What a tape knows of who trades.
pub(in crate::widgets) struct Traders {
    portfolio: Portfolio,
    names: WalletNames,
    /// Whose the numbered accounts are: the followed wallets', and those a
    /// press asked for.
    owners: Memo<Shared<Owners>>,
    /// Those a press asked for.
    learned: Signal<Shared<Owners>>,
    /// The asking a press waits for: the last one pressed.
    asking: RefCell<Option<TaskHandle>>,
    /// Why the last press opened no card.
    pub said: Signal<Option<Said>>,
    /// The wallets the user follows.
    pub followed: Memo<Rc<Followed>>,
}

impl Traders {
    /// Who trades on the exchanges `venues`, asked for in the session of
    /// `scope`.
    pub fn new(scope: SessionScope, portfolio: Portfolio, venues: Memo<Vec<String>>) -> Self {
        let (names, groups) = (WalletNames::get(), AddressGroups::get());
        // The accounts whose numbers are wanted: every named wallet on each
        // exchange, and the grouped ones where their group watches them.
        let wanted = {
            let portfolio = portfolio.clone();
            computed(move || {
                let venues = venues.get();
                let mut wanted: Vec<Account> = Vec::new();
                let mut want = |account: Account| {
                    if !wanted.contains(&account) {
                        wanted.push(account);
                    }
                };
                for venue in venues.iter().filter(|venue| names_traders(venue)) {
                    names.with(|names| {
                        for address in names.keys() {
                            if let Ok(account) = portfolio.account(venue, address) {
                                want(account);
                            }
                        }
                    });
                }
                groups.with(|groups| {
                    for group in groups.all() {
                        for account in group.accounts(&portfolio) {
                            if names_traders(&account.venue) && venues.contains(&account.venue) {
                                want(account);
                            }
                        }
                    }
                });
                wanted
            })
        };
        let numbers = {
            let portfolio = portfolio.clone();
            // An exchange that names wallets by their address has none to
            // ask for.
            follow_all(scope, wanted, move |account| {
                portfolio.watch_numbers(account)
            })
        };
        let learned = signal(Shared::new(Owners::new()));
        let owners = computed(move || {
            let mut owners = learned.with(|learned| Owners::clone(&learned.0));
            for (account, numbers) in numbers.arrived().unwrap_or_default() {
                owners.extend(numbers.iter().map(|number| (*number, account.clone())));
            }
            Shared::new(owners)
        });
        let followed = computed(move || {
            owners.with(|owners| {
                names.with(|names| {
                    groups.with(|groups| {
                        let grouped = groups.all().iter().flat_map(|group| &group.addresses);
                        let addresses = names
                            .keys()
                            .map(String::as_str)
                            .chain(grouped.map(|listed| listed.address.as_str()));
                        Rc::new(Followed::of(addresses, &owners.0))
                    })
                })
            })
        });
        Self {
            portfolio,
            names,
            owners,
            learned,
            asking: RefCell::default(),
            said: signal(None),
            followed,
        }
    }

    /// The address of `party`, as far as it is known (tracked).
    pub fn address(&self, party: Party) -> Option<String> {
        match party {
            Party::Wallet(address) => Some(format!("{address:#x}")),
            Party::Account(number) => self
                .owners
                .with(|owners| Some(owners.0.get(&number)?.address.clone())),
        }
    }

    /// What `party` is called (tracked): what its wallet is, or its number
    /// while whose it is is not known.
    pub fn called(&self, party: Party) -> Called {
        self.address(party).map_or_else(
            || Called {
                text: number_text(party),
                yours: false,
            },
            |address| self.names.called(&address),
        )
    }

    /// What a tooltip says of the wallet at `address` (tracked).
    pub fn spelled(&self, address: &str) -> String {
        self.names.spelled(address)
    }

    /// Whether the accounts of `venue` are read here, so that a card has
    /// something to show of one.
    pub fn reads(&self, venue: &str) -> bool {
        self.portfolio.source(venue).is_some()
    }

    /// Opens `card` on the wallet of `party`, which traded on `venue`; a
    /// number that is nobody's yet is asked for first. Pressing another
    /// meanwhile lets go of it.
    pub fn open(self: &Rc<Self>, party: Party, venue: &str, card: WalletCard) {
        self.said.set(None);
        let known = untracked(|| self.address(party)).map(|address| Account {
            venue: venue.to_owned(),
            address,
        });
        let number = match (known, party) {
            (Some(account), _) => {
                self.asking.take();
                card.open(account);
                return;
            }
            (None, Party::Account(number)) => number,
            (None, Party::Wallet(_)) => return,
        };
        let (traders, venue) = (Rc::downgrade(self), venue.to_owned());
        let portfolio = self.portfolio.clone();
        let task = TaskHandle::spawn(async move {
            let owner = portfolio.owner(&venue, number).await;
            let Some(traders) = traders.upgrade() else {
                return;
            };
            let exchange = exchanges::display_name(&venue);
            let why = match owner {
                Ok(Some(account)) => {
                    traders.learned.update(|learned| {
                        let mut owners = Owners::clone(&learned.0);
                        owners.insert(number, account.clone());
                        *learned = Shared::new(owners);
                    });
                    card.open(account);
                    return;
                }
                Ok(None) => format!("#{number} is {exchange}'s own account: it has no wallet."),
                Err(error) => format!(
                    "Could not ask {exchange} whose account #{number} is: {}",
                    error.message
                ),
            };
            traders.said.set(Some(Said {
                text: why,
                voice: Voice::Failed,
            }));
        });
        self.asking.replace(Some(task));
    }
}

/// `#787770`: an account by its number.
fn number_text(party: Party) -> String {
    match party {
        Party::Account(number) => format!("#{number}"),
        Party::Wallet(address) => short_address(&format!("{address:#x}")),
    }
}
