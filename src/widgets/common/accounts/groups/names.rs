//! What the user calls wallets ([`WalletNames`]): one copy for the app,
//! which the shell restores from storage and provides, and which saves
//! itself whenever it changes.
//!
//! A name belongs to an address, as its venue's source writes it, and not
//! to an account: an address on two exchanges is one wallet with one name,
//! whatever groups hold it. Two wallets may be called the same.
//!
//! Saved as an object whose `names` is an object of names by address. Read
//! leniently: a name that is not text, or has nothing in it, is left out.

use std::collections::BTreeMap;

use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::model::clean_name;
use crate::storage;

/// The names of wallets, by address.
pub(crate) type Names = BTreeMap<String, String>;

/// The wallets' names, which the wallet card changes.
#[derive(Clone, Copy)]
pub(crate) struct WalletNames(Signal<Names>);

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
        Self(signal(saved.as_ref().map(read).unwrap_or_default()))
    }

    /// Reads every name (tracked).
    pub(crate) fn with<R>(self, read: impl FnOnce(&Names) -> R) -> R {
        self.0.with(read)
    }

    /// What the wallet at `address` is called, if the user named it
    /// (tracked).
    pub(crate) fn name_of(self, address: &str) -> Option<String> {
        self.0.with(|names| names.get(address).cloned())
    }

    /// Calls the wallet at `address` `name`, without the space around it,
    /// and saves that; with nothing in it the wallet has no name again.
    pub(crate) fn rename(self, address: &str, name: &str) {
        let name = clean_name(name);
        if self
            .0
            .with_untracked(|names| names.get(address) == name.as_ref())
        {
            return;
        }
        let mut names = self.0.get_untracked();
        match name {
            Some(name) => names.insert(address.to_owned(), name),
            None => names.remove(address),
        };
        if let Err(error) = storage::save_wallet_names(&json!({ "names": names })) {
            log::warn!("Lattice: unable to save wallet names: {error}");
        }
        self.0.set(names);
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
