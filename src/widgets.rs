//! Lattice's widgets: what a workspace tab shows. Each builds its view
//! from its widget session (`crate::data::session`), which keeps its data
//! while the widget is in the workspace.
//!
//! This file is the registry: one line per widget, in the order the
//! picker ([`picker`]) lists them. Each widget lives in its folder, whose
//! `mod.rs` implements [`host::Widget`]; adding one is its `mod` line and
//! its registry line here, and nothing else outside its folder. From the
//! list, [`registry`] makes [`WidgetKind`] (the catalog), [`WidgetSettings`]
//! (a tab's kind and settings) and [`view`] (a tab's view, which the host
//! starts the same way for every widget). A tab saves its kind with its
//! settings; a tab saved before kinds existed is a Market Screener
//! ([`WidgetKind::UNNAMED`]).

pub(crate) mod common;
mod host;
pub(crate) mod picker;
mod registry;
#[cfg(test)]
mod sending_tests;

// The widgets, each listed once in the registry below.
mod account_performance;
mod account_summary;
mod basis_monitor;
mod bitcoin_fees;
mod bitcoin_hashrate;
mod bitcoin_mempool;
mod bitcoin_mining_pools;
mod book_imbalance;
mod chart;
mod correlation_finder;
mod correlation_matrix;
mod data_chart;
mod defi_protocols;
mod depth_chart;
mod dex_pools;
mod ethos_market;
mod ethos_markets;
mod ethos_score;
mod events;
mod fear_greed;
mod funding_arb;
mod funding_heatmap;
mod funding_rates;
mod futures_curve;
mod hyperliquid_apps;
mod hyperliquid_network;
mod large_positions;
mod liquidation_feed;
mod liquidation_map;
mod macro_strip;
mod market_data;
mod market_heatmap;
mod market_screener;
mod market_totals;
mod open_interest;
mod open_orders;
mod options_chain;
mod order_book;
mod outcome_markets;
mod pnl_calendar;
mod positions;
mod premium_arb_chart;
mod price_alerts;
mod price_delta_monitor;
mod relative_performance;
mod risk_monitor;
mod running_twaps;
mod top_traders;
mod trade_history;
mod trade_panel;
mod trade_stream;
mod unusual_activity;
mod volatility_board;
mod whale_tape;
mod yield_curve;
mod yields;

pub(crate) use self::{data_chart::of_protocol_tvl, positions::Alerts as WalletAlerts};

pub(crate) use host::{Category, Linking, SettingsPanel, TabContext, TabHandle};

registry::registry! {
    account_performance::AccountPerformance,
    account_summary::AccountSummary,
    basis_monitor::BasisMonitor,
    bitcoin_fees::BitcoinFees,
    bitcoin_hashrate::BitcoinHashrate,
    bitcoin_mempool::BitcoinMempool,
    bitcoin_mining_pools::BitcoinMiningPools,
    book_imbalance::BookImbalance,
    chart::Chart,
    correlation_finder::CorrelationFinder,
    correlation_matrix::CorrelationMatrix,
    data_chart::DataChart,
    defi_protocols::DefiProtocols,
    depth_chart::DepthChart,
    dex_pools::DexPools,
    ethos_market::EthosMarket,
    ethos_markets::EthosMarkets,
    ethos_score::EthosScore,
    events::Events,
    fear_greed::FearGreed,
    funding_arb::FundingArb,
    funding_heatmap::FundingHeatmap,
    funding_rates::FundingRates,
    futures_curve::FuturesCurve,
    large_positions::LargePositions,
    hyperliquid_apps::HyperliquidApps,
    hyperliquid_network::HyperliquidNetwork,
    liquidation_feed::LiquidationFeed,
    liquidation_map::LiquidationMap,
    macro_strip::MacroStrip,
    market_data::MarketData,
    market_heatmap::MarketHeatmap,
    market_screener::MarketScreener,
    market_screener::Watchlist,
    market_totals::MarketTotals,
    open_interest::OpenInterest,
    open_orders::OpenOrders,
    options_chain::OptionsChain,
    order_book::OrderBook,
    outcome_markets::OutcomeMarkets,
    pnl_calendar::PnlCalendar,
    positions::Positions,
    premium_arb_chart::PremiumArbChart,
    price_alerts::PriceAlerts,
    price_delta_monitor::PriceDeltaMonitor,
    relative_performance::RelativePerformance,
    risk_monitor::RiskMonitor,
    running_twaps::RunningTwaps,
    top_traders::TopTraders,
    trade_history::TradeHistory,
    trade_panel::TradePanel,
    trade_stream::TradeStream,
    volatility_board::VolatilityBoard,
    unusual_activity::UnusualActivity,
    whale_tape::WhaleTape,
    yield_curve::YieldCurve,
    yields::Yields,
}

impl WidgetKind {
    /// The kind of a tab whose record names none: every tab saved before
    /// kinds existed was a Market Screener, the first widget, and its tabs
    /// still save no kind.
    pub const UNNAMED: Self = Self::MarketScreener;
}
