//! The events a chart marks, which its settings turn on (`events`:
//! [`EventsShown`]): when economic figures are out and the Fed decides, and
//! with them what is dated of the coin charted (a delisting, its network's
//! upgrade).
//!
//! - What is asked for ([`ChartEvents`]) is the stretch of time the plot
//!   shows and two weeks ahead of it, on edges that stay as it is panned a
//!   little ([`stretch`]). While a further one is on its way the last one's
//!   events show.
//! - An event is on the plot by a short word for what it is ([`tag`]) and
//!   says the rest on hover: its title, its time and its figures. Nothing is
//!   forecast. [`placed`] puts them on the plot for [`marks::dates_layer`].
//!
//! Of an event that lasts, its beginning is marked. While there are none to be
//! had, the chart says so ([`ChartEvents::missing`]).

use std::{cell::OnceCell, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    ChartSettings,
    marks::{self, Dated, Dates},
    session::ChartSession,
    settings::Interval,
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Ferris, MarketSelection,
            events::{Event, Events, EventsAsked, Importance, Kind, Precision},
        },
        markets::MarketId,
    },
    shell::clock::{Clock, ClockPrefs},
    widgets::{
        common::{
            Shared,
            choice::Choice,
            request::{State, data_of, follow_some, unserved},
        },
        events::{figures_text, time_text},
    },
};

/// Which events a chart marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EventsShown {
    #[default]
    Off,
    /// Economic releases and the Fed's dates.
    Macro,
    /// Those, and the events that name the coin charted.
    Coin,
}

impl Choice for EventsShown {
    const ALL: &'static [Self] = &[Self::Off, Self::Macro, Self::Coin];

    fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Macro => "macro",
            Self::Coin => "coin",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Macro => "Macro",
            Self::Coin => "Macro and this coin",
        }
    }
}

/// What a chart says when it has no events to mark, and with a server from
/// before it had them.
const UNAVAILABLE: &str = "Events unavailable";
const UNSERVED: &str = "Lattice's server does not have events yet";

/// The kinds that are marked whatever is charted.
const MACRO: [Kind; 2] = [Kind::Release, Kind::Fed];

/// How far ahead of what the plot shows events are asked for, and the most
/// that is asked for at once, in days.
const AHEAD: f64 = 14.0;
const MOST: f64 = 5.0 * 365.0;
/// The days the edges of what is asked for are whole numbers of, the first
/// that is no less than the plot shows.
const EDGES: [f64; 3] = [7.0, 30.0, 365.0];
/// A day, in seconds.
const DAY: f64 = 86_400.0;

/// The stretch of time to ask for, in Unix milliseconds, for a plot that
/// shows `view` (Unix seconds).
pub(super) fn stretch(view: (f64, f64)) -> (f64, f64) {
    let (from, to) = (view.0 / DAY, view.1 / DAY);
    let edge = EDGES.into_iter().find(|edge| *edge >= to - from);
    let edge = edge.unwrap_or(EDGES[1]);
    let to = ((to + AHEAD) / edge).ceil() * edge;
    let from = ((from / edge).floor() * edge).max(to - MOST);
    (from * DAY * 1_000.0, to * DAY * 1_000.0)
}

/// The events a chart marks, as they last came.
pub(super) struct ChartEvents {
    /// The stretch asked for; none until the plot shows a bar.
    span: Signal<Option<(f64, f64)>>,
    events: Signal<Option<Shared<Events>>>,
    /// Why there are none, where they are not to be had.
    pub missing: Memo<Option<&'static str>>,
}

impl ChartEvents {
    /// Those of the chart with `settings`, asked for only while they mark
    /// some.
    pub fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<ChartSettings>,
    ) -> Rc<Self> {
        let span = signal(None);
        let shown = computed(move || settings.with(ChartSettings::events));
        let market: Memo<Option<MarketSelection>> = computed(move || {
            (shown.get() == EventsShown::Coin).then(|| settings.with(ChartSettings::market))
        });
        // Until the coin's are asked for, and where its exchange lists no such
        // market, there are the others.
        let (finder, markets, owner) = (OnceCell::new(), markets.clone(), Owner::current());
        let coin = computed(move || {
            let id = market.with(|market| {
                let market = market.as_ref()?;
                // The session's, and held by no chart that marks no coin's.
                let finder = finder.get_or_init(|| owner.run(|| markets.finder()));
                Some(finder.market_id(market))
            });
            match id {
                Some(MarketId::Known(id)) => Some(id),
                _ => None,
            }
        });
        let asked = computed(move || {
            if shown.get() == EventsShown::Off {
                return None;
            }
            let market_id = coin.get();
            Some(EventsAsked {
                span: Some(span.get()?),
                kinds: match market_id {
                    Some(_) => Vec::new(),
                    None => MACRO.to_vec(),
                },
                least: Importance::Medium,
                market_id,
            })
        });
        let events = signal(None);
        // Another coin's go at once, another stretch's once its own are there.
        let of = computed(move || {
            let asked = asked.get();
            asked.map(|asked| asked.market_id)
        });
        effect(move || {
            of.with(|_| ());
            events.try_set(None);
        });
        let state: Signal<State<Events>> = follow_some(scope, asked, move |asked| {
            ferris.queries().watch(ferris.events_query(asked))
        });
        effect(move || {
            if let Some(came) = data_of(state.get()) {
                events.try_set(Some(Shared(came)));
            }
        });
        let missing = computed(move || {
            let state = state.get()?;
            state.with(|state| {
                let error = state.error.as_ref().filter(|_| state.data.is_none())?;
                Some(if unserved(error) {
                    UNSERVED
                } else {
                    UNAVAILABLE
                })
            })
        });
        Rc::new(Self {
            span,
            events,
            missing,
        })
    }

    /// The plot shows `view` (Unix seconds). Called with each of the chart's
    /// scenes.
    pub fn look(&self, view: Option<(f64, f64)>) {
        self.span.try_set(view.map(stretch));
    }
}

/// The word an event is on the plot by.
pub(super) fn tag(event: &Event) -> &'static str {
    let known = match event.topic.as_deref() {
        Some("cpi") => Some("CPI"),
        Some("jobs") => Some("JOBS"),
        Some("ppi") => Some("PPI"),
        Some("gdp") => Some("GDP"),
        Some("pce") => Some("PCE"),
        Some("decision") => Some("FOMC"),
        Some("minutes") => Some("MIN"),
        Some("press-conference") => Some("PRESS"),
        Some("listing") => Some("LIST"),
        Some("delisting") => Some("DELIST"),
        Some("maintenance") => Some("MAINT"),
        _ => None,
    };
    known.unwrap_or(match event.kind {
        Kind::Release => "DATA",
        Kind::Fed => "FED",
        Kind::Speech => "SPEECH",
        Kind::Regulator => "REG",
        Kind::Notice => "NOTICE",
        Kind::Status => "STATUS",
        Kind::Transfer => "TRANSFER",
        Kind::Upgrade => "UPGRADE",
        Kind::Vote => "VOTE",
        Kind::Stablecoin => "SUPPLY",
    })
}

/// What `event` says on hover at `now`: its title, its time on the clock
/// `prefs` set, and its figures.
fn says(event: &Event, at: f64, now: f64, prefs: ClockPrefs) -> String {
    let time = time_text(at, event.precision, prefs);
    let moves = if event.tentative {
        ", which may still move"
    } else {
        ""
    };
    let figures = figures_text(event, now).map(|figures| format!("\n{figures}"));
    format!(
        "{}\n{time}{moves}{}",
        event.title,
        figures.unwrap_or_default()
    )
}

/// What `events` has to mark, as `shown` says: what is of medium importance
/// and more, dated, and either macroeconomic or of the coin asked for.
pub(super) fn dated(
    events: &Events,
    shown: EventsShown,
    now: f64,
    prefs: ClockPrefs,
) -> Vec<Dated> {
    let marked = events.events.iter().filter(|event| {
        // With a coin asked for, one that names any names that one.
        let of_coin = shown == EventsShown::Coin && !event.assets.is_empty();
        event.importance >= Importance::Medium && (MACRO.contains(&event.kind) || of_coin)
    });
    let dated = marked.filter_map(|event| {
        let at = event.at?;
        Some(Dated {
            time: at / 1_000.0,
            all_day: event.precision == Precision::Day,
            weight: event.importance as u8,
            tag: tag(event),
            text: says(event, at, now, prefs).into(),
        })
    });
    dated.collect()
}

/// The events of the chart of `session` on its plot as it looks now; none
/// while its settings (`saved`) mark none, or there is no bar.
pub(super) fn placed(
    session: &Rc<ChartSession>,
    saved: Memo<ChartSettings>,
) -> Memo<Option<Dates>> {
    let session = session.clone();
    let clock = use_context::<Clock>();
    let shown = computed(move || saved.with(ChartSettings::events));
    let events = session.events.events;
    let marked = computed(move || {
        let shown = shown.get();
        if shown == EventsShown::Off {
            return None;
        }
        let prefs = clock.map(Clock::get).unwrap_or_default();
        events.with(|events| Some(dated(&events.as_ref()?.0, shown, unix_ms(), prefs)))
    });
    let step = computed(move || {
        saved.with(|saved| match saved.interval() {
            Interval::Tick => 0.0,
            Interval::Candles(timeframe) => timeframe.seconds(),
        })
    });
    computed(move || {
        marked.with(|marked| {
            let marked = marked.as_ref()?;
            let scene = session.plot.scene.get();
            session.with_times(|times| marks::place_dates(&scene.0, times, marked, step.get()))
        })
    })
}
