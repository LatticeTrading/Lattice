//! What options say of a chart's coin, for the range they imply
//! ([`indicators::Kind::Move`](super::indicators::Kind::Move)): the expiries
//! of the coin's chain, followed ([`Follows`]) while such an indicator shows
//! and the chart is of one market priced in dollars.
//!
//! The chain is the one of the venue the indicator names, else of the first
//! that lists the coin, and the row then says whose it is.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    ChartSettings,
    indicators::{Expiry, Implied, Indicator},
    settings::Interval,
};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris, Filed,
            coin::coin_of,
            options::{OptionExpiry, OptionsVenue},
            universe::is_dollar,
        },
    },
    widgets::common::{
        options::{Listing, OptionsFeed, OptionsPick, UNSERVED},
        request::Standing,
    },
};

/// What its row says where it has none.
const NOT_DOLLARS: &str = "Needs a price in dollars";
const UNAVAILABLE: &str = "Options unavailable";

/// The days of the year volatilities are of.
const YEAR: f64 = 365.0;

/// What a chart needs of options.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    /// Nothing: no such indicator shows, or it says itself why it does not.
    Nothing,
    /// The market is not priced in what options are.
    NotDollars,
    /// A chain, of whose coin the chart's price is that of so many.
    Chain(OptionsPick, f64),
}

impl Wanted {
    fn of(settings: &ChartSettings) -> Self {
        let mut shown = settings.indicators().iter().filter(|one| !one.hidden());
        let Some(at) = shown.find_map(Indicator::options_source) else {
            return Self::Nothing;
        };
        if settings.interval() == Interval::Tick || settings.charted().second.is_some() {
            return Self::Nothing;
        }
        let market = settings.market();
        if !is_dollar(&market.quote) {
            return Self::NotDollars;
        }
        let native = market.exchange_market_id.as_deref();
        let named = coin_of(&market.exchange, native, &market.base, Filed::Unsaid);
        let venue = OptionsVenue::ALL.get(at).copied().unwrap_or_default();
        Self::Chain(OptionsPick::of(venue, &named.coin), named.units)
    }
}

/// A chart's hold on the options its indicators read.
pub(super) struct Follows {
    wanted: Memo<Wanted>,
    feed: OptionsFeed,
}

impl Follows {
    /// What the chart with `settings` needs; `changed` is told of each change.
    pub fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<ChartSettings>,
        changed: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let wanted = computed(move || settings.with(Wanted::of));
        let pick = computed(move || match wanted.get() {
            Wanted::Chain(pick, _) => Some(pick),
            Wanted::Nothing | Wanted::NotDollars => None,
        });
        let feed = OptionsFeed::follow_some(scope, ferris, pick, false);
        effect(move || {
            wanted.with(|_| ());
            feed.listing.with(|_| ());
            feed.chain.with(|_| ());
            feed.standing.with(|_| ());
            changed();
        });
        Rc::new(Self { wanted, feed })
    }

    /// What there is now, for the indicators; none while none reads it.
    pub fn implied(&self) -> Option<Implied> {
        let (pick, units) = match self.wanted.get_untracked() {
            Wanted::Nothing => return None,
            Wanted::NotDollars => return Some(Implied::Refused(NOT_DOLLARS.into())),
            Wanted::Chain(pick, units) => (pick, units),
        };
        let venue = match self.feed.listing.get_untracked() {
            Listing::Loading => return Some(Implied::Loading),
            Listing::Unserved => {
                return Some(Implied::Refused(UNSERVED.trim_end_matches('.').into()));
            }
            Listing::Failed(_) => return Some(Implied::Refused(UNAVAILABLE.into())),
            Listing::Nowhere(coin) => {
                return Some(Implied::Refused(format!("No options on {coin}").into()));
            }
            Listing::On(venue, _) => venue,
        };
        let standing = self.feed.standing.get_untracked();
        let Some(chain) = self.feed.chain.get_untracked() else {
            return Some(match standing {
                Standing::Failed(_) | Standing::Missing => Implied::Refused(UNAVAILABLE.into()),
                _ => Implied::Loading,
            });
        };
        let expiries = chain.0.expiries.iter();
        let expiries = expiries.filter_map(|expiry| read(expiry, units)).collect();
        let instead = (venue != pick.venue())
            .then(|| format!("{}'s: {} has none", venue.name(), pick.venue().name()));
        let old = match standing {
            Standing::Stale => Some(format!("{} is not answering", venue.name())),
            Standing::Behind(_) => Some("could not refresh".to_owned()),
            _ => None,
        };
        let said: Vec<String> = instead.into_iter().chain(old).collect();
        Some(Implied::Of(expiries, said.join(" \u{b7} ")))
    }
}

/// What `expiry` says of a price that is that of `units` of the coin: the
/// range of one deviation as Ferris has it, else worked out from its
/// volatility and its forward; none where neither is known.
pub(super) fn read(expiry: &OptionExpiry, units: f64) -> Option<Expiry> {
    let given = expiry.range.filter(|(low, high)| 0.0 < *low && low < high);
    let (forward, deviation) = match given {
        Some((low, high)) => ((low * high).sqrt(), (high / low).ln() / 2.0),
        None => {
            let volatility = expiry.atm_iv.filter(|iv| *iv > 0.0)? / 100.0;
            let years = Some(expiry.days / YEAR).filter(|years| *years > 0.0)?;
            (expiry.forward?, volatility * years.sqrt())
        }
    };
    Some(Expiry {
        time: expiry.expiry_ms / 1_000.0,
        forward: forward * units,
        variance: deviation * deviation,
    })
}
