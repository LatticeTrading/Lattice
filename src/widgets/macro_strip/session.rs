//! The Macro Strip's session: its watch, how it stands, its series' newest
//! values and the picker's search (the widget's data, described in the
//! parent module).

use nsh_core::prelude::*;

use super::settings::{DEFAULTS, MacroStripSettings};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Ferris,
            series::{LatestSeries, SeriesFilter, SeriesInfo, is_unserved},
        },
        net::ApiError,
    },
    widgets::common::{
        latest::{self, Since, find},
        request::{self, Standing, Words},
        search_picker::Search,
    },
};

/// What is said with a server from before it had any series.
pub(super) const UNSERVED: &str = "Lattice's server does not have these series yet.";
/// The words its request is warned of in.
pub(super) const WORDS: Words = Words {
    source: "Lattice's server",
    last: "these are the last",
    kept: "showing them as they last came",
};
/// How many series the picker lists: every one there is with nothing
/// typed, which is all but the thousands of single protocols.
const LISTED: u32 = 500;

/// A Macro Strip's session state (its watch lives in the effect `new`
/// starts).
pub(crate) struct MacroStripSession {
    /// Its series' newest values as they last came. Those of the cells that
    /// stay are kept while one is added or taken out.
    pub(super) latest: Signal<Shared<Vec<LatestSeries>>>,
    pub(super) standing: Memo<Standing>,
    /// The search of the picker that adds a series.
    pub(super) search: Search<SeriesInfo>,
}

impl MacroStripSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: &Ferris,
        settings: Signal<MacroStripSettings>,
    ) -> Self {
        // In one order, so that moving a cell asks nothing.
        let ids = computed(move || {
            let mut ids = settings.with(MacroStripSettings::cells);
            ids.sort_unstable();
            ids
        });
        let state = {
            let ferris = ferris.clone();
            request::follow(scope, ids, move |ids: &Vec<String>| {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                ferris
                    .queries()
                    .watch(ferris.series_latest_query(&ids, &Since::DAYS))
            })
        };
        let latest = signal(Shared(Default::default()));
        effect(move || {
            if let Some(series) = request::data_of(state.get()) {
                latest.set(Shared(series));
            }
        });
        Self {
            latest,
            standing: computed(move || latest::standing(state.get())),
            search: search(ferris.clone()),
        }
    }
}

/// What the cell of the series `id` is called: its short name if it is one
/// of the nine, its own, or its id until that is known.
pub(super) fn name_of(latest: &[LatestSeries], id: &str) -> String {
    let short = DEFAULTS.iter().find(|(known, _)| *known == id);
    let own = || find(latest, id)?.name.clone();
    short
        .map(|(_, name)| (*name).to_owned())
        .or_else(|| own().filter(|name| !name.is_empty()))
        .unwrap_or_else(|| id.to_owned())
}

/// The picker's search of the catalog, all of it with nothing typed.
fn search(ferris: Ferris) -> Search<SeriesInfo> {
    let ask = move |search: Option<String>| {
        let ferris = ferris.clone();
        async move {
            let query = ferris.series_catalog_query(&SeriesFilter {
                search,
                limit: Some(LISTED),
                ..SeriesFilter::default()
            });
            let found = ferris.queries().get(query).await?;
            Ok::<_, ApiError>(found.series.clone())
        }
    };
    let every = ask.clone();
    Search::new(
        None,
        move || {
            let asked = every(None);
            async move {
                asked.await.map_err(|error| {
                    if is_unserved(&error) {
                        UNSERVED.to_owned()
                    } else {
                        format!("Could not load the series: {}", error.message)
                    }
                })
            }
        },
        move |wanted| ask(Some(wanted)),
    )
}
