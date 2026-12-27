//! Bitcoin's network through Ferris: fees, the mempool, mining and
//! difficulty, as mempool.space reports them.
//!
//! Ferris proxies mempool.space behind cached `GET` routes under
//! `/v1/bitcoin` and projects their replies down to what a client shows;
//! the app never asks mempool.space itself. The ones read here:
//!
//! - `GET /v1/bitcoin/fees` ([`Ferris::watch_bitcoin_fees`]): the fee rates
//!   mempool.space recommends for a transaction to confirm in the next
//!   block, within half an hour, within an hour and with no hurry, the
//!   lowest rate nodes relay, and the blocks it projects from the mempool
//!   as it is, the next one first.
//! - `GET /v1/bitcoin/mempool` ([`Ferris::watch_bitcoin_mempool`]): what
//!   waits unconfirmed: how many transactions, their virtual size, the fees
//!   they pay, and the queue by fee rate (`feeHistogram`).
//! - `GET /v1/bitcoin/mempool/history?period=`
//!   ([`Ferris::watch_bitcoin_mempool_history`]): the mempool over time, a
//!   point a minute over two hours or a day, averages over longer.
//! - `GET /v1/bitcoin/blocks` ([`Ferris::watch_bitcoin_blocks`]): the 15
//!   blocks mined last, the newest first.
//! - `GET /v1/bitcoin/hashrate?period=` ([`Ferris::watch_bitcoin_mining`]):
//!   the network's hashrate, a point a day, and the difficulty retargets
//!   inside the period.
//! - `GET /v1/bitcoin/blocks/revenue?period=`
//!   ([`Ferris::watch_bitcoin_mining`]): what a block earned its miner and
//!   the fees in it, averages of several blocks a point beyond three days.
//! - `GET /v1/bitcoin/mining/rewards` ([`Ferris::watch_bitcoin_rewards`]):
//!   what miners earned over the last 144 blocks (about a day; longer
//!   windows are not read).
//! - `GET /v1/bitcoin/overview` ([`Ferris::watch_bitcoin_overview`]): the
//!   network now, of which its hashrate is read.
//! - `GET /v1/bitcoin/difficulty-adjustment`
//!   ([`Ferris::watch_bitcoin_epoch`]): how far the current difficulty
//!   epoch is, and what the next retarget is estimated to be and when.
//! - `GET /v1/bitcoin/mining/pools?period=`
//!   ([`Ferris::watch_bitcoin_pools`]): the pools ranked by the blocks they
//!   found in the period.
//! - `GET /v1/bitcoin/mining/dominance?period=`
//!   ([`Ferris::watch_bitcoin_dominance`]): the larger pools' share of the
//!   hashrate, a point a week. It takes a month and longer, and names a
//!   pool without its slug.
//!
//! Units, which are easy to mix up: fee rates are satoshis per virtual
//! byte (sat/vB) and are fractions well under 1 in a quiet mempool, so
//! they are never rounded to whole numbers; fees and rewards are satoshis
//! (100,000,000 to a bitcoin); `vsize` is virtual bytes (vB, a block holds
//! about 1,000,000) and `size` plain bytes; hashrate is hashes per second;
//! every time is Unix milliseconds. A `period` is one of the fixed values
//! a route takes ([`Period`]); Ferris refuses any other.
//!
//! Every reply carries `source`, `sourceUrl`, `fetchedAt` and `stale`
//! (`true` while Ferris serves its last good copy because mempool.space did
//! not answer), read as its [`Credit`]: a view of this data names
//! mempool.space and opens [`Credit::source_url`].
//!
//! Ferris keeps live data (fees, the mempool, the epoch, a history of two
//! hours or a day) for 30 seconds and charts for ten minutes, and all its
//! callers share 60 requests a minute to mempool.space. So a watched
//! request is asked again as Ferris's own guidance says and never sooner:
//! fees, the mempool and the mined blocks every 30 seconds
//! ([`LIVE_REFRESH`]), the epoch and a short history every minute
//! ([`EPOCH_REFRESH`]), anything charted over longer and what is read
//! beside it every ten minutes ([`CHART_REFRESH`]).
//!
//! Replies are read leniently, member by member: a figure of the wrong
//! type is no figure, a row without what names it is left out, and only a
//! reply without its core list or object fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    reply::{Site, number, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often watched fees, the watched mempool and the watched mined blocks
/// are asked again.
pub const LIVE_REFRESH: Duration = Duration::from_secs(30);
/// How often the watched epoch and a watched history of two hours or a day
/// are asked again.
pub const EPOCH_REFRESH: Duration = Duration::from_secs(60);
/// How often a watched chart or ranking, and what is read beside one, is
/// asked again.
pub const CHART_REFRESH: Duration = Duration::from_secs(10 * 60);
/// What the data is credited to.
pub const SOURCE: &str = "mempool.space";
/// Where a view sends its reader when a reply names no page of its own.
pub const SOURCE_URL: &str = "https://mempool.space";
/// The site the data is credited to.
const SITE: Site = Site {
    within: SOURCE_URL,
    home: SOURCE_URL,
};
/// The satoshis in a bitcoin.
pub const SATS_PER_BTC: f64 = 100_000_000.0;
/// The virtual bytes a block holds.
pub const BLOCK_VSIZE: f64 = 1_000_000.0;

/// A stretch of time a route reports on, counted back from now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    H2,
    H24,
    D3,
    W1,
    M1,
    M3,
    M6,
    Y1,
    Y2,
    Y3,
    Y4,
    All,
}

impl Period {
    /// Every period, shortest first.
    pub const EVERY: [Self; 12] = [
        Self::H2,
        Self::H24,
        Self::D3,
        Self::W1,
        Self::M1,
        Self::M3,
        Self::M6,
        Self::Y1,
        Self::Y2,
        Self::Y3,
        Self::Y4,
        Self::All,
    ];
    /// The ones the mempool's history takes.
    pub const MEMPOOL: [Self; 11] = [
        Self::H2,
        Self::H24,
        Self::W1,
        Self::M1,
        Self::M3,
        Self::M6,
        Self::Y1,
        Self::Y2,
        Self::Y3,
        Self::Y4,
        Self::All,
    ];
    /// The ones the hashrate takes: its points are a day apart, so nothing
    /// shorter than a month. The blocks' revenue takes them all.
    pub const HASHRATE: [Self; 7] = [
        Self::M1,
        Self::M3,
        Self::M6,
        Self::Y1,
        Self::Y2,
        Self::Y3,
        Self::All,
    ];
    /// The ones the pool ranking takes.
    pub const POOLS: [Self; 10] = [
        Self::H24,
        Self::D3,
        Self::W1,
        Self::M1,
        Self::M3,
        Self::M6,
        Self::Y1,
        Self::Y2,
        Self::Y3,
        Self::All,
    ];

    /// What a request and settings name it.
    pub fn id(self) -> &'static str {
        match self {
            Self::H2 => "2h",
            Self::H24 => "24h",
            Self::D3 => "3d",
            Self::W1 => "1w",
            Self::M1 => "1m",
            Self::M3 => "3m",
            Self::M6 => "6m",
            Self::Y1 => "1y",
            Self::Y2 => "2y",
            Self::Y3 => "3y",
            Self::Y4 => "4y",
            Self::All => "all",
        }
    }

    /// What the controls call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::H2 => "2H",
            Self::H24 => "24H",
            Self::D3 => "3D",
            Self::W1 => "1W",
            Self::M1 => "1M",
            Self::M3 => "3M",
            Self::M6 => "6M",
            Self::Y1 => "1Y",
            Self::Y2 => "2Y",
            Self::Y3 => "3Y",
            Self::Y4 => "4Y",
            Self::All => "All",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::EVERY.into_iter().find(|period| period.id() == id)
    }

    /// Whether Ferris keeps a series over it as live data (30 seconds),
    /// not as a chart (ten minutes).
    pub fn is_live(self) -> bool {
        matches!(self, Self::H2 | Self::H24)
    }
}

/// The fee rates mempool.space recommends, in sat/vB.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recommended {
    /// To confirm in the next block.
    pub fastest: Option<f64>,
    /// Within about half an hour.
    pub half_hour: Option<f64>,
    /// Within about an hour.
    pub hour: Option<f64>,
    /// With no hurry: twice the minimum, or the hour's when that is less.
    pub economy: Option<f64>,
    /// The lowest rate nodes relay: less never confirms.
    pub minimum: Option<f64>,
}

/// A block mempool.space projects from the mempool as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedBlock {
    /// Its transactions' virtual size, in vB. The last block of a deep
    /// queue stands for everything left and runs to many blocks' worth.
    pub vsize: Option<f64>,
    /// How many transactions it holds.
    pub tx_count: Option<f64>,
    /// The fees they pay together, in satoshis.
    pub total_fees: Option<f64>,
    /// The fee rate half its transactions pay more than, in sat/vB.
    pub median_fee: Option<f64>,
    /// Fee rates through it, lowest to highest, in sat/vB.
    pub fee_range: Vec<f64>,
}

impl ProjectedBlock {
    fn read(value: &Value) -> Option<Self> {
        value.as_object()?;
        let mut fee_range: Vec<f64> = value
            .get("feeRange")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|rate| {
                rate.as_f64()
                    .filter(|rate| rate.is_finite() && *rate >= 0.0)
            })
            .collect();
        fee_range.sort_by(f64::total_cmp);
        Some(Self {
            vsize: amount(value, "blockVsize"),
            tx_count: amount(value, "txCount"),
            total_fees: amount(value, "totalFees"),
            median_fee: amount(value, "medianFee"),
            fee_range,
        })
    }

    /// How many blocks' worth of transactions it stands for: one, or more
    /// for the last of a deep queue.
    pub fn blocks(&self) -> f64 {
        self.vsize
            .map_or(1.0, |vsize| (vsize / BLOCK_VSIZE).ceil().max(1.0))
    }
}

/// The fee market as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fees {
    pub recommended: Recommended,
    /// The projected blocks, the next one first.
    pub projected: Vec<ProjectedBlock>,
    pub credit: Credit,
}

impl Fees {
    /// The fees in `reply`; an error when it holds neither the rates nor
    /// the projected blocks.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rates = reply.get("recommended").filter(|rates| rates.is_object());
        let blocks = reply.get("projectedBlocks").and_then(Value::as_array);
        if rates.is_none() && blocks.is_none() {
            return Err(ApiError::invalid_response("the reply holds no fee rates"));
        }
        let rate = |name: &str| rates.and_then(|rates| amount(rates, name));
        Ok(Self {
            recommended: Recommended {
                fastest: rate("fastest"),
                half_hour: rate("halfHour"),
                hour: rate("hour"),
                economy: rate("economy"),
                minimum: rate("minimum"),
            },
            projected: blocks
                .into_iter()
                .flatten()
                .filter_map(ProjectedBlock::read)
                .collect(),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// What waits unconfirmed, as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mempool {
    /// How many transactions wait.
    pub count: Option<f64>,
    /// Their virtual size together, in vB.
    pub vsize: Option<f64>,
    /// The fees they pay together, in satoshis.
    pub total_fee: Option<f64>,
    /// The queue by fee rate, highest first: a rate in sat/vB and the vB
    /// waiting at it.
    pub histogram: Vec<(f64, f64)>,
    pub credit: Credit,
}

impl Mempool {
    /// The mempool in `reply`; an error when it says neither how many
    /// transactions wait nor how large they are.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let (count, vsize) = (amount(reply, "count"), amount(reply, "vsize"));
        if count.is_none() && vsize.is_none() {
            return Err(ApiError::invalid_response("the reply holds no mempool"));
        }
        let mut histogram: Vec<(f64, f64)> = reply
            .get("feeHistogram")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|band| Some((at(band, 0)?, at(band, 1)?)))
            .filter(|(rate, vsize)| *rate >= 0.0 && *vsize >= 0.0)
            .collect();
        histogram.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(Self {
            count,
            vsize,
            total_fee: amount(reply, "totalFee"),
            histogram,
            credit: Credit::read(reply, &SITE),
        })
    }

    /// The virtual bytes waiting at `rate` sat/vB or more: what is ahead of
    /// a transaction paying it. Nothing without the queue.
    pub fn ahead_of(&self, rate: f64) -> Option<f64> {
        (!self.histogram.is_empty()).then(|| {
            self.histogram
                .iter()
                .take_while(|(band, _)| *band >= rate)
                .map(|(_, vsize)| vsize)
                .sum()
        })
    }
}

/// The mempool at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MempoolPoint {
    /// When, in Unix milliseconds.
    pub time_ms: f64,
    /// How many transactions waited (an average over a long period).
    pub count: Option<f64>,
    /// Their virtual size together, in vB.
    pub vsize: Option<f64>,
    /// What came in, in vB a second.
    pub inflow: Option<f64>,
    /// The lowest fee rate the node accepted, in sat/vB.
    pub min_fee: Option<f64>,
}

/// The mempool over a period, as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct MempoolHistory {
    /// The points, oldest first.
    pub points: Vec<MempoolPoint>,
    pub credit: Credit,
}

impl MempoolHistory {
    /// The history in `reply`; an error when it holds no list of points.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("points")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no mempool history"))?;
        let mut points: Vec<MempoolPoint> = rows
            .iter()
            .filter_map(|row| {
                Some(MempoolPoint {
                    time_ms: number(row, "timestamp")?,
                    count: amount(row, "count"),
                    vsize: amount(row, "vsize"),
                    inflow: amount(row, "vbytesPerSecond"),
                    min_fee: amount(row, "minFee"),
                })
            })
            .collect();
        // Oldest first, as a plot reads a series: mempool.space's minutes
        // come a little out of order now and then.
        points.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
        points.dedup_by(|later, earlier| later.time_ms == earlier.time_ms);
        Ok(Self {
            points,
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// One difficulty retarget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retarget {
    /// When, in Unix milliseconds.
    pub time_ms: f64,
    /// The difficulty from then on.
    pub difficulty: f64,
    /// How far it moved from the one before, in percent.
    pub change_percent: Option<f64>,
}

/// The network's hashrate over a period, as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hashrate {
    /// A time in Unix milliseconds and the hashes a second then, a point a
    /// day, oldest first.
    pub hashrates: Vec<(f64, f64)>,
    /// The retargets inside the period, oldest first.
    pub retargets: Vec<Retarget>,
    /// The hashrate now, in hashes a second.
    pub current_hashrate: Option<f64>,
    /// The difficulty now.
    pub current_difficulty: Option<f64>,
    pub credit: Credit,
}

impl Hashrate {
    /// The hashrate in `reply`; an error when it holds no list of points.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("hashrates")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no hashrate"))?;
        let mut hashrates: Vec<(f64, f64)> = rows
            .iter()
            .filter_map(|row| Some((at(row, 0)?, at(row, 1)?)))
            .filter(|(_, rate)| *rate >= 0.0)
            .collect();
        hashrates.sort_by(|a, b| a.0.total_cmp(&b.0));
        hashrates.dedup_by(|later, earlier| later.0 == earlier.0);
        let mut retargets: Vec<Retarget> = reply
            .get("difficulty")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| {
                Some(Retarget {
                    time_ms: number(row, "timestamp")?,
                    difficulty: amount(row, "difficulty")?,
                    change_percent: number(row, "changePercent"),
                })
            })
            .collect();
        retargets.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
        Ok(Self {
            hashrates,
            retargets,
            current_hashrate: amount(reply, "currentHashrate"),
            current_difficulty: amount(reply, "currentDifficulty"),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// What a block earned its miner: one block's, or the average of several.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevenuePoint {
    /// When it was mined, in Unix milliseconds.
    pub time_ms: f64,
    /// Its height; the mean of several.
    pub height: Option<f64>,
    /// The subsidy and the fees together, in satoshis.
    pub reward: Option<f64>,
    /// The fees, in satoshis.
    pub fees: Option<f64>,
    /// The fees' part of the reward, in percent.
    pub fee_share_percent: Option<f64>,
}

/// What blocks earned their miners over a period, as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Revenue {
    /// The points, oldest first.
    pub points: Vec<RevenuePoint>,
    pub credit: Credit,
}

impl Revenue {
    /// The revenue in `reply`; an error when it holds no list of points.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("points")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no miner revenue"))?;
        let mut points: Vec<RevenuePoint> = rows
            .iter()
            .filter_map(|row| {
                Some(RevenuePoint {
                    time_ms: number(row, "timestamp")?,
                    height: amount(row, "avgHeight"),
                    reward: amount(row, "avgRewards"),
                    fees: amount(row, "avgFees"),
                    fee_share_percent: amount(row, "feeSharePercent"),
                })
            })
            .collect();
        // A block may be dated before the one it follows.
        points.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
        points.dedup_by(|later, earlier| later.time_ms == earlier.time_ms);
        Ok(Self {
            points,
            credit: Credit::read(reply, &SITE),
        })
    }

    /// How many blocks a point averages: the heights the points span, a
    /// point's part of them.
    pub fn blocks_a_point(&self) -> Option<f64> {
        let gaps = self.points.len().checked_sub(1).filter(|gaps| *gaps > 0)?;
        let (first, last) = (self.points.first()?.height?, self.points.last()?.height?);
        Some((last - first) / gaps as f64).filter(|blocks| *blocks > 0.0)
    }
}

/// Which history of Bitcoin's mining is asked for: each is a route of its
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningSeries {
    /// The hashrate, with the difficulty.
    Hashrate,
    /// What blocks earned their miners.
    Revenue,
}

/// A history of Bitcoin's mining over a period: what
/// [`Ferris::watch_bitcoin_mining`] watches, of the series it was asked
/// for.
#[derive(Clone, Debug, PartialEq)]
pub enum MiningHistory {
    Hashrate(Hashrate),
    Revenue(Revenue),
}

impl MiningHistory {
    pub fn credit(&self) -> &Credit {
        match self {
            Self::Hashrate(hashrate) => &hashrate.credit,
            Self::Revenue(revenue) => &revenue.credit,
        }
    }
}

/// What miners earned over the last day's worth of blocks, as Ferris last
/// had it. Amounts are satoshis.
#[derive(Clone, Debug, PartialEq)]
pub struct DayRewards {
    /// The blocks counted: 144, a day's at ten minutes a block.
    pub block_count: Option<f64>,
    /// The subsidies and the fees together.
    pub reward: Option<f64>,
    /// The fees' part of it, in percent.
    pub fee_share_percent: Option<f64>,
    /// The fees a block, on average.
    pub fees_per_block: Option<f64>,
    pub credit: Credit,
}

impl DayRewards {
    /// The last day's rewards in `reply`; an error when it holds none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let day = reply
            .get("windows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|window| window.get("window").and_then(Value::as_str) == Some("24h"))
            .ok_or_else(|| ApiError::invalid_response("the reply holds no rewards of a day"))?;
        Ok(Self {
            block_count: amount(day, "blockCount"),
            reward: amount(day, "totalReward"),
            fee_share_percent: amount(day, "feeSharePercent"),
            fees_per_block: amount(day, "avgFeesPerBlock"),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// The network now, as Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    /// The hashrate, in hashes a second.
    pub hashrate: f64,
    pub credit: Credit,
}

impl Overview {
    /// The network in `reply`; an error when it says no hashrate.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let hashrate = amount(reply, "hashrate")
            .filter(|hashrate| *hashrate > 0.0)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no hashrate"))?;
        Ok(Self {
            hashrate,
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// A mined block.
#[derive(Clone, Debug, PartialEq)]
pub struct MinedBlock {
    pub height: f64,
    /// The pool that found it; nothing when mempool.space knows none.
    pub pool: Option<String>,
    /// When its miner dated it, in Unix milliseconds.
    pub time_ms: Option<f64>,
    /// The fee rate at the middle of the block, in sat/vB. A block less
    /// than half full has none: mempool.space counts the empty space as
    /// paying nothing, and says 0 or what lies under the block's lowest
    /// rate.
    pub median_fee: Option<f64>,
    /// The fees in it, in satoshis.
    pub total_fees: Option<f64>,
    /// The fees and the subsidy together, in satoshis.
    pub reward: Option<f64>,
    /// How many transactions it holds.
    pub tx_count: Option<f64>,
}

impl MinedBlock {
    fn read(value: &Value) -> Option<Self> {
        let lowest = value.get("feeRange").and_then(|range| at(range, 0));
        Some(Self {
            height: amount(value, "height")?,
            pool: value.get("pool").and_then(|pool| string(pool, "name")),
            time_ms: amount(value, "timestamp"),
            median_fee: amount(value, "medianFee")
                .filter(|median| *median > 0.0 && lowest.is_none_or(|lowest| *median >= lowest)),
            total_fees: amount(value, "totalFees"),
            reward: amount(value, "reward"),
            tx_count: amount(value, "txCount"),
        })
    }
}

/// The blocks mined last, as Ferris last had them.
#[derive(Clone, Debug, PartialEq)]
pub struct MinedBlocks {
    /// The blocks, the newest first.
    pub blocks: Vec<MinedBlock>,
    pub credit: Credit,
}

impl MinedBlocks {
    /// The blocks in `reply`; an error when it lists none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("blocks")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no mined blocks"))?;
        let mut blocks: Vec<MinedBlock> = rows.iter().filter_map(MinedBlock::read).collect();
        blocks.sort_by(|a, b| b.height.total_cmp(&a.height));
        Ok(Self {
            blocks,
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// The current difficulty epoch, as Ferris last had it. An epoch is 2,016
/// blocks, after which the difficulty is set again so that blocks come ten
/// minutes apart.
#[derive(Clone, Debug, PartialEq)]
pub struct Epoch {
    /// How much of the epoch is mined, in percent.
    pub progress_percent: Option<f64>,
    /// What the next retarget is estimated to move the difficulty by, in
    /// percent.
    pub estimated_change_percent: Option<f64>,
    /// When it is estimated to come, in Unix milliseconds.
    pub estimated_retarget_at_ms: Option<f64>,
    /// The blocks left until it.
    pub remaining_blocks: Option<f64>,
    /// The time left until it as of the reply, in milliseconds.
    pub remaining_time_ms: Option<f64>,
    /// What the last retarget moved the difficulty by, in percent.
    pub previous_change_percent: Option<f64>,
    /// The block the next retarget takes effect at.
    pub next_retarget_height: Option<f64>,
    /// How far apart this epoch's blocks have come, in milliseconds.
    pub avg_block_time_ms: Option<f64>,
    pub credit: Credit,
}

impl Epoch {
    /// The epoch in `reply`; an error when it says neither how far the
    /// epoch is nor what is left of it.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let progress = amount(reply, "progressPercent");
        let remaining = amount(reply, "remainingBlocks");
        if progress.is_none() && remaining.is_none() {
            return Err(ApiError::invalid_response(
                "the reply holds no difficulty epoch",
            ));
        }
        Ok(Self {
            progress_percent: progress.map(|percent| percent.min(100.0)),
            estimated_change_percent: number(reply, "estimatedChangePercent"),
            estimated_retarget_at_ms: amount(reply, "estimatedRetargetAt"),
            remaining_blocks: remaining,
            remaining_time_ms: amount(reply, "remainingTimeMs"),
            previous_change_percent: number(reply, "previousChangePercent"),
            next_retarget_height: amount(reply, "nextRetargetHeight"),
            avg_block_time_ms: amount(reply, "avgBlockTimeMs"),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// One mining pool of a ranking.
#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    pub name: String,
    /// Its place by blocks found, from 1.
    pub rank: Option<f64>,
    /// The blocks it found in the period.
    pub block_count: Option<f64>,
    /// Its part of every block found in the period, from 0 to 1.
    pub share: Option<f64>,
    /// Its blocks that held the coinbase transaction only.
    pub empty_blocks: Option<f64>,
    /// How alike its blocks were to the ones mempool.space projected, in
    /// percent (a block's "health").
    pub avg_match_rate: Option<f64>,
    /// How its blocks' fees compared with the projected ones', as a
    /// fraction: `-0.02` is 2% less than expected.
    pub avg_fee_delta: Option<f64>,
}

impl Pool {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            name: string(value, "name")?,
            rank: amount(value, "rank"),
            block_count: amount(value, "blockCount"),
            share: amount(value, "share"),
            empty_blocks: amount(value, "emptyBlocks"),
            avg_match_rate: amount(value, "avgMatchRate"),
            avg_fee_delta: number(value, "avgFeeDelta"),
        })
    }
}

/// The mining pools over a period, as Ferris last had them.
#[derive(Clone, Debug, PartialEq)]
pub struct Pools {
    /// The pools, the one that found most blocks first.
    pub pools: Vec<Pool>,
    /// Every block found in the period.
    pub block_count: Option<f64>,
    /// The network's hashrate estimated from them, in hashes a second.
    pub estimated_hashrate: Option<f64>,
    pub credit: Credit,
}

impl Pools {
    /// The ranking in `reply`; an error when it lists no pools.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("pools")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no mining pools"))?;
        Ok(Self {
            pools: rows.iter().filter_map(Pool::read).collect(),
            block_count: amount(reply, "blockCount"),
            estimated_hashrate: amount(reply, "estimatedHashrate"),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// A pool's share of the hashrate, week by week.
#[derive(Clone, Debug, PartialEq)]
struct PoolShares {
    name: String,
    /// When a week began, in Unix milliseconds, and the share then, from 0
    /// to 1.
    weeks: Vec<(f64, f64)>,
}

/// The larger pools' share of the hashrate over a period, week by week, as
/// Ferris last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct Dominance {
    pools: Vec<PoolShares>,
    /// The first and the last week of the period, of any pool.
    weeks: Option<(f64, f64)>,
    pub credit: Credit,
}

impl Dominance {
    /// The shares in `reply`; an error when it lists no pools.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("pools")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no pools' shares"))?;
        let pools: Vec<PoolShares> = rows
            .iter()
            .filter_map(|row| {
                let points = row.get("points")?.as_array()?;
                let weeks = points
                    .iter()
                    .filter_map(|week| Some((at(week, 0)?, at(week, 2)?)))
                    .filter(|(_, share)| *share >= 0.0)
                    .collect();
                Some(PoolShares {
                    name: string(row, "name")?,
                    weeks,
                })
            })
            .collect();
        let weeks = pools
            .iter()
            .flat_map(|pool| &pool.weeks)
            .fold(None, |weeks, &(week, _)| match weeks {
                None => Some((week, week)),
                Some((first, last)) => Some((week.min(first), week.max(last))),
            });
        Ok(Self {
            pools,
            weeks,
            credit: Credit::read(reply, &SITE),
        })
    }

    /// How far the share of the pool called `name` moved from the period's
    /// first week to its last, as a fraction of the whole hashrate: `0.02`
    /// is two points. Nothing for a pool without a share in both.
    pub fn change(&self, name: &str) -> Option<f64> {
        let (first, last) = self.weeks.filter(|(first, last)| first < last)?;
        let pool = self.pools.iter().find(|pool| pool.name == name)?;
        let share_in = |week: f64| {
            pool.weeks
                .iter()
                .find(|(began, _)| *began == week)
                .map(|(_, share)| *share)
        };
        Some(share_in(last)? - share_in(first)?)
    }
}

/// [`number`] for what is counted or measured: one below zero is no
/// figure.
fn amount(value: &Value, name: &str) -> Option<f64> {
    number(value, name).filter(|number| *number >= 0.0)
}

/// The finite number at `place` of the list `value` is.
fn at(value: &Value, place: usize) -> Option<f64> {
    value
        .get(place)?
        .as_f64()
        .filter(|number| number.is_finite())
}

/// Reads a reply.
type Read<T> = fn(&Value) -> Result<T, ApiError>;

/// What the connection panel calls a request for `detail`.
fn subject(detail: &str) -> Subject {
    Subject {
        exchange: String::new(),
        name: "Bitcoin network".to_owned(),
        detail: detail.to_owned(),
    }
}

impl Ferris {
    /// The request for `path` under `/v1/bitcoin`, read by `read`: shared
    /// by everything asking the same, and asked again every `refresh`
    /// while watched.
    fn bitcoin_query<T: 'static>(
        &self,
        path: String,
        refresh: Duration,
        detail: &str,
        read: Read<T>,
    ) -> QuerySpec<T> {
        let route = format!("/v1/bitcoin/{path}");
        self.get_query(format!("ferris:bitcoin:{path}"), Ok(route), read)
            .refresh_every(refresh)
            .subject(subject(detail))
    }

    /// Watches the recommended fee rates and the projected blocks, asked
    /// again every [`LIVE_REFRESH`].
    pub fn watch_bitcoin_fees(&self) -> Watch<Fees> {
        self.queries.watch(self.bitcoin_query(
            "fees".to_owned(),
            LIVE_REFRESH,
            "Fee rates and projected blocks",
            Fees::read,
        ))
    }

    /// Watches what waits unconfirmed, asked again every [`LIVE_REFRESH`].
    pub fn watch_bitcoin_mempool(&self) -> Watch<Mempool> {
        self.queries.watch(self.bitcoin_query(
            "mempool".to_owned(),
            LIVE_REFRESH,
            "Mempool",
            Mempool::read,
        ))
    }

    /// Watches the mempool over `period`, asked again every
    /// [`EPOCH_REFRESH`] over two hours or a day, every [`CHART_REFRESH`]
    /// over longer.
    pub fn watch_bitcoin_mempool_history(&self, period: Period) -> Watch<MempoolHistory> {
        let refresh = if period.is_live() {
            EPOCH_REFRESH
        } else {
            CHART_REFRESH
        };
        self.queries.watch(self.bitcoin_query(
            format!("mempool/history?period={}", period.id()),
            refresh,
            &format!("Mempool history · {}", period.label()),
            MempoolHistory::read,
        ))
    }

    /// Watches the blocks mined last, asked again every [`LIVE_REFRESH`].
    pub fn watch_bitcoin_blocks(&self) -> Watch<MinedBlocks> {
        self.queries.watch(self.bitcoin_query(
            "blocks".to_owned(),
            LIVE_REFRESH,
            "Mined blocks",
            MinedBlocks::read,
        ))
    }

    /// Watches `series` over `period`, asked again every
    /// [`CHART_REFRESH`]: the hashrate with its retargets, or what blocks
    /// earned their miners. Only the one named is asked for.
    pub fn watch_bitcoin_mining(
        &self,
        series: MiningSeries,
        period: Period,
    ) -> Watch<MiningHistory> {
        let id = period.id();
        let (path, detail, read): (_, _, Read<MiningHistory>) = match series {
            MiningSeries::Hashrate => (
                format!("hashrate?period={id}"),
                "Hashrate and difficulty",
                |reply| Hashrate::read(reply).map(MiningHistory::Hashrate),
            ),
            MiningSeries::Revenue => (
                format!("blocks/revenue?period={id}"),
                "Miner revenue",
                |reply| Revenue::read(reply).map(MiningHistory::Revenue),
            ),
        };
        self.queries.watch(self.bitcoin_query(
            path,
            CHART_REFRESH,
            &format!("{detail} · {}", period.label()),
            read,
        ))
    }

    /// Watches what miners earned over the last 144 blocks, asked again
    /// every [`CHART_REFRESH`].
    pub fn watch_bitcoin_rewards(&self) -> Watch<DayRewards> {
        self.queries.watch(self.bitcoin_query(
            "mining/rewards".to_owned(),
            CHART_REFRESH,
            "Miner revenue of a day",
            DayRewards::read,
        ))
    }

    /// Watches the network now, asked again every [`CHART_REFRESH`]: its
    /// hashrate moves over days.
    pub fn watch_bitcoin_overview(&self) -> Watch<Overview> {
        self.queries.watch(self.bitcoin_query(
            "overview".to_owned(),
            CHART_REFRESH,
            "Hashrate now",
            Overview::read,
        ))
    }

    /// Watches the current difficulty epoch, asked again every
    /// [`EPOCH_REFRESH`].
    pub fn watch_bitcoin_epoch(&self) -> Watch<Epoch> {
        self.queries.watch(self.bitcoin_query(
            "difficulty-adjustment".to_owned(),
            EPOCH_REFRESH,
            "Difficulty epoch",
            Epoch::read,
        ))
    }

    /// Watches the mining pools ranked over `period`, asked again every
    /// [`CHART_REFRESH`].
    pub fn watch_bitcoin_pools(&self, period: Period) -> Watch<Pools> {
        self.queries.watch(self.bitcoin_query(
            format!("mining/pools?period={}", period.id()),
            CHART_REFRESH,
            &format!("Mining pools · {}", period.label()),
            Pools::read,
        ))
    }

    /// Watches the larger pools' share of the hashrate week by week over
    /// `period` (one of [`Period::HASHRATE`]), asked again every
    /// [`CHART_REFRESH`].
    pub fn watch_bitcoin_dominance(&self, period: Period) -> Watch<Dominance> {
        self.queries.watch(self.bitcoin_query(
            format!("mining/dominance?period={}", period.id()),
            CHART_REFRESH,
            &format!("Mining pools' share · {}", period.label()),
            Dominance::read,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nsh_core::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::widgets::common::{
        bitcoin::testing::{self, Mood},
        ferris_bench::{self, asked, asked_times, start_manual},
    };

    /// Whether what `watch` follows came, watched until the app goes.
    fn came<T: 'static>(watch: Watch<T>) -> Box<dyn Fn() -> bool> {
        let state = watch.release_on_cleanup();
        Box::new(move || state.with(|state| state.data.is_some()))
    }

    /// Each Bitcoin route watched twice, as by two widgets showing it, and
    /// how many of the watches have their reply.
    #[component]
    fn Watching() -> impl IntoElement {
        let ferris = ferris_bench::services().ferris;
        let watches: Vec<_> = (0..2)
            .flat_map(|_| {
                [
                    came(ferris.watch_bitcoin_fees()),
                    came(ferris.watch_bitcoin_mempool()),
                    came(ferris.watch_bitcoin_mempool_history(Period::H24)),
                    came(ferris.watch_bitcoin_mempool_history(Period::Y1)),
                    came(ferris.watch_bitcoin_epoch()),
                    came(ferris.watch_bitcoin_mining(MiningSeries::Hashrate, Period::Y1)),
                    came(ferris.watch_bitcoin_mining(MiningSeries::Revenue, Period::Y1)),
                    came(ferris.watch_bitcoin_blocks()),
                    came(ferris.watch_bitcoin_rewards()),
                    came(ferris.watch_bitcoin_overview()),
                    came(ferris.watch_bitcoin_dominance(Period::M3)),
                    came(ferris.watch_bitcoin_pools(Period::W1)),
                ]
            })
            .collect();
        text(move || format!("{} answered", watches.iter().filter(|came| came()).count()))
    }

    #[test]
    fn a_route_is_asked_once_for_all_its_watchers_and_again_at_its_pace() {
        let (mut app, network) = start_manual(
            nsh_testing::windowed_root::<Watching>(),
            testing::routes(Mood::Well),
        );
        let times = |routes: &[&str]| -> Vec<usize> {
            routes
                .iter()
                .map(|route| asked_times(&network, &format!("/v1/bitcoin/{route}")))
                .collect()
        };
        // Live data, the epoch and a short history, and what is charted
        // over longer.
        const LIVE: [&str; 3] = ["fees", "mempool", "blocks"];
        const MINUTELY: [&str; 2] = ["difficulty-adjustment", "mempool/history?period=24h"];
        const CHARTED: [&str; 7] = [
            "hashrate?period=1y",
            "blocks/revenue?period=1y",
            "mining/rewards",
            "overview",
            "mining/dominance?period=3m",
            "mempool/history?period=1y",
            "mining/pools?period=1w",
        ];

        // One request a route answers both its watchers.
        app.wait_for("24 answered").unwrap();
        assert_eq!(asked(&network).len(), 12);

        // Not asked again before its time.
        app.run_for(Duration::from_secs(25)).unwrap();
        assert_eq!(asked(&network).len(), 12);
        // Live data every half minute.
        app.run_for(Duration::from_secs(10)).unwrap();
        assert_eq!(times(&LIVE), [2; 3]);
        assert_eq!(times(&MINUTELY), [1, 1]);
        // The epoch and a short history every minute.
        app.run_for(Duration::from_secs(30)).unwrap();
        assert_eq!(times(&LIVE), [3; 3]);
        assert_eq!(times(&MINUTELY), [2, 2]);
        assert_eq!(times(&CHARTED), [1; 7]);
        // The rest every ten minutes.
        app.run_for(Duration::from_secs(8 * 60 + 30)).unwrap();
        assert_eq!(times(&CHARTED), [1; 7]);
        app.run_for(Duration::from_secs(60)).unwrap();
        assert_eq!(times(&CHARTED), [2; 7]);
    }

    #[test]
    fn periods_go_by_the_ids_ferris_takes() {
        assert!(
            Period::EVERY
                .iter()
                .all(|period| Period::from_id(period.id()) == Some(*period))
        );
        assert_eq!(Period::from_id("2H"), None);
        assert_eq!(Period::from_id("5y"), None);
        // Each route takes its own, and only the short ones are live.
        assert!(!Period::MEMPOOL.contains(&Period::D3));
        assert!(!Period::HASHRATE.contains(&Period::W1));
        assert!(!Period::POOLS.contains(&Period::H2));
        let live: Vec<Period> = Period::EVERY
            .into_iter()
            .filter(|period| period.is_live())
            .collect();
        assert_eq!(live, [Period::H2, Period::H24]);
    }

    #[test]
    fn fees_keep_their_fractions_and_survive_damage() {
        // As the live route answered on 2026-12-20, cut to two blocks.
        let fees = Fees::read(&json!({
            "source": "mempool.space", "sourceUrl": "https://mempool.space",
            "fetchedAt": 1_797_759_126_700_u64, "stale": false,
            "recommended": {
                "fastest": 1.0, "halfHour": 0.5, "hour": 0.235, "economy": 0.2, "minimum": 0.1,
            },
            "projectedBlocks": [
                { "blockSize": 1_860_374.0, "blockVsize": 997_877.75, "txCount": 5344,
                  "totalFees": 791_090.0, "medianFee": 0.2364,
                  "feeRange": [0.234, 0.236, 0.236, 0.236, 0.236, 1.203, 30.16] },
                { "blockSize": 106_532_864.0, "blockVsize": 32_142_506.75, "txCount": 52_942,
                  "totalFees": 3_842_845.0, "medianFee": 0.12,
                  "feeRange": [0.1, 0.1, 0.104, 0.105, 0.12, 0.12, 0.12, 0.12, 0.12, 0.15, 0.175] },
            ],
        }))
        .unwrap();
        assert_eq!(fees.recommended.hour, Some(0.235));
        assert_eq!(fees.recommended.minimum, Some(0.1));
        assert_eq!(fees.projected.len(), 2);
        let next = &fees.projected[0];
        assert_eq!(
            (next.vsize, next.tx_count, next.total_fees, next.median_fee),
            (
                Some(997_877.75),
                Some(5344.0),
                Some(791_090.0),
                Some(0.2364)
            )
        );
        assert_eq!(
            (next.fee_range.first(), next.fee_range.last()),
            (Some(&0.234), Some(&30.16))
        );
        // The last block of a deep queue stands for many.
        assert_eq!(next.blocks(), 1.0);
        assert_eq!(fees.projected[1].blocks(), 33.0);
        assert_eq!(fees.credit.fetched_at_ms, Some(1_797_759_126_700.0));
        assert!(!fees.credit.stale);

        // A figure of the wrong type is no figure; what is no block is
        // left out; the rates alone are a reply.
        let damaged = Fees::read(&json!({
            "stale": true,
            "recommended": { "fastest": "1", "halfHour": null, "hour": -2.0, "economy": 0.2 },
            "projectedBlocks": [7, { "medianFee": 0.3, "feeRange": [2.0, "x", 0.5] }],
        }))
        .unwrap();
        assert_eq!(
            damaged.recommended,
            Recommended {
                economy: Some(0.2),
                ..Recommended::default()
            }
        );
        assert_eq!(damaged.projected.len(), 1);
        assert_eq!(damaged.projected[0].fee_range, [0.5, 2.0]);
        assert_eq!(damaged.projected[0].vsize, None);
        assert!(damaged.credit.stale);
        assert!(Fees::read(&json!({ "recommended": { "fastest": 1.0 } })).is_ok());
        assert_eq!(
            Fees::read(&json!({ "code": "UPSTREAM_ERROR" }))
                .unwrap_err()
                .code,
            "INVALID_RESPONSE"
        );
    }

    #[test]
    fn the_mempool_says_what_is_ahead_of_a_fee_rate() {
        let mempool = Mempool::read(&json!({
            "source": "mempool.space", "sourceUrl": "https://mempool.space",
            "fetchedAt": 1_797_759_126_796_u64, "stale": false,
            "count": 102_949, "vsize": 39_103_561, "totalFee": 5_929_574.0,
            "feeHistogram": [[0.10000101, 99_129.0], [30.2, 50_000.0], [1.0, 60_000.0],
                             ["x", 1.0], [0.0, 28_552.0]],
        }))
        .unwrap();
        assert_eq!(
            (mempool.count, mempool.vsize, mempool.total_fee),
            (Some(102_949.0), Some(39_103_561.0), Some(5_929_574.0))
        );
        // Highest rate first, whatever the reply's order.
        assert_eq!(mempool.histogram.len(), 4);
        assert_eq!(mempool.histogram[0], (30.2, 50_000.0));
        assert_eq!(mempool.ahead_of(31.0), Some(0.0));
        assert_eq!(mempool.ahead_of(1.0), Some(110_000.0));
        assert_eq!(mempool.ahead_of(0.0), Some(237_681.0));

        let bare = Mempool::read(&json!({ "count": 5 })).unwrap();
        assert_eq!((bare.vsize, bare.total_fee), (None, None));
        assert_eq!(bare.ahead_of(1.0), None);
        assert!(Mempool::read(&json!({ "feeHistogram": [] })).is_err());
    }

    #[test]
    fn a_mempool_history_reads_oldest_first() {
        // Two hours and a day carry `totalFee`; longer periods do not, and
        // average their counts.
        let history = MempoolHistory::read(&json!({
            "source": "mempool.space", "sourceUrl": "https://mempool.space/graphs/mempool",
            "fetchedAt": 1_797_759_127_000_u64, "stale": false, "period": "24h",
            "points": [
                { "timestamp": 1_797_758_698_000_u64, "count": 104_640.0, "vsize": 39_651_989.0,
                  "vbytesPerSecond": 567.0, "minFee": 0.1, "totalFee": 7_029_332.0 },
                { "timestamp": 1_797_758_578_000_u64, "count": 104_422.5, "vsize": 39_586_734.4,
                  "vbytesPerSecond": 474.4, "minFee": 0.100_000_001_490_116_12 },
                { "timestamp": 1_797_758_698_000_u64, "count": 1.0 },
                { "count": 9.0 },
                { "timestamp": 1_797_758_758_000_u64, "count": null, "vsize": "big" },
            ],
        }))
        .unwrap();
        let times: Vec<f64> = history.points.iter().map(|point| point.time_ms).collect();
        assert_eq!(
            times,
            [
                1_797_758_578_000.0,
                1_797_758_698_000.0,
                1_797_758_758_000.0
            ]
        );
        assert_eq!(history.points[0].count, Some(104_422.5));
        assert_eq!(history.points[0].inflow, Some(474.4));
        assert_eq!(history.points[1].vsize, Some(39_651_989.0));
        assert_eq!(
            (history.points[2].count, history.points[2].vsize),
            (None, None)
        );
        assert_eq!(
            history.credit.source_url,
            "https://mempool.space/graphs/mempool"
        );
        assert!(
            MempoolHistory::read(&json!({ "points": [] }))
                .unwrap()
                .points
                .is_empty()
        );
        assert!(MempoolHistory::read(&json!({ "period": "24h" })).is_err());
    }

    #[test]
    fn a_hashrate_reads_its_points_and_its_retargets() {
        let hashrate = Hashrate::read(&json!({
            "source": "mempool.space",
            "sourceUrl": "https://mempool.space/graphs/mining/hashrate-difficulty",
            "fetchedAt": 1_797_759_142_103_u64, "stale": false, "period": "3m",
            "currentHashrate": 9.218_451_765_141_103e20,
            "currentDifficulty": 134_676_186_573_113.9,
            "hashrates": [
                [1_797_638_400_000_u64, 7.889_562_370_513_639e20],
                [1_797_724_800_000_u64, 8.932_948_554_327_941e20],
                [1_797_724_800_000_u64, 1.0],
                [null, 2.0],
            ],
            "difficulty": [
                { "timestamp": 1_797_059_800_000_u64, "height": 979_776,
                  "difficulty": 134_676_186_573_113.9, "changePercent": -7.176_798_582_077_026 },
                { "timestamp": 1_795_756_640_000_u64, "height": 977_760,
                  "difficulty": 145_088_938_867_954.3, "changePercent": 7.613_694_667_816_162 },
                { "timestamp": 1_795_756_640_001_u64, "height": 1 },
            ],
        }))
        .unwrap();
        assert_eq!(hashrate.hashrates.len(), 2);
        assert_eq!(hashrate.hashrates[1].1, 8.932_948_554_327_941e20);
        assert_eq!(hashrate.current_hashrate, Some(9.218_451_765_141_103e20));
        assert_eq!(hashrate.current_difficulty, Some(134_676_186_573_113.9));
        assert_eq!(hashrate.retargets.len(), 2);
        assert_eq!(hashrate.retargets[0].time_ms, 1_795_756_640_000.0);
        assert_eq!(
            hashrate.retargets[1].change_percent,
            Some(-7.176_798_582_077_026)
        );
        assert!(Hashrate::read(&json!({ "difficulty": [] })).is_err());
    }

    #[test]
    fn revenue_reads_oldest_first_and_how_many_blocks_a_point_averages() {
        // As the live route answered on 2026-12-27, cut to its ends, out of
        // order.
        let revenue = Revenue::read(&json!({
            "source": "mempool.space",
            "sourceUrl": "https://mempool.space/graphs/mining/block-rewards",
            "fetchedAt": 1_798_352_790_227_u64, "stale": false, "period": "1y",
            "points": [
                { "timestamp": 1_766_837_705_000_u64, "avgHeight": 929_714,
                  "avgRewards": 314_139_247.0, "avgFees": 1_639_247.0,
                  "avgSubsidy": 312_500_000.0, "feeSharePercent": 0.521_821 },
                { "timestamp": 1_766_820_729_000_u64, "avgHeight": 929_689,
                  "avgRewards": 314_041_116.0, "avgFees": 1_541_116.0,
                  "avgSubsidy": 312_500_000.0, "feeSharePercent": 0.490_737 },
                { "timestamp": 1_798_339_315_000_u64, "avgHeight": 929_789,
                  "avgRewards": null, "avgFees": -1.0, "feeSharePercent": "low" },
                { "avgHeight": 1 },
            ],
        }))
        .unwrap();
        assert_eq!(revenue.points.len(), 3);
        assert_eq!(revenue.points[0].height, Some(929_689.0));
        assert_eq!(revenue.points[1].reward, Some(314_139_247.0));
        assert_eq!(revenue.points[1].fees, Some(1_639_247.0));
        assert_eq!(revenue.points[1].fee_share_percent, Some(0.521_821));
        let last = revenue.points[2];
        assert_eq!(
            (last.reward, last.fees, last.fee_share_percent),
            (None, None, None)
        );
        assert_eq!(revenue.blocks_a_point(), Some(50.0));

        let none = Revenue::read(&json!({ "points": [] })).unwrap();
        assert_eq!(none.blocks_a_point(), None);
        assert!(Revenue::read(&json!({ "period": "1y" })).is_err());
    }

    #[test]
    fn a_days_rewards_and_the_hashrate_now_are_read_or_refused() {
        let day = DayRewards::read(&json!({
            "windows": [
                { "window": "1w", "blockCount": 1008, "totalReward": 316_900_329_962.0 },
                { "window": "24h", "blockCount": 144, "totalReward": 45_168_768_436.0,
                  "totalFees": 168_768_436.0, "feeSharePercent": 0.373_64,
                  "avgFeesPerBlock": 1_172_003.0 },
            ],
        }))
        .unwrap();
        assert_eq!(
            (day.block_count, day.reward),
            (Some(144.0), Some(45_168_768_436.0))
        );
        assert_eq!(day.fees_per_block, Some(1_172_003.0));
        assert!(DayRewards::read(&json!({ "windows": [{ "window": "1w" }] })).is_err());

        let now = Overview::read(&json!({ "hashrate": 8.702e20, "tipHeight": 981_799 })).unwrap();
        assert_eq!(now.hashrate, 8.702e20);
        // No hashrate is none, never one to divide by.
        for hashrate in [json!(null), json!(0.0), json!("fast")] {
            assert!(Overview::read(&json!({ "hashrate": hashrate })).is_err());
        }
    }

    #[test]
    fn a_block_less_than_half_full_has_no_median_rate() {
        // As the live route answered on 2026-12-27, cut to three blocks.
        let mined = MinedBlocks::read(&json!({
            "blocks": [
                { "height": 981_794, "timestamp": 1_798_348_571_000_u64, "txCount": 633,
                  "weight": 1_154_902, "pool": { "slug": "viabtc", "name": "ViaBTC" },
                  "totalFees": 537_864.0, "reward": 313_037_864.0, "medianFee": 0.0,
                  "feeRange": [1.0, 1.0, 1.011, 1.363, 2.278, 4.04, 300.0] },
                { "height": 981_798, "timestamp": 1_798_350_385_000_u64, "txCount": 7278,
                  "pool": null, "totalFees": 316_990.0, "reward": 312_816_990.0,
                  "medianFee": 0.173_228, "feeRange": [0.168, 0.173, 20.1] },
                { "height": 981_793, "medianFee": 0.4, "feeRange": [1.0, 2.0] },
                { "medianFee": 1.0 },
            ],
        }))
        .unwrap();
        let heights: Vec<f64> = mined.blocks.iter().map(|block| block.height).collect();
        assert_eq!(heights, [981_798.0, 981_794.0, 981_793.0]);
        let medians: Vec<Option<f64>> = mined.blocks.iter().map(|block| block.median_fee).collect();
        assert_eq!(medians, [Some(0.173_228), None, None]);
        assert_eq!(mined.blocks[0].pool, None);
        assert_eq!(mined.blocks[1].pool.as_deref(), Some("ViaBTC"));
        assert!(MinedBlocks::read(&json!({ "blocks": null })).is_err());
    }

    #[test]
    fn a_pools_share_moves_from_the_first_week_of_all_to_the_last() {
        let dominance = Dominance::read(&json!({
            "pools": [
                { "name": "AntPool", "points": [[1000, 1e20, 0.2], [2000, 1e20, 0.5],
                                                [3000, 1e20, 0.17]] },
                { "name": "Late", "points": [[2000, 1e18, 0.01], [3000, 1e18, 0.02]] },
                { "name": "Gone", "points": [[1000, 1e18, 0.01], [2000, 1e18, 0.02]] },
                { "points": [[1000, 1e18, 0.3]] },
            ],
        }))
        .unwrap();
        assert!((dominance.change("AntPool").unwrap() + 0.03).abs() < 1e-9);
        // A week without a share is no share of nothing.
        for name in ["Late", "Gone", "Unheard Of"] {
            assert_eq!(dominance.change(name), None, "{name}");
        }
        let week = Dominance::read(&json!({
            "pools": [{ "name": "AntPool", "points": [[1000, 1e20, 0.2]] }],
        }))
        .unwrap();
        assert_eq!(week.change("AntPool"), None);
        assert!(Dominance::read(&json!({})).is_err());
    }

    #[test]
    fn an_epoch_reads_how_far_it_is_and_what_comes() {
        let epoch = Epoch::read(&json!({
            "source": "mempool.space", "sourceUrl": "https://mempool.space/mining",
            "fetchedAt": 1_797_759_127_329_u64, "stale": false,
            "progressPercent": 56.101_190_476_190_474,
            "estimatedChangePercent": -2.878_052_756_435_834,
            "estimatedRetargetAt": 1_798_306_345_510_u64, "remainingBlocks": 885,
            "remainingTimeMs": 547_218_510, "previousChangePercent": -7.176_806_430_652_192,
            "previousRetargetAt": 1_797_059_800_000_u64, "nextRetargetHeight": 981_792,
            "avgBlockTimeMs": 618_326, "adjustedAvgBlockTimeMs": 618_326,
            "expectedBlocks": 1165.545,
        }))
        .unwrap();
        assert_eq!(epoch.progress_percent, Some(56.101_190_476_190_474));
        assert_eq!(epoch.estimated_change_percent, Some(-2.878_052_756_435_834));
        assert_eq!(epoch.remaining_blocks, Some(885.0));
        assert_eq!(epoch.remaining_time_ms, Some(547_218_510.0));
        assert_eq!(epoch.next_retarget_height, Some(981_792.0));
        assert_eq!(epoch.credit.source_url, "https://mempool.space/mining");
        // A change may be below zero; what is counted may not.
        let odd = Epoch::read(&json!({ "progressPercent": 120.0, "remainingBlocks": -3 })).unwrap();
        assert_eq!(
            (odd.progress_percent, odd.remaining_blocks),
            (Some(100.0), None)
        );
        assert!(Epoch::read(&json!({ "estimatedChangePercent": 1.0 })).is_err());
    }

    #[test]
    fn a_ranking_reads_its_pools_and_leaves_out_the_nameless() {
        let pools = Pools::read(&json!({
            "source": "mempool.space", "sourceUrl": "https://mempool.space/graphs/mining/pools",
            "fetchedAt": 1_797_759_143_169_u64, "stale": false, "period": "1w",
            "blockCount": 951, "estimatedHashrate": 8.833_780_791_867_59e20,
            "estimatedHashrate3d": 8.3e20, "estimatedHashrate1w": 9.0e20,
            "pools": [
                { "slug": "foundryusa", "name": "Foundry USA", "link": "https://foundrydigital.com",
                  "rank": 1, "blockCount": 236, "share": 0.248_159_831_756_046_28,
                  "emptyBlocks": 0, "avgMatchRate": 99.98, "avgFeeDelta": -0.018_919_38 },
                { "slug": "nameless", "rank": 2 },
                { "name": "Public Pool", "rank": 16, "blockCount": 1, "share": null,
                  "emptyBlocks": "none", "avgMatchRate": 100.0, "avgFeeDelta": 0.02 },
            ],
        }))
        .unwrap();
        assert_eq!(pools.block_count, Some(951.0));
        assert_eq!(pools.estimated_hashrate, Some(8.833_780_791_867_59e20));
        assert_eq!(pools.pools.len(), 2);
        let foundry = &pools.pools[0];
        assert_eq!(
            (foundry.name.as_str(), foundry.rank, foundry.block_count),
            ("Foundry USA", Some(1.0), Some(236.0))
        );
        assert_eq!(foundry.avg_fee_delta, Some(-0.018_919_38));
        let public = &pools.pools[1];
        assert_eq!((public.share, public.empty_blocks), (None, None));
        assert_eq!(public.avg_fee_delta, Some(0.02));
        assert!(Pools::read(&json!({ "blockCount": 1 })).is_err());
    }

    #[test]
    fn a_credit_opens_only_a_page_of_mempool_space() {
        let page = |url: Value| Credit::read(&json!({ "sourceUrl": url }), &SITE).source_url;
        assert_eq!(
            page(json!("https://mempool.space/mining")),
            "https://mempool.space/mining"
        );
        assert_eq!(page(json!("https://mempool.space")), SOURCE_URL);
        for other in [
            json!("https://mempool.space.evil.example/x"),
            json!("http://mempool.space/mining"),
            json!("https://mempool.space/a b"),
            json!("javascript:alert(1)"),
            json!(7),
        ] {
            assert_eq!(page(other), SOURCE_URL);
        }
        assert_eq!(
            Credit::read(&json!({}), &SITE),
            Credit {
                source_url: SOURCE_URL.to_owned(),
                ..Credit::default()
            }
        );
    }
}
