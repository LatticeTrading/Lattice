//! What the picked pair paid day by day ([`Record`]), added up from each
//! leg's settled rates by UTC day over the last thirty days that are over.
//!
//! A day counts only when all of its settlements are there: one a market was
//! listed in, or with a rate missing between two others, is not known, and
//! neither is the pair's day then. A market's rates are missing where two
//! settlements are further apart than those around them; an interval that an
//! exchange changed is not taken for that. Spot settles nothing: every day of
//! it is there, and pays nothing.

use std::{cell::RefCell, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{calc::Leg as PairLeg, slippage::Wanted};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Capabilities, Ferris, HistoryFeed, Metric, Past, Product, market_history::HistoryPoint,
        },
        net::QueryState,
    },
    exchanges,
};

/// The days a pair is looked back on.
pub(super) const DAYS: usize = 30;
/// A day, in seconds.
const DAY: f64 = 86_400.0;
/// How late a settlement may be said to be at its time, in seconds.
const LATE: f64 = 60.0;
/// How long before the first day its rates are asked for, in seconds: the
/// settlement before it says that the day is whole.
const BEFORE: f64 = 57_600.0;

/// What is known of a pair's days.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Record {
    /// A leg's settled rates are on their way.
    Loading,
    /// There are none, and why.
    Missing(String),
    Days {
        /// How many days are known, and how many of those paid.
        known: usize,
        positive: usize,
        /// The one that paid least: when it began (Unix seconds), and what it
        /// paid in percent of one leg.
        worst: (f64, f64),
    },
}

impl Record {
    /// What `short` was paid less what `long` paid, a day each.
    pub fn of(long: &[Option<f64>], short: &[Option<f64>], first: f64) -> Self {
        let days = long.iter().zip(short).enumerate();
        let days = days.filter_map(|(at, (long, short))| {
            Some((first + at as f64 * DAY, (*short)? - (*long)?))
        });
        let days: Vec<(f64, f64)> = days.collect();
        let Some(worst) = days.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1)) else {
            return Self::Missing("No day of the last 30 has all of its settled rates.".to_owned());
        };
        Self::Days {
            known: days.len(),
            positive: days.iter().filter(|(_, paid)| *paid > 0.0).count(),
            worst,
        }
    }
}

/// When the first of the [`DAYS`] days that were over by `now` began (both
/// Unix seconds).
pub(super) fn first_day(now: f64) -> f64 {
    ((now / DAY).floor() - DAYS as f64) * DAY
}

/// What a market settled on each of [`DAYS`] days from `first` on, in percent:
/// its `points` added up, oldest first. None for a day that is not whole.
pub(super) fn daily(points: &[HistoryPoint], first: f64) -> Vec<Option<f64>> {
    let mut days = vec![None; DAYS];
    let (Some(oldest), Some(newest)) = (points.first(), points.last()) else {
        return days;
    };
    let gaps: Vec<f64> = points
        .windows(2)
        .map(|pair| pair[1].time - pair[0].time)
        .collect();
    // The settlement after the last is due as long after it as it was itself.
    let through = newest.time + gaps.last().copied().unwrap_or(0.0);
    for (at, day) in days.iter_mut().enumerate() {
        let begins = first + at as f64 * DAY;
        if oldest.time <= begins + LATE && through >= begins + DAY - LATE {
            *day = Some(0.0);
        }
    }
    let day_of = |time: f64| ((time - first) / DAY).floor();
    for point in points {
        let at = day_of(point.time);
        if at < 0.0 {
            continue;
        }
        if let Some(day) = days.get_mut(at as usize) {
            // One that is no number leaves its day unknown.
            *day = day
                .filter(|_| point.values[0].is_finite())
                .map(|paid| paid + point.values[0]);
        }
    }
    for (at, gap) in gaps.iter().enumerate() {
        let beside = [at.checked_sub(1), at.checked_add(1)];
        let usual = beside
            .into_iter()
            .filter_map(|at| gaps.get(at?).copied())
            .fold(0.0, f64::max);
        if usual > 0.0 && *gap > 1.5 * usual {
            let from = day_of(points[at].time + usual).max(0.0) as usize;
            let to = day_of(points[at + 1].time - usual);
            if to >= 0.0 {
                let to = (to as usize).min(DAYS - 1);
                days.iter_mut()
                    .take(to + 1)
                    .skip(from)
                    .for_each(|day| *day = None);
            }
        }
    }
    days
}

/// What a leg's days are read from: its market's settled rates, or nothing
/// for a spot market.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Settles {
    Rates(Wanted),
    Nothing,
}

impl Settles {
    pub fn of(leg: &PairLeg) -> Self {
        if leg.is_spot() {
            Self::Nothing
        } else {
            Self::Rates(leg.wanted())
        }
    }
}

/// One leg's settled rates: what is asked for, or why nothing is.
enum Leg {
    Feed(HistoryFeed),
    Nothing,
    Says(Record),
}

/// The settled rates of the picked pair's legs, held as long as the session.
pub(super) struct Records {
    legs: RefCell<Vec<Leg>>,
    /// Counts what came.
    came: Signal<u64>,
}

impl Records {
    /// Follows both legs `picked` names, the long one first, under `session`.
    pub fn follow(
        session: SessionScope,
        ferris: Ferris,
        found: ReadSignal<QueryState<Capabilities>>,
        picked: Memo<Option<[Settles; 2]>>,
    ) -> Rc<Self> {
        let records = Rc::new(Self {
            legs: RefCell::default(),
            came: signal(0),
        });
        let followed = records.clone();
        effect(move || {
            let legs = picked.get().into_iter().flatten();
            let capabilities = found.get();
            untracked(|| {
                let next = legs.map(|leg| followed.leg(&ferris, &capabilities, &leg));
                let next: Vec<Leg> = session.run(|| next.collect());
                // What the new ones share with the last goes on.
                let last = followed.legs.replace(next);
                drop(last);
                followed.came.update(|came| *came += 1);
            });
        });
        records
    }

    fn leg(&self, ferris: &Ferris, found: &QueryState<Capabilities>, of: &Settles) -> Leg {
        let Settles::Rates(of) = of else {
            return Leg::Nothing;
        };
        let name = exchanges::display_name(&of.exchange);
        let Some(capabilities) = &found.data else {
            return Leg::Says(Record::Loading);
        };
        match capabilities.history(&of.exchange, Metric::Funding, Product::Perp, None) {
            // They may be the last run's, of a server that had less.
            Err(_) if found.fetching => Leg::Says(Record::Loading),
            Err(why) => Leg::Says(Record::Missing(format!("{name}: {why}."))),
            Ok(interval) => {
                let came = self.came;
                let feed = ferris.market_history(
                    &of.exchange,
                    &of.market_id,
                    Metric::Funding,
                    interval,
                    move || {
                        came.try_set(came.get_untracked().wrapping_add(1));
                    },
                );
                feed.want_older(first_day(unix_ms() / 1_000.0) - BEFORE);
                Leg::Feed(feed)
            }
        }
    }

    /// Keeps the newest settlements coming, or no more.
    pub fn show(&self, shown: bool) {
        for leg in self.legs.borrow().iter() {
            if let Leg::Feed(feed) = leg {
                feed.follow(shown);
            }
        }
    }

    /// What the pair paid by day, as far as it came (tracked).
    pub fn read(&self) -> Record {
        self.came.get();
        let first = first_day(unix_ms() / 1_000.0);
        let mut days = Vec::with_capacity(2);
        for leg in self.legs.borrow().iter() {
            match leg {
                Leg::Says(record) => return record.clone(),
                Leg::Nothing => days.push(vec![Some(0.0); DAYS]),
                Leg::Feed(feed) => match feed.past() {
                    Past::Loading => return Record::Loading,
                    Past::Failed => {
                        return Record::Missing(
                            "The settled rates could not be read yet.".to_owned(),
                        );
                    }
                    Past::Refused(why) => return Record::Missing(why.to_string()),
                    Past::Here(history) => {
                        let oldest = history.points.first().map(|point| point.time);
                        let back = oldest.is_some_and(|oldest| oldest <= first);
                        if !back && history.start.is_none() && oldest.is_some() {
                            return Record::Loading;
                        }
                        days.push(daily(&history.points, first));
                    }
                },
            }
        }
        match days.as_slice() {
            [long, short] => Record::of(long, short, first),
            _ => Record::Loading,
        }
    }
}
