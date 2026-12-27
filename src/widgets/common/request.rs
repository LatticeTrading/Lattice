//! A request a widget watches through Ferris, as the widgets that show an
//! outside source's data keep it and say how it stands (DefiLlama's,
//! Ethos Network's, the Fear & Greed Index, Bitcoin's network):
//!
//! - a watch that follows the widget's settings ([`follow`]), or lasts only
//!   while they show what it is for ([`follow_while`]), the state of
//!   the one watched now ([`State`]) and what it last got ([`data_of`]);
//! - how the request stands ([`Standing`]): what the widget says in its
//!   middle with nothing to show ([`Standing::said`]) and what its strip
//!   warns of ([`Standing::warning`], [`warnings`]), in the words its
//!   source's widgets share ([`Words`]);
//! - whether the server has what was asked for at all ([`unserved`]), and
//!   when Ferris got what shows ([`as_of`]).
//!
//! A request that never changes is watched with `scope.run(..)` and its
//! watch held by the session; only one a setting names is followed.

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use crate::{
    data::{
        SessionScope,
        ferris::Credit,
        net::{ApiError, QueryState, Watch},
    },
    shell::clock::{self, ClockPrefs},
};

/// The state of a watched request, once there is a watch.
pub(crate) type State<T> = Option<ReadSignal<QueryState<T>>>;

/// Watches what `key` names, under `scope`'s session: another key's
/// request is watched before the last one is let go, so what they share
/// stays cached, and the watch lives as long as the widget is in the
/// workspace. Gives the state of the one watched now.
pub(crate) fn follow<K, T>(
    scope: SessionScope,
    key: Memo<K>,
    watch: impl Fn(&K) -> Watch<T> + 'static,
) -> Signal<State<T>>
where
    K: Clone + PartialEq + 'static,
    T: 'static,
{
    let feed = signal(None::<ReadSignal<QueryState<T>>>);
    let held: RefCell<Option<Watch<T>>> = RefCell::new(None);
    effect(move || {
        let key = key.get();
        untracked(|| {
            let next = scope.run(|| watch(&key));
            feed.set(Some(next.state()));
            *held.borrow_mut() = Some(next);
        });
    });
    feed
}

/// Watches what `watch` does under `scope`'s session only while `shown`:
/// otherwise there is no watch, so it is neither asked for nor warned of.
/// Gives the state of the watch while there is one.
pub(crate) fn follow_while<T: 'static>(
    scope: SessionScope,
    shown: Memo<bool>,
    watch: impl Fn() -> Watch<T> + 'static,
) -> Signal<State<T>> {
    let key = computed(move || shown.get().then_some(()));
    follow_some(scope, key, move |()| watch())
}

/// [`follow`] of what `key` names while it names something: otherwise there
/// is no watch, as in [`follow_while`].
pub(crate) fn follow_some<K, T>(
    scope: SessionScope,
    key: Memo<Option<K>>,
    watch: impl Fn(&K) -> Watch<T> + 'static,
) -> Signal<State<T>>
where
    K: Clone + PartialEq + 'static,
    T: 'static,
{
    let feed: Signal<State<T>> = signal(None);
    let held: RefCell<Option<Watch<T>>> = RefCell::new(None);
    effect(move || {
        let key = key.get();
        untracked(|| {
            // Under the session, not this run of the effect.
            let next = key.map(|key| scope.run(|| watch(&key)));
            feed.set(next.as_ref().map(Watch::state));
            *held.borrow_mut() = next;
        });
    });
    feed
}

/// What `state` last got, whatever came after (tracked).
pub(crate) fn data_of<T: 'static>(state: State<T>) -> Option<Rc<T>> {
    state.and_then(|state| state.with(|state| state.data.clone()))
}

/// Whether `error` says that the server does not have what was asked for at
/// all: it is older than the route, or the part behind it is switched off
/// there.
pub(crate) fn unserved(error: &ApiError) -> bool {
    error.status == Some(404) || error.code == "SOURCE_OFF"
}

/// How a watched request stands: what a widget says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Asked for, not answered yet.
    Loading,
    /// As Ferris last got it from its source.
    Ready,
    /// Ferris's last good copy: its source did not answer it.
    Stale,
    /// Shown as it last came: the latest request failed, with this.
    Behind(String),
    /// Nothing to show: the request failed, with this.
    Failed(String),
    /// Nothing to show: its source has nothing under what was asked for (a
    /// slug DefiLlama does not list, a userkey nobody has on Ethos). Only
    /// a request whose widget reads a failure so stands so
    /// ([`Self::read_or_missing`]).
    Missing,
}

impl Standing {
    /// How a request stands whose data, when it has any, says whether it
    /// is `stale`, and whose latest fetch gave `error`.
    pub fn of(stale: Option<bool>, error: Option<&ApiError>) -> Self {
        match (stale, error) {
            (None, None) => Self::Loading,
            (None, Some(error)) => Self::Failed(error.message.clone()),
            (Some(_), Some(error)) => Self::Behind(error.message.clone()),
            (Some(true), None) => Self::Stale,
            (Some(false), None) => Self::Ready,
        }
    }

    /// How `state` stands (tracked), its data saying whether it is stale
    /// through `stale`; loading while there is no watch.
    pub fn read<T: 'static>(state: State<T>, stale: fn(&T) -> bool) -> Self {
        Self::read_or_missing(state, stale, |_| None)
    }

    /// [`Self::read`] for a request that may name what its source does
    /// not have, which Ferris answers `404` with a code of the source's:
    /// a failure before any data came stands as `missing` says of it, and
    /// as a failure when that says nothing.
    pub fn read_or_missing<T: 'static>(
        state: State<T>,
        stale: fn(&T) -> bool,
        missing: impl FnOnce(&ApiError) -> Option<Self>,
    ) -> Self {
        let Some(state) = state else {
            return Self::Loading;
        };
        state.with(|state| {
            let (stale, error) = (state.data.as_deref().map(stale), state.error.as_ref());
            match (stale, error) {
                (None, Some(error)) => missing(error),
                _ => None,
            }
            .unwrap_or_else(|| Self::of(stale, error))
        })
    }

    /// Whether there is data to show.
    pub fn has_data(&self) -> bool {
        matches!(self, Self::Ready | Self::Stale | Self::Behind(_))
    }

    /// What a widget says in its middle with nothing to show, one of
    /// `[loading, unavailable, empty]`; nothing once it shows something.
    /// A widget whose source may not have what was asked for says that
    /// itself: here it is unavailable.
    pub fn said(&self, shown: bool, says: [&'static str; 3]) -> &'static str {
        let [loading, unavailable, empty] = says;
        match self {
            _ if shown => "",
            Self::Loading => loading,
            Self::Failed(_) | Self::Missing => unavailable,
            Self::Ready | Self::Stale | Self::Behind(_) => empty,
        }
    }

    /// What the strip over a widget warns of about `what` (`fee rates`,
    /// `TVL`), in its source's `words`; nothing while all is well. The
    /// source not answering is a hint that what shows is Ferris's last
    /// copy; a failure says why.
    pub fn warning(&self, words: &Words, what: &str) -> Option<String> {
        let Words { source, last, kept } = words;
        match self {
            Self::Loading | Self::Ready | Self::Missing => None,
            Self::Stale => Some(format!(
                "{source} is not answering: {last} {what} Lattice's backend has."
            )),
            Self::Behind(error) => Some(format!("Could not refresh the {what} ({error}): {kept}.")),
            Self::Failed(error) => Some(format!("Could not load the {what}: {error}")),
        }
    }
}

/// The words the widgets of one source warn of its requests in
/// ([`Standing::warning`]): the source's name, and the two turns of phrase
/// its widgets have of their own.
pub(crate) struct Words<'a> {
    /// What the source is called: `DefiLlama`.
    pub source: &'a str,
    /// What says that Ferris's last copy shows, up to what it is of:
    /// `this is the last` (TVL Lattice's backend has).
    pub last: &'static str,
    /// What says that what came before a failed refresh still shows:
    /// `showing it as it last came`.
    pub kept: &'static str,
}

impl<'a> Words<'a> {
    /// The words about `source` for a request named as one thing (`TVL`,
    /// `list`, `index`).
    pub const fn about(source: &'a str) -> Self {
        Self {
            source,
            last: "this is the last",
            kept: "showing it as it last came",
        }
    }
}

/// The warnings of several requests in one, in their source's `words`;
/// nothing while all are well. The ones Ferris serves its last copy of
/// are said together (`the last fee rates and mempool`), the rest each on
/// its own.
pub(crate) fn warnings(words: &Words, parts: &[(&Standing, &str)]) -> Option<String> {
    let stale: Vec<&str> = parts
        .iter()
        .filter(|(standing, _)| **standing == Standing::Stale)
        .map(|(_, what)| *what)
        .collect();
    let together = match stale.as_slice() {
        [] => None,
        [one] => Standing::Stale.warning(words, one),
        [first @ .., last] => {
            Standing::Stale.warning(words, &format!("{} and {last}", first.join(", ")))
        }
    };
    let said: Vec<String> = together
        .into_iter()
        .chain(
            parts
                .iter()
                .filter(|(standing, _)| **standing != Standing::Stale)
                .filter_map(|(standing, what)| standing.warning(words, what)),
        )
        .collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// Whether `error` says that the server does not have a route: it is older
/// than it, or the route's source is switched off there.
pub(crate) fn unserved(error: &ApiError) -> bool {
    error.status == Some(404) || error.code == "SOURCE_OFF"
}

/// When Ferris got a reply from its source, on the clock `prefs` set:
/// `as of Dec 20 09:32`; nothing for a reply that does not say.
pub(crate) fn as_of(credit: &Credit, prefs: ClockPrefs) -> Option<String> {
    let fetched = credit.fetched_at_ms?;
    let at = clock::format_day_time((fetched / 1000.0).floor() as i64, prefs);
    Some(format!("as of {at}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_says_when_ferris_got_it() {
        let utc = ClockPrefs::default();
        let dated = Credit {
            fetched_at_ms: Some(1_797_759_126_700.0),
            ..Credit::default()
        };
        assert_eq!(as_of(&dated, utc).unwrap(), "as of Dec 20 09:32");
        assert_eq!(as_of(&Credit::default(), utc), None);
    }

    #[test]
    fn a_request_stands_as_its_data_and_its_error_say() {
        let failure = ApiError::network("offline");
        assert_eq!(Standing::of(None, None), Standing::Loading);
        assert_eq!(Standing::of(Some(false), None), Standing::Ready);
        assert_eq!(Standing::of(Some(true), None), Standing::Stale);
        assert_eq!(
            Standing::of(Some(false), Some(&failure)),
            Standing::Behind("offline".to_owned())
        );
        assert_eq!(
            Standing::of(None, Some(&failure)),
            Standing::Failed("offline".to_owned())
        );
        // What a source does not have is a failure until a widget reads
        // it otherwise.
        let missing = ApiError::api(Some(404), "NOT_FOUND", "not found");
        assert_eq!(
            Standing::of(None, Some(&missing)),
            Standing::Failed("not found".to_owned())
        );
        assert!(Standing::Stale.has_data() && Standing::Behind(String::new()).has_data());
        assert!(!Standing::Missing.has_data() && !Standing::Failed(String::new()).has_data());

        let says = ["loading", "unavailable", "empty"];
        assert_eq!(Standing::Loading.said(false, says), "loading");
        assert_eq!(
            Standing::Failed(String::new()).said(false, says),
            "unavailable"
        );
        assert_eq!(Standing::Missing.said(false, says), "unavailable");
        assert_eq!(Standing::Ready.said(false, says), "empty");
        assert_eq!(Standing::Stale.said(true, says), "");
    }

    #[test]
    fn only_what_is_wrong_warns_in_its_sources_words() {
        let words = Words::about("DefiLlama");
        for quiet in [Standing::Loading, Standing::Ready, Standing::Missing] {
            assert_eq!(quiet.warning(&words, "TVL"), None);
        }
        assert_eq!(
            Standing::Stale.warning(&words, "TVL").unwrap(),
            "DefiLlama is not answering: this is the last TVL Lattice's backend has."
        );
        let behind = Standing::Behind("offline".to_owned());
        assert_eq!(
            behind.warning(&words, "list").unwrap(),
            "Could not refresh the list (offline): showing it as it last came."
        );
        assert_eq!(
            Standing::Failed("offline".to_owned())
                .warning(&words, "index")
                .unwrap(),
            "Could not load the index: offline"
        );

        // Several requests: the stale ones are said together.
        assert_eq!(
            warnings(
                &words,
                &[(&Standing::Ready, "TVL"), (&Standing::Loading, "list")]
            ),
            None
        );
        assert_eq!(
            warnings(
                &words,
                &[(&Standing::Stale, "TVL"), (&Standing::Stale, "list")]
            )
            .unwrap(),
            "DefiLlama is not answering: this is the last TVL and list Lattice's backend has."
        );
        let three = [
            (&Standing::Stale, "TVL"),
            (&Standing::Stale, "list"),
            (&Standing::Stale, "index"),
        ];
        assert!(
            warnings(&words, &three)
                .unwrap()
                .contains("the last TVL, list and index Lattice's")
        );
        assert_eq!(
            warnings(&words, &[(&Standing::Stale, "TVL"), (&behind, "list")]).unwrap(),
            "DefiLlama is not answering: this is the last TVL Lattice's backend has. Could not \
             refresh the list (offline): showing it as it last came."
        );
    }
}
