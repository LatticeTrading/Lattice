//! What the tests of the widgets that show Bitcoin's network share: the
//! routes of a stubbed Ferris ([`routes`], for
//! [`crate::widgets::common::ferris_bench`]) that answer as the live one
//! does (shapes and figures read off it on 2026-12-20, the blocks' and
//! the miners' on 2026-12-27, its lists cut short), and what they answer
//! ([`answered`]).

use std::sync::Arc;

use nsh_engine::HttpRequest;
use nsh_testing::{StubReply, StubRoute};
use serde_json::{Value, json};

use crate::widgets::common::ferris_bench::{FERRIS, Routes, answer, member, route_of};

/// A day and a minute, in milliseconds.
const DAY_MS: u64 = 86_400_000;
const MINUTE_MS: u64 = 60_000;
/// When the stubbed Ferris got its replies: Dec 20 2026 09:32 UTC.
pub(crate) const FETCHED_MS: u64 = 1_797_759_126_700;
/// The start of the latest day of the stubbed hashrate, and its first
/// day's and latest day's hashrate, a day's apart by [`HASHRATE_STEP`].
const LATEST_DAY_MS: u64 = 1_797_724_800_000;
pub(crate) const LATEST_HASHRATE: f64 = 8.932_948_554_327_941e20;
pub(crate) const HASHRATE_STEP: f64 = 1e18;
/// The stubbed mempool's virtual size now, and when its history over a
/// day, two hours and longer began.
pub(crate) const VSIZE_NOW: f64 = 39_651_989.0;
pub(crate) const VSIZE_DAY_AGO: f64 = 49_801_778.0;
pub(crate) const VSIZE_HOURS_AGO: f64 = 40_000_000.0;
pub(crate) const VSIZE_LONG_AGO: f64 = 30_000_000.0;

/// How the stubbed Ferris answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
    /// As the live one does while mempool.space answers it.
    Well,
    /// Its last good copies: mempool.space is not answering.
    Stale,
    /// Nothing: mempool.space's budget is spent and it has no copy.
    Limited,
}

/// What every reply says of itself, credited to `page`, fresh.
fn credited(page: &str, mut reply: Value) -> Value {
    let members = reply.as_object_mut().expect("a reply is an object");
    members.insert("source".to_owned(), json!("mempool.space"));
    members.insert("sourceUrl".to_owned(), json!(page));
    members.insert("fetchedAt".to_owned(), json!(FETCHED_MS));
    members.insert("stale".to_owned(), json!(false));
    reply
}

/// The fee market: the rates recommended, and the queue cut into three
/// blocks, the last standing for all the rest.
fn fees() -> Value {
    json!({
        "recommended": {
            "fastest": 1.0, "halfHour": 0.5, "hour": 0.235, "economy": 0.2, "minimum": 0.1,
        },
        "projectedBlocks": [
            { "blockSize": 1_860_374.0, "blockVsize": 997_877.75, "txCount": 5344,
              "totalFees": 791_090.0, "medianFee": 0.236_266_666_666_666_74,
              "feeRange": [0.234_472_542_588_085_92, 0.236, 0.236, 0.236,
                           0.236_266_666_666_666_68, 1.202_846_975_088_967_9,
                           30.160_427_807_486_63] },
            { "blockSize": 1_644_709.0, "blockVsize": 997_994.5, "txCount": 7784,
              "totalFees": 234_505.0, "medianFee": 0.236,
              "feeRange": [0.225_865_209_471_766_86, 0.232_120_451_693_851_95, 0.234, 0.236,
                           0.236, 0.236, 0.236] },
            { "blockSize": 106_532_864.0, "blockVsize": 32_142_506.75, "txCount": 52_942,
              "totalFees": 3_842_845.0, "medianFee": 0.12,
              "feeRange": [0.1, 0.1, 0.104, 0.105, 0.12, 0.12, 0.12, 0.12, 0.12, 0.15, 0.175] },
        ],
    })
}

/// What waits: its bands, highest rate first, add up to its size.
fn mempool() -> Value {
    json!({
        "count": 102_949, "vsize": 39_103_561.0, "totalFee": 5_929_574.0,
        "feeHistogram": [
            [30.160_427, 3_561.0],
            [1.202_846, 400_000.0],
            [0.5, 600_000.0],
            [0.236, 3_100_000.0],
            [0.2, 5_000_000.0],
            [0.12, 29_971_448.0],
            [0.0, 28_552.0],
        ],
    })
}

/// The mempool over `period`: minutes over two hours or a day (two of
/// them out of order, as mempool.space sends them), days over longer,
/// each ending at [`VSIZE_NOW`].
fn history(period: &str) -> Value {
    let latest = FETCHED_MS - 428_700;
    let point = |time: u64, count: f64, vsize: f64, inflow: f64| {
        json!({
            "timestamp": time, "count": count, "vsize": vsize,
            "vbytesPerSecond": inflow, "minFee": 0.1, "totalFee": vsize / 6.0,
        })
    };
    let (step, began) = match period {
        "2h" => (MINUTE_MS, VSIZE_HOURS_AGO),
        "24h" => (MINUTE_MS, VSIZE_DAY_AGO),
        _ => (DAY_MS, VSIZE_LONG_AGO),
    };
    let mut points = vec![
        point(latest - 4 * step, 109_029.0, began, 884.0),
        point(latest - 2 * step, 105_100.0, 44_000_000.0, 640.0),
        point(latest - 3 * step, 106_998.0, 48_829_113.0, 722.0),
        point(latest - step, 104_508.0, 39_618_800.0, 513.0),
        point(latest, 104_640.0, VSIZE_NOW, 567.0),
    ];
    if step == DAY_MS {
        // Averages carry no fee total.
        for point in &mut points {
            point.as_object_mut().unwrap().remove("totalFee");
        }
    }
    json!({ "period": period, "points": points, "feeLevels": [] })
}

/// How many days of hashrate `period` holds.
pub(crate) fn hashrate_days(period: &str) -> u64 {
    match period {
        "1m" => 30,
        "3m" => 91,
        _ => 365,
    }
}

/// The hashrate a day over `period`, rising by [`HASHRATE_STEP`] a day to
/// [`LATEST_HASHRATE`], with the four retargets of its last three months.
fn hashrate(period: &str) -> Value {
    let days = hashrate_days(period);
    let hashrates: Vec<Value> = (0..days)
        .rev()
        .map(|ago| {
            json!([
                LATEST_DAY_MS - ago * DAY_MS,
                LATEST_HASHRATE - ago as f64 * HASHRATE_STEP
            ])
        })
        .collect();
    json!({
        "period": period,
        "currentHashrate": 9.218_451_765_141_103e20,
        "currentDifficulty": 134_676_186_573_113.9,
        "hashrates": hashrates,
        "difficulty": [
            { "timestamp": 1_791_011_796_000_u64, "height": 969_696,
              "difficulty": 132_716_002_350_731.3, "changePercent": -0.030_899_047_851_562_5 },
            { "timestamp": 1_792_154_251_000_u64, "height": 971_712,
              "difficulty": 140_577_680_051_919.6, "changePercent": 5.923_700_332_641_602 },
            { "timestamp": 1_795_756_640_000_u64, "height": 977_760,
              "difficulty": 145_088_938_867_954.3, "changePercent": 7.613_694_667_816_162 },
            { "timestamp": 1_797_059_800_000_u64, "height": 979_776,
              "difficulty": 134_676_186_573_113.9, "changePercent": -7.176_798_582_077_026 },
        ],
    })
}

/// The epoch under way.
fn epoch() -> Value {
    json!({
        "progressPercent": 56.101_190_476_190_474,
        "estimatedChangePercent": -2.878_052_756_435_834,
        "estimatedRetargetAt": 1_798_306_345_510_u64,
        "remainingBlocks": 885,
        "remainingTimeMs": 547_218_510_u64,
        "previousChangePercent": -7.176_806_430_652_192,
        "previousRetargetAt": 1_797_059_800_000_u64,
        "nextRetargetHeight": 981_792,
        "avgBlockTimeMs": 618_326,
        "adjustedAvgBlockTimeMs": 618_326,
        "expectedBlocks": 1165.545,
    })
}

/// The pools ranked over `period`: a week's as the live route's first
/// three and its last, four times the blocks over anything else.
fn pools(period: &str) -> Value {
    let times = if period == "1w" { 1 } else { 4 };
    let pool =
        |slug: &str, name: &str, rank: u64, blocks: u64, empty: u64, matched: f64, delta: Value| {
            json!({
                "slug": slug, "name": name, "link": "https://example.com", "rank": rank,
                "blockCount": blocks * times, "share": blocks as f64 / 951.0,
                "emptyBlocks": empty, "avgMatchRate": matched, "avgFeeDelta": delta,
            })
        };
    json!({
        "period": period,
        "blockCount": 951 * times,
        "estimatedHashrate": 8.833_780_791_867_59e20,
        "estimatedHashrate3d": 8.307_508_024_085_167e20,
        "estimatedHashrate1w": 9.067_661_898_014_31e20,
        "pools": [
            pool("foundryusa", "Foundry USA", 1, 236, 0, 99.98, json!(-0.018_919_38)),
            pool("antpool", "AntPool", 2, 201, 1, 99.39, json!(-0.041_965_66)),
            pool("f2pool", "F2Pool", 3, 130, 2, 99.2, json!(0.006_632_26)),
            pool("braiinssolo", "Braiins Solo", 17, 1, 0, 100.0, Value::Null),
        ],
    })
}

/// What blocks earned over `period`: a point a day, 50 blocks each, whose
/// fees fall from 0.02 BTC a block to the latest day's 0.0125 BTC.
fn revenue(period: &str) -> Value {
    let days = hashrate_days(period);
    let points: Vec<Value> = (0..days)
        .rev()
        .map(|ago| {
            let fees = if ago + 1 == days { 2e6 } else { 1.25e6 };
            let reward = 312.5e6 + fees;
            json!({
                "timestamp": LATEST_DAY_MS - ago * DAY_MS, "avgHeight": 980_000 - ago * 50,
                "avgRewards": reward, "avgFees": fees, "avgSubsidy": 312.5e6,
                "feeSharePercent": fees / reward * 100.0,
            })
        })
        .collect();
    json!({ "period": period, "points": points })
}

/// What miners earned over the last blocks, of a day and a week.
fn rewards() -> Value {
    json!({
        "windows": [
            { "window": "24h", "startHeight": 981_656, "endHeight": 981_799, "blockCount": 144,
              "totalReward": 45_168_768_436.0, "totalFees": 168_768_436.0,
              "totalSubsidy": 45_000_000_000.0, "feeSharePercent": 0.373_639_667_061_388_6,
              "txCount": 820_325, "avgFeesPerBlock": 1_172_003.027_777_777_8,
              "avgFeePerTx": 205.733, "avgTxPerBlock": 5696.7 },
            { "window": "1w", "startHeight": 980_792, "endHeight": 981_799, "blockCount": 1008,
              "totalReward": 316_900_329_962.0, "totalFees": 1_900_329_962.0,
              "totalSubsidy": 315_000_000_000.0, "feeSharePercent": 0.599_661 },
        ],
    })
}

/// The blocks mined last: one of a pool, one of none known, and one less
/// than half full, whose median mempool.space says is 0.
fn blocks() -> Value {
    json!({
        "blocks": [
            { "height": 981_799, "timestamp": 1_798_351_318_000_u64, "txCount": 1614,
              "weight": 2_404_303, "pool": { "slug": "viabtc", "name": "ViaBTC" },
              "totalFees": 1_352_858.0, "reward": 313_852_858.0,
              "medianFee": 1.001_107_133_940_476_7, "avgFeeRate": 2.0,
              "feeRange": [1.0, 1.0, 1.0, 1.316, 2.113, 3.841, 76.608] },
            { "height": 981_798, "timestamp": 1_798_350_385_000_u64, "txCount": 7278,
              "weight": 3_996_279, "pool": null, "totalFees": 316_990.0,
              "reward": 312_816_990.0, "medianFee": 0.173_228_346_456_692_9,
              "avgFeeRate": 0.0, "feeRange": [0.168, 0.168, 0.171, 0.173, 0.174, 0.179, 20.1] },
            { "height": 981_794, "timestamp": 1_798_348_571_000_u64, "txCount": 633,
              "weight": 1_154_902, "pool": { "slug": "viabtc", "name": "ViaBTC" },
              "totalFees": 537_864.0, "reward": 313_037_864.0, "medianFee": 0.0,
              "avgFeeRate": 1.0, "feeRange": [1.0, 1.0, 1.011, 1.363, 2.278, 4.04, 300.0] },
        ],
    })
}

/// The larger pools' shares over three weeks: Foundry USA's fell by 1.5
/// points, AntPool's rose by 0.84, F2Pool has none in the first week.
fn dominance(period: &str) -> Value {
    const WEEK_MS: u64 = 7 * DAY_MS;
    let week = |ago: u64, share: f64| json!([LATEST_DAY_MS - ago * WEEK_MS, share * 1e21, share]);
    json!({
        "period": period,
        "pools": [
            { "name": "Foundry USA", "points": [week(2, 0.265), week(1, 0.3), week(0, 0.25)] },
            { "name": "AntPool", "points": [week(2, 0.1963), week(1, 0.2), week(0, 0.2047)] },
            { "name": "F2Pool", "points": [week(1, 0.13), week(0, 0.1354)] },
        ],
    })
}

/// What the stubbed Ferris answers at `path` (under `/v1/bitcoin/`) for
/// `period` while mempool.space answers it; nothing at a path it has no
/// route for.
pub(crate) fn answered(path: &str, period: &str) -> Option<Value> {
    let (page, body) = match path {
        "fees" => ("https://mempool.space", fees()),
        "mempool" => ("https://mempool.space", mempool()),
        "mempool/history" => ("https://mempool.space/graphs/mempool", history(period)),
        "hashrate" => (
            "https://mempool.space/graphs/mining/hashrate-difficulty",
            hashrate(period),
        ),
        "overview" => (
            "https://mempool.space",
            json!({ "tipHeight": 981_799, "hashrate": 8.702_049_696_807_881e20 }),
        ),
        "blocks" => ("https://mempool.space/blocks", blocks()),
        "blocks/revenue" => (
            "https://mempool.space/graphs/mining/block-rewards",
            revenue(period),
        ),
        "mining/rewards" => (
            "https://mempool.space/graphs/mining/block-rewards",
            rewards(),
        ),
        "mining/dominance" => (
            "https://mempool.space/graphs/mining/pools-dominance",
            dominance(period),
        ),
        "difficulty-adjustment" => ("https://mempool.space/mining", epoch()),
        "mining/pools" => ("https://mempool.space/graphs/mining/pools", pools(period)),
        _ => return None,
    };
    Some(credited(page, body))
}

/// Answers the stubbed Ferris's Bitcoin routes in `mood`.
fn stub(mood: Mood, request: &HttpRequest, reply: StubReply) {
    let (path, query) = route_of(request);
    let path = path.strip_prefix("/v1/bitcoin/").unwrap_or_default();
    let period = member(&query, "period").unwrap_or_default();
    let (status, body) = match (mood, answered(path, period)) {
        (Mood::Limited, _) => (
            503,
            json!({
                "code": "UPSTREAM_RATE_LIMITED",
                "message": "mempool.space's request budget is spent",
            }),
        ),
        (_, Some(mut body)) => {
            body["stale"] = json!(mood == Mood::Stale);
            (200, body)
        }
        (_, None) => (
            404,
            json!({ "code": "NOT_FOUND", "message": "no such route" }),
        ),
    };
    answer(reply, status, &body);
}

/// The stubbed Ferris's Bitcoin routes, answered in `mood`.
pub(crate) fn routes(mood: Mood) -> Routes {
    vec![(
        format!("GET {FERRIS}/v1/bitcoin/*"),
        StubRoute::Handler(Arc::new(move |request, reply| stub(mood, &request, reply))),
    )]
}
