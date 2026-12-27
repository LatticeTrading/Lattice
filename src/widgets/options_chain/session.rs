//! The Options Chain's session: the chain its settings name and the rows
//! its table shows of it, or its strikes' open interest (the widget's data, described in the parent
//! module).

use nsh_core::prelude::*;

use super::{
    board::Board,
    interest::Interest,
    settings::{OptionsChainSettings, Shows},
};
use crate::{
    data::{SessionScope, Shared, ferris::Ferris},
    widgets::common::options::{OptionsFeed, OptionsPick},
};

/// An Options Chain's session state.
pub(crate) struct OptionsChainSession {
    pub(super) feed: OptionsFeed,
    /// The chain the settings name.
    pub(super) pick: Memo<OptionsPick>,
    /// The table's rows, made while it shows.
    pub(super) board: Signal<Board>,
    /// The open interest view's strikes, made while it shows.
    pub(super) interest: Signal<Shared<Interest>>,
}

impl OptionsChainSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<OptionsChainSettings>,
    ) -> Self {
        let pick = computed(move || settings.with(|settings| settings.pick().clone()));
        let feed = OptionsFeed::follow(scope, ferris, pick, true);
        let board = signal(Board::default());
        let interest = signal(Shared::new(Interest::default()));
        scope.while_visible(move || {
            effect(move || {
                let made = feed.chain.with(|chain| {
                    let chain = chain.as_ref().map(|chain| &*chain.0);
                    settings.with(|settings| match settings.view() {
                        Shows::Table => {
                            let next = chain.map(|chain| Board::of(chain, settings));
                            (Some(next.unwrap_or_default()), None)
                        }
                        Shows::OpenInterest => {
                            let next = chain.map(|chain| Interest::of(chain, settings));
                            (None, Some(next.unwrap_or_default()))
                        }
                    })
                });
                if let Some(next) = made.0 {
                    board.set(next);
                }
                if let Some(next) = made.1
                    && interest.with_untracked(|interest| *interest.0 != next)
                {
                    interest.set(Shared::new(next));
                }
            });
        });
        Self {
            feed,
            pick,
            board,
            interest,
        }
    }
}
