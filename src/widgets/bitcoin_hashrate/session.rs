//! The Bitcoin Mining's session: its watches, its plot, and what its view
//! says under the plot: of the epoch under way, or of what miners earned
//! in a day.
//!
//! - The history of a period is one watched request, shared with every
//!   widget plotting the same and asked again every ten minutes: the
//!   hashrate with the retargets inside it, or what blocks earned their
//!   miners. The measure plotted says which ([`Measure::series`]), and the
//!   other is not asked for. The plot is the shared one of a measure over a
//!   period ([`PeriodPlot`], of what [`Measure`] states here).
//! - Beside the hashrate and the difficulty the epoch is watched, asked
//!   again every minute; beside what miners earn, their last day's rewards
//!   and the hashrate now ([`DayRewards`], [`Overview`]), every ten
//!   minutes. Each is watched only while its figures show: hidden, it is
//!   neither asked for nor warned of.
//! - The difficulty is plotted from the retargets: a point a day of the
//!   hashrate's, at the difficulty in force that day ([`difficulty_bars`]).
//! - The plot and the figures are made again while the widget shows; a
//!   hidden one keeps its watches and makes nothing.

use nsh_core::prelude::*;

use super::settings::{BitcoinHashrateSettings, Measure};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Credit, Ferris,
            bitcoin::{
                DayRewards, Epoch, Hashrate, MiningHistory, MiningSeries, Overview, Period,
                RevenuePoint, SATS_PER_BTC,
            },
        },
        net::Watch,
    },
    format,
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        bitcoin::{
            btc, count, counted, hashrate,
            period_plot::{PeriodMeasure, PeriodPlot},
            short,
        },
        figures::{NONE, Sign},
        plot,
        request::{self, Standing},
    },
};

/// What the plot says in its middle while it has no point: asked for, not
/// answered; answered with none; and not answered at all.
pub(super) const LOADING: &str = "Loading hashrate…";
pub(super) const EMPTY: &str = "No hashrate for this period.";
pub(super) const UNAVAILABLE: &str = "Hashrate unavailable.";
pub(super) const REVENUE_LOADING: &str = "Loading miner revenue…";
const REVENUE_EMPTY: &str = "No miner revenue for this period.";
pub(super) const REVENUE_UNAVAILABLE: &str = "Miner revenue unavailable.";
/// The hashes a second of an exahash.
const EXAHASH: f64 = 1e18;

/// The difficulty over the days `hashrate` has a point for: each day at
/// the difficulty of the last retarget before it. The days before the
/// period's first retarget are at what that retarget moved it from; a
/// period with no retarget is at the difficulty now. The days and the
/// retargets both run oldest first, so each retarget is passed once.
fn difficulty_bars(hashrate: &Hashrate) -> Vec<Candle> {
    let before = match hashrate.retargets.first() {
        Some(first) => first
            .change_percent
            .map(|percent| first.difficulty / (1.0 + percent / 100.0))
            .filter(|difficulty| difficulty.is_finite() && *difficulty > 0.0),
        None => hashrate.current_difficulty,
    };
    let mut retargets = hashrate.retargets.iter().peekable();
    let mut in_force = before;
    plot::bars_of(hashrate.hashrates.iter().filter_map(|(time_ms, _)| {
        while let Some(retarget) = retargets.next_if(|retarget| retarget.time_ms <= *time_ms) {
            in_force = Some(retarget.difficulty);
        }
        Some((*time_ms, in_force?))
    }))
}

impl PeriodMeasure for Measure {
    type History = MiningHistory;
    type Request = MiningSeries;

    /// More hashrate, or a higher difficulty, is the network growing; more
    /// revenue is its miners' gain.
    const GAINS: bool = true;

    fn request(self) -> MiningSeries {
        self.series()
    }

    fn says(self) -> [&'static str; 3] {
        match self.series() {
            MiningSeries::Hashrate => [LOADING, UNAVAILABLE, EMPTY],
            MiningSeries::Revenue => [REVENUE_LOADING, REVENUE_UNAVAILABLE, REVENUE_EMPTY],
        }
    }

    fn is_share(self) -> bool {
        self == Self::FeeShare
    }

    fn watch(ferris: &Ferris, series: MiningSeries, period: Period) -> Watch<MiningHistory> {
        ferris.watch_bitcoin_mining(series, period)
    }

    fn credit(history: &MiningHistory) -> &Credit {
        history.credit()
    }

    /// Amounts in bitcoin, a share in percent.
    fn bars(self, history: &MiningHistory) -> Vec<Candle> {
        let bitcoin = |sats: f64| sats / SATS_PER_BTC;
        let read = |point: &RevenuePoint| match self {
            Self::Hashrate | Self::Difficulty => None,
            Self::Revenue => point.reward.map(bitcoin),
            Self::Fees => point.fees.map(bitcoin),
            Self::FeeShare => point.fee_share_percent,
        };
        match (self, history) {
            (Self::Hashrate, MiningHistory::Hashrate(hashrate)) => {
                plot::bars_of(hashrate.hashrates.iter().copied())
            }
            (Self::Difficulty, MiningHistory::Hashrate(hashrate)) => difficulty_bars(hashrate),
            (_, MiningHistory::Hashrate(_)) => Vec::new(),
            (_, MiningHistory::Revenue(revenue)) => plot::bars_of(
                revenue
                    .points
                    .iter()
                    .filter_map(|point| Some((point.time_ms, read(point)?))),
            ),
        }
    }

    /// A hashrate with its unit (`921.8 EH/s`), a difficulty in short
    /// (`134.7T`), an amount as what a block has of it (`3.139 BTC a
    /// block`).
    fn written(self, value: f64) -> String {
        match self {
            Self::Hashrate => hashrate(value),
            Self::Difficulty => short(value),
            Self::Revenue | Self::Fees => format!("{} a block", btc(value)),
            Self::FeeShare => share(value),
        }
    }
}

/// A share of `percent`, to a hundredth.
fn share(percent: f64) -> String {
    format!("{percent:.2}%")
}

/// One of the epoch's figures, a cell each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EpochFigure {
    /// What the next retarget is estimated to move the difficulty by.
    Estimate,
    /// When it is due.
    Due,
    /// What the last one moved it by.
    Previous,
    /// How far apart this epoch's blocks come.
    BlockTime,
}

impl EpochFigure {
    pub const ALL: [Self; 4] = [Self::Estimate, Self::Due, Self::Previous, Self::BlockTime];

    /// What its test ids end in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Estimate => "estimate",
            Self::Due => "due",
            Self::Previous => "previous",
            Self::BlockTime => "block-time",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Estimate => "Next Retarget",
            Self::Due => "Retarget In",
            Self::Previous => "Last Retarget",
            Self::BlockTime => "Block Time",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Estimate => {
                "What the next retarget is estimated to change the difficulty by, at the pace \
                 this epoch's blocks come, and the block it takes effect at."
            }
            Self::Due => "When the next retarget is estimated to come, and the time until then.",
            Self::Previous => "What the last retarget changed the difficulty by.",
            Self::BlockTime => {
                "How far apart this epoch's blocks come on average. The difficulty is set so \
                 that they come ten minutes apart."
            }
        }
    }
}

/// One of the figures of what miners earned over the last day, a cell each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DayFigure {
    /// The subsidies and the fees.
    Revenue,
    /// The fees' part of them.
    FeeShare,
    /// The fees a block.
    Fees,
    /// What a unit of hashrate earned.
    PerHashrate,
}

impl DayFigure {
    pub const ALL: [Self; 4] = [Self::Revenue, Self::FeeShare, Self::Fees, Self::PerHashrate];

    /// What its test ids end in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Revenue => "day-revenue",
            Self::FeeShare => "day-fee-share",
            Self::Fees => "day-fees",
            Self::PerHashrate => "day-per-hashrate",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Revenue => "24h Revenue",
            Self::FeeShare => "Fee Share",
            Self::Fees => "Fees a Block",
            Self::PerHashrate => "Per EH/s",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Revenue => {
                "What miners earned over the last 144 blocks, about a day: the subsidies and \
                 the fees."
            }
            Self::FeeShare => "The fees' part of what miners earned over the last 144 blocks.",
            Self::Fees => "The fees in a block, on average over the last 144.",
            Self::PerHashrate => {
                "What an exahash a second earns a day: what miners earned over the last 144 \
                 blocks, over the network's hashrate now."
            }
        }
    }
}

/// What the cells say of `rewards` and the network `now`, one a
/// [`DayFigure`], in their order; dashes for what is missing.
pub(super) fn day_cells(rewards: Option<&DayRewards>, now: Option<&Overview>) -> Vec<Cell> {
    let reward = rewards
        .and_then(|rewards| rewards.reward)
        .map(|sats| sats / SATS_PER_BTC);
    let day = || Some("24h".to_owned());
    DayFigure::ALL
        .into_iter()
        .map(|figure| match figure {
            DayFigure::Revenue => Cell::plain(
                reward.map(btc),
                rewards
                    .and_then(|rewards| rewards.block_count)
                    .map(|blocks| counted(blocks, "block", "blocks")),
            ),
            DayFigure::FeeShare => Cell::plain(
                rewards
                    .and_then(|rewards| rewards.fee_share_percent)
                    .map(share),
                day(),
            ),
            DayFigure::Fees => Cell::plain(
                rewards
                    .and_then(|rewards| rewards.fees_per_block)
                    .map(|sats| btc(sats / SATS_PER_BTC)),
                day(),
            ),
            DayFigure::PerHashrate => Cell::plain(
                reward
                    .zip(now)
                    .map(|(reward, now)| btc(reward / (now.hashrate / EXAHASH))),
                Some("a day".to_owned()),
            ),
        })
        .collect()
}

/// A cell under the plot: what it reads, the note beside its title, and
/// which way it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub text: String,
    pub note: String,
    pub sign: Sign,
}

impl Cell {
    fn plain(text: Option<String>, note: Option<String>) -> Self {
        Self {
            text: text.unwrap_or_else(|| NONE.to_owned()),
            note: note.unwrap_or_default(),
            sign: Sign::Flat,
        }
    }

    /// A change of `percent`, colored by what shows of it.
    fn change(percent: Option<f64>, note: Option<String>) -> Self {
        let fraction = percent.map(|percent| percent / 100.0);
        Self {
            text: fraction.map_or_else(|| NONE.to_owned(), format::signed_percent),
            note: note.unwrap_or_default(),
            sign: fraction.map_or(Sign::Flat, Sign::of_percent),
        }
    }
}

/// A stretch of time in its two largest units: `6d 8h`, `3h 12m`,
/// `10m 18s`, `42s`; a smaller unit of nothing is still written
/// (`3h 0m`), where a chart measurement's time leaves it out.
pub(super) fn span(ms: f64) -> String {
    if !ms.is_finite() || ms < 0.0 {
        return NONE.to_owned();
    }
    let secs = (ms / 1000.0).round() as u64;
    let (days, hours, minutes, seconds) =
        (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, _) => format!("{minutes}m {seconds}s"),
        (0, _, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

/// What the view says of the epoch under way.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EpochBoard {
    /// How much of the epoch is mined, from 0 to 1; none until it is
    /// known.
    pub progress: Option<f64>,
    /// What is said beside the track (`56.1% · 885 blocks left`). The
    /// share is cut to a tenth, not rounded: an epoch with a block left is
    /// not 100.0% mined.
    pub progress_text: String,
    /// The cells, one an [`EpochFigure`], in their order.
    pub cells: Vec<Cell>,
    /// When the next retarget is estimated to come, in Unix milliseconds.
    pub due_at_ms: Option<f64>,
}

impl EpochBoard {
    /// What `epoch` has to show; dashes for what is missing.
    pub fn of(epoch: Option<&Epoch>) -> Self {
        let progress = epoch.and_then(|epoch| epoch.progress_percent);
        let left = epoch.and_then(|epoch| epoch.remaining_blocks);
        let progress_text = match (progress, left) {
            (None, None) => NONE.to_owned(),
            (progress, left) => [
                progress.map(|percent| format!("{:.1}%", (percent * 10.0).floor() / 10.0)),
                left.map(|left| format!("{} left", counted(left, "block", "blocks"))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        };
        let cells = EpochFigure::ALL
            .into_iter()
            .map(|figure| match figure {
                EpochFigure::Estimate => Cell::change(
                    epoch.and_then(|epoch| epoch.estimated_change_percent),
                    epoch
                        .and_then(|epoch| epoch.next_retarget_height)
                        .map(|height| format!("at {}", count(height))),
                ),
                EpochFigure::Due => Cell::plain(
                    epoch.and_then(|epoch| epoch.remaining_time_ms).map(span),
                    None,
                ),
                EpochFigure::Previous => {
                    Cell::change(epoch.and_then(|epoch| epoch.previous_change_percent), None)
                }
                EpochFigure::BlockTime => Cell::plain(
                    epoch.and_then(|epoch| epoch.avg_block_time_ms).map(span),
                    Some("target 10m".to_owned()),
                ),
            })
            .collect();
        Self {
            progress: progress.map(|percent| (percent / 100.0).clamp(0.0, 1.0)),
            progress_text,
            cells,
            due_at_ms: epoch.and_then(|epoch| epoch.estimated_retarget_at_ms),
        }
    }

    /// The note beside `figure`'s title: its cell's, or for when the
    /// retarget is due, the day and the time on the clock `prefs` set.
    pub fn note(&self, figure: EpochFigure, prefs: ClockPrefs) -> String {
        match (figure, self.due_at_ms) {
            (EpochFigure::Due, Some(at)) => {
                clock::format_day_time((at / 1000.0).floor() as i64, prefs)
            }
            _ => self
                .cell(figure)
                .map(|cell| cell.note.clone())
                .unwrap_or_default(),
        }
    }

    /// The cell of `figure`.
    pub fn cell(&self, figure: EpochFigure) -> Option<&Cell> {
        let at = EpochFigure::ALL
            .iter()
            .position(|listed| *listed == figure)?;
        self.cells.get(at)
    }
}

/// A Bitcoin Mining's session state: its watches, its plot, and what its
/// view says under it.
pub(crate) struct BitcoinHashrateSession {
    /// The history of the period, and its plot.
    pub(super) plot: PeriodPlot<Measure>,
    /// How the epoch's request stands, the last day's rewards' and the
    /// hashrate's now; loading while it is not watched.
    pub(super) epoch_standing: Memo<Standing>,
    pub(super) rewards_standing: Memo<Standing>,
    pub(super) now_standing: Memo<Standing>,
    /// What is said of the epoch, made again while the widget shows.
    pub(super) board: Signal<EpochBoard>,
    /// What is said of the last day's rewards, one a [`DayFigure`], in
    /// their order, made again while the widget shows.
    pub(super) day: Signal<Vec<Cell>>,
}

impl BitcoinHashrateSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BitcoinHashrateSettings>,
    ) -> Self {
        let plot = PeriodPlot::new(scope, ferris.clone(), settings);
        // Only the figures that show are watched: the epoch's beside the
        // hashrate, the day's beside what miners earn.
        let shown =
            move |series| computed(move || settings.with(|settings| settings.figures_of(series)));
        let (epoch_shown, day_shown) =
            (shown(MiningSeries::Hashrate), shown(MiningSeries::Revenue));
        let epoch = {
            let ferris = ferris.clone();
            request::follow_while(scope, epoch_shown, move || ferris.watch_bitcoin_epoch())
        };
        let rewards = {
            let ferris = ferris.clone();
            request::follow_while(scope, day_shown, move || ferris.watch_bitcoin_rewards())
        };
        let now = request::follow_while(scope, day_shown, move || ferris.watch_bitcoin_overview());
        let epoch_standing =
            computed(move || Standing::read(epoch.get(), |epoch| epoch.credit.stale));
        let rewards_standing =
            computed(move || Standing::read(rewards.get(), |rewards| rewards.credit.stale));
        let now_standing = computed(move || Standing::read(now.get(), |now| now.credit.stale));

        let board = signal(EpochBoard::of(None));
        let day = signal(day_cells(None, None));
        scope.while_visible(move || {
            effect(move || {
                let next = EpochBoard::of(request::data_of(epoch.get()).as_deref());
                if board.with_untracked(|board| *board != next) {
                    board.set(next);
                }
            });
            effect(move || {
                let rewards = request::data_of(rewards.get());
                let now = request::data_of(now.get());
                let next = day_cells(rewards.as_deref(), now.as_deref());
                if day.with_untracked(|day| *day != next) {
                    day.set(next);
                }
            });
        });
        Self {
            plot,
            epoch_standing,
            rewards_standing,
            now_standing,
            board,
            day,
        }
    }
}
