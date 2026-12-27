//! The Top Traders' session ([`TopTradersSession`]): what is typed in its
//! search, and for each of its two lists what is watched of it, how that
//! stands and the table its view shows ([`Board`]; the widget's data,
//! described in the parent module).

use std::time::Duration;

use nsh_core::prelude::*;

use super::settings::{List, RankedColumn, TopTradersSettings, TraderColumn, VaultColumn};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            rankings::{Head, Ranked, Ranking, Trader, Traders, Vault, Vaults},
        },
        net::ApiError,
        portfolio::short_address,
    },
    format,
    widgets::common::{
        Shared,
        figures::Sign,
        request::{self, Standing, Words},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// How long the search waits after a keystroke before it asks.
pub(super) const DEBOUNCE: Duration = Duration::from_millis(250);
/// The words a list is warned of in.
const WORDS: Words = Words::about("Hyperliquid");
/// What is said of a server that has no such lists.
pub(super) const UNAVAILABLE: &str = "Rankings are not available from Lattice's server.";

/// The tables' rows: each list's, in the order it was asked for.
impl Rows for Traders {
    type Row = Trader;

    fn rows(&self) -> &[Trader] {
        &self.traders
    }
}

impl Rows for Vaults {
    type Row = Vault;

    fn rows(&self) -> &[Vault] {
        &self.vaults
    }
}

/// A list as the widget shows it.
pub(super) trait Listing: Ranked + Rows {
    fn head(&self) -> &Head;
}

impl Listing for Traders {
    fn head(&self) -> &Head {
        &self.head
    }
}

impl Listing for Vaults {
    fn head(&self) -> &Head {
        &self.head
    }
}

/// An amount of US dollars as a cell writes it.
fn dollars(amount: Option<f64>) -> (String, Tone) {
    amount.map_or_else(none, |amount| (format::compact_usd(amount), Tone::Plain))
}

/// What was made, signed and toned by what shows of it.
fn made(amount: Option<f64>) -> (String, Tone) {
    let Some(amount) = amount else {
        return none();
    };
    let text = format::compact_usd(amount);
    if text.trim_start_matches('-') == "$0" {
        return ("$0".to_owned(), Sign::Flat.into());
    }
    if amount > 0.0 {
        (format!("+{text}"), Sign::Up.into())
    } else {
        (text, Sign::Down.into())
    }
}

/// How long ago `made_ms` was at `now_ms`: `45d`, `1y 120d`.
pub(super) fn age(made_ms: f64, now_ms: f64) -> String {
    const DAY_MS: f64 = 86_400_000.0;
    let days = ((now_ms - made_ms) / DAY_MS).floor().max(0.0);
    let (years, days) = ((days / 365.0).floor(), days % 365.0);
    if years < 1.0 {
        format!("{days:.0}d")
    } else {
        format!("{years:.0}y {days:.0}d")
    }
}

/// What a wallet is called in a row: `yours` (the name the user gave it),
/// the one it `chose` for itself, or its address in short.
pub(super) fn called(yours: Option<String>, chose: Option<&str>, address: &str) -> (String, Tone) {
    match (yours, chose) {
        (Some(name), _) => (name, Tone::Plain),
        (None, Some(name)) => (name.to_owned(), Tone::Muted),
        (None, None) => (short_address(address), Tone::Muted),
    }
}

/// What the cell of `row`, the `rank`th, reads in `column`; `yours` says the
/// name the user gave an address.
pub(super) fn trader_cell(
    rank: usize,
    row: &Trader,
    column: TraderColumn,
    yours: impl Fn(&str) -> Option<String>,
) -> (String, Tone) {
    match column {
        TraderColumn::Rank => (rank.to_string(), Tone::Faint),
        TraderColumn::Name => called(yours(&row.address), row.name.as_deref(), &row.address),
        TraderColumn::Value => dollars(row.account_value),
        TraderColumn::Pnl => made(row.pnl),
        TraderColumn::Roi => table::change(row.roi),
        TraderColumn::Volume => dollars(row.volume),
    }
}

/// The same of a vault, at `now_ms`.
pub(super) fn vault_cell(
    rank: usize,
    row: &Vault,
    column: VaultColumn,
    now_ms: f64,
    yours: impl Fn(&str) -> Option<String>,
) -> (String, Tone) {
    match column {
        VaultColumn::Rank => (rank.to_string(), Tone::Faint),
        VaultColumn::Name => called(yours(&row.address), row.name.as_deref(), &row.address),
        VaultColumn::Tvl => dollars(row.tvl),
        VaultColumn::Apr => table::change(row.apr),
        VaultColumn::Pnl => made(row.pnl),
        VaultColumn::Age => row
            .created_ms
            .map_or_else(none, |made| (age(made, now_ms), Tone::Muted)),
        VaultColumn::Leader => match &row.leader {
            Some(leader) => called(yours(leader), None, leader),
            None => none(),
        },
    }
}

/// Whether `error` says that the server has no such lists: it is older than
/// them, or their source is switched off there.
fn unserved(error: &ApiError) -> bool {
    error.status == Some(404) || error.code == "SOURCE_OFF"
}

/// One list as its table shows it.
pub(crate) struct Board<L: Rows> {
    /// The rows, made again while the widget shows.
    pub table: Signal<Shared<Table<L>>>,
    pub standing: Memo<Standing>,
    /// What is wrong, in a sentence; nothing while all is well.
    pub trouble: Memo<Option<String>>,
}

impl<L: Listing> Board<L> {
    /// The board of what `ranking` asks for, while it asks for something.
    fn new(scope: SessionScope, ferris: &Ferris, ranking: Memo<Option<Ranking>>) -> Self {
        let feed = {
            let ferris = ferris.clone();
            request::follow_some(scope, ranking, move |ranking| {
                ferris.watch_ranked::<L>(ranking)
            })
        };
        let standing =
            computed(move || Standing::read(feed.get(), |list: &L| list.head().credit.stale));
        // What shows: the rows asked for, and until they come those there
        // were, unless they are of another period than the titles say.
        let shown = signal(None::<Shared<L>>);
        effect(move || {
            if let Some(list) = request::data_of(feed.get()) {
                shown.set(Some(Shared(list)));
                return;
            }
            let failed = standing.with(|standing| matches!(standing, Standing::Failed(_)));
            let period = ranking.with(|ranking| ranking.as_ref().map(|ranking| ranking.period));
            let other = shown.with_untracked(|shown| {
                let held = shown.as_ref().and_then(|shown| shown.0.period());
                period.is_some() && held != period
            });
            if failed || other {
                shown.set(None);
            }
        });
        let trouble = computed(move || {
            let gone = feed.get().is_some_and(|state| {
                state.with(|state| state.error.as_ref().is_some_and(unserved))
            });
            if gone {
                return Some(UNAVAILABLE.to_owned());
            }
            standing.with(|standing| standing.warning(&WORDS, "list"))
        });
        let table = table::kept(
            scope,
            move || shown.get().map(|shown| shown.0),
            // As it came: Ferris ordered the whole list.
            |list| (0..list.rows().len()).collect(),
        );
        Self {
            table,
            standing,
            trouble,
        }
    }
}

/// A Top Traders' session state.
pub(crate) struct TopTradersSession {
    /// What is typed in the search field, kept while the widget is in the
    /// workspace.
    pub(super) search: Signal<String>,
    pub(super) traders: Board<Traders>,
    pub(super) vaults: Board<Vaults>,
}

impl TopTradersSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<TopTradersSettings>,
    ) -> Self {
        let search = signal(String::new());
        // What is asked for: what was typed once typing has stopped, and
        // nothing at once when it was cleared.
        let wanted = signal(String::new());
        effect(move || {
            let typed = search.with(|text| text.trim().to_owned());
            if typed.is_empty() {
                wanted.set(typed);
                return;
            }
            // The task ends with this run of the effect: another keystroke
            // starts another.
            spawn(async move {
                timer(DEBOUNCE).await;
                wanted.set(typed);
            });
        });

        let traders = Self::ranking(settings, wanted, List::Traders, TopTradersSettings::traders);
        let vaults = Self::ranking(settings, wanted, List::Vaults, TopTradersSettings::vaults);
        Self {
            search,
            traders: Board::new(scope, &ferris, traders),
            vaults: Board::new(scope, &ferris, vaults),
        }
    }

    /// What `settings` ask of `list`, ordered as `order` reads there; nothing
    /// while the other list shows.
    fn ranking<O>(
        settings: Signal<TopTradersSettings>,
        search: Signal<String>,
        list: List,
        order: fn(&TopTradersSettings) -> O,
    ) -> Memo<Option<Ranking>>
    where
        O: TableSettings,
        O::Column: RankedColumn,
    {
        computed(move || {
            settings.with(|settings| {
                (settings.list() == list).then(|| {
                    let order = order(settings);
                    let (sort, reversed) = order.sort().asked();
                    Ranking {
                        period: settings.period(),
                        sort,
                        ascending: order.descending() == reversed,
                        least: settings.least().dollars(),
                        search: search.get(),
                    }
                })
            })
        })
    }
}
