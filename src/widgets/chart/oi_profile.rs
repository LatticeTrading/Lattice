//! The open interest by price a chart shows
//! ([`Kind::Profile`](super::indicators::Kind::Profile)): asked of Ferris's
//! recorder ([`Traded`]) while such an indicator shows, for the stretch of time
//! on the plot ([`stretch`]).
//!
//! The stretch is of whole bars, and up to now while the newest bar shows. It is
//! asked for anew once it has rested for a moment ([`REST`]), so a pan asks
//! once, where it ends; what is there stays until the new one comes. Another
//! market's goes at once.

use std::{cell::OnceCell, rc::Rc, time::Duration};

use nsh_core::prelude::*;

use super::{
    ChartSettings,
    indicators::{Indicator, Interest},
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Candle, Ferris, MarketSelection, Product,
            oi_profile::{Profile, ProfileAsked, is_not_recorded},
        },
        markets::MarketId,
        net::ApiError,
    },
    widgets::common::{
        Shared,
        request::{State, data_of, follow_some, unserved},
    },
};

/// How long the stretch is as it is before it is asked for.
const REST: Duration = Duration::from_millis(300);
/// The longest one asked for, in seconds: a year.
const MOST: f64 = 365.0 * 86_400.0;
/// What it is whole numbers of where bars are shorter, in seconds.
const MINUTE: f64 = 60.0;

/// What its row says where it has none.
const NONE: &str = "No open interest";
const UNLISTED: &str = "Its exchange no longer lists this market";
const UNSERVED: &str = "Lattice's server does not have open interest by price yet";
const OFF: &str = "Lattice's server does not record open interest";
const NOT_RECORDED: &str = "Not recorded for this market";
const FAILED: &str = "Open interest by price unavailable";

/// From when to when (Unix seconds), which is up to now where it has no end.
type Stretch = (f64, Option<f64>);

/// The times of the bars of `bars` between the slots `left` and
/// `right`: when the first opens and the last closes, which is none where that
/// is the newest. None at all without a bar.
pub(super) fn stretch(bars: &[Candle], left: f64, right: f64) -> Option<Stretch> {
    let newest = bars.len().checked_sub(1)?;
    let first = (left.max(0.0) as usize).min(newest);
    let to = bars.get(right.max(0.0).ceil() as usize);
    let to = to.map(|bar| (bar.time / MINUTE).ceil() * MINUTE);
    let from = (bars[first].time / MINUTE).floor() * MINUTE;
    let end = to.unwrap_or(bars[newest].time);
    Some((from.max(end - MOST), to))
}

/// A chart's hold on the open interest by price its indicator shows.
pub(super) struct Traded {
    /// The stretch on the plot.
    view: Signal<Option<Stretch>>,
    /// It is of one market that has open interest; none while no indicator
    /// shows any.
    has: Memo<Option<bool>>,
    /// Why the market has no id to ask by, where it is not on its way.
    unnamed: Memo<Option<&'static str>>,
    state: Signal<State<Profile>>,
    /// The last that came, and its stretch.
    held: Signal<Option<(Shared<Profile>, Stretch)>>,
}

impl Traded {
    /// What the chart with `settings` needs; `changed` is told of each change.
    pub fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<ChartSettings>,
        changed: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let rows = computed(move || {
            settings.with(|settings| {
                let mut shown = settings.indicators().iter().filter(|one| !one.hidden());
                shown.find_map(Indicator::profile_rows)
            })
        });
        let has = computed(move || {
            rows.get()?;
            let kind = settings.with(|settings| {
                let one = settings.charted().second.is_none();
                one.then(|| settings.market().kind.product())
            });
            Some(matches!(kind, Some(Product::Perp | Product::Future)))
        });
        let market: Memo<Option<MarketSelection>> = computed(move || {
            (has.get() == Some(true)).then(|| settings.with(ChartSettings::market))
        });
        let (finder, markets, owner) = (OnceCell::new(), markets.clone(), Owner::current());
        let id = computed(move || {
            market.with(|market| {
                let market = market.as_ref()?;
                // The session's, and held by no chart that shows none.
                let finder = finder.get_or_init(|| owner.run(|| markets.finder()));
                Some(finder.market_id(market))
            })
        });
        let unnamed = computed(move || match id.get()? {
            MarketId::Unlisted => Some(UNLISTED),
            MarketId::Failed => Some(FAILED),
            MarketId::Known(_) | MarketId::Awaited => None,
        });

        let view: Signal<Option<Stretch>> = signal(None);
        let rested = signal(None);
        effect(move || {
            let on = has.get() == Some(true);
            let view = view.get().filter(|_| on);
            // The first is asked for as it is, and so is none.
            if view.is_none() || rested.get_untracked().is_none() {
                rested.try_set(view);
                return;
            }
            // Gone with this run of the effect once the view moves on.
            set_timeout(REST, move || {
                rested.try_set(view);
            });
        });
        let asked = computed(move || {
            let (Some(MarketId::Known(market_id)), Some((from, to))) = (id.get(), rested.get())
            else {
                return None;
            };
            Some(ProfileAsked {
                market_id,
                from: from * 1_000.0,
                to: to.map(|to| to * 1_000.0),
                rows: rows.get()?,
            })
        });

        let held = signal(None);
        effect(move || {
            market.with(|_| ());
            held.try_set(None);
        });
        let state: Signal<State<Profile>> = follow_some(scope, asked, move |asked| {
            ferris.queries().watch(ferris.oi_profile_query(asked))
        });
        effect(move || {
            if let Some(came) = data_of(state.get())
                && let Some(asked) = asked.get_untracked()
            {
                let to = asked.to.map(|to| to / 1_000.0);
                held.try_set(Some((Shared(came), (asked.from / 1_000.0, to))));
            }
        });
        let error = computed(move || state.get()?.with(|state| state.error.clone()));
        effect(move || {
            has.with(|_| ());
            unnamed.with(|_| ());
            held.with(|_| ());
            error.with(|_| ());
            changed();
        });
        Rc::new(Self {
            view,
            has,
            unnamed,
            state,
            held,
        })
    }

    /// The plot shows `view` ([`stretch`]). Called with each of the chart's
    /// scenes.
    pub fn look(&self, view: Option<Stretch>) {
        self.view.try_set(view);
    }

    /// What there is now, for the indicators; none while none shows it.
    pub fn interest(&self) -> Option<Interest> {
        if !self.has.get_untracked()? {
            return Some(Interest::Refused(NONE));
        }
        let state = self.state.get_untracked();
        let error = state.and_then(|state| state.with_untracked(|state| state.error.clone()));
        Some(match self.held.get_untracked() {
            Some((profile, stretch)) => Interest::Of {
                profile: profile.0,
                stretch,
                behind: error.is_some(),
            },
            None => match (self.unnamed.get_untracked(), error) {
                (Some(why), _) => Interest::Refused(why),
                (None, Some(error)) => Interest::Refused(why_not(&error)),
                (None, None) => Interest::Loading,
            },
        })
    }
}

/// Why a request that failed with `error` has nothing.
fn why_not(error: &ApiError) -> &'static str {
    if is_not_recorded(error) {
        NOT_RECORDED
    } else if error.code == "RECORDER_OFF" {
        OFF
    } else if unserved(error) {
        UNSERVED
    } else {
        FAILED
    }
}
