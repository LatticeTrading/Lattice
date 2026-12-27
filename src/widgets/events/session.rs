//! The Events' session ([`EventsSession`]): the request its settings ask for,
//! the board its view shows, made again as events come and as the clock
//! reaches one, and the notifications it was asked for.

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    board::Board,
    settings::{EventsSettings, List},
    tell::Teller,
};
use crate::{
    data::{
        DataServices, SessionScope, Shared,
        ferris::{
            events::{Events, EventsAsked},
            exchange_status::ExchangeStatuses,
        },
        markets::MarketId,
        net::ApiError,
    },
    exchanges,
    notify::Notifications,
    shell::clock::{Clock, ticking_seconds},
    widgets::common::request::{Standing, State, data_of, follow_some, follow_while, unserved},
};

/// What is said of a server that has no events.
pub(super) const UNAVAILABLE: &str = "Events are not available from Lattice's server.";
/// The same of one that does not say how the exchanges are doing.
pub(super) const STATUS_UNAVAILABLE: &str =
    "How the exchanges are doing is not available from Lattice's server.";
/// How soon a source's schedule ends for it to be said, in milliseconds.
const ENDS_SOON: f64 = 45.0 * 86_400_000.0;

/// What there is to ask for the coin the settings follow.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Ask(EventsAsked),
    /// The market's catalog is on its way.
    Awaited,
}

pub(crate) struct EventsSession {
    pub(super) events: Signal<State<Events>>,
    /// The events as of now; `None` before any came.
    pub(super) board: Memo<Option<Shared<Board>>>,
    /// The clock's second, in Unix milliseconds.
    pub(super) now: Memo<f64>,
    /// The market followed is one its exchange does not list, so there is no
    /// telling its coin's events.
    pub(super) unlisted: Memo<bool>,
    /// How the exchanges are doing; watched only while that view shows.
    pub(super) statuses: Signal<State<ExchangeStatuses>>,
    /// The exchanges whose halted coins show.
    pub(super) opened: Signal<HashSet<String>>,
    /// The widget has room for the time left and the kinds.
    pub(super) width: Signal<f32>,
}

impl EventsSession {
    /// A session following `settings`, the session's copy of the tab's, that
    /// posts to `center`.
    pub(super) fn new(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<EventsSettings>,
        center: Option<Notifications>,
    ) -> Self {
        let finder = services.markets.finder();
        let market = computed(move || settings.with(|settings| settings.market().cloned()));
        let id = computed(move || {
            market.with(|market| market.as_ref().map(|market| finder.market_id(market)))
        });
        let wanted = computed(move || match id.get() {
            Some(MarketId::Known(market_id)) => Wanted::Ask(EventsAsked {
                market_id: Some(market_id),
                ..EventsAsked::default()
            }),
            Some(MarketId::Awaited) => Wanted::Awaited,
            None | Some(MarketId::Failed | MarketId::Unlisted) => {
                Wanted::Ask(EventsAsked::default())
            }
        });
        let asked = computed(move || match wanted.get() {
            Wanted::Ask(asked) => Some(asked),
            Wanted::Awaited => None,
        });
        let ferris = services.ferris.clone();
        let events = follow_some(scope, asked, move |asked| {
            ferris.queries().watch(ferris.events_query(asked))
        });

        let of_exchanges = computed(move || {
            scope.is_visible() && settings.with(|settings| settings.list() == List::Exchanges)
        });
        let ferris = services.ferris.clone();
        let statuses = follow_while(scope, of_exchanges, move || {
            ferris.queries().watch(ferris.exchange_status_query())
        });

        let seconds = ticking_seconds();
        // Counted, not told the time: the board reads the clock itself.
        let turn = signal(0_u32);
        let board = computed(move || {
            turn.get();
            let events = data_of(events.get())?;
            let now = unix_ms();
            Some(settings.with(|settings| Shared::new(Board::of(&events, settings, now))))
        });
        effect(move || {
            seconds.get();
            let due = board.with_untracked(|board| {
                let board = board.as_ref();
                board.is_some_and(|board| board.0.changes_at <= unix_ms())
            });
            if due {
                turn.update(|turn| *turn = turn.wrapping_add(1));
            }
        });
        if let Some(center) = center {
            tell(events, settings, seconds, center);
        }
        Self {
            events,
            board,
            now: computed(move || seconds.get() as f64 * 1000.0),
            unlisted: computed(move || {
                id.with(|id| matches!(id, Some(MarketId::Failed | MarketId::Unlisted)))
            }),
            statuses,
            opened: signal(HashSet::new()),
            width: signal(f32::INFINITY),
        }
    }

    /// How the request stands (tracked). A source that does not answer is
    /// told on its own ([`stale_text`]).
    pub(super) fn standing(&self) -> Standing {
        Standing::read(self.events.get(), |_| false)
    }

    /// What is wrong with the events (tracked).
    pub(super) fn trouble(&self) -> Option<String> {
        let error = self
            .events
            .get()
            .and_then(|state| state.with(|state| state.error.clone()));
        let failed = match (error, self.standing()) {
            (Some(error), Standing::Failed(_)) => Some(failed_text(&error)),
            (_, Standing::Behind(error)) => Some(format!(
                "Could not refresh the events ({error}): showing them as they last came."
            )),
            _ => None,
        };
        let stale = data_of(self.events.get()).and_then(|events| stale_text(&events));
        let unlisted = self.unlisted.get().then(|| {
            "Its exchange does not list the market followed: every coin's events show.".to_owned()
        });
        let said: Vec<String> = failed.into_iter().chain(stale).chain(unlisted).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }
}

impl EventsSession {
    /// What is wrong with how the exchanges are doing (tracked).
    pub(super) fn status_trouble(&self) -> Option<String> {
        let state = self.statuses.get()?;
        let error = state.with(|state| state.error.clone());
        let failed = error.map(|error| {
            if unserved(&error) {
                STATUS_UNAVAILABLE.to_owned()
            } else if state.with(|state| state.data.is_some()) {
                format!(
                    "Could not refresh how the exchanges are doing ({}): showing it as it last \
                     came.",
                    error.message
                )
            } else {
                format!(
                    "Could not load how the exchanges are doing: {}",
                    error.message
                )
            }
        });
        let old = data_of(Some(state)).and_then(|statuses| {
            let stale = statuses.0.iter().filter(|status| {
                let transfers = status.transfers.as_ref();
                transfers.is_some_and(|transfers| transfers.stale)
            });
            let names: Vec<&str> = stale
                .map(|status| exchanges::display_name(&status.exchange))
                .collect();
            let names = names.join(", ");
            (!names.is_empty()).then(|| format!("Halted coins as they last were: {names}."))
        });
        let said: Vec<String> = failed.into_iter().chain(old).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// Shows the halted coins of `exchange`, or hides them.
    pub(super) fn toggle(&self, exchange: &str) {
        self.opened.update(|opened| {
            if !opened.remove(exchange) {
                opened.insert(exchange.to_owned());
            }
        });
    }
}

/// What is said of no events, for `error`.
pub(super) fn failed_text(error: &ApiError) -> String {
    if unserved(error) {
        UNAVAILABLE.to_owned()
    } else {
        format!("Could not load the events: {}", error.message)
    }
}

/// The sources that do not answer, whose events are the last Ferris had.
pub(super) fn stale_text(events: &Events) -> Option<String> {
    let stale = events.sources.iter().filter(|source| source.stale);
    let names: Vec<&str> = stale.map(|source| source.name.as_str()).collect();
    (!names.is_empty()).then(|| format!("Not answering, so as it last was: {}.", names.join(", ")))
}

/// The sources whose published dates end soon, with the day they do in
/// `date`'s words: what comes after them is not known yet.
pub(super) fn ends_text(events: &Events, now: f64, date: impl Fn(f64) -> String) -> Option<String> {
    let ending = events.sources.iter().filter_map(|source| {
        let until = source.covers_until?;
        (until - now < ENDS_SOON).then(|| format!("{} {}", source.name, date(until)))
    });
    let ending: Vec<String> = ending.collect();
    (!ending.is_empty()).then(|| format!("Dates known until: {}.", ending.join(", ")))
}

/// Posts to `center` what `settings` ask to be told of `events`: as they come,
/// and by the clock.
fn tell(
    events: Signal<State<Events>>,
    settings: Signal<EventsSettings>,
    seconds: Signal<i64>,
    center: Notifications,
) {
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let teller = Rc::new(RefCell::new(Teller::default()));
    let read = RefCell::new(None::<State<Events>>);
    let heard = teller.clone();
    effect(move || {
        let state = events.get();
        let Some(events) = data_of(state) else {
            return;
        };
        let told = untracked(|| {
            let mut teller = heard.borrow_mut();
            // Another request's events are not news beside this one's.
            if read.replace(Some(state)) != Some(state) {
                teller.restart();
            }
            settings.with(|settings| teller.news(&events, settings, prefs()))
        });
        told.into_iter().for_each(|notice| center.post(notice));
    });
    effect(move || {
        seconds.get();
        let told = untracked(|| {
            let events = data_of(events.get())?;
            let mut teller = teller.borrow_mut();
            Some(settings.with(|settings| teller.near(&events, settings, unix_ms(), prefs())))
        });
        for notice in told.into_iter().flatten() {
            center.post(notice);
        }
    });
}
