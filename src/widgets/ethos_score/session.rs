//! The Ethos Score's session ([`EthosScoreSession`]): the score history of
//! the person its settings name, the person, the series it plots, its
//! plot, and the search its picker asks Ethos's people with (the widget's
//! data, described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::settings::{EthosScoreSettings, Style};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            ethos::{
                LEVELS, MAX_SCORE, Markets, People, Person, Profile, SEARCH_MIN, ScoreHistory,
                ScorePoint, Span, level_of,
            },
        },
    },
    format,
    widgets::common::{
        Shared,
        ethos::{self, DEBOUNCE, NONE, Sign, Standing, level_label, score_text},
        plot::{Mode, Plot, Viewport},
    },
};

/// The slots a plot with nothing to draw yet looks at.
const UNFITTED: f64 = 100.0;

/// What the plot says in its middle while it has no point.
pub(super) const LOADING: &str = "Loading score history...";
pub(super) const UNAVAILABLE: &str = "Score history is unavailable.";
pub(super) const UNKNOWN: &str = "Ethos knows nobody under this userkey.";
pub(super) const EMPTY: &str = "Ethos has no score history for this person.";

/// What the plot says in its middle of a history that stands as
/// `standing`, with no point to plot; nothing once it has one.
pub(super) fn said(standing: &Standing, plotted: bool) -> &'static str {
    match standing {
        _ if plotted => "",
        Standing::Loading => LOADING,
        Standing::Failed(_) => UNAVAILABLE,
        Standing::Unknown => UNKNOWN,
        Standing::Ready | Standing::Stale | Standing::Behind(_) => EMPTY,
    }
}

/// What is plotted of `points`: a bar of one value a point, oldest first,
/// whole seconds apart at least.
pub(super) fn bars_of(points: &[ScorePoint]) -> Vec<Candle> {
    let mut bars: Vec<Candle> = Vec::with_capacity(points.len());
    for point in points {
        let bar = Candle {
            time: (point.time_ms / 1000.0).floor(),
            open: point.score,
            high: point.score,
            low: point.score,
            close: point.score,
            volume: None,
        };
        match bars.last_mut() {
            Some(last) if last.time >= bar.time => {
                *last = Candle {
                    time: last.time,
                    ..bar
                };
            }
            _ => bars.push(bar),
        }
    }
    bars
}

/// How `style` draws the series: green above its baseline, red below.
pub(super) fn mode_of(style: Style) -> Mode {
    match style {
        Style::Line => Mode::Signed,
        Style::Area => Mode::SignedArea,
    }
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
    /// The level it is in (`Distinguished`); nothing with no score.
    pub level: String,
    /// How many points it moved over the span plotted (`+154`).
    pub change: String,
    /// What colors [`Self::change`], by what shows of it.
    pub sign: Sign,
}

impl Readout {
    /// The readout of `bars`, the series plotted of `history`; dashes with
    /// neither a score nor a point.
    pub fn of(history: Option<&ScoreHistory>, bars: &[Candle]) -> Self {
        let now = history
            .and_then(|history| history.score)
            .or_else(|| bars.last().map(|bar| bar.close));
        let level = match (history.and_then(|history| history.level.as_deref()), now) {
            (Some(level), Some(_)) => level_label(level),
            (None, Some(score)) => level_label(level_of(score)),
            (_, None) => String::new(),
        };
        let change = match (bars.first(), bars.last()) {
            (Some(first), Some(last)) if bars.len() > 1 => signed_points(last.close - first.close),
            _ => NONE.to_owned(),
        };
        Self {
            score: now.map_or_else(|| NONE.to_owned(), score_text),
            level,
            sign: Sign::of(&change),
            change,
        }
    }
}

/// What the strip under the plot says of `person`: their handle, and the
/// reviews they received by what they said.
pub(super) fn person_line(person: &Person) -> String {
    let mut parts = Vec::new();
    if let Some(handle) = person.handle() {
        parts.push(handle);
    }
    parts.push(match person.reviews {
        Some(reviews) if reviews.positive + reviews.neutral + reviews.negative > 0 => format!(
            "Reviews {} positive, {} neutral, {} negative",
            format::grouped(reviews.positive as f64, 0),
            format::grouped(reviews.neutral as f64, 0),
            format::grouped(reviews.negative as f64, 0),
        ),
        _ => "No reviews".to_owned(),
    });
    parts.join(" · ")
}

/// One person the picker offers.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    /// What picking them charts.
    pub userkey: String,
    pub name: String,
    /// Their handle, beside their name.
    pub handle: String,
    pub score: Option<f64>,
}

impl Choice {
    /// `person` as a choice; `None` for one with no userkey to ask by.
    fn of(person: &Person) -> Option<Self> {
        Some(Self {
            userkey: person.userkey.clone()?,
            name: person.name.clone(),
            handle: person.handle().unwrap_or_default(),
            score: person.score,
        })
    }
}

/// What a search's answer offers: its people as Ethos ranks them.
pub(super) fn choices_of(found: &People) -> Vec<Choice> {
    found.people.iter().filter_map(Choice::of).collect()
}

/// What the picker offers before anything is typed: the people Ethos has
/// a market on, the most traded first, each once.
pub(super) fn market_choices(list: &Markets) -> Vec<Choice> {
    let mut choices: Vec<Choice> = Vec::new();
    for person in list
        .markets
        .iter()
        .filter_map(|market| market.subject.as_ref())
    {
        if let Some(choice) = Choice::of(person)
            && !choices.iter().any(|known| known.userkey == choice.userkey)
        {
            choices.push(choice);
        }
    }
    choices
}

/// What the picker lists.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Found {
    /// Nothing typed, and the people with a market not here yet.
    Waiting,
    /// Nothing typed: the people with a market ([`market_choices`]).
    Markets(Vec<Choice>),
    /// Too little typed for Ethos to search by.
    Short,
    /// Asked, not answered yet.
    Searching,
    Listed(Vec<Choice>),
    /// What was asked failed: what the picker says of it.
    Failed(String),
}

/// The picker's search, kept by the session so it is as it was left when
/// the widget's page shows again.
#[derive(Clone, Copy)]
pub(super) struct Search {
    /// Whether the picker is open: nothing is asked while it is not.
    pub open: Signal<bool>,
    /// What is typed.
    pub text: Signal<String>,
    /// What it lists for what is typed.
    pub found: Signal<Found>,
}

impl Search {
    /// A search that asks `ferris` for what is typed, once typing has
    /// stopped for [`DEBOUNCE`] and it is [`SEARCH_MIN`] characters at
    /// least, and lists the answer unless something else was typed
    /// meanwhile (what it listed before stays until then). One request
    /// per text, shared and kept by the query hub, so typing the same
    /// again asks nothing. With nothing typed it lists the people of the
    /// markets' list, asked for once unless the hub has it fresh.
    fn new(ferris: Ferris) -> Self {
        let (open, text) = (signal(false), signal(String::new()));
        let found = signal(Found::Waiting);
        let asked = Rc::new(Cell::new(0_u64));
        effect(move || {
            let wanted = text.with(|text| text.trim().to_owned());
            let turn = asked.get().wrapping_add(1);
            asked.set(turn);
            if !open.get() {
                return;
            }
            let (ferris, asked) = (ferris.clone(), asked.clone());
            if wanted.is_empty() {
                if !found.with_untracked(|found| matches!(found, Found::Markets(_))) {
                    found.try_set(Found::Waiting);
                }
                spawn(async move {
                    let answer = ferris.queries().get(ferris.ethos_markets_query()).await;
                    if asked.get() != turn {
                        return;
                    }
                    found.try_set(match answer {
                        Ok(list) => Found::Markets(market_choices(&list)),
                        Err(error) => Found::Failed(format!(
                            "Could not load the people with a market: {}",
                            error.message
                        )),
                    });
                });
                return;
            }
            if wanted.chars().count() < SEARCH_MIN {
                found.try_set(Found::Short);
                return;
            }
            // What was found last stays until the next answer.
            if !found.with_untracked(|found| matches!(found, Found::Listed(_))) {
                found.try_set(Found::Searching);
            }
            spawn(async move {
                timer(DEBOUNCE).await;
                if asked.get() != turn {
                    return;
                }
                let answer = ferris
                    .queries()
                    .get(ferris.ethos_people_query(&wanted))
                    .await;
                if asked.get() != turn {
                    return;
                }
                found.try_set(match answer {
                    Ok(people) => Found::Listed(choices_of(&people)),
                    Err(error) => Found::Failed(format!("Could not search: {}", error.message)),
                });
            });
        });
        Self { open, text, found }
    }
}

/// The series the plot last started over for, and how it stood then.
#[derive(Clone, PartialEq)]
struct Fitted {
    /// What was plotted: whose, and which span of it.
    series: (String, Span),
    /// How many points it had.
    points: usize,
    /// How many times the user had moved the viewport.
    moves: u64,
}

/// An Ethos Score's session state: its person and their score's history,
/// its plot, and what its view says of the span plotted (its watches live
/// in the effects `new` starts).
pub(crate) struct EthosScoreSession {
    /// The person as they last came, whatever came after.
    pub(super) profile: Memo<Option<Shared<Profile>>>,
    /// How the request for the person stands: unknown when Ethos has
    /// nobody under the userkey.
    pub(super) person: Memo<Standing>,
    /// How the score's history stands, or that Ethos knows nobody under
    /// the userkey.
    pub(super) standing: Memo<Standing>,
    /// Its plot. Where it looks starts over, on the whole span, when
    /// another series is plotted, and follows the span as it grows until
    /// the user moves it.
    pub(super) plot: Rc<Plot>,
    /// The score now and how far it moved, updated while it shows.
    pub(super) readout: Signal<Readout>,
    /// What the plot says in its middle while it has no point.
    pub(super) status: Signal<&'static str>,
    /// The picker's search.
    pub(super) search: Search,
}

impl EthosScoreSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<EthosScoreSettings>,
    ) -> Self {
        let user = computed(move || settings.with(|settings| settings.user().to_owned()));
        let series = computed(move || settings.with(|s| (s.user().to_owned(), s.span())));
        let person = {
            let ferris = ferris.clone();
            ethos::follow(scope, user, move |user| ferris.watch_ethos_user(user))
        };
        let feed = {
            let ferris = ferris.clone();
            ethos::follow(scope, series, move |(user, span)| {
                ferris.watch_ethos_score(user, *span)
            })
        };
        let profile = computed(move || {
            person
                .get()
                .and_then(|state| state.with(|state| state.data.clone()))
                .map(Shared)
        });
        let history = computed(move || {
            feed.get()
                .and_then(|state| state.with(|state| state.data.clone()))
                .map(Shared)
        });
        let person = ethos::standing_or_missing(
            person,
            |profile: &Profile| profile.stale,
            || Some(Standing::Unknown),
        );
        // The history's `404` is the person's when there is nobody under
        // the userkey, and Ethos's own when it lost a history it has: which
        // one is not known until the person's request answers.
        let standing = ethos::standing_or_missing(
            feed,
            |history: &ScoreHistory| history.stale,
            move || match person.get() {
                missing @ (Standing::Loading | Standing::Unknown) => Some(missing),
                _ => None,
            },
        );
        let picked =
            computed(move || settings.with(|settings| (settings.style(), settings.levels())));

        let plot = Plot::new(Mode::Signed, UNFITTED);
        let readout = signal(Readout::of(None, &[]));
        let status = signal(LOADING);
        let fitted: Rc<RefCell<Option<Fitted>>> = Rc::default();
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                // New data, another person or another span: the plot
                // draws again.
                {
                    let plot = plot.clone();
                    effect(move || {
                        history.with(|_| ());
                        standing.with(|_| ());
                        series.with(|_| ());
                        picked.get();
                        plot.mark();
                    });
                }
                let (drawn, fitted) = (plot.clone(), fitted.clone());
                plot.drive(move || {
                    let plot = &drawn;
                    let (style, levels) = picked.get_untracked();
                    let (history, standing) = untracked(|| (history.get(), standing.get()));
                    let history = history.as_ref().map(|history| &*history.0);
                    let bars = history.map_or_else(Vec::new, |history| bars_of(&history.points));
                    // Another series starts over on the whole of it; the
                    // same one grown is followed until the user looks
                    // elsewhere.
                    let series = series.get_untracked();
                    let refit = match &*fitted.borrow() {
                        None => true,
                        Some(last) => {
                            last.series != series
                                || (last.points != bars.len() && last.moves == plot.moves())
                        }
                    };
                    if refit {
                        *fitted.borrow_mut() = Some(Fitted {
                            series,
                            points: bars.len(),
                            moves: plot.moves(),
                        });
                        plot.viewport
                            .set(Viewport::showing(bars.len().max(2) as f64));
                    }
                    // With its levels marked, the plot makes room for the
                    // ones the scores that show are in.
                    let (held, scene) =
                        plot.frame_with(&bars, None, 0, mode_of(style), |first, end, _| {
                            let shown = bars.get(first..end.min(bars.len()))?;
                            let low = shown.iter().map(|bar| bar.close).reduce(f64::min)?;
                            let high = shown.iter().map(|bar| bar.close).reduce(f64::max)?;
                            levels.then(|| room_of(low, high))
                        });
                    // Green above what the span began at, red below.
                    let scene = scene.with_baseline(bars.first().map_or(0.0, |first| first.close));
                    batch(|| {
                        plot.show(held, scene);
                        readout.try_set(Readout::of(history, &bars));
                        status.try_set(said(&standing, !bars.is_empty()));
                    });
                });
            });
        }

        Self {
            profile,
            person,
            standing,
            plot,
            readout,
            status,
            search: Search::new(ferris),
        }
    }
}
