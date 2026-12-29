//! Versioned workspace persistence through NSH's platform storage service.
//!
//! NSH maps this service to the native app data directory on desktop and to
//! browser storage on WebAssembly, so the same Rust persistence boundary works
//! on both targets.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use nsh_core::storage::Storage;
use serde::{Deserialize, Deserializer, Serialize};

use crate::layout::Grid;

const STORAGE_VERSION: u32 = 1;
const STORAGE_KEY: &str = "lattice.workspace.v1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredPage {
    pub id: usize,
    pub grid: Grid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredWorkspace {
    pub version: u32,
    pub active_page_id: usize,
    pub next_page_id: usize,
    pub pages: Vec<StoredPage>,
}

impl Default for StoredWorkspace {
    fn default() -> Self {
        Self {
            version: STORAGE_VERSION,
            active_page_id: 1,
            next_page_id: 2,
            pages: Vec::new(),
        }
    }
}

/// Load the last workspace. Missing, old, or malformed state opens a fresh
/// workspace rather than preventing the app from starting.
pub(crate) fn load() -> StoredWorkspace {
    let Some(contents) = Storage::get_item(STORAGE_KEY) else {
        return StoredWorkspace::default();
    };
    match serde_json::from_str::<StoredWorkspace>(&contents) {
        Ok(workspace) if workspace.version == STORAGE_VERSION => workspace,
        Ok(workspace) => {
            log::warn!("Lattice: ignoring workspace version {}", workspace.version);
            StoredWorkspace::default()
        }
        Err(error) => {
            log::warn!("Lattice: ignoring malformed workspace: {error}");
            StoredWorkspace::default()
        }
    }
}

pub(crate) fn save(workspace: &StoredWorkspace) -> Result<()> {
    let contents = serde_json::to_string(workspace).context("serializing workspace")?;
    Storage::set_item(STORAGE_KEY, contents).context("saving workspace")?;
    Ok(())
}

const SETTINGS_KEY: &str = "lattice.settings.v1";

/// The user's preferences from Settings. A field added later takes its
/// default, so earlier saves keep loading.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredSettings {
    /// The chosen theme's id (its file name in `themes/`).
    pub theme: Option<String>,
    /// How the Everything Bar's clock reads.
    pub clock: StoredClock,
    /// The Everything Bar's link color id (`blue`): which widgets its
    /// search sends a pick to. Absent: the default color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_color: Option<String>,
    /// How notifications pop up.
    pub notifications: StoredNotifications,
    /// How the app updates itself.
    pub updates: StoredUpdates,
    /// The bar lengths the user added to the charts' (`45m`), read as none
    /// where they are not a list of names
    /// (`crate::widgets::common::intervals`).
    #[serde(
        deserialize_with = "names_or_none",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub custom_intervals: Vec<String>,
}

/// The texts of a list, and none of anything else: a member of the wrong type
/// would reset every other setting with it.
fn names_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let saved = serde_json::Value::deserialize(deserializer)?;
    let names = saved.as_array().into_iter().flatten();
    Ok(names
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect())
}

/// The updates' saved choices (`crate::updates`), each absent until the
/// user made it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredUpdates {
    /// The hours between two checks; 0 never checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every_hours: Option<u32>,
    /// Whether a version found installs as the app quits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_quit: Option<bool>,
    /// The version the user ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<String>,
}

/// The notifications' saved preferences (`crate::notify::Prefs`): popups
/// on, in the default corner, until the user says otherwise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredNotifications {
    /// Whether a notification pops up in a corner of the window as it
    /// arrives. The bell's list keeps it either way.
    pub popups: bool,
    /// The corner's id (`bottom-right`). Absent, or one no longer
    /// offered: the default corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner: Option<String>,
}

impl Default for StoredNotifications {
    fn default() -> Self {
        Self {
            popups: true,
            corner: None,
        }
    }
}

/// The clock's saved preferences: 24-hour UTC+0 by default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredClock {
    pub hour12: bool,
    /// Minutes east of UTC (UTC-6 is -360).
    pub utc_offset_minutes: i16,
}

/// Load the saved preferences; missing or malformed ones are the defaults.
pub(crate) fn load_settings() -> StoredSettings {
    let Some(contents) = Storage::get_item(SETTINGS_KEY) else {
        return StoredSettings::default();
    };
    serde_json::from_str(&contents).unwrap_or_else(|error| {
        log::warn!("Lattice: ignoring malformed settings: {error}");
        StoredSettings::default()
    })
}

pub(crate) fn save_settings(settings: &StoredSettings) -> Result<()> {
    let contents = serde_json::to_string(settings).context("serializing settings")?;
    Storage::set_item(SETTINGS_KEY, contents).context("saving settings")?;
    Ok(())
}

const ADDRESS_GROUPS_KEY: &str = "lattice.address-groups.v1";

/// The saved address groups as they were written, which their model reads
/// leniently (`crate::widgets::common::accounts`); `None` when none are
/// saved or what is saved is not JSON.
pub(crate) fn load_address_groups() -> Option<serde_json::Value> {
    let contents = Storage::get_item(ADDRESS_GROUPS_KEY)?;
    serde_json::from_str(&contents)
        .map_err(|error| log::warn!("Lattice: ignoring malformed address groups: {error}"))
        .ok()
}

pub(crate) fn save_address_groups(groups: &impl Serialize) -> Result<()> {
    let contents = serde_json::to_string(groups).context("serializing address groups")?;
    Storage::set_item(ADDRESS_GROUPS_KEY, contents).context("saving address groups")?;
    Ok(())
}

const WALLET_NAMES_KEY: &str = "lattice.wallet-names.v1";

/// The saved wallet names as they were written, which their store reads
/// leniently (`crate::widgets::common::accounts`); `None` when none are
/// saved or what is saved is not JSON.
pub(crate) fn load_wallet_names() -> Option<serde_json::Value> {
    let contents = Storage::get_item(WALLET_NAMES_KEY)?;
    serde_json::from_str(&contents)
        .map_err(|error| log::warn!("Lattice: ignoring malformed wallet names: {error}"))
        .ok()
}

pub(crate) fn save_wallet_names(names: &impl Serialize) -> Result<()> {
    let contents = serde_json::to_string(names).context("serializing wallet names")?;
    Storage::set_item(WALLET_NAMES_KEY, contents).context("saving wallet names")?;
    Ok(())
}

const MARKET_RANKS_KEY: &str = "lattice.market-ranks.v1";

/// The volumes markets were last ranked by, by exchange and catalog id
/// (`crate::data::markets`); none when none are saved or what is saved is
/// not that, which the next save replaces.
pub(crate) fn load_market_ranks() -> BTreeMap<String, BTreeMap<String, u64>> {
    let Some(contents) = Storage::get_item(MARKET_RANKS_KEY) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&contents).unwrap_or_else(|error| {
        log::warn!("Lattice: ignoring malformed market ranks: {error}");
        BTreeMap::new()
    })
}

pub(crate) fn save_market_ranks(ranks: &impl Serialize) -> Result<()> {
    let contents = serde_json::to_string(ranks).context("serializing market ranks")?;
    Storage::set_item(MARKET_RANKS_KEY, contents).context("saving market ranks")?;
    Ok(())
}

const SHARED_LAYOUTS_KEY: &str = "lattice.shared-layouts.v1";

/// A layout this device shared (`crate::data::ferris::layouts`).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredShare {
    pub code: String,
    /// Its name in links.
    pub slug: String,
    pub name: String,
    /// Whether Community lists it.
    pub public: bool,
    /// When it was shared, in Unix milliseconds.
    pub created: f64,
    /// The secret that removes it, which the server says once: whoever has it
    /// can take the layout from everybody, and do nothing else with it.
    pub key: String,
}

/// The layouts this device shared, newest first; none when none are saved or
/// what is saved is no list. An entry that cannot be read is left out alone.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "for the form that shares, which is made next")
)]
pub(crate) fn load_shared_layouts() -> Vec<StoredShare> {
    let Some(contents) = Storage::get_item(SHARED_LAYOUTS_KEY) else {
        return Vec::new();
    };
    let saved: Vec<serde_json::Value> = serde_json::from_str(&contents).unwrap_or_else(|error| {
        log::warn!("Lattice: ignoring malformed shared layouts: {error}");
        Vec::new()
    });
    let mut shares: Vec<StoredShare> = saved
        .into_iter()
        .filter_map(|share| serde_json::from_value(share).ok())
        .collect();
    shares.sort_by(|a, b| b.created.total_cmp(&a.created));
    shares
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "for the form that shares, which is made next")
)]
pub(crate) fn save_shared_layouts(shares: &[StoredShare]) -> Result<()> {
    let contents = serde_json::to_string(shares).context("serializing shared layouts")?;
    Storage::set_item(SHARED_LAYOUTS_KEY, contents).context("saving shared layouts")?;
    Ok(())
}

/// Where what `venue` keeps to trade between runs is saved.
fn trading_key(venue: &str) -> String {
    format!("lattice.trading.{venue}.v1")
}

/// What the exchange `venue` keeps to trade for the user's accounts between
/// runs, as its integration wrote it (`crate::data::trading`); `None` when
/// it keeps nothing or what is saved is not JSON.
///
/// It is the one thing saved that is a secret: keys that can trade, and
/// cannot send an account's funds anywhere but to the wallet that owns it,
/// in the clear, as everything this storage holds is. An integration saves
/// only what its exchange lets it revoke.
pub(crate) fn load_trading_keys(venue: &str) -> Option<serde_json::Value> {
    let contents = Storage::get_item(&trading_key(venue))?;
    serde_json::from_str(&contents)
        .map_err(|error| log::warn!("Lattice: ignoring malformed {venue} trading keys: {error}"))
        .ok()
}

/// Saves what `venue` keeps to trade between runs; `None` keeps nothing
/// (the entry goes).
pub(crate) fn save_trading_keys(venue: &str, keys: Option<&serde_json::Value>) -> Result<()> {
    let Some(keys) = keys else {
        Storage::remove_item(&trading_key(venue));
        return Ok(());
    };
    let contents = serde_json::to_string(keys).context("serializing trading keys")?;
    Storage::set_item(trading_key(venue), contents).context("saving trading keys")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use nsh_core::prelude::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::{Headless, MemoryStorage};

    use super::*;

    #[test]
    fn damaged_custom_intervals_reset_nothing_else() {
        let read = |intervals: serde_json::Value| -> StoredSettings {
            let saved = serde_json::json!({ "theme": "dusk", "custom_intervals": intervals });
            serde_json::from_value(saved).expect("the settings still read")
        };
        for damaged in [serde_json::json!("45m"), serde_json::json!({ "45m": 1 })] {
            let settings = read(damaged);
            assert_eq!(settings.theme.as_deref(), Some("dusk"));
            assert!(settings.custom_intervals.is_empty());
        }
        assert_eq!(
            read(serde_json::json!(["45m", 7, "10s"])).custom_intervals,
            ["45m", "10s"]
        );
        let untouched = serde_json::to_value(StoredSettings::default()).expect("settings");
        assert_eq!(untouched.get("custom_intervals"), None);
    }

    /// Nothing but what it is given: the platform's storage.
    #[component]
    fn Shares() -> impl IntoElement {
        let share = |code: &str, created: f64| StoredShare {
            code: code.to_owned(),
            slug: "desk".to_owned(),
            name: "Desk".to_owned(),
            public: false,
            created,
            key: "secret".to_owned(),
        };
        let read = || {
            let shares = load_shared_layouts().into_iter();
            let shares: Vec<_> = shares
                .map(|share| format!("{} {}", share.code, share.key))
                .collect();
            shares.join(", ")
        };
        let mut said = vec![read()];
        save_shared_layouts(&[share("AAAAAA", 1.0), share("BBBBBB", 2.0)]).unwrap();
        said.push(read());
        // One entry damaged, by hand or by a newer build.
        let saved = Storage::get_item(SHARED_LAYOUTS_KEY).unwrap();
        let mut saved: Vec<serde_json::Value> = serde_json::from_str(&saved).unwrap();
        saved[1]["key"] = serde_json::json!(7);
        saved.push(serde_json::Value::Null);
        let damaged = serde_json::to_string(&saved).unwrap();
        Storage::set_item(SHARED_LAYOUTS_KEY, damaged).unwrap();
        said.push(read());
        Storage::set_item(SHARED_LAYOUTS_KEY, "{}".to_owned()).unwrap();
        said.push(read());
        text(format!("Shares [{}]", said.join("] [")))
    }

    #[test]
    fn shared_layouts_are_kept_newest_first_and_a_damaged_one_is_lost_alone() {
        let mut app = Headless::start(EngineConfig {
            storage: Some(MemoryStorage::new([])),
            ..EngineConfig::new(nsh_testing::windowed_root::<Shares>())
        })
        .unwrap();
        app.wait_for("Shares [] [BBBBBB secret, AAAAAA secret] [AAAAAA secret] []")
            .unwrap();
    }

    #[test]
    fn workspace_round_trips_layout_and_repairs_ids() {
        let mut grid = Grid::default();
        grid.spawn(crate::widgets::WidgetKind::MarketScreener);
        grid.add_tab(1, crate::widgets::WidgetKind::MarketScreener);
        let storage = StoredWorkspace {
            pages: vec![StoredPage { id: 1, grid }],
            ..StoredWorkspace::default()
        };
        let json = serde_json::to_string(&storage).expect("serialize workspace");
        let mut restored: StoredWorkspace =
            serde_json::from_str(&json).expect("deserialize workspace");
        restored.pages[0].grid.repair_counters();
        assert_eq!(restored.version, STORAGE_VERSION);
        assert_eq!(restored.pages[0].grid.layouts[4][0].tabs.len(), 2);
        assert_eq!(
            restored.pages[0]
                .grid
                .spawn(crate::widgets::WidgetKind::MarketScreener),
            2
        );
    }
}
