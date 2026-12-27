//! What the Events says of the exchanges themselves: whether each trades, and
//! which of its coins cannot be moved.

use std::rc::Rc;

use super::board::time_text;
use crate::{
    data::ferris::{
        events::Precision,
        exchange_status::{ExchangeStatus, ExchangeStatuses, Halted, Trading},
    },
    exchanges,
    shell::clock::ClockPrefs,
    theme::{self, Role},
};

/// What an exchange's state is called.
pub(super) fn state_text(trading: Trading) -> &'static str {
    match trading {
        Trading::Normal => "Normal",
        Trading::Limited => "Limited",
        Trading::Maintenance => "Maintenance",
        Trading::Unknown => "Unknown",
        Trading::Unpublished => "Not published",
    }
}

/// The color it is said in: only what is known has one.
pub(super) fn state_color(trading: Trading) -> Role {
    match trading {
        Trading::Normal => theme::SUCCESS,
        Trading::Limited => theme::WARNING,
        Trading::Maintenance => theme::DANGER,
        Trading::Unknown | Trading::Unpublished => theme::TEXT_FAINT,
    }
}

/// The exchanges in the order they show: those with a problem first, the
/// worst of them before the others, then by name.
pub(super) fn ordered(statuses: &ExchangeStatuses) -> Vec<Rc<ExchangeStatus>> {
    let mut ordered = statuses.0.clone();
    ordered.sort_by_cached_key(|status| {
        let place = match status.trading {
            Trading::Maintenance => 0,
            Trading::Limited => 1,
            Trading::Normal | Trading::Unknown | Trading::Unpublished => 2,
        };
        (
            place,
            exchanges::display_name(&status.exchange).to_lowercase(),
        )
    });
    ordered
}

/// How many of an exchange's coins cannot be moved; a dash where it does not
/// say.
pub(super) fn halted_text(status: &ExchangeStatus) -> String {
    match status.transfers.as_ref().map(|transfers| transfers.coins()) {
        None => "—".to_owned(),
        Some(0) => "none halted".to_owned(),
        Some(coins) => format!("{coins} halted"),
    }
}

/// What does not work of a coin.
pub(super) fn direction_text(halted: &Halted) -> &'static str {
    match (halted.deposit, halted.withdraw) {
        (false, true) => "No deposits",
        (true, false) => "No withdrawals",
        _ => "No deposits or withdrawals",
    }
}

/// What an exchange's row says on hover.
pub(super) fn status_says(status: &ExchangeStatus, prefs: ClockPrefs) -> String {
    let name = exchanges::display_name(&status.exchange);
    let time = |at: f64| time_text(at, Precision::Minute, prefs);
    let mut said = vec![match status.trading {
        Trading::Unpublished => {
            format!("{name} publishes no status: whether it trades is not known here.")
        }
        Trading::Unknown => format!("{name}'s status could not be read."),
        trading => {
            let since = status.since.map_or_else(
                || ", as it was when Ferris first asked".to_owned(),
                |since| format!(" since {}", time(since)),
            );
            format!("{name}: {}{since}.", state_text(trading).to_lowercase())
        }
    }];
    said.extend(status.message.clone());
    said.push(match &status.transfers {
        None => "Which coins cannot be moved it does not say.".to_owned(),
        Some(transfers) if transfers.halted.is_empty() => {
            "Every coin can be moved, by its word.".to_owned()
        }
        Some(transfers) => {
            let coins = transfers.coins();
            let s = if coins == 1 { "" } else { "s" };
            format!("{coins} coin{s} cannot be moved over some network. Press to see which.")
        }
    });
    if status.transfers.as_ref().is_some_and(|held| held.stale) {
        said.push("That is as it last was: it does not answer now.".to_owned());
    }
    let read = status
        .checked_at
        .map(|at| format!("Status read {}.", time(at)));
    let data = status
        .last_data_at
        .map(|at| format!("Market data last came {}.", time(at)));
    said.extend(read);
    said.extend(data);
    said.join("\n")
}

/// What the strip under the exchanges says.
pub(super) fn status_summary(statuses: &ExchangeStatuses) -> String {
    let count = |of: fn(Trading) -> bool| {
        let counted = statuses.0.iter().filter(|status| of(status.trading));
        counted.count()
    };
    let trouble = count(|trading| matches!(trading, Trading::Limited | Trading::Maintenance));
    let silent = count(|trading| trading == Trading::Unpublished);
    let mut said = format!("{} exchanges · {trouble} with a problem", statuses.0.len());
    if silent > 0 {
        let s = if silent == 1 { "es" } else { "" };
        said.push_str(&format!(" · {silent} publish{s} no status"));
    }
    said
}
