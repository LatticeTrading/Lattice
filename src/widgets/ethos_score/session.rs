//! The Ethos Score's session ([`EthosScoreSession`]): whom it charts
//! ([`Coin`]), their score's history, the person, the series it plots, its
//! plot, and the search its picker asks Ethos's people with (the widget's
//! data, described in the parent module).

use std::{collections::HashSet, rc::Rc};

use nsh_core::prelude::*;

use super::{
    coin::{self, Charted, Coin},
    settings::EthosScoreSettings,
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{
            Candle, Ferris,
            ethos::{
                LEVELS, MAX_SCORE, Markets as Listed, NOT_FOUND, People, Person, Profile, Role,
                SEARCH_MIN, ScoreHistory, ScorePoint, level_of,
            },
        },
    },
    format,
    widgets::common::{
        Shared,
        ethos::{level_label, score_text},
        figures::{NONE, Sign},
        plot::{self, Mode, Room, Series, SeriesPlot},
        request::{self, Standing},
        search_picker::{Found, Search},
    },
};

/// What the plot says in its middle while it has no point.
pub(super) const LOADING: &str = "Loading score history...";
pub(super) const UNAVAILABLE: &str = "Score history is unavailable.";
pub(super) const UNKNOWN: &str = "Ethos knows nobody under this userkey.";
pub(super) const EMPTY: &str = "Ethos has no score history for this person.";

/// What the plot says in its middle of a history that stands as
/// `standing`, with no point to plot; nothing once it has one.
pub(super) fn said(standing: &Standing, plotted: bool) -> &'static str {
    match standing {
        Standing::Missing if !plotted => UNKNOWN,
        _ => standing.said(plotted, [LOADING, UNAVAILABLE, EMPTY]),
    }
}

/// What is plotted of `points`: a bar of one value a point, oldest first,
/// whole seconds apart at least.
pub(super) fn bars_of(points: &[ScorePoint]) -> Vec<Candle> {
    plot::bars_of(points.iter().map(|point| (point.time_ms, point.score)))
}

/// The scores a plot of scores from `low` to `high` makes room for, so
/// the levels they are in show whole: from where the lowest one's level
/// begins to where the one after the highest one's does (the highest
/// score there is, for the last level).
pub(super) fn room_of(low: f64, high: f64) -> (f64, f64) {
    let floor = LEVELS
        .iter()
        .rev()
        .map(|(_, least)| *least)
        .find(|least| *least <= low)
        .unwrap_or(0.0);
    let ceiling = LEVELS
        .iter()
        .map(|(_, least)| *least)
        .find(|least| *least > high)
        .unwrap_or(MAX_SCORE);
    (floor, ceiling.max(high))
}

/// A move of `points` in a score as it is written, a gain saying so:
/// `+154`, `-25`, `0`.
pub(super) fn signed_points(points: f64) -> String {
    match format::grouped(points, 0) {
        written if points > 0.0 && written != "0" => format!("+{written}"),
        written => written,
    }
}

/// What the widget says of the span plotted, under its header.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Readout {
    /// The score now (`2,386`): what Ethos says it is, or the series' last
    /// point.
    pub score: String,
    /// The level it is in (`Distinguished`), or that nobody reviewed them;
    /// nothing with no score.
    pub level: String,
    /// How many points it moved over the span plotted (`+154`).
    pub change: String,
    /// What colors [`Self::change`], by what shows of it.
    pub sign: Sign,
}

/// What is known of whether anybody reviewed a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reviewed {
    /// Somebody did, or it cannot be told: a score's level is its level.
    Yes,
    /// Nobody did: Ethos starts everybody at 1,200 to 1,518, so the level
    /// says nothing of them.
    No,
    /// The person is on their way.
    Awaited,
}

impl Readout {
    /// The readout of `bars`, the series plotted of `history`, of a person
    /// who was `reviewed`; dashes with neither a score nor a point.
    pub fn of(history: Option<&ScoreHistory>, reviewed: Reviewed, bars: &[Candle]) -> Self {
        let now = history
            .and_then(|history| history.score)
            .or_else(|| bars.last().map(|bar| bar.close));
        let level = match (history.and_then(|history| history.level.as_deref()), now) {
            (_, None) => String::new(),
            _ if reviewed == Reviewed::Awaited => String::new(),
            _ if reviewed == Reviewed::No => "No reviews".to_owned(),
            (Some(level), Some(_)) => level_label(level),
            (None, Some(score)) => level_label(level_of(score)),
        };
        let moved = match (bars.first(), bars.last()) {
            (Some(first), Some(last)) if bars.len() > 1 => Some(last.close - first.close),
            _ => None,
        };
        Self {
            score: now.map_or_else(|| NONE.to_owned(), score_text),
            level,
            change: moved.map_or_else(|| NONE.to_owned(), signed_points),
            sign: moved.map_or(Sign::Flat, |points| Sign::of(points, 0)),
        }
    }
}

/// What the strip under the plot says of `person`: their handle, the
/// `others` of the coin the widget follows, and the reviews they received
/// by what they said.
pub(super) fn person_line(person: &Person, others: Vec<String>) -> String {
    let mut parts = Vec::new();
    if let Some(handle) = person.handle() {
        parts.push(handle);
    }
    parts.extend(others);
    match person.reviews {
        _ if person.is_unreviewed() => parts.push("No reviews".to_owned()),
        Some(reviews) => parts.push(format!(
            "Reviews {} positive, {} neutral, {} negative",
            format::grouped(reviews.positive as f64, 0),
            format::grouped(reviews.neutral as f64, 0),
            format::grouped(reviews.negative as f64, 0),
        )),
        // Ethos did not say.
        None => {}
    }
    parts.join(" · ")
}

/// One person the picker offers.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PersonChoice {
    /// What picking them charts.
    pub userkey: String,
    pub name: String,
    /// Their handle, beside their name.
    pub handle: String,
    pub score: Option<f64>,
    /// What they are to the coin the widget follows, and in words.
    pub role: Option<(Role, String)>,
}

impl PersonChoice {
    /// `person` as a choice; `None` for one with no userkey to ask by.
    pub(super) fn of(person: &Person) -> Option<Self> {
        Some(Self {
            userkey: person.userkey.clone()?,
            name: person.name.clone(),
            handle: person.handle().unwrap_or_default(),
            score: person.score,
            role: None,
        })
    }

    /// Whether `other` is the same person: Ethos knows one by several
    /// userkeys, and by one handle.
    fn is(&self, other: &Self) -> bool {
        self.userkey == other.userkey
            || (!self.handle.is_empty() && self.handle.eq_ignore_ascii_case(&other.handle))
    }
}

/// What the picker lists of what its search `found`, with the accounts of
/// the coin followed, `coins`: first of all before anything is typed, and
/// with their role wherever they are found.
pub(super) fn listed(coins: &[PersonChoice], found: &Found<PersonChoice>) -> Vec<PersonChoice> {
    let known = |choice: &PersonChoice| coins.iter().find(|coin| coin.is(choice));
    match found {
        Found::Listed(people) => people
            .iter()
            .map(|choice| known(choice).unwrap_or(choice).clone())
            .collect(),
        Found::Waiting | Found::Offered(_) | Found::Failed(_) => {
            let others = found.choices().into_iter();
            coins
                .iter()
                .cloned()
                .chain(others.filter(|choice| known(choice).is_none()))
                .collect()
        }
        Found::Short(_) | Found::Searching => Vec::new(),
    }
}

/// What a search's answer offers: its people as Ethos ranks them.
pub(super) fn choices_of(found: &People) -> Vec<PersonChoice> {
    found.people.iter().filter_map(PersonChoice::of).collect()
}

/// What the picker offers before anything is typed: the people Ethos has
/// a market on, the most traded first, each once.
pub(super) fn market_choices(list: &Listed) -> Vec<PersonChoice> {
    let mut known = HashSet::new();
    list.markets
        .iter()
        .filter_map(|market| market.subject.as_ref())
        .filter(|person| {
            person
                .userkey
                .as_deref()
                .is_some_and(|key| known.insert(key))
        })
        .filter_map(PersonChoice::of)
        .collect()
}

/// The picker's search: from [`SEARCH_MIN`] characters on, it asks
/// `ferris` for the people a text finds, one request per text, shared and
/// kept by the query hub, so typing the same again asks nothing. With
/// nothing typed it offers the people with a market ([`market_choices`]),
/// whose list is asked for once unless the hub has it fresh.
fn search(ferris: Ferris) -> Search<PersonChoice> {
    let asker = ferris.clone();
    Search::new(
        Some((SEARCH_MIN, "Type two characters or more.")),
        move || {
            let ferris = ferris.clone();
            async move {
                let list = ferris.queries().get(ferris.ethos_markets_query()).await;
                list.map(|list| market_choices(&list)).map_err(|error| {
                    format!("Could not load the people with a market: {}", error.message)
                })
            }
        },
        move |wanted| {
            let ferris = asker.clone();
            async move {
                let query = ferris.ethos_people_query(&wanted);
                let people = ferris.queries().get(query).await?;
                Ok(choices_of(&people))
            }
        },
    )
}

/// An Ethos Score's session state: its person and their score's history,
/// its plot, and what its view says of the span plotted (its watches live
/// in the effects `new` starts).
pub(crate) struct EthosScoreSession {
    /// The coin it follows, and whom it charts.
    pub(super) coin: Coin,
    /// The person as they last came, whatever came after.
    pub(super) profile: Memo<Option<Shared<Profile>>>,
    /// How the request for the person stands: unknown when Ethos has
    /// nobody under the userkey.
    pub(super) person: Memo<Standing>,
    /// How the score's history stands, or that Ethos knows nobody under
    /// the userkey.
    pub(super) standing: Memo<Standing>,
    /// Its plot of the span, with the score now and how far it moved.
    pub(super) plotted: SeriesPlot<Readout>,
    /// The picker's search.
    pub(super) search: Search<PersonChoice>,
    /// What the picker lists.
    pub(super) choices: Memo<Vec<PersonChoice>>,
}

impl EthosScoreSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<EthosScoreSettings>,
    ) -> Self {
        let coin = Coin::new(scope, &ferris, markets, settings);
        let charted = coin.charted;
        let user = computed(move || match charted.get() {
            Charted::Person(userkey) => Some(userkey),
            Charted::Nobody(_) => None,
        });
        let span = computed(move || settings.with(EthosScoreSettings::span));
        let series = computed(move || Some((user.get()?, span.get())));
        let person = {
            let ferris = ferris.clone();
            request::follow_some(scope, user, move |user: &String| {
                ferris.watch_ethos_user(user)
            })
        };
        let feed = {
            let ferris = ferris.clone();
            request::follow_some(scope, series, move |(user, span)| {
                ferris.watch_ethos_score(user, *span)
            })
        };
        let profile = computed(move || request::data_of(person.get()).map(Shared));
        let history = computed(move || request::data_of(feed.get()).map(Shared));
        // Ferris answers `404 NOT_FOUND` when Ethos has nobody under the
        // userkey.
        let person = computed(move || {
            Standing::read_or_missing(
                person.get(),
                |profile: &Profile| profile.stale,
                |error| (error.code == NOT_FOUND).then_some(Standing::Missing),
            )
        });
        // The history's `404` is the person's when there is nobody under
        // the userkey, and Ethos's own when it lost a history it has: which
        // one is not known until the person's request answers.
        let standing = computed(move || {
            Standing::read_or_missing(
                feed.get(),
                |history: &ScoreHistory| history.stale,
                |error| {
                    (error.code == NOT_FOUND)
                        .then(|| person.get())
                        .filter(|person| matches!(person, Standing::Loading | Standing::Missing))
                },
            )
        });
        let picked =
            computed(move || settings.with(|settings| (settings.style(), settings.levels())));

        // A person who failed to load is not known to have no review.
        let reviewed = computed(move || {
            profile.with(|profile| match profile {
                Some(profile) if profile.0.person.is_unreviewed() => Reviewed::No,
                None if person.with(|person| *person == Standing::Loading) => Reviewed::Awaited,
                _ => Reviewed::Yes,
            })
        });

        // New data, another person, another span or another style: the
        // series is made again.
        let initial = Readout::of(None, Reviewed::Awaited, &[]);
        let plotted = SeriesPlot::new(scope, Mode::Signed, initial, LOADING, move || {
            let (style, levels) = picked.get();
            let history = history.get();
            let history = history.as_ref().map(|history| &*history.0);
            let bars = history.map_or_else(Vec::new, |history| bars_of(&history.points));
            Some(Series {
                key: series.get(),
                mode: style.mode(),
                // Green above what the span began at, red below.
                baseline: bars.first().map(|first| first.close),
                // With its levels marked, the plot makes room for the ones
                // the scores that show are in.
                room: levels.then(|| Rc::new(|_, (low, high)| room_of(low, high)) as Room),
                readout: Readout::of(history, reviewed.get(), &bars),
                status: standing.with(|standing| said(standing, !bars.is_empty())),
                bars: Rc::new(bars),
            })
        });

        let search = search(ferris);
        let (found, accounts) = (search.found, coin.accounts);
        let choices = computed(move || {
            let coins = accounts.with(|accounts| {
                accounts
                    .as_ref()
                    .map_or_else(Vec::new, |accounts| coin::offered(&accounts.0.accounts))
            });
            found.with(|found| listed(&coins, found))
        });
        Self {
            coin,
            profile,
            person,
            standing,
            plotted,
            search,
            choices,
        }
    }
}
