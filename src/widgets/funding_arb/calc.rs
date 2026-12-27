//! The Funding Arb Finder's arithmetic, apart from where its figures come
//! from: perpetuals' annualised funding ([`Quote`]) grouped by base asset,
//! the two venues each asset is best held long and short on once their fees
//! are paid ([`opportunities`]), what holding that pair costs ([`Cost`]) and
//! what it pays a year before and after ([`rank`]). There are thousands of
//! perpetuals and a hundred pairs to show, so they are compared where their
//! statistics are, and only a pair shown is copied out of them
//! ([`Ranked::keep`]).
//!
//! Every rate here is a percentage a year (simple, not compounded), as the
//! API restates a funding rate whatever interval its venue pays it on, so
//! an hourly venue and an eight-hourly one compare as they are.
//!
//! What a pair costs is known in full, in part or not at all, and says which
//! ([`Total`]): a fee nobody published, a book nobody read and a size that
//! does not fit are never a cost of nothing. A net that leaves something out
//! is the most the pair can pay ([`Net::AtMost`]), and one that leaves out a
//! fee is no net.

use std::{borrow::Cow, cmp::Ordering, collections::HashMap, rc::Rc};

use crate::{data::ferris::market_stats::Decimal, widgets::funding_rates::session::interval_text};

/// What pairs are looked for and costed by: the settings' part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Terms {
    /// The user's own total for the fees of opening and closing both legs, in
    /// basis points of one leg, in place of the exchanges' rates.
    pub own_fee_bps: Option<u16>,
    /// What each leg is opened with, in dollars.
    pub size_usd: u32,
    /// How many days the pair is held.
    pub hold_days: u16,
    /// The least a leg trades in 24 hours, in dollars; none is any market,
    /// one whose volume nobody says too.
    pub min_volume_usd: Option<u32>,
    /// How far apart the two mark prices may be, in basis points.
    pub max_gap_bps: u16,
    /// What the pairs are ranked by.
    pub rank_by: RankBy,
}

/// How far back what a pair paid is added up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Window {
    Week,
    Month,
}

impl Window {
    pub const ALL: [Self; 2] = [Self::Week, Self::Month];

    pub const fn days(self) -> u32 {
        match self {
            Self::Week => 7,
            Self::Month => 30,
        }
    }
}

/// What a market or a pair has paid over each of [`Window::ALL`], in percent
/// of the position, where that is known.
pub(super) type Paid = [Option<f64>; 2];

/// What pairs are ranked by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RankBy {
    /// What is left of today's rates after costs.
    #[default]
    Net,
    /// What the pair paid, before costs.
    Paid(Window),
}

impl Terms {
    /// `bps` paid once per holding period, as a percentage a year.
    pub fn a_year(&self, bps: f64) -> f64 {
        bps / 100.0 * 365.0 / f64::from(self.hold_days.max(1))
    }
}

/// What taking liquidity costs in a market.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fee {
    /// The rate, in basis points; `own`: the connected wallet's.
    Taker { bps: f64, own: bool },
    /// The exchange's catalog, which says, has not arrived.
    Loading,
    /// The catalog does not say.
    Unknown,
    /// The market is not in the catalog.
    Unlisted,
}

impl Fee {
    fn bps(self) -> Option<f64> {
        match self {
            Self::Taker { bps, .. } => Some(bps),
            _ => None,
        }
    }
}

/// One perpetual's funding at one venue, in its statistics: a side a pair
/// can be made of.
#[derive(Clone, Copy, Debug)]
pub(super) struct Quote<'a> {
    pub exchange: &'a str,
    pub market_id: &'a str,
    pub symbol: &'a str,
    pub base: &'a str,
    pub annualized: &'a Decimal,
    pub apr: f64,
    pub mark: Option<f64>,
    /// How often its venue pays funding, in milliseconds.
    pub interval_ms: Option<f64>,
    pub stale: bool,
    /// Whether it is quoted in an asset taken for a dollar.
    pub in_dollars: bool,
    /// What it traded in the last 24 hours, in dollars, when that is known.
    pub volume: Option<f64>,
    pub fee: Fee,
    /// The rates it settled added up: above zero, longs paid.
    pub paid: Paid,
}

impl Quote<'_> {
    /// Whether a leg can be on it.
    fn tradable(&self, terms: &Terms) -> bool {
        let traded = |least: u32| self.volume.is_some_and(|volume| volume >= f64::from(least));
        self.in_dollars && terms.min_volume_usd.is_none_or(traded)
    }

    fn keep(&self) -> Leg {
        Leg {
            exchange: self.exchange.to_owned(),
            market_id: self.market_id.to_owned(),
            symbol: self.symbol.to_owned(),
            annualized: self.annualized.clone(),
            mark: self.mark,
            interval: interval_text(self.interval_ms),
            stale: self.stale,
            fee: self.fee,
            paid: self.paid,
        }
    }
}

/// A side of a pair that is shown.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Leg {
    /// The exchange id, lower case.
    pub exchange: String,
    /// The id the catalog issued the market, which its statistics share.
    pub market_id: String,
    /// The display pair (`BTC/USDT`).
    pub symbol: String,
    /// Its funding a year in percent, exactly as the API sent it.
    pub annualized: Decimal,
    /// Its mark price, when its venue serves one.
    pub mark: Option<f64>,
    /// How often its venue pays funding (`8h`).
    pub interval: String,
    /// Whether the funding is older than its venue's freshness window.
    pub stale: bool,
    pub fee: Fee,
    /// The rates it settled added up: above zero, longs paid.
    pub paid: Paid,
}

/// What opening and closing both legs of a pair costs in fees, in basis
/// points of one leg.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fees {
    /// The user's own total.
    Own(f64),
    /// What each leg pays, both ways.
    Taker { long: f64, short: f64 },
    /// A leg's catalog has not arrived.
    Loading,
    /// A leg's fee is not known.
    Unknown,
}

impl Fees {
    fn of(terms: &Terms, long: Fee, short: Fee) -> Self {
        if let Some(own) = terms.own_fee_bps {
            return Self::Own(f64::from(own));
        }
        match (long.bps(), short.bps()) {
            (Some(long), Some(short)) => Self::Taker {
                long: 2.0 * long,
                short: 2.0 * short,
            },
            _ if long == Fee::Loading || short == Fee::Loading => Self::Loading,
            _ => Self::Unknown,
        }
    }

    fn bps(self) -> Option<f64> {
        match self {
            Self::Own(bps) => Some(bps),
            Self::Taker { long, short } => Some(long + short),
            Self::Loading | Self::Unknown => None,
        }
    }
}

/// What buying and selling a leg costs against its mid price.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Slip {
    /// In basis points; `stale`: by an older book, the exchange not
    /// answering.
    Bps { bps: f64, stale: bool },
    /// Its book is being read.
    Loading,
    /// It is not asked for, or could not be.
    Unread,
    /// The size does not fit in its book.
    TooThin,
    /// Its book could not be read, and why.
    NoBook(Rc<str>),
}

/// What a pair costs: its fees, and each leg's slippage at the size held.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cost {
    pub fees: Fees,
    pub long: Slip,
    pub short: Slip,
}

/// How much of a pair's cost is known, in basis points of one leg.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Total {
    /// All of it.
    Whole(f64),
    /// The fees; the slippage is on its way.
    Slipping(f64),
    /// The fees alone.
    Fees(f64),
    /// The fees are on their way.
    Loading,
    /// The size does not fit in a leg's book.
    TooThin,
    /// A fee is not known, or a book could not be read.
    Unknown,
}

impl Cost {
    pub fn total(&self) -> Total {
        let legs = [&self.long, &self.short];
        if legs.contains(&&Slip::TooThin) {
            return Total::TooThin;
        }
        let fees = match (self.fees, self.fees.bps()) {
            (_, Some(fees)) => fees,
            (Fees::Loading, _) => return Total::Loading,
            _ => return Total::Unknown,
        };
        if legs.iter().any(|slip| matches!(slip, Slip::NoBook(_))) {
            return Total::Unknown;
        }
        match (&self.long, &self.short) {
            (Slip::Bps { bps: long, .. }, Slip::Bps { bps: short, .. }) => {
                Total::Whole(fees + long + short)
            }
            _ if legs.contains(&&Slip::Unread) => Total::Fees(fees),
            _ => Total::Slipping(fees),
        }
    }

    /// Whether a leg's slippage is by an older book.
    pub fn stale(&self) -> bool {
        [&self.long, &self.short]
            .iter()
            .any(|slip| matches!(slip, Slip::Bps { stale: true, .. }))
    }
}

/// What is left of a pair's spread after its costs, in percent a year.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Net {
    /// After all of them.
    Of(f64),
    /// After those known: what it pays is no more than this.
    AtMost(f64),
    /// What it costs is on its way.
    Loading,
    /// There is no saying.
    Unknown,
}

impl Net {
    fn of(spread: f64, total: Total, terms: &Terms) -> Self {
        match total {
            Total::Whole(bps) => Self::Of(spread - terms.a_year(bps)),
            Total::Slipping(bps) | Total::Fees(bps) => Self::AtMost(spread - terms.a_year(bps)),
            Total::Loading => Self::Loading,
            Total::TooThin | Total::Unknown => Self::Unknown,
        }
    }

    fn figure(self) -> Option<f64> {
        match self {
            Self::Of(net) | Self::AtMost(net) => Some(net),
            Self::Loading | Self::Unknown => None,
        }
    }
}

/// One base asset's best pair: long where funding is lowest, short where
/// it is highest, on two different venues.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Opportunity {
    /// The base asset, upper case.
    pub asset: String,
    pub long: Leg,
    pub short: Leg,
    /// The short leg's funding less the long leg's, in percent a year.
    pub spread: f64,
    pub cost: Cost,
    /// The spread less the cost, spread over the holding period.
    pub net: Net,
    /// What holding the pair paid, in percent of one leg, before costs.
    pub paid: Paid,
    /// How far the short venue's mark price is above the long venue's, in
    /// basis points of the long venue's; none while either is unknown.
    pub gap_bps: Option<f64>,
    /// How many venues list the asset with usable funding.
    pub venues: usize,
}

impl Opportunity {
    /// What tells its row apart: its asset and its two markets, so a row
    /// whose venues change is made again.
    pub fn key(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            self.asset,
            self.long.exchange,
            self.long.market_id,
            self.short.exchange,
            self.short.market_id
        )
    }
}

/// The best pair of an asset, in its statistics.
#[derive(Clone, Debug)]
pub(super) struct Pair<'a> {
    pub asset: Cow<'a, str>,
    pub long: Quote<'a>,
    pub short: Quote<'a>,
    pub spread: f64,
    pub fees: Fees,
    /// The spread less the fees, a year, while those are known.
    pub after_fees: Option<f64>,
    pub paid: Paid,
    pub venues: usize,
}

impl Pair<'_> {
    /// What it goes by among the others before their books are read.
    fn standing(&self, rank_by: RankBy) -> (Option<f64>, f64) {
        let figure = match rank_by {
            RankBy::Net => self.after_fees,
            RankBy::Paid(window) => self.paid[window as usize],
        };
        (figure, self.spread)
    }
}

/// A pair with what it costs, where it ranks.
#[derive(Clone, Debug)]
pub(super) struct Ranked<'a> {
    pub pair: Pair<'a>,
    pub cost: Cost,
    pub net: Net,
}

impl Ranked<'_> {
    /// The pair apart from its statistics, to be shown.
    pub fn keep(&self) -> Opportunity {
        let pair = &self.pair;
        Opportunity {
            asset: pair.asset.to_string(),
            long: pair.long.keep(),
            short: pair.short.keep(),
            spread: pair.spread,
            cost: self.cost.clone(),
            net: self.net,
            paid: pair.paid,
            gap_bps: gap_bps(pair.long.mark, pair.short.mark),
            venues: pair.venues,
        }
    }
}

/// A base asset as pairs are grouped by it: trimmed, upper case.
pub(super) fn asset_of(base: &str) -> Cow<'_, str> {
    let base = base.trim();
    if base.bytes().any(|byte| byte.is_ascii_lowercase()) {
        Cow::Owned(base.to_ascii_uppercase())
    } else {
        Cow::Borrowed(base)
    }
}

/// How far `short`'s mark price is above `long`'s, in basis points of
/// `long`'s; none while either is unknown or `long`'s is not positive.
pub(super) fn gap_bps(long: Option<f64>, short: Option<f64>) -> Option<f64> {
    let (long, short) = (long?, short?);
    (long.is_finite() && short.is_finite() && long > 0.0).then(|| (short - long) / long * 10_000.0)
}

/// What being long one market and short another paid, where both are known:
/// what the short was paid less what the long paid.
fn paid_by(long: Paid, short: Paid) -> Paid {
    Window::ALL.map(|window| {
        let at = window as usize;
        Some(short[at]? - long[at]?)
    })
}

/// What a look through the quotes found.
#[derive(Debug, Default)]
pub(super) struct Found<'a> {
    /// The best pair of each asset that has one, in the order they rank
    /// before their books are read: those without the figure they rank by
    /// last, the widest first (ties by asset name).
    pub pairs: Vec<Pair<'a>>,
    /// The assets two venues or more list that have no pair, for what
    /// `terms` leave out.
    pub left_out: Vec<Cow<'a, str>>,
}

/// The best pair of every base asset of `quotes` that two venues or more
/// list, as `terms` have it: of the legs quoted in dollars and traded
/// enough, and of the pairs marked close enough to be one asset, the one
/// with the most left of its spread once the fees are paid. One whose fees
/// are not known is taken only where no other is there.
///
/// A pair is never both on one venue. A quote whose rate is no number is
/// left out.
pub(super) fn opportunities<'a>(quotes: &[Quote<'a>], terms: &Terms) -> Found<'a> {
    let mut groups: HashMap<Cow<'a, str>, Vec<Quote<'a>>> = HashMap::new();
    for quote in quotes.iter().filter(|quote| quote.apr.is_finite()) {
        groups.entry(asset_of(quote.base)).or_default().push(*quote);
    }
    let mut found = Found::default();
    for (asset, quotes) in groups {
        let mut venues: Vec<&str> = quotes.iter().map(|quote| quote.exchange).collect();
        venues.sort_unstable();
        venues.dedup();
        if venues.len() < 2 {
            continue;
        }
        match best_pair(&asset, &quotes, venues.len(), terms) {
            Some(pair) => found.pairs.push(pair),
            None => found.left_out.push(asset),
        }
    }
    found.pairs.sort_by(|a, b| {
        better(b.standing(terms.rank_by), a.standing(terms.rank_by))
            .then_with(|| a.asset.cmp(&b.asset))
    });
    found
}

/// `asset`'s best pair among `quotes` (all of that asset, on `venues`
/// venues); none when `terms` leave every one out.
fn best_pair<'a>(
    asset: &Cow<'a, str>,
    quotes: &[Quote<'a>],
    venues: usize,
    terms: &Terms,
) -> Option<Pair<'a>> {
    let legs: Vec<&Quote<'a>> = quotes
        .iter()
        .filter(|quote| quote.tradable(terms))
        .collect();
    let mut best: Option<Pair<'a>> = None;
    for long in &legs {
        for short in &legs {
            // One paying the short less than it costs the long is the other
            // way round.
            if long.exchange == short.exchange || short.apr < long.apr {
                continue;
            }
            let close = gap_bps(long.mark, short.mark)
                .is_some_and(|gap| gap.abs() <= f64::from(terms.max_gap_bps));
            if !close {
                continue;
            }
            let spread = short.apr - long.apr;
            let fees = Fees::of(terms, long.fee, short.fee);
            let after_fees = fees.bps().map(|bps| spread - terms.a_year(bps));
            let wins = best.as_ref().is_none_or(|best| {
                better((after_fees, spread), (best.after_fees, best.spread)) == Ordering::Greater
            });
            if wins {
                best = Some(Pair {
                    asset: asset.clone(),
                    long: **long,
                    short: **short,
                    spread,
                    fees,
                    after_fees,
                    paid: paid_by(long.paid, short.paid),
                    venues,
                });
            }
        }
    }
    best
}

/// Which of two pairs is the better by what is left of each, and its spread:
/// one with a figure over one without, then the one with more left, then the
/// wider.
fn better(a: (Option<f64>, f64), b: (Option<f64>, f64)) -> Ordering {
    let left = match (a.0, b.0) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        (a, b) => a.is_some().cmp(&b.is_some()),
    };
    left.then_with(|| a.1.total_cmp(&b.1))
}

/// The last place a pair can rank in by what is known of its cost.
const UNTRADABLE: u8 = 3;

/// `pairs`, each with its legs' slippage as `slips` reads it, ranked as
/// `terms` have it.
///
/// - By net, the best first. A pair whose slippage is neither known nor on its
///   way comes after those: its net is only the most it can pay. One with no
///   net is last.
/// - By what they paid, the most first. One that cannot be traded at the size,
///   or whose cost is not known, comes after those; one of which it is not
///   known what it paid is last.
pub(super) fn rank<'a>(
    pairs: Vec<Pair<'a>>,
    terms: &Terms,
    mut slips: impl FnMut(&Pair<'a>) -> [Slip; 2],
) -> Vec<Ranked<'a>> {
    let place = |ranked: &Ranked<'_>| match ranked.cost.total() {
        Total::Whole(_) | Total::Slipping(_) => 0,
        Total::Fees(_) => 1,
        Total::Loading => 2,
        Total::TooThin | Total::Unknown => UNTRADABLE,
    };
    let mut ranked: Vec<Ranked<'a>> = pairs
        .into_iter()
        .map(|pair| {
            let [long, short] = slips(&pair);
            let cost = Cost {
                fees: pair.fees,
                long,
                short,
            };
            let net = Net::of(pair.spread, cost.total(), terms);
            Ranked { pair, cost, net }
        })
        .collect();
    ranked.sort_by(|a, b| {
        let left = |ranked: &Ranked<'_>| match terms.rank_by {
            RankBy::Net => (ranked.net.figure(), ranked.pair.spread),
            paid => ranked.pair.standing(paid),
        };
        let place = |ranked: &Ranked<'_>| match terms.rank_by {
            RankBy::Net => (false, place(ranked)),
            RankBy::Paid(_) => (left(ranked).0.is_none(), place(ranked) / UNTRADABLE),
        };
        place(a)
            .cmp(&place(b))
            .then_with(|| better(left(b), left(a)))
            .then_with(|| a.pair.asset.cmp(&b.pair.asset))
    });
    ranked
}
