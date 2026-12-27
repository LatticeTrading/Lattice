//! The Hyperliquid Network's settings: it has none, and saves none.

use serde::Serialize;
use serde_json::Value;

/// One Hyperliquid Network's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HyperliquidNetworkSettings {}

impl From<Value> for HyperliquidNetworkSettings {
    fn from(_: Value) -> Self {
        Self {}
    }
}
