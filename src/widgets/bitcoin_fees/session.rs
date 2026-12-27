//! The Bitcoin Fees' session: its watches, and what its view reads of
//! them.
//!
//! - The fee rates with the projected blocks, and the mempool, are each
//!   one watched request, shared with every widget showing the same and
//!   asked again every 30 seconds
//!   ([`LIVE_REFRESH`](crate::data::ferris::bitcoin::LIVE_REFRESH)).
//! - The blocks mined last are another, watched only while the settings
//!   show them.
//! - What the view reads ([`Board`]) is made again from a new reply while
//!   the widget shows; a hidden one keeps its watches and makes nothing.

use nsh_core::prelude::*;

use super::settings::BitcoinFeesSettings;
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            bitcoin::{
                BLOCK_VSIZE, Fees, Mempool, MinedBlock, MinedBlocks, ProjectedBlock, Recommended,
                SATS_PER_BTC,
            },
        },
        net::{QueryState, Watch},
    },
    format::reaches,
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        bitcoin::{btc, count, counted, fee_rate, fee_rate_unit, vsize},
        figures::NONE,
        request::{self, Standing},
    },
};

/// What the strip says until the rates came.
pub(super) const LOADING: &str = "Loading fee rates…";
/// What the blocks' table says of a queue with nothing in it.
pub(super) const NO_BLOCKS: &str = "No blocks projected.";
/// What the mined blocks' table says of a reply without one.
pub(super) const NO_MINED: &str = "No mined blocks.";
/// How far apart blocks come, in minutes: what a projected block's place
/// in the queue is said in.
const BLOCK_MINUTES: usize = 10;

/// One of the rates mempool.space recommends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tier {
    Fastest,
    HalfHour,
    Hour,
    Economy,
    Minimum,
}

impl Tier {
    /// Every tier, dearest first.
    pub const ALL: [Self; 5] = [
        Self::Fastest,
        Self::HalfHour,
        Self::Hour,
        Self::Economy,
        Self::Minimum,
    ];

    /// What its test ids end in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Fastest => "fastest",
            Self::HalfHour => "half-hour",
            Self::Hour => "hour",
            Self::Economy => "economy",
            Self::Minimum => "minimum",
        }
    }

    /// Its cell's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Fastest => "Fastest",
            Self::HalfHour => "Half Hour",
            Self::Hour => "Hour",
            Self::Economy => "Economy",
            Self::Minimum => "Minimum",
        }
    }

    /// What paying it gets, for its tooltip.
    fn meaning(self) -> &'static str {
        match self {
            Self::Fastest => "The rate to confirm in the next block.",
            Self::HalfHour => "The rate to confirm within about half an hour.",
            Self::Hour => "The rate to confirm within about an hour.",
            Self::Economy => "The rate for a transaction in no hurry.",
            Self::Minimum => "The lowest rate nodes relay: less never confirms.",
        }
    }

    /// Its rate among `recommended`.
    fn rate(self, recommended: &Recommended) -> Option<f64> {
        match self {
            Self::Fastest => recommended.fastest,
            Self::HalfHour => recommended.half_hour,
            Self::Hour => recommended.hour,
            Self::Economy => recommended.economy,
            Self::Minimum => recommended.minimum,
        }
    }
}

/// A figure's cell: what it reads, the note beside its title, its
/// tooltip, and whether there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Figure {
    pub text: String,
    pub note: String,
    pub hint: String,
    pub known: bool,
}

impl Figure {
    /// A figure of `text`.
    fn of(text: String, note: String, hint: &str) -> Self {
        Self {
            text,
            note,
            hint: hint.to_owned(),
            known: true,
        }
    }

    /// A figure there is none of.
    fn none(hint: &str) -> Self {
        Self {
            text: NONE.to_owned(),
            note: String::new(),
            hint: hint.to_owned(),
            known: false,
        }
    }
}

/// What waits, a cell each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Waiting {
    Count,
    Size,
    Fees,
    NextBlock,
}

impl Waiting {
    pub const ALL: [Self; 4] = [Self::Count, Self::Size, Self::Fees, Self::NextBlock];

    pub fn id(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Size => "size",
            Self::Fees => "fees",
            Self::NextBlock => "next-block",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Count => "Unconfirmed",
            Self::Size => "Backlog",
            Self::Fees => "Fees Waiting",
            Self::NextBlock => "Next Block Fees",
        }
    }
}

/// A projected block's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BlockRow {
    /// When it is due (`~10m`), or `Later` for the one that stands for the
    /// rest of the queue.
    pub due: String,
    /// The rate half its transactions pay more than.
    pub median: String,
    /// The lowest and the highest rate in it.
    pub range: String,
    /// The fees it collects.
    pub fees: String,
    /// How many transactions it holds.
    pub transactions: String,
    /// Its virtual size.
    pub size: String,
    /// What its tooltip says.
    pub hint: String,
}

/// When the block `place` blocks from now (from 0) is due: `~10m`,
/// `~1h 20m`.
fn due_in(place: usize) -> String {
    let minutes = (place + 1) * BLOCK_MINUTES;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("~{minutes}m"),
        (hours, 0) => format!("~{hours}h"),
        (hours, minutes) => format!("~{hours}h {minutes}m"),
    }
}

/// An amount of satoshis: as they are while they round to below a million
/// (`791,090 sats`), in bitcoin from there (`0.0593 BTC`, `3.144 BTC`,
/// `452.39 BTC`), to the places of what it rounds to (`0.99996 BTC` reads
/// `1.000 BTC`).
pub(super) fn sats(amount: f64) -> String {
    if !amount.is_finite() {
        return NONE.to_owned();
    }
    if !reaches(amount.abs(), 1_000_000.0, 0) {
        return counted(amount, "sat", "sats");
    }
    btc(amount / SATS_PER_BTC)
}

/// What `write` makes of `figure`; a dash for none.
fn read(figure: Option<f64>, write: fn(f64) -> String) -> String {
    figure.map_or_else(|| NONE.to_owned(), write)
}

/// How many blocks `vbytes` of transactions fill, the last one counted
/// whole: `40 blocks`, `1 block`.
pub(super) fn blocks_deep(vbytes: f64) -> String {
    counted((vbytes / BLOCK_VSIZE).ceil().max(0.0), "block", "blocks")
}

impl BlockRow {
    /// The row of `block`, the one `place` blocks from now.
    fn of(place: usize, block: &ProjectedBlock) -> Self {
        let deep = block.blocks() > 1.0;
        let range = match (block.fee_range.first(), block.fee_range.last()) {
            (Some(low), Some(high)) => format!("{} – {}", fee_rate(*low), fee_rate(*high)),
            _ => NONE.to_owned(),
        };
        let hint = if deep {
            format!(
                "Everything left in the queue: about {} more.",
                blocks_deep(block.vsize.unwrap_or_default())
            )
        } else if place == 0 {
            "The next block, as mempool.space projects it from the queue.".to_owned()
        } else {
            format!("The block {} from now, as the queue stands.", place + 1)
        };
        Self {
            due: if deep {
                "Later".to_owned()
            } else {
                due_in(place)
            },
            median: read(block.median_fee, fee_rate),
            range,
            fees: read(block.total_fees, sats),
            transactions: read(block.tx_count, count),
            size: read(block.vsize, vsize),
            hint,
        }
    }
}

/// A mined block's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MinedRow {
    pub height: String,
    /// The pool that found it.
    pub pool: String,
    /// The fee rate at its middle.
    pub median: String,
    /// The fees it collected.
    pub fees: String,
    /// How many transactions it holds.
    pub transactions: String,
    /// What its miner earned.
    reward: Option<String>,
    /// When it was mined, in seconds since the Unix epoch.
    mined_at: Option<i64>,
}

impl MinedRow {
    fn of(block: &MinedBlock) -> Self {
        Self {
            height: count(block.height),
            pool: block.pool.clone().unwrap_or_else(|| NONE.to_owned()),
            median: read(block.median_fee, fee_rate),
            fees: read(block.total_fees, sats),
            transactions: read(block.tx_count, count),
            reward: block.reward.map(sats),
            mined_at: block.time_ms.map(|ms| (ms / 1000.0).floor() as i64),
        }
    }

    /// How long ago it was mined, `now` in seconds since the Unix epoch.
    pub fn age(&self, now: i64) -> String {
        self.mined_at
            .map_or_else(|| NONE.to_owned(), |mined| age(now - mined))
    }

    /// Its tooltip: when it was mined, on the clock `prefs` set, and what
    /// that earned.
    pub fn hint(&self, prefs: ClockPrefs) -> String {
        let mined = self.mined_at.map_or_else(
            || "Mined".to_owned(),
            |at| format!("Mined {}", clock::format_day_time(at, prefs)),
        );
        match &self.reward {
            Some(reward) => format!("{mined}, for {reward} with the subsidy."),
            None => format!("{mined}."),
        }
    }
}

/// How long ago `seconds` is, in whole minutes, its two largest units:
/// `12m`, `1h 5m`, `2d 3h`. A miner's clock may run ahead: a block dated
/// after now reads as one of this minute, `<1m`.
pub(super) fn age(seconds: i64) -> String {
    let minutes = seconds / 60;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        _ if minutes < 1 => "<1m".to_owned(),
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h {minutes}m"),
        (days, hours, _) => format!("{days}d {hours}h"),
    }
}

/// What the view reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Board {
    /// The recommended rates, one a [`Tier`], in their order.
    pub rates: Vec<Figure>,
    /// What waits, one a [`Waiting`], in their order.
    pub waiting: Vec<Figure>,
    /// The projected blocks, the next one first.
    pub blocks: Vec<BlockRow>,
    /// The mined blocks, the newest first.
    pub mined: Vec<MinedRow>,
}

impl Board {
    /// What `fees`, `mempool` and `mined` have to show; dashes for what is
    /// missing.
    pub fn of(fees: Option<&Fees>, mempool: Option<&Mempool>, mined: Option<&MinedBlocks>) -> Self {
        let rates = Tier::ALL
            .into_iter()
            .map(|tier| rate_of(tier, fees, mempool))
            .collect();
        let waiting = Waiting::ALL
            .into_iter()
            .map(|figure| waiting_of(figure, fees, mempool))
            .collect();
        let blocks = fees.map_or_else(Vec::new, |fees| {
            fees.projected
                .iter()
                .enumerate()
                .map(|(place, block)| BlockRow::of(place, block))
                .collect()
        });
        let mined = mined.map_or_else(Vec::new, |mined| {
            mined.blocks.iter().map(MinedRow::of).collect()
        });
        Self {
            rates,
            waiting,
            blocks,
            mined,
        }
    }

    /// The figure of `tier`.
    pub fn rate(&self, tier: Tier) -> Option<&Figure> {
        let at = Tier::ALL.iter().position(|listed| *listed == tier)?;
        self.rates.get(at)
    }

    /// The figure of what waits.
    pub fn waits(&self, figure: Waiting) -> Option<&Figure> {
        let at = Waiting::ALL.iter().position(|listed| *listed == figure)?;
        self.waiting.get(at)
    }
}

/// The cell of `tier`: its rate, and in its tooltip what it gets and how
/// much of the queue pays as much or more.
fn rate_of(tier: Tier, fees: Option<&Fees>, mempool: Option<&Mempool>) -> Figure {
    let Some(rate) = fees.and_then(|fees| tier.rate(&fees.recommended)) else {
        return Figure::none(tier.meaning());
    };
    let ahead = mempool
        .and_then(|mempool| mempool.ahead_of(rate))
        .map(|ahead| {
            format!(
                "\n{} waits at {} or more ({}).",
                vsize(ahead),
                fee_rate_unit(rate),
                blocks_deep(ahead)
            )
        })
        .unwrap_or_default();
    Figure::of(
        fee_rate(rate),
        "sat/vB".to_owned(),
        &format!("{}{ahead}", tier.meaning()),
    )
}

/// The cell of what waits.
fn waiting_of(figure: Waiting, fees: Option<&Fees>, mempool: Option<&Mempool>) -> Figure {
    let next = fees.and_then(|fees| fees.projected.first());
    let (value, note, hint) = match figure {
        Waiting::Count => (
            mempool.and_then(|mempool| mempool.count).map(count),
            "txs".to_owned(),
            "The transactions waiting to confirm.",
        ),
        Waiting::Size => {
            let size = mempool.and_then(|mempool| mempool.vsize);
            (
                size.map(vsize),
                size.map(blocks_deep).unwrap_or_default(),
                "The virtual size of everything waiting, and the blocks it fills: a block \
                 holds a million virtual bytes.",
            )
        }
        Waiting::Fees => (
            mempool.and_then(|mempool| mempool.total_fee).map(sats),
            String::new(),
            "The fees everything waiting pays together.",
        ),
        Waiting::NextBlock => (
            next.and_then(|next| next.total_fees).map(sats),
            next.and_then(|next| next.median_fee)
                .map(|median| format!("median {}", fee_rate(median)))
                .unwrap_or_default(),
            "The fees the next block collects as the queue stands, and its median rate in \
             sat/vB.",
        ),
    };
    match value {
        Some(text) => Figure::of(text, note, hint),
        None => Figure::none(hint),
    }
}

/// A Bitcoin Fees' session state: its watches, and what its view reads.
pub(crate) struct BitcoinFeesSession {
    /// The fee rates and projected blocks, as watched.
    pub(super) fees: ReadSignal<QueryState<Fees>>,
    /// How each stands.
    pub(super) fees_standing: Memo<Standing>,
    pub(super) mempool_standing: Memo<Standing>,
    /// Loading while the mined blocks are hidden, and not watched.
    pub(super) mined_standing: Memo<Standing>,
    /// What the view reads, made again while the widget shows.
    pub(super) board: Signal<Board>,
    /// The fees' and the mempool's watches, held while the widget is in
    /// the workspace.
    _watches: (Watch<Fees>, Watch<Mempool>),
}

impl BitcoinFeesSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BitcoinFeesSettings>,
    ) -> Self {
        // The fees and the mempool are the same requests whatever the
        // settings: watched once, under the session.
        let watches = scope.run(|| (ferris.watch_bitcoin_fees(), ferris.watch_bitcoin_mempool()));
        let (fees, mempool) = (watches.0.state(), watches.1.state());
        let fees_standing =
            computed(move || Standing::read(Some(fees), |fees: &Fees| fees.credit.stale));
        let mempool_standing = computed(move || {
            Standing::read(Some(mempool), |mempool: &Mempool| mempool.credit.stale)
        });
        let mined_shown = computed(move || settings.with(BitcoinFeesSettings::mined));
        let mined =
            request::follow_while(scope, mined_shown, move || ferris.watch_bitcoin_blocks());
        let mined_standing =
            computed(move || Standing::read(mined.get(), |mined| mined.credit.stale));

        let board = signal(Board::of(None, None, None));
        scope.while_visible(move || {
            effect(move || {
                let fees = fees.with(|state| state.data.clone());
                let mempool = mempool.with(|state| state.data.clone());
                let mined = request::data_of(mined.get());
                let next = Board::of(fees.as_deref(), mempool.as_deref(), mined.as_deref());
                if board.with_untracked(|board| *board != next) {
                    board.set(next);
                }
            });
        });

        Self {
            fees,
            fees_standing,
            mempool_standing,
            mined_standing,
            board,
            _watches: watches,
        }
    }
}
