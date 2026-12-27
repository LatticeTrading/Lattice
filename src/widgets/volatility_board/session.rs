//! The Volatility Board's session ([`BoardSession`]): the chain it follows,
//! the volatility history while that shows, and its plot (the widget's data,
//! described in the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{BoardSettings, Shows};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            options::{DVOL_COINS, VolatilityDay, VolatilityHistory, is_unserved},
        },
    },
    widgets::common::{
        Shared,
        options::{OptionsFeed, OptionsPick, UNSERVED},
        plot::{self, Mode, Range, Series, SeriesPlot, extent},
        request::{self, Standing, Words},
    },
};

const DAY_MS: f64 = 86_400_000.0;
pub(super) const LOADING: &str = "Loading volatility…";
const UNAVAILABLE: &str = "The volatility history is unavailable.";
const EMPTY: &str = "No volatility history to plot.";
/// What the history says of a coin without the index.
pub(super) const UNCOVERED: &str = "DVOL covers BTC and ETH only";
/// The words the history is warned of in.
const WORDS: Words = Words::about("Deribit");

/// What the view reads of the history plotted: DVOL as the plot's bars, and
/// for each what the coin did.
#[derive(Clone, PartialEq)]
pub(super) struct Lines {
    pub dvol: Shared<Vec<Candle>>,
    pub realized: Shared<Vec<Option<f64>>>,
}

/// What `range` plots of `days`, counted back from the latest: a bar a day
/// that has the index, and what the coin did by then.
pub(super) fn lines_of(days: &[VolatilityDay], range: Range) -> Lines {
    let from = match (days.last(), range.days()) {
        (Some(latest), Some(days)) => latest.time_ms - days * DAY_MS,
        _ => f64::NEG_INFINITY,
    };
    let shown: Vec<&VolatilityDay> = days
        .iter()
        .filter(|day| day.time_ms >= from && day.dvol.is_some())
        .collect();
    let dvol = plot::bars_of(
        shown
            .iter()
            .filter_map(|day| Some((day.time_ms, day.dvol?))),
    );
    Lines {
        dvol: Shared::new(dvol),
        realized: Shared::new(shown.iter().map(|day| day.realized).collect()),
    }
}

/// A Volatility Board's session state.
pub(crate) struct BoardSession {
    pub(super) pick: Memo<OptionsPick>,
    pub(super) shows: Memo<Shows>,
    pub(super) feed: OptionsFeed,
    /// The history as it last came.
    pub(super) history: Memo<Option<Shared<VolatilityHistory>>>,
    /// Its plot, drawn while it shows.
    pub(super) plotted: SeriesPlot<Lines>,
    /// What is wrong with what shows, in a sentence; nothing while all is
    /// well.
    pub(super) trouble: Memo<Option<String>>,
}

impl BoardSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BoardSettings>,
    ) -> Self {
        let pick = computed(move || settings.with(|settings| settings.pick().clone()));
        let shows = computed(move || settings.with(BoardSettings::shows));
        let range = computed(move || settings.with(BoardSettings::range));
        let needs = computed(move || match shows.get() {
            Shows::Term => Some(false),
            Shows::Smile => Some(true),
            Shows::History => None,
        });
        let feed = OptionsFeed::follow_for(scope, ferris.clone(), pick, needs);

        // The coin, of a chain that may settle in something else
        // (`BTC_USDC`), where Deribit has an index of it.
        let coin = computed(move || {
            pick.with(|pick| {
                let coin = pick.underlying().split('_').next().unwrap_or_default();
                DVOL_COINS.into_iter().find(|covered| *covered == coin)
            })
        });
        let asked = computed(move || coin.get().filter(|_| shows.get() == Shows::History));
        let state = request::follow_some(scope, asked, move |coin| {
            ferris.queries().watch(ferris.volatility_query(coin))
        });
        let history = computed(move || request::data_of(state.get()).map(Shared));
        let standing = computed(move || {
            Standing::read_or_missing(
                state.get(),
                |history: &VolatilityHistory| history.credit.stale,
                |error| is_unserved(error).then_some(Standing::Missing),
            )
        });

        let none = Lines {
            dvol: Shared::new(Vec::new()),
            realized: Shared::new(Vec::new()),
        };
        let plotted = SeriesPlot::new(scope, Mode::Line, none, LOADING, move || {
            if shows.get() != Shows::History {
                return None;
            }
            let range = range.get();
            let lines = history.with(|history| {
                let days = history.as_ref().map_or(&[][..], |history| &history.0.days);
                lines_of(days, range)
            });
            let realized = lines.realized.0.clone();
            Some(Series {
                key: (coin.get(), range),
                bars: lines.dvol.0.clone(),
                mode: Mode::Line,
                baseline: None,
                room: Some(Rc::new(move |bars, ends| extent(&realized, bars, ends))),
                status: match (coin.get(), standing.get()) {
                    (None, _) => UNCOVERED,
                    (_, Standing::Missing) => UNSERVED,
                    (_, standing) => {
                        let shown = !lines.dvol.0.is_empty();
                        standing.said(shown, [LOADING, UNAVAILABLE, EMPTY])
                    }
                },
                readout: lines,
            })
        });

        let trouble = computed(move || match (shows.get(), coin.get()) {
            (Shows::History, Some(_)) => {
                standing.with(|standing| standing.warning(&WORDS, "volatility"))
            }
            (Shows::History, None) => None,
            _ => feed.warning(),
        });
        Self {
            pick,
            shows,
            feed,
            history,
            plotted,
            trouble,
        }
    }
}
