//! The Options Chain's session: the chain its settings name and the rows
//! its table shows of it (the widget's data, described in the parent
//! module).

use nsh_core::prelude::*;

use super::{board::Board, settings::OptionsChainSettings};
use crate::{
    data::{SessionScope, ferris::Ferris},
    widgets::common::options::{OptionsFeed, OptionsPick},
};

/// An Options Chain's session state.
pub(crate) struct OptionsChainSession {
    pub(super) feed: OptionsFeed,
    /// The chain the settings name.
    pub(super) pick: Memo<OptionsPick>,
    /// The expiry that shows, made while the widget does.
    pub(super) board: Signal<Board>,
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
        scope.while_visible(move || {
            effect(move || {
                let next = feed.chain.with(|chain| {
                    let chain = chain.as_ref();
                    chain.map_or_else(Board::default, |chain| {
                        settings.with(|settings| Board::of(&chain.0, settings))
                    })
                });
                board.set(next);
            });
        });
        Self { feed, pick, board }
    }
}
