//! What the matrix's buttons and its settings panel do to the markets
//! compared ([`Controls`]): add one, change one, take one out, and the
//! market picker they open for it.
//!
//! The matrix and the settings panel each have their own (a picker opened
//! from one closes with it), and both say why a change was not made in the
//! widget's own strip (the session's [`refusal`]).
//!
//! [`refusal`]: super::session::CorrelationSession::refusal

use nsh_core::prelude::*;

use super::{
    session::CorrelationSession,
    settings::{CorrelationSettings, MAX_MARKETS, Refused},
};
use crate::{
    data::ferris::{Channel, MarketKey, MarketSelection, Operation, Requirement},
    widgets::{TabContext, common::MarketPicker},
};

/// What the market picker is open for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Picking {
    /// A market to add.
    Add,
    /// A market to put in place of the one this names.
    Change(MarketKey),
}

/// The markets' controls of one view of the widget.
#[derive(Clone)]
pub(super) struct Controls {
    pub(super) tab: TabContext<CorrelationSettings>,
    /// What this view's market picker is open for, if it is open.
    pub picking: Signal<Option<Picking>>,
    refusal: Signal<Option<Refused>>,
}

impl Controls {
    /// Controls of `tab`'s markets, with no picker open.
    pub fn new(session: &CorrelationSession, tab: &TabContext<CorrelationSettings>) -> Self {
        Self {
            tab: tab.clone(),
            picking: signal(None),
            refusal: session.refusal,
        }
    }

    /// Whether the matrix holds as many markets as it can (tracked).
    pub fn full(&self) -> bool {
        self.tab
            .settings
            .with(|settings| settings.markets().len() >= MAX_MARKETS)
    }

    /// Opens the picker for `picking`.
    pub fn open(&self, picking: Picking) {
        self.refusal.set(None);
        self.picking.set(Some(picking));
    }

    /// Saves a change to the markets, or says why it was refused.
    fn change(
        &self,
        change: impl FnOnce(CorrelationSettings) -> Result<CorrelationSettings, Refused>,
    ) {
        match change(self.tab.settings.get_untracked()) {
            Ok(settings) => {
                self.tab.save(&settings);
                self.refusal.set(None);
            }
            Err(refused) => self.refusal.set(Some(refused)),
        }
    }

    /// Takes the market `key` names out of the matrix.
    pub fn remove(&self, key: &MarketKey) {
        self.change(|settings| Ok(settings.without(key)));
    }

    /// This view's market picker, while it is open for something.
    pub fn picker(&self) -> impl IntoElement + use<> {
        let (controls, picking) = (self.clone(), self.picking);
        dynamic(move || picking.get().map(|target| controls.picker_for(target)))
    }

    /// The market picker, open for `target`: a pick is saved (or refused,
    /// which the widget then says), and Clear takes out the market being
    /// changed. It offers the markets whose exchange serves candles both
    /// ways (their history and the live topic), which is what a candle
    /// feed asks for.
    fn picker_for(&self, target: Picking) -> View {
        let current = match &target {
            Picking::Add => None,
            Picking::Change(key) => self
                .tab
                .settings
                .with_untracked(CorrelationSettings::markets)
                .into_iter()
                .find(|market| market.identity() == *key),
        };
        let pick = {
            let (target, controls) = (target.clone(), self.clone());
            move |picked: MarketSelection| {
                controls.change(|settings| match &target {
                    Picking::Add => settings.adding(picked),
                    Picking::Change(replaced) => settings.replacing(replaced, picked),
                });
            }
        };
        let mut picker = MarketPicker::new(pick)
            .requires(Requirement {
                snapshot: Some(Operation::FetchOhlcv),
                realtime: Some(Channel::Ohlcv),
            })
            .current(current);
        if let Picking::Change(key) = target {
            let controls = self.clone();
            picker = picker.on_clear("Remove market", move || controls.remove(&key));
        }
        let picking = self.picking;
        picker.view(move || picking.set(None))
    }
}
