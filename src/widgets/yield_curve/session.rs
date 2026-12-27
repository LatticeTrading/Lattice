//! The Yield Curve's session: its watch, how it stands and the curves its
//! view draws (the widget's data, described in the parent module).

use nsh_core::prelude::*;

use super::{
    curve::{Curves, ids},
    settings::YieldCurveSettings,
};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{Ferris, series::LatestSeries},
        net::Watch,
    },
    widgets::common::{
        latest::{self, Since},
        request::{self, Standing, Words},
    },
};

pub(super) const LOADING: &str = "Loading yields…";
/// What is said with a server from before it had them.
pub(super) const UNSERVED: &str = "Lattice's server does not have Treasury yields yet.";
const FAILED: &str = "No yields to show.";
/// What is said of a reply without one.
const NONE_CAME: &str = "The US Treasury's yields are not available right now.";
/// The words its request is warned of in.
pub(super) const WORDS: Words = Words {
    source: "The US Treasury",
    last: "these are the last",
    kept: "showing them as they last came",
};

/// A Yield Curve's session state.
pub(crate) struct YieldCurveSession {
    /// Held so the yields stay asked for while the widget is in the
    /// workspace.
    _watch: Watch<Vec<LatestSeries>>,
    /// The yields as they last came.
    pub(super) latest: Memo<Option<Shared<Vec<LatestSeries>>>>,
    pub(super) standing: Memo<Standing>,
    /// What the plot says while there is no curve on it.
    pub(super) status: Memo<SharedString>,
    /// The curves, made again while the widget shows.
    pub(super) curves: Signal<Curves>,
}

impl YieldCurveSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: &Ferris,
        settings: Signal<YieldCurveSettings>,
    ) -> Self {
        let ids = ids();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let query = ferris.series_latest_query(&ids, &Since::DAYS);
        let watch = scope.run(|| ferris.queries().watch(query));
        let state = watch.state();
        let latest = computed(move || request::data_of(Some(state)).map(Shared));
        let standing = computed(move || latest::standing(Some(state)));

        let curves = signal(Curves::default());
        scope.while_visible(move || {
            effect(move || {
                let (since, real) = settings.with(|settings| (settings.compare(), settings.real()));
                let next = latest.with(|latest| {
                    let latest = latest.as_ref().map(|latest| latest.0.as_slice());
                    Curves::of(latest.unwrap_or_default(), since, real)
                });
                if curves.with_untracked(|curves| *curves != next) {
                    curves.set(next);
                }
            });
        });
        let status = computed(move || {
            let said = match standing.get() {
                Standing::Missing => UNSERVED,
                standing => standing.said(false, [LOADING, FAILED, NONE_CAME]),
            };
            said.into()
        });
        Self {
            _watch: watch,
            latest,
            standing,
            status,
            curves,
        }
    }
}
