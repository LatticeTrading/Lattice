//! What the user calls wallets ([`WalletNames`]): one copy for the app,
//! which the shell restores from storage and provides, and which saves
//! itself whenever it changes.
//!
//! A name belongs to an address, as its venue's source writes it, and not
//! to an account: an address on two exchanges is one wallet with one name,
//! whatever groups hold it. Two wallets may be called the same.
//!
//! What a wallet is called wherever one shows is [`WalletNames::called`]:
//! the user's name for it, else the one it goes by on Hyperliquid
//! ([`PublicNames`]), else its address in short. The public names are asked
//! for once the first wallet shows, and kept up to date from then on. They
//! say nothing certain: anybody may choose any name, so they show in muted
//! text and their tooltip says whose choice they are.
//!
//! Saved as an object whose `names` is an object of names by address. Read
//! leniently: a name that is not text, or has nothing in it, is left out.

use std::collections::BTreeMap;

use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::model::clean_name;
use crate::{
    data::{
        DataServices,
        ferris::{
            Ferris,
            rankings::{PublicName, PublicNames},
        },
        portfolio::short_address,
    },
    storage, theme,
    widgets::common::Shared,
};

/// The names of wallets, by address.
pub(crate) type Names = BTreeMap<String, String>;

/// What a wallet is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Called {
    pub text: String,
    /// The user named it; else the name is a public one, or its address.
    pub yours: bool,
}

impl Called {
    /// The color it reads in: a name the user gave is what is read, anything
    /// else is muted (tracked).
    pub(crate) fn color(&self) -> AdaptiveColor {
        if self.yours {
            theme::TEXT.get()
        } else {
            theme::TEXT_MUTED.get()
        }
    }
}

/// The wallets' names, which the wallet card changes.
#[derive(Clone, Copy)]
pub(crate) struct WalletNames {
    yours: Signal<Names>,
    /// The names wallets go by in public, once they arrived.
    public: Signal<Option<Shared<PublicNames>>>,
    /// Who to ask for them, until the first wallet shows.
    asks: Stored<Option<(Ferris, Owner)>>,
}

impl WalletNames {
    /// The saved names, provided to everything under the current owner
    /// (the shell).
    pub(crate) fn provide() -> Self {
        let names = Self::restore();
        provide_context(names);
        names
    }

    /// The names provided above; where none are (a component on its own),
    /// the saved ones.
    pub(crate) fn get() -> Self {
        use_context::<Self>().unwrap_or_else(Self::restore)
    }

    fn restore() -> Self {
        let saved = storage::load_wallet_names();
        let ferris = DataServices::try_get().map(|services| services.ferris);
        Self {
            yours: signal(saved.as_ref().map(read).unwrap_or_default()),
            public: signal(None),
            asks: stored(ferris.map(|ferris| (ferris, Owner::current()))),
        }
    }

    /// Asks for the public names, the first time a wallet is to be called
    /// something. They are watched under the owner of the names, not under
    /// whatever shows that wallet.
    fn ask(self) {
        let Some((ferris, owner)) = self.asks.with(Option::take) else {
            return;
        };
        let public = self.public;
        owner.run(|| {
            spawn(async move {
                let names = ferris.watch_public_names().release_on_cleanup();
                effect(move || {
                    if let Some(names) = names.with(|state| state.data.clone()) {
                        public.set(Some(Shared(names)));
                    }
                });
            });
        });
    }

    /// The name `address` goes by in public (tracked).
    pub(crate) fn public_name(self, address: &str) -> Option<PublicName> {
        self.ask();
        self.public
            .with(|names| names.as_ref()?.0.get(address).cloned())
    }

    /// What the wallet at `address` is called (tracked): the user's name for
    /// it, the one it goes by in public, or its address in short.
    pub(crate) fn called(self, address: &str) -> Called {
        self.called_or(address, None)
    }

    /// [`Self::called`] where it shows with a name `given` to it there (by
    /// its owner, or in the list it is a row of), which goes before the
    /// public one.
    pub(crate) fn called_or(self, address: &str, given: Option<&str>) -> Called {
        let yours = self.name_of(address);
        Called {
            yours: yours.is_some(),
            text: yours
                .or_else(|| given.map(str::to_owned))
                .or_else(|| Some(self.public_name(address)?.name))
                .unwrap_or_else(|| short_address(address)),
        }
    }

    /// What its tooltip reads (tracked): the whole address, and whose choice
    /// its public name is.
    pub(crate) fn spelled(self, address: &str) -> String {
        match self.public_name(address) {
            Some(PublicName { name, vault: false }) => {
                format!("{address}\nCalls itself {name} on Hyperliquid")
            }
            Some(PublicName { name, vault: true }) => {
                format!("{address}\nA Hyperliquid vault its leader named {name}")
            }
            None => address.to_owned(),
        }
    }

    /// Reads every name (tracked).
    pub(crate) fn with<R>(self, read: impl FnOnce(&Names) -> R) -> R {
        self.yours.with(read)
    }

    /// What the wallet at `address` is called, if the user named it
    /// (tracked).
    pub(crate) fn name_of(self, address: &str) -> Option<String> {
        self.yours.with(|names| names.get(address).cloned())
    }

    /// Calls the wallet at `address` `name`, without the space around it,
    /// and saves that; with nothing in it the wallet has no name again.
    pub(crate) fn rename(self, address: &str, name: &str) {
        let name = clean_name(name);
        if self
            .yours
            .with_untracked(|names| names.get(address) == name.as_ref())
        {
            return;
        }
        let mut names = self.yours.get_untracked();
        match name {
            Some(name) => names.insert(address.to_owned(), name),
            None => names.remove(address),
        };
        if let Err(error) = storage::save_wallet_names(&json!({ "names": names })) {
            log::warn!("Lattice: unable to save wallet names: {error}");
        }
        self.yours.set(names);
    }
}

/// The names `saved` holds.
fn read(saved: &Value) -> Names {
    let names = saved.get("names").and_then(Value::as_object);
    names
        .into_iter()
        .flatten()
        .filter_map(|(address, name)| Some((address.clone(), clean_name(name.as_str()?)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_names_read_leniently() {
        let names = read(&json!({ "names": {
            "0x01": " Whale ", "0x02": "  ", "0x03": 7, "0x04": "Whale",
        } }));
        let kept = [("0x01", "Whale"), ("0x04", "Whale")];
        assert_eq!(
            names,
            kept.map(|(address, name)| (address.to_owned(), name.to_owned()))
                .into()
        );
        for nothing in [json!(null), json!([]), json!({ "names": ["Whale"] })] {
            assert_eq!(read(&nothing), Names::new(), "{nothing}");
        }
    }
}
