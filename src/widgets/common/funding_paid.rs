//! What perpetuals have paid in funding, for the widgets that show it (the
//! Funding Rates, the Funding Arb Finder, the Funding Heatmap): the summaries of the exchanges
//! wanted, watched while something shows them ([`follow_summaries`]), what one
//! says of a market ([`told`]), and in words why it says nothing ([`lacking`],
//! [`unread`]).

use nsh_core::prelude::*;

use super::Keyed;
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            funding_history::{FundingSummary, Settled},
        },
        net::{ApiError, QueryState, Watch},
    },
    exchanges, format,
};

/// An exchange's funding summary as asked for.
pub(crate) type Summary = QueryState<FundingSummary>;

/// The summaries watched, by exchange.
pub(crate) type Summaries = Signal<Vec<(String, ReadSignal<Summary>)>>;

/// Watches what the perpetuals of each of `exchanges` have paid while it
/// `shows`: one request per exchange, shared with whatever else asks.
pub(crate) fn follow_summaries(
    session: SessionScope,
    ferris: Ferris,
    shows: Memo<bool>,
    exchanges: Memo<Vec<String>>,
) -> Summaries {
    let watches = Keyed::<String, Watch<FundingSummary>>::default();
    let summaries = signal(Vec::new());
    effect(move || {
        let wanted = if shows.get() {
            exchanges.get()
        } else {
            Vec::new()
        };
        untracked(|| {
            watches.follow(
                wanted
                    .into_iter()
                    .map(|exchange| (exchange.clone(), exchange)),
                |_, _| true,
                |exchange| {
                    let query = ferris.funding_summary_query(exchange);
                    session.run(|| ferris.queries().watch(query))
                },
            );
            summaries.set(watches.with(|held| {
                let state = |(exchange, watch): &(String, Watch<FundingSummary>)| {
                    (exchange.clone(), watch.state())
                };
                held.iter().map(state).collect()
            }));
        });
    });
    summaries
}

/// `summaries` as they are (tracked).
pub(crate) fn summaries_now(summaries: Summaries) -> Vec<(String, Summary)> {
    let read = |(exchange, state): &(String, ReadSignal<Summary>)| (exchange.clone(), state.get());
    summaries.with(|summaries| summaries.iter().map(read).collect())
}

/// What a summary says of one market.
pub(crate) struct Told<'a> {
    pub settled: &'a Settled,
    /// What is to be known of its figures, each sentence after a space.
    pub note: String,
    /// What is to be said beside a figure there is none of, likewise.
    pub fetching: &'static str,
}

/// What `summary`, `exchange`'s, says of its market `id`; else why nothing.
pub(crate) fn told<'a>(
    exchange: &str,
    id: &str,
    summary: Option<&'a Summary>,
) -> Result<Told<'a>, String> {
    let Some(state) = summary.filter(|state| !state.is_loading()) else {
        return Err("The settled rates are loading.".to_owned());
    };
    let Some(summary) = &state.data else {
        let error = state.error.as_ref();
        return Err(error.map_or_else(String::new, |error| unread("funding history", error)));
    };
    let fetching = if summary.complete {
        ""
    } else {
        " The past is still being fetched."
    };
    let Some(settled) = summary.markets.get(id) else {
        return Err(format!(
            "There are no settled rates of this market.{fetching}"
        ));
    };
    let mut note = String::new();
    if summary.sampled {
        let exchange = exchanges::display_name(exchange);
        note.push_str(&format!(
            " {exchange} publishes no past rates: these are the ones seen nearest each settlement."
        ));
    }
    if summary.stale || state.error.is_some() {
        note.push_str(" The latest refresh failed: this is from before it.");
    }
    Ok(Told {
        settled,
        note,
        fetching,
    })
}

/// Why there is no `what`: a Ferris that does not serve it yet says 404
/// and nothing else.
pub(crate) fn unread(what: &str, error: &ApiError) -> String {
    if error.status == Some(404) {
        format!("This server does not serve {what} yet.")
    } else {
        format!("The {what} could not be read: {}", error.message)
    }
}

/// Why `settled` has no figure over `days` days.
pub(crate) fn lacking(settled: &Settled, days: u32, now: f64) -> String {
    const DAY: f64 = 86_400_000.0;
    match settled.first_ms {
        Some(first) if now - first < f64::from(days) * DAY => {
            let since = format::iso_time(Some(first));
            let since = since.get(..10).unwrap_or(&since);
            format!("Settled rates go back to {since} only: this needs {days} days of them.")
        }
        Some(_) => format!("A settled rate of the last {days} days is missing."),
        None => "There are no settled rates of this market.".to_owned(),
    }
}
