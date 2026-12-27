//! What the widgets on options share: which chain one shows, as its settings
//! save it ([`OptionsPick`]), the chain itself followed through Ferris
//! ([`OptionsFeed`]) and the selects of their bar ([`coin_select`],
//! [`bar_select`]).
//!
//! A pick is a venue and a coin, and says what was asked for, not what
//! shows: a coin the venue does not list, or a venue that is switched off,
//! shows the first venue that lists the coin ([`OptionsList::find`]), and the
//! venue picked is back as soon as it can be. So a market sent to a widget's
//! link color changes the coin alone.

use nsh_base::SelectItem;
use nsh_core::prelude::*;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use super::{
    Shared,
    request::{self, Standing, State, Words},
};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris, Filed, MarketSelection,
            coin::coin_of,
            options::{Listed, OptionsChain, OptionsList, OptionsVenue, Underlying, is_unserved},
        },
        net::Watch,
    },
    format, theme, ui,
};

const DEFAULT_COIN: &str = "BTC";
pub(crate) const LOADING: &str = "Loading options…";
/// What is said with a server from before it had them.
pub(crate) const UNSERVED: &str = "Lattice's server does not have options yet.";

/// Which chain a widget's settings name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OptionsPick {
    /// `None` is Deribit.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "by_id")]
    venue: Option<OptionsVenue>,
    /// An underlying's id, or a coin; `None` is BTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    underlying: Option<String>,
}

fn by_id<S: Serializer>(venue: &Option<OptionsVenue>, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(venue.unwrap_or_default().id())
}

impl OptionsPick {
    /// The chain of the `underlying` of `venue`.
    pub fn of(venue: OptionsVenue, underlying: &str) -> Self {
        let underlying = underlying.trim().to_ascii_uppercase();
        Self {
            venue: (venue != OptionsVenue::default()).then_some(venue),
            underlying: (!underlying.is_empty() && underlying != DEFAULT_COIN)
                .then_some(underlying),
        }
    }

    /// The pick saved in `saved`, a widget's settings, read leniently.
    pub fn read(saved: &Map<String, Value>) -> Self {
        let text = |name: &str| saved.get(name).and_then(Value::as_str).unwrap_or_default();
        let venue = OptionsVenue::from_id(text("venue")).unwrap_or_default();
        Self::of(venue, text("underlying"))
    }

    pub fn venue(&self) -> OptionsVenue {
        self.venue.unwrap_or_default()
    }

    pub fn underlying(&self) -> &str {
        self.underlying.as_deref().unwrap_or(DEFAULT_COIN)
    }

    /// The same venue's chain of the coin `market` is of.
    pub fn with_market(&self, market: &MarketSelection) -> Self {
        let native = market.exchange_market_id.as_deref();
        let coin = coin_of(&market.exchange, native, &market.base, Filed::Unsaid).coin;
        Self::of(self.venue(), &coin)
    }
}

/// What a pick comes to with what the venues list now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Listing {
    Loading,
    /// The server is from before it had options.
    Unserved,
    /// What the venues list could not be read.
    Failed(String),
    /// No venue lists the coin.
    Nowhere(String),
    On(OptionsVenue, Underlying),
}

impl Listing {
    fn of(list: Option<&OptionsList>, standing: &Standing, pick: &OptionsPick) -> Self {
        let Some(list) = list else {
            return match standing {
                Standing::Missing => Self::Unserved,
                Standing::Failed(error) => Self::Failed(error.clone()),
                _ => Self::Loading,
            };
        };
        match list.find(pick.venue(), pick.underlying()) {
            Some((venue, underlying)) => Self::On(venue, underlying.clone()),
            // A venue whose list did not come may have it.
            None => {
                let unread = |listed: &&Listed| listed.underlyings.is_none();
                match list.venues.iter().find(unread) {
                    Some(listed) => {
                        Self::Failed(format!("{} did not say what it lists", listed.venue.name()))
                    }
                    None => Self::Nowhere(pick.underlying().to_owned()),
                }
            }
        }
    }
}

/// The chain a widget's pick comes to, followed as the pick and what the
/// venues list change. A hidden widget keeps its watches.
#[derive(Clone, Copy)]
pub(crate) struct OptionsFeed {
    pub list: Memo<Option<Shared<OptionsList>>>,
    pub listing: Memo<Listing>,
    /// The chain as it last came.
    pub chain: Memo<Option<Shared<OptionsChain>>>,
    /// How the chain stands.
    pub standing: Memo<Standing>,
}

impl OptionsFeed {
    /// The feed of `pick` under `scope`'s session, with every contract of
    /// the chain or its expiries alone.
    pub fn follow(
        scope: SessionScope,
        ferris: Ferris,
        pick: Memo<OptionsPick>,
        contracts: bool,
    ) -> Self {
        Self::follow_for(scope, ferris, pick, computed(move || Some(contracts)))
    }

    /// [`Self::follow`] for a widget that needs the contracts at times
    /// (`Some(true)`), the expiries alone at others, and at others no chain:
    /// what is listed is followed all the while.
    pub fn follow_for(
        scope: SessionScope,
        ferris: Ferris,
        pick: Memo<OptionsPick>,
        needs: Memo<Option<bool>>,
    ) -> Self {
        let pick = computed(move || Some(pick.get()));
        Self::start(scope, ferris, pick, needs)
    }

    /// The feed of `pick` as [`Self::follow`] has it, with nothing asked for
    /// while there is none; its listing is then still loading.
    pub fn follow_some(
        scope: SessionScope,
        ferris: Ferris,
        pick: Memo<Option<OptionsPick>>,
        contracts: bool,
    ) -> Self {
        Self::start(scope, ferris, pick, computed(move || Some(contracts)))
    }

    fn start(
        scope: SessionScope,
        ferris: Ferris,
        pick: Memo<Option<OptionsPick>>,
        needs: Memo<Option<bool>>,
    ) -> Self {
        let listed: Signal<State<OptionsList>> = {
            let ferris = ferris.clone();
            let on = computed(move || pick.with(Option::is_some));
            request::follow_while(scope, on, move || -> Watch<OptionsList> {
                ferris.queries().watch(ferris.options_list_query())
            })
        };
        let list = computed(move || request::data_of(listed.get()).map(Shared));
        let list_stands = computed(move || {
            Standing::read_or_missing(
                listed.get(),
                |list| list.stale,
                |error| is_unserved(error).then_some(Standing::Missing),
            )
        });
        let listing = computed(move || {
            list.with(|list| {
                let list = list.as_ref().map(|list| &*list.0);
                pick.with(|pick| match pick {
                    Some(pick) => list_stands.with(|standing| Listing::of(list, standing, pick)),
                    None => Listing::Loading,
                })
            })
        });
        let named = computed(move || match listing.get() {
            Listing::On(venue, underlying) => Some((venue, underlying.id, needs.get()?)),
            _ => None,
        });
        let state = request::follow_some(scope, named, move |(venue, underlying, contracts)| {
            let query = ferris.options_chain_query(*venue, underlying, *contracts);
            ferris.queries().watch(query)
        });
        let chain = computed(move || request::data_of(state.get()).map(Shared));
        let standing = computed(move || Standing::read(state.get(), |chain| chain.credit.stale));
        Self {
            list,
            listing,
            chain,
            standing,
        }
    }

    /// What the widget says in its middle while it has no chain to show;
    /// nothing once it has (tracked).
    pub fn said(&self) -> Option<String> {
        self.listing.with(|listing| match listing {
            Listing::Loading => Some(LOADING.to_owned()),
            Listing::Unserved => Some(UNSERVED.to_owned()),
            Listing::Failed(_) => Some("No options to show.".to_owned()),
            Listing::Nowhere(coin) => Some(format!("No options on {coin}")),
            Listing::On(..) => self.standing.with(|standing| match standing {
                Standing::Loading => Some(LOADING.to_owned()),
                Standing::Failed(_) | Standing::Missing => Some("No options to show.".to_owned()),
                _ => None,
            }),
        })
    }

    /// What its strip warns of; nothing while all is well (tracked).
    pub fn warning(&self) -> Option<String> {
        self.listing.with(|listing| match listing {
            Listing::Failed(error) => Some(format!("Could not load what is listed: {error}")),
            Listing::On(venue, _) => {
                let words = Words {
                    source: venue.name(),
                    last: "these are the last",
                    kept: "showing them as they last came",
                };
                self.standing
                    .with(|standing| standing.warning(&words, "options"))
            }
            _ => None,
        })
    }
}

/// The day an expiry is, as traders write it: `29 Jan 27`. A UTC day,
/// whatever clock is set.
pub(crate) fn expiry_day(expiry_ms: f64) -> String {
    #[expect(clippy::cast_possible_truncation)]
    let day = (expiry_ms / 86_400_000.0).floor() as i64;
    let (year, month, day) = format::civil_date(day);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[(month - 1).clamp(0, 11) as usize];
    format!("{day} {month} {:02}", year.rem_euclid(100))
}

/// The days left to an expiry: whole ones, to a tenth in the last ten.
pub(crate) fn days_left(days: f64) -> String {
    if days < 10.0 {
        format!("{days:.1}")
    } else {
        format!("{days:.0}")
    }
}

/// What a select calls `underlying`, of the ones its venue lists: its coin,
/// and what it settles in where the coin has several chains there.
fn name_of(underlying: &Underlying, all: &[Underlying]) -> String {
    let same = all.iter().filter(|one| one.coin == underlying.coin).count();
    if same > 1 && underlying.settle != underlying.coin && !underlying.settle.is_empty() {
        format!("{} {}", underlying.coin, underlying.settle)
    } else {
        underlying.coin.clone()
    }
}

/// Every chain of `list`, by venue: the id a select knows it by and what it
/// reads (`Deribit BTC`).
fn chains(list: &OptionsList) -> Vec<(String, String)> {
    let named = |listed: &Listed| {
        let (venue, all) = (listed.venue, listed.underlyings.clone().unwrap_or_default());
        let row = |one: &Underlying| {
            let name = format!("{} {}", venue.name(), name_of(one, &all));
            (chain_id(venue, &one.id), name)
        };
        all.iter().map(row).collect::<Vec<_>>()
    };
    list.venues.iter().flat_map(named).collect()
}

fn chain_id(venue: OptionsVenue, underlying: &str) -> String {
    format!("{}:{underlying}", venue.id())
}

/// The select of the chains there are, reading the one `feed` shows; a pick
/// is given to `save`.
pub(crate) fn coin_select(
    feed: OptionsFeed,
    pick: Memo<OptionsPick>,
    save: impl Fn(OptionsPick) + 'static,
) -> impl IntoElement {
    let all = computed(move || {
        feed.list.with(|list| {
            let list = list.as_ref();
            list.map_or_else(Vec::new, |list| chains(&list.0))
        })
    });
    let current = computed(move || match feed.listing.get() {
        Listing::On(venue, underlying) => chain_id(venue, &underlying.id),
        _ => String::new(),
    });
    let shown = move || {
        let current = current.get();
        let named = all.with(|all| {
            let named = all.iter().find(|(id, _)| *id == current);
            named.map(|(_, name)| name.clone())
        });
        // The coin picked, while no venue has it.
        named.unwrap_or_else(|| pick.with(|pick| pick.underlying().to_owned()))
    };
    bar_select(
        "Coin",
        1.0,
        shown,
        move || {
            let item = |(id, name): &(String, String)| SelectItem::new(id.clone(), name.clone());
            all.with(|all| all.iter().map(item).collect())
        },
        move || current.get(),
        move |id| {
            let picked = id.split_once(':');
            if let Some((venue, underlying)) = picked
                && let Some(venue) = OptionsVenue::from_id(venue)
            {
                save(OptionsPick::of(venue, underlying));
            }
        },
    )
}

/// One of the selects that share a widget's bar: what it `shown`s, which
/// opens its list. The room is shared by their `share`s, as long as what
/// each says is, and `name` names it for assistive tech.
pub(crate) fn bar_select(
    name: &'static str,
    share: f32,
    shown: impl Fn() -> String + 'static,
    items: impl Fn() -> Vec<SelectItem> + 'static,
    value: impl Fn() -> String + 'static,
    on_pick: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let trigger = view()
        .size_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(5.0))
        .px(px(8.0))
        .overflow_hidden()
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .child(
            text(shown)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .tabular_nums(),
        )
        .child(text("▾").flex_none().text_color(theme::TEXT_FAINT));
    ui::select_from(
        items,
        move || SharedString::from(value()),
        on_pick,
        name,
        trigger,
    )
    .flex_1()
    .flex_grow(share)
    .min_w(px(0.0))
    .h_full()
    .border_r_1()
    .border_color(theme::BORDER)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pick(saved: Value) -> OptionsPick {
        OptionsPick::read(saved.as_object().unwrap())
    }

    fn list() -> OptionsList {
        OptionsList::read(&json!({ "venues": [
            { "venue": "deribit", "underlyings": [
                { "id": "BTC", "coin": "BTC", "settle": "BTC" },
                { "id": "BTC_USDC", "coin": "BTC", "settle": "USDC" },
                { "id": "SOL_USDC", "coin": "SOL", "settle": "USDC" } ] },
            { "venue": "bybit", "underlyings": [
                { "id": "DOGE", "coin": "DOGE", "settle": "USDT" } ] },
        ] }))
        .unwrap()
    }

    #[test]
    fn a_pick_saves_what_differs_and_reads_leniently() {
        let start = OptionsPick::default();
        assert_eq!(
            (start.venue(), start.underlying()),
            (OptionsVenue::Deribit, "BTC")
        );
        assert_eq!(serde_json::to_value(&start).unwrap(), json!({}));
        assert_eq!(
            pick(json!({ "venue": "deribit", "underlying": "BTC" })),
            start
        );
        assert_eq!(pick(json!({ "venue": "okx", "underlying": 3 })), start);
        let saved = json!({ "venue": "bybit", "underlying": "ETH" });
        assert_eq!(serde_json::to_value(pick(saved.clone())).unwrap(), saved);
    }

    #[test]
    fn an_expiry_is_its_utc_day() {
        assert_eq!(expiry_day(1_801_209_600_000.0), "29 Jan 27");
        assert_eq!(
            (days_left(33.16), days_left(2.25)),
            ("33".into(), "2.2".into())
        );
    }

    #[test]
    fn a_market_changes_the_coin_and_keeps_the_venue() {
        let mut market = MarketSelection::bybit_btc_usdt();
        market.base = "1000PEPE".to_owned();
        let picked = pick(json!({ "venue": "bybit" })).with_market(&market);
        assert_eq!(
            (picked.venue(), picked.underlying()),
            (OptionsVenue::Bybit, "PEPE")
        );
    }

    #[test]
    fn a_pick_shows_where_it_is_listed() {
        let list = list();
        let listing = |saved: Value| Listing::of(Some(&list), &Standing::Ready, &pick(saved));
        let Listing::On(venue, one) = listing(json!({ "underlying": "DOGE" })) else {
            panic!("Bybit lists it");
        };
        assert_eq!((venue, one.id.as_str()), (OptionsVenue::Bybit, "DOGE"));
        let nowhere = listing(json!({ "underlying": "PEPE" }));
        assert_eq!(nowhere, Listing::Nowhere("PEPE".to_owned()));
        // One whose list did not come may have it.
        let mut unread = list.clone();
        unread.venues[1].underlyings = None;
        let pepe = pick(json!({ "underlying": "PEPE" }));
        let listing = Listing::of(Some(&unread), &Standing::Ready, &pepe);
        assert_eq!(
            listing,
            Listing::Failed("Bybit did not say what it lists".to_owned())
        );
        assert_eq!(
            Listing::of(None, &Standing::Missing, &pepe),
            Listing::Unserved
        );
        assert_eq!(
            Listing::of(None, &Standing::Loading, &pepe),
            Listing::Loading
        );
    }

    #[test]
    fn a_coin_with_two_chains_says_what_each_settles_in() {
        let names: Vec<String> = chains(&list()).into_iter().map(|(_, name)| name).collect();
        assert_eq!(
            names,
            [
                "Deribit BTC",
                "Deribit BTC USDC",
                "Deribit SOL",
                "Bybit DOGE"
            ]
        );
    }
}
