//! The markets of the statistics scopes polled, as of one moment: every row
//! of every scope, each field's effective state, and the USD rates their
//! volume estimates use (the old app's `MarketUniverseService` and
//! `AssetUsdRates`).
//!
//! A [`Universe`] is built from the feeds' latest snapshots and never
//! changes after; a new snapshot, or a value going stale, builds the next
//! one. Rows point into the snapshots rather than copying them. The Market
//! Screener shows one; the app's market directory ([`crate::data::Markets`])
//! reads the volumes it ranks markets by from another.
//!
//! What a universe has of one scope alone (a [`Part`]) is kept with the
//! scope's snapshot ([`KeptPart`]) and shared by every universe of it: when
//! one scope answers, the others' rows are not read again. A part is made
//! again once a value in it goes stale or its feed's latest refresh fails
//! or recovers, and goes with its snapshot. What depends on several scopes,
//! the USD rates, is worked out for each universe, for the assets its rows
//! are quoted in; where a rate came from is read again when a tooltip asks
//! ([`Universe::usd_detail`]).
//!
//! [`FeedSnap::day`] reads a market's last 24 hours out of its statistics
//! (the `priceChange24h` field) for the widgets that show them, member by
//! member: what the venue fills, what it never does, and what cannot be
//! shown right now and why.

use std::{cell::RefCell, cmp::Ordering, collections::HashMap, rc::Rc};

use super::{
    MarketStatsScope, Product, SettlementVolume, StatsSnapshot, Venue,
    market_stats::{FieldState, StatsFieldName, StatsMarket},
};
use crate::{data::net::ApiError, format};

/// What one scope's feed had at the moment the universe was built.
pub struct FeedSnap {
    pub scope: Rc<MarketStatsScope>,
    /// `Bybit · Linear perpetuals`.
    pub label: String,
    /// The latest good statistics, kept through later failures.
    pub snapshot: Option<Rc<StatsSnapshot>>,
    /// The latest fetch's error, cleared by the next success.
    pub error: Option<ApiError>,
}

impl FeedSnap {
    pub fn new(
        scope: Rc<MarketStatsScope>,
        snapshot: Option<Rc<StatsSnapshot>>,
        error: Option<ApiError>,
    ) -> Self {
        let label = format!(
            "{} · {}",
            Venue::listed(&scope.exchange).map_or(scope.exchange.as_str(), |venue| venue.name),
            scope.partition.label
        );
        Self {
            scope,
            label,
            snapshot,
            error,
        }
    }

    /// The exchange does not have this partition after all (an inverse
    /// scope a venue lacks): it is left out entirely, not shown as an error.
    pub fn absent(&self) -> bool {
        self.snapshot.is_none() && self.error.as_ref().is_some_and(|e| e.code == "BAD_SYMBOL")
    }

    /// What `market`, one of its snapshot quoted in an asset taken for a
    /// dollar ([`is_dollar`]), traded in the last 24 hours, in dollars; none
    /// while the venue does not say.
    ///
    /// A venue that says it in coins alone (Bitfinex, Binance's COIN-M) has
    /// them at the market's own price. So has one that says it in the coin a
    /// market settles in (KuCoin's coin-margined ones, whose base figure
    /// counts contracts and is not read).
    pub fn dollar_volume(&self, market: &StatsMarket, now_ms: f64) -> Option<f64> {
        let state = self.effective(market.fields.meta(StatsFieldName::Volume24h), now_ms);
        if !is_dollar(&market.quote) || !matches!(state, FieldState::Available | FieldState::Stale)
        {
            return None;
        }
        let volume = market.fields.volume24h.as_ref()?.value.as_ref()?;
        let coins = if has_quote_asset_volume(market) {
            match volume.quote_volume {
                Some(dollars) => return figure(dollars),
                None => volume.base_volume,
            }
        } else if market.settle.as_deref() == Some(market.base.as_str()) {
            volume.quote_volume
        } else {
            None
        };
        let price = COIN_PRICES.into_iter().find_map(|field| {
            let price = market.fields.price(field)?.usable()?;
            let price = price.amount.as_str().trim().parse::<f64>().ok()?;
            Some(price).filter(|price| price.is_finite() && *price > 0.0)
        })?;
        figure(figure(coins?)? * price)
    }

    /// The state of `market`'s `field` as shown (`market` is one of this
    /// feed's snapshot): the API's own when it is not available; stale when
    /// the latest refresh failed or it is older than the exchange's
    /// freshness window for it ([`StatsCapability::stale_after`]); else
    /// available.
    ///
    /// [`StatsCapability::stale_after`]: super::market_stats::StatsCapability::stale_after
    pub fn effective(
        &self,
        market: &StatsMarket,
        field: StatsFieldName,
        now_ms: f64,
    ) -> FieldState {
        let Some(meta) = market.fields.meta(field) else {
            return FieldState::Unavailable;
        };
        if meta.state != FieldState::Available {
            return meta.state;
        }
        let refresh_failed = self.snapshot.is_some() && self.error.is_some();
        let scope = &self.scope;
        let lasts = scope.capability.stale_after(scope.partition.product, field);
        let old = meta
            .received_timestamp
            .is_some_and(|at| now_ms - at >= lasts);
        if refresh_failed || old {
            FieldState::Stale
        } else {
            FieldState::Available
        }
    }
}

/// One figure of a market's last 24 hours, as its statistics have it.
#[derive(Clone, Debug, PartialEq)]
pub enum DayStat {
    Known(f64),
    /// The statistics do not carry it: the backend or the venue has none
    /// for this product, or the venue never fills this member. Whatever a
    /// widget read it from before the statistics carried any is where it
    /// still comes from.
    Missing,
    /// They carry it, and it is not to be shown right now; why. Shown as
    /// absent with its reason, never as zero.
    Absent(Rc<str>),
}

impl DayStat {
    pub fn known(&self) -> Option<f64> {
        match self {
            Self::Known(value) => Some(*value),
            _ => None,
        }
    }

    pub fn is_missing(&self) -> bool {
        *self == Self::Missing
    }

    /// Why it is not shown, when the statistics say.
    pub fn reason(&self) -> Option<&Rc<str>> {
        match self {
            Self::Absent(why) => Some(why),
            _ => None,
        }
    }
}

/// A market's last 24 hours, as its statistics have them
/// ([`FeedSnap::day`]).
#[derive(Clone, Debug, PartialEq)]
pub struct DayStats {
    /// How far the price is from where it was 24 hours ago, as a fraction
    /// (`0.05`: five percent up).
    pub change: DayStat,
    /// The change is the mark price against the day's opening price, for a
    /// venue that publishes the open and no percentage (Hyperliquid);
    /// else it is the venue's own percentage.
    pub from_open: bool,
    /// The highest and the lowest price traded in the 24 hours.
    pub high: DayStat,
    pub low: DayStat,
}

impl DayStats {
    /// The statistics carry none of it.
    pub const MISSING: Self = Self {
        change: DayStat::Missing,
        from_open: false,
        high: DayStat::Missing,
        low: DayStat::Missing,
    };

    /// They carry it, and none of it is to be shown right now.
    fn absent(why: String) -> Self {
        let why: Rc<str> = why.into();
        Self {
            change: DayStat::Absent(why.clone()),
            from_open: false,
            high: DayStat::Absent(why.clone()),
            low: DayStat::Absent(why),
        }
    }

    /// Whether any of the three is not in the statistics.
    pub fn any_missing(&self) -> bool {
        self.change.is_missing() || self.high.is_missing() || self.low.is_missing()
    }
}

impl FeedSnap {
    /// Its exchange's name for people.
    fn venue(&self) -> &str {
        Venue::listed(&self.scope.exchange).map_or(self.scope.exchange.as_str(), |venue| venue.name)
    }

    /// `market`'s last 24 hours as of `now_ms`, read from its 24h price
    /// change (`market` is one of this feed's snapshot).
    ///
    /// Everything is [`DayStat::Missing`] when the scope does not ask for
    /// the field (its exchange does not advertise it for the product: an
    /// older backend, Variational, TxFlow, Binance's options) or
    /// the venue marks it unsupported for this market. Each member the
    /// venue fills is known while the field is available, and
    /// [`DayStat::Absent`] with why while it is stale; one it leaves null
    /// is missing either way, so what a venue never fills does not come
    /// and go with its freshness. A field that is unavailable is absent
    /// whole. The change is the venue's own percentage; where it publishes
    /// the day's opening price and no percentage, the mark price against
    /// that open
    /// ([`PriceChange::change`](super::market_stats::PriceChange::change)).
    pub fn day(&self, market: &StatsMarket, now_ms: f64) -> DayStats {
        if !self.scope.fields.contains(&StatsFieldName::PriceChange24h) {
            return DayStats::MISSING;
        }
        let venue = self.venue();
        let Some(field) = market.fields.price_change24h.as_ref() else {
            return DayStats::absent(format!(
                "{venue}'s statistics have no 24h price change for this market."
            ));
        };
        let meta = field.meta();
        let state = self.effective(market, StatsFieldName::PriceChange24h, now_ms);
        let stale: Option<Rc<str>> = match state {
            FieldState::Available => None,
            FieldState::Unsupported | FieldState::NotApplicable => return DayStats::MISSING,
            FieldState::Stale => Some(
                format!(
                    "{venue}'s 24h price change has not been refreshed since {}.",
                    format::iso_time(meta.received_timestamp)
                )
                .into(),
            ),
            _ => {
                let why = meta
                    .why()
                    .map_or_else(String::new, |why| format!(" ({why})"));
                return DayStats::absent(format!(
                    "{venue} has no 24h price change for this market right now{why}."
                ));
            }
        };
        let Some(value) = field.value.as_ref() else {
            return DayStats::absent(stale.map_or_else(
                || format!("{venue}'s statistics name no 24h price change for this market."),
                |why| why.to_string(),
            ));
        };
        let stat = |figure: Option<f64>| match (figure, &stale) {
            (None, _) => DayStat::Missing,
            (Some(_), Some(why)) => DayStat::Absent(why.clone()),
            (Some(figure), None) => DayStat::Known(figure),
        };
        let (change, from_open) = if value.change_percent.is_some() {
            (stat(value.change(None)), false)
        } else if value.open_price.is_some() {
            // A stale open says so itself, whatever the mark price is.
            match (&stale, self.mark(market, now_ms)) {
                (Some(why), _) => (DayStat::Absent(why.clone()), true),
                (None, DayStat::Known(mark)) => (stat(value.change(Some(mark))), true),
                (None, other) => (other, true),
            }
        } else {
            (DayStat::Missing, false)
        };
        DayStats {
            change,
            from_open,
            high: stat(value.high()),
            low: stat(value.low()),
        }
    }

    /// `market`'s mark price as of `now_ms`, for a change measured from
    /// the day's open: missing where its statistics carry no mark price at
    /// all (a spot market), absent with why while it is not fresh.
    fn mark(&self, market: &StatsMarket, now_ms: f64) -> DayStat {
        let field = match market.fields.mark_price.as_ref() {
            Some(field) if self.scope.fields.contains(&StatsFieldName::MarkPrice) => field,
            _ => return DayStat::Missing,
        };
        match self.effective(market, StatsFieldName::MarkPrice, now_ms) {
            FieldState::Available => field
                .value
                .as_ref()
                .and_then(|price| price.amount.as_str().trim().parse::<f64>().ok())
                .filter(|price| price.is_finite() && *price > 0.0)
                .map_or(DayStat::Missing, DayStat::Known),
            FieldState::Unsupported | FieldState::NotApplicable => DayStat::Missing,
            _ => DayStat::Absent(
                format!(
                    "{} has no fresh mark price to measure this market's 24h change to.",
                    self.venue()
                )
                .into(),
            ),
        }
    }
}

/// A market's product family, from its settlement asset alone (never from
/// the venue or a guess at the quote).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Linear,
    Inverse,
    Unknown,
    /// Spot markets have none.
    None,
}

impl Family {
    fn of(market: &StatsMarket) -> Self {
        if market.product == Product::Spot {
            return Self::None;
        }
        match market.settle.as_deref() {
            None => Self::Unknown,
            Some(settle) if settle == market.base => Self::Inverse,
            Some(settle) if settle == market.quote => Self::Linear,
            Some(_) => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Inverse => "Inverse",
            Self::Unknown | Self::None => "—",
        }
    }
}

/// How sure a derived figure is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Derived {
    Available,
    Stale,
    Unavailable,
}

impl Derived {
    fn of(state: FieldState) -> Self {
        match state {
            FieldState::Available => Self::Available,
            FieldState::Stale => Self::Stale,
            _ => Self::Unavailable,
        }
    }

    fn worst(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unavailable, _) | (_, Self::Unavailable) => Self::Unavailable,
            (Self::Stale, _) | (_, Self::Stale) => Self::Stale,
            _ => Self::Available,
        }
    }
}

/// A row's 24h quote volume in USD, estimated through its quote asset's
/// rate ([`Universe::usd_rates`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsdVolume {
    pub value: Option<f64>,
    pub status: Derived,
}

impl UsdVolume {
    const UNAVAILABLE: Self = Self {
        value: None,
        status: Derived::Unavailable,
    };
}

/// One market row: a market of a feed's snapshot.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// Its feed, an index into [`Universe::feeds`].
    pub feed: usize,
    /// Its market, an index into that feed's snapshot.
    pub market: usize,
    pub family: Family,
    pub usd_volume: UsdVolume,
}

/// What a universe has of one scope alone: its rows, and what each one's
/// volume is worth where its quote asset is taken for a dollar.
#[derive(Debug)]
struct Part {
    /// What it was made for, besides its snapshot.
    scope: Rc<MarketStatsScope>,
    failed: bool,
    /// From when until when (not with) nothing in it goes stale.
    since: f64,
    until: f64,
    /// When the next available field asked for turns stale.
    next_change: Option<f64>,
    /// Its rows; each universe sets which feed they are of.
    rows: Vec<Row>,
    /// The other quote assets volumes are in, and the rows of each, whose
    /// volume is in it until a universe has its rate.
    quoted: Vec<(String, Vec<usize>)>,
}

impl Part {
    /// `feed`'s part, of its `snapshot`, as of `now_ms`.
    fn of(feed: &FeedSnap, snapshot: &StatsSnapshot, now_ms: f64) -> Self {
        let scope = &feed.scope;
        let mut part = Self {
            scope: scope.clone(),
            failed: feed.error.is_some(),
            since: f64::NEG_INFINITY,
            until: f64::INFINITY,
            next_change: None,
            rows: Vec::with_capacity(snapshot.markets.len()),
            quoted: Vec::new(),
        };
        // The volumes are read whether they were asked for or not.
        let volume = StatsFieldName::Volume24h;
        let unasked = (!scope.fields.contains(&volume)).then_some(volume);
        // Each field read, and how long its values last.
        let fields: Vec<(StatsFieldName, f64)> = scope
            .fields
            .iter()
            .copied()
            .chain(unasked)
            .map(|field| {
                let lasts = scope.capability.stale_after(scope.partition.product, field);
                (field, lasts)
            })
            .collect();
        // A market listed twice keeps its first place and its last
        // statistics.
        let mut seen: HashMap<&str, usize> = HashMap::with_capacity(snapshot.markets.len());
        for (position, market) in snapshot.markets.iter().enumerate() {
            if !market.active || market.product != scope.partition.product {
                continue;
            }
            // After a failed refresh everything is stale already.
            if !part.failed {
                for &(field, lasts) in &fields {
                    let Some(meta) = market.fields.meta(field) else {
                        continue;
                    };
                    let (FieldState::Available, Some(at)) = (meta.state, meta.received_timestamp)
                    else {
                        continue;
                    };
                    let due = at + lasts;
                    if due <= now_ms {
                        part.since = part.since.max(due);
                        continue;
                    }
                    part.until = part.until.min(due);
                    if unasked != Some(field) {
                        part.next_change = Some(part.next_change.map_or(due, |next| next.min(due)));
                    }
                }
            }
            let row = Row {
                feed: 0,
                market: position,
                family: Family::of(market),
                usd_volume: UsdVolume::UNAVAILABLE,
            };
            match seen.get(market.market_id.as_str()) {
                Some(&slot) => part.rows[slot] = row,
                None => {
                    seen.insert(&market.market_id, part.rows.len());
                    part.rows.push(row);
                }
            }
        }
        for (at, row) in part.rows.iter_mut().enumerate() {
            let market = &snapshot.markets[row.market];
            // Estimated for perpetuals whose volume is in the quote asset.
            if market.product != Product::Perp || !has_quote_asset_volume(market) {
                continue;
            }
            let (state, Some(amount)) = quote_volume(feed, market, now_ms) else {
                continue;
            };
            let status = Derived::of(state);
            if status == Derived::Unavailable {
                continue;
            }
            row.usd_volume = UsdVolume {
                value: Some(amount),
                status,
            };
            if is_dollar(&market.quote) {
                continue;
            }
            match part
                .quoted
                .iter_mut()
                .find(|(asset, _)| same_asset(&market.quote, asset))
            {
                Some((_, rows)) => rows.push(at),
                None => part.quoted.push((normalize(&market.quote), vec![at])),
            }
        }
        part
    }

    /// Whether it is still `feed`'s part as of `now_ms`, of the snapshot it
    /// is kept with.
    fn holds(&self, feed: &FeedSnap, now_ms: f64) -> bool {
        let same_scope = Rc::ptr_eq(&self.scope, &feed.scope)
            || (self.scope.partition.product == feed.scope.partition.product
                && self.scope.fields == feed.scope.fields
                && self.scope.capability.stale_after_ms == feed.scope.capability.stale_after_ms
                && self.scope.capability.field_stale_after_ms
                    == feed.scope.capability.field_stale_after_ms);
        same_scope
            && self.failed == feed.error.is_some()
            && self.since <= now_ms
            && now_ms < self.until
    }
}

/// The [`Part`] of a snapshot last made, kept in it.
#[derive(Debug, Default)]
pub(super) struct KeptPart(RefCell<Option<Rc<Part>>>);

impl FeedSnap {
    /// Its part as of `now_ms`, made only when the one kept is not it; none
    /// without statistics.
    fn part(&self, now_ms: f64) -> Option<Rc<Part>> {
        let snapshot = self.snapshot.as_ref()?;
        let mut kept = snapshot.part.0.borrow_mut();
        if let Some(part) = kept.as_ref().filter(|part| part.holds(self, now_ms)) {
            return Some(part.clone());
        }
        let part = Rc::new(Part::of(self, snapshot, now_ms));
        *kept = Some(part.clone());
        Some(part)
    }
}

/// Every row of every feed, as of [`Universe::evaluated_at`].
pub struct Universe {
    pub feeds: Vec<FeedSnap>,
    pub rows: Vec<Row>,
    /// When the fields' states were evaluated (Unix milliseconds).
    pub evaluated_at: f64,
    /// When the next available field turns stale with no new data, if one
    /// will: the universe is built again then.
    pub next_change: Option<f64>,
    /// One line per scope with something to report (an error, incomplete
    /// coverage, failed sources).
    pub messages: Vec<String>,
    /// Some scope has neither data nor an error yet.
    pub waiting: bool,
    /// Some scope has answered (data or an error).
    pub answered: bool,
}

impl Universe {
    pub fn empty() -> Self {
        Self::build(Vec::new(), 0.0)
    }

    /// The universe of `feeds` evaluated at `now_ms`.
    pub fn build(feeds: Vec<FeedSnap>, now_ms: f64) -> Self {
        let mut rows = Vec::new();
        let mut next_change: Option<f64> = None;
        let mut messages = Vec::new();
        let (mut waiting, mut answered) = (false, false);
        // The quote assets that need a rate, and the rows of each.
        let mut quoted: Vec<(String, Vec<usize>)> = Vec::new();
        let parts: Vec<Option<Rc<Part>>> = feeds
            .iter()
            .map(|feed| (!feed.absent()).then(|| feed.part(now_ms)).flatten())
            .collect();
        rows.reserve_exact(parts.iter().flatten().map(|part| part.rows.len()).sum());
        for (index, (feed, part)) in feeds.iter().zip(&parts).enumerate() {
            if feed.absent() {
                continue;
            }
            match (&feed.snapshot, &feed.error) {
                (None, None) => waiting = true,
                _ => answered = true,
            }
            if let Some(message) = status_line(feed) {
                messages.push(message);
            }
            let Some(part) = part else {
                continue;
            };
            next_change = match (next_change, part.next_change) {
                (Some(next), Some(due)) => Some(next.min(due)),
                (next, due) => next.or(due),
            };
            let first = rows.len();
            for (asset, of_part) in &part.quoted {
                let of_part = of_part.iter().map(|at| first + at);
                match quoted.iter_mut().find(|(known, _)| known == asset) {
                    Some((_, rows)) => rows.extend(of_part),
                    None => quoted.push((asset.clone(), of_part.collect())),
                }
            }
            rows.extend(part.rows.iter().map(|row| Row {
                feed: index,
                ..*row
            }));
        }
        let mut universe = Self {
            feeds,
            rows,
            evaluated_at: now_ms,
            next_change,
            messages,
            waiting,
            answered,
        };
        let assets: Vec<&str> = quoted.iter().map(|(asset, _)| asset.as_str()).collect();
        let rates = universe.usd_rates(&assets);
        for ((_, rows), rate) in quoted.iter().zip(rates) {
            for &at in rows {
                let volume = &mut universe.rows[at].usd_volume;
                *volume = volume.at(rate.as_ref());
            }
        }
        universe
    }

    /// Whether it is still what its feeds say at `now_ms`: nothing went
    /// stale since it was evaluated.
    pub fn holds(&self, now_ms: f64) -> bool {
        self.evaluated_at <= now_ms && self.next_change.is_none_or(|due| now_ms < due)
    }

    /// How a row's USD volume was estimated, or why it was not: the quote
    /// volume, the rate's route and the markets it was read from (the old
    /// app's tooltip).
    pub fn usd_detail(&self, row: &Row) -> String {
        let market = self.market(row);
        let (_, quote_volume) = quote_volume(self.feed(row), market, self.evaluated_at);
        let quote = normalize(&market.quote);
        let rate_of = |asset: &str| self.usd_rates(&[asset]).pop().flatten();
        let rate = rate_of(&quote);
        let via = rate
            .as_ref()
            .and_then(|rate| rate.via)
            .and_then(|via| Some((via, rate_of(via)?)));
        let mut lines = vec![
            "Estimated USD volume".to_owned(),
            format!(
                "Quote volume: {} {}",
                quote_volume.map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
                market.quote
            ),
        ];
        let mut route = rate
            .as_ref()
            .map_or("unavailable", |rate| rate.route.label())
            .to_owned();
        let pairs: Vec<String> = [rate.as_ref(), via.as_ref().map(|(_, rate)| rate)]
            .into_iter()
            .flatten()
            .filter_map(|rate| {
                let market = self.market(&self.rows[rate.source?.row]);
                Some(format!("{}/{}", market.base, market.quote))
            })
            .collect();
        if !pairs.is_empty() {
            route = format!("{route} · {} → {quote}/USD", pairs.join(" → "));
        }
        lines.push(format!("Route: {route}"));
        if let Some(rate) = &rate {
            lines.push(self.provenance(&quote, rate));
        }
        if let Some((asset, rate)) = &via {
            lines.push(format!("Intermediate:\n{}", self.provenance(asset, rate)));
        }
        let reason = if market.product != Product::Perp {
            Some("USD volume is estimated for perpetuals only.".to_owned())
        } else if !has_quote_asset_volume(market) {
            Some("Volume is reported in the settlement asset, not the quote asset.".to_owned())
        } else if quote_volume.is_none() {
            Some("No usable quote volume.".to_owned())
        } else if rate.is_none() {
            Some(format!("No USD rate for {quote}."))
        } else {
            None
        };
        lines.extend(reason);
        lines.join("\n")
    }

    pub fn feed(&self, row: &Row) -> &FeedSnap {
        &self.feeds[row.feed]
    }

    pub fn market(&self, row: &Row) -> &StatsMarket {
        let snapshot = self.feeds[row.feed]
            .snapshot
            .as_ref()
            .expect("a row's feed has its snapshot");
        &snapshot.markets[row.market]
    }

    /// The order rows fall back on when they tie: by scope, then market.
    pub fn compare_keys(&self, a: &Row, b: &Row) -> Ordering {
        self.feed(a)
            .scope
            .partition
            .id
            .cmp(&self.feed(b).scope.partition.id)
            .then_with(|| self.market(a).market_id.cmp(&self.market(b).market_id))
    }

    /// The effective state of a row's field.
    pub fn effective(&self, row: &Row, field: StatsFieldName) -> FieldState {
        self.feed(row)
            .effective(self.market(row), field, self.evaluated_at)
    }
}

/// What a scope reports besides its rows, if anything.
fn status_line(feed: &FeedSnap) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(error) = &feed.error {
        parts.push(error.message.clone());
    }
    if let Some(snapshot) = &feed.snapshot {
        let coverage = &snapshot.coverage;
        if !coverage.enumeration_complete {
            parts.push("Statistics coverage incomplete.".to_owned());
        }
        for failure in &coverage.source_failures {
            let detail = if failure.message.is_empty() {
                &failure.reason
            } else {
                &failure.message
            };
            parts.push(format!("{}: {detail}", failure.source));
        }
    }
    (!parts.is_empty()).then(|| format!("{}: {}", feed.label, parts.join(" · ")))
}

// USD rates.

/// Quote assets assumed worth one dollar. Assumptions, not measured pegs:
/// lookalikes (`USD1`, `USDE`, ...) are never assumed and need a market.
const USD_ANCHORS: [&str; 4] = ["USD", "USDT", "USDC", "USDT0"];
/// The price fields a rate is read from, in order of preference.
const PRICE_PREFERENCE: [StatsFieldName; 3] = [
    StatsFieldName::LastPrice,
    StatsFieldName::MarkPrice,
    StatsFieldName::IndexPrice,
];

/// The prices a volume in coins is valued at, in order of preference.
const COIN_PRICES: [StatsFieldName; 3] = [
    StatsFieldName::MarkPrice,
    StatsFieldName::LastPrice,
    StatsFieldName::IndexPrice,
];

/// The assets a rate may go through when an asset has no market quoted in an
/// anchor.
const REFERENCES: [&str; 2] = ["BTC", "ETH"];

fn normalize(asset: &str) -> String {
    asset.trim().to_ascii_uppercase()
}

/// Whether `asset`, as a market names it, is `normal` ([`normalize`]d).
fn same_asset(asset: &str, normal: &str) -> bool {
    asset.trim().eq_ignore_ascii_case(normal)
}

/// Whether `asset` is taken for a dollar ([`USD_ANCHORS`]).
pub fn is_dollar(asset: &str) -> bool {
    USD_ANCHORS.iter().any(|anchor| same_asset(asset, anchor))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Anchor,
    Direct,
    Cross,
}

impl Route {
    fn label(self) -> &'static str {
        match self {
            Self::Anchor => "anchor",
            Self::Direct => "direct",
            Self::Cross => "cross",
        }
    }
}

/// An asset's worth in US dollars.
#[derive(Clone, Copy, Debug)]
struct UsdRate {
    rate: f64,
    status: Derived,
    route: Route,
    /// The market it was read from; `None` for an anchor.
    source: Option<Edge>,
    /// A cross's reference asset (`BTC`), whose own rate it went through.
    via: Option<&'static str>,
}

impl UsdRate {
    const ANCHOR: Self = Self {
        rate: 1.0,
        status: Derived::Available,
        route: Route::Anchor,
        source: None,
        via: None,
    };
}

impl UsdVolume {
    /// This volume, of an asset worth `rate`, in US dollars.
    fn at(self, rate: Option<&UsdRate>) -> Self {
        let (Some(amount), Some(rate)) = (self.value, rate) else {
            return Self::UNAVAILABLE;
        };
        let value = amount * rate.rate;
        if !value.is_finite() {
            return Self::UNAVAILABLE;
        }
        Self {
            value: Some(value),
            status: self.status.worst(rate.status),
        }
    }
}

/// One market's price as a candidate rate for its base asset.
#[derive(Clone, Copy, Debug)]
struct Edge {
    /// Its row in the universe.
    row: usize,
    /// The price it was read from.
    field: StatsFieldName,
    rate: f64,
    status: Derived,
    /// The market's quote volume, to prefer the most traded market.
    volume_rank: f64,
}

/// Whether the quote slot holds volume in the market's quote asset: some
/// venues report settlement volume there ([`Venue::settlement_volume`]:
/// Extended for every market, KuCoin for coin-margined ones).
fn has_quote_asset_volume(market: &StatsMarket) -> bool {
    let settlement_volume = match Venue::of(&market.exchange).settlement_volume {
        SettlementVolume::Never => false,
        SettlementVolume::Always => true,
        SettlementVolume::CoinMargined => market.settle.as_deref() == Some(market.base.as_str()),
    };
    !settlement_volume || market.settle.as_deref() == Some(market.quote.as_str())
}

/// `amount` when it can be a volume: finite and not negative.
fn figure(amount: f64) -> Option<f64> {
    (amount.is_finite() && amount >= 0.0).then_some(amount)
}

/// The 24h quote volume of `market`, of `feed`, when it is a finite,
/// non-negative number, and its effective state as of `now_ms`.
fn quote_volume(feed: &FeedSnap, market: &StatsMarket, now_ms: f64) -> (FieldState, Option<f64>) {
    let state = feed.effective(market, StatsFieldName::Volume24h, now_ms);
    let amount = market
        .fields
        .volume24h
        .as_ref()
        .and_then(|field| field.value.as_ref())
        .and_then(|volume| volume.quote_volume)
        .and_then(figure);
    (state, amount)
}

impl Universe {
    /// The USD rate of each of `assets` ([`normalize`]d) the universe can
    /// prove: an anchor's is one; else that of the asset's best market
    /// quoted in an anchor; else, through BTC's or ETH's own such rate, that
    /// of its best market quoted in either.
    fn usd_rates(&self, assets: &[&str]) -> Vec<Option<UsdRate>> {
        if assets.iter().all(|asset| is_dollar(asset)) {
            return vec![Some(UsdRate::ANCHOR); assets.len()];
        }
        // The best anchored market of each asset, the references' too, and
        // every market of an asset quoted in a reference.
        let sought: Vec<&str> = assets.iter().copied().chain(REFERENCES).collect();
        let mut direct: Vec<Option<Edge>> = vec![None; sought.len()];
        let mut crossed: Vec<(usize, usize, Edge)> = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            let market = self.market(row);
            if !sought.iter().any(|asset| same_asset(&market.base, asset)) {
                continue;
            }
            let anchored = is_dollar(&market.quote);
            let reference = REFERENCES
                .iter()
                .position(|asset| same_asset(&market.quote, asset));
            if !anchored && reference.is_none() {
                continue;
            }
            let Some(edge) = self.edge(at) else {
                continue;
            };
            for (place, asset) in sought.iter().enumerate() {
                if !same_asset(&market.base, asset) {
                    continue;
                }
                match reference {
                    _ if anchored => self.prefer(&mut direct[place], edge),
                    // An asset is no measure of itself.
                    Some(reference) if REFERENCES[reference] != *asset => {
                        crossed.push((place, reference, edge));
                    }
                    _ => {}
                }
            }
        }
        assets
            .iter()
            .enumerate()
            .map(|(place, asset)| {
                if is_dollar(asset) {
                    return Some(UsdRate::ANCHOR);
                }
                if let Some(edge) = direct[place] {
                    return Some(UsdRate {
                        rate: edge.rate,
                        status: edge.status,
                        route: Route::Direct,
                        source: Some(edge),
                        via: None,
                    });
                }
                // Only the references' direct rates: a cross never feeds
                // another (TOKEN/ETH via ETH/BTC via BTC/USDT).
                let mut best: Option<Edge> = None;
                let mut via = None;
                for &(of, reference, edge) in &crossed {
                    let Some(own) = direct[assets.len() + reference].filter(|_| of == place) else {
                        continue;
                    };
                    let rate = edge.rate * own.rate;
                    if !(rate.is_finite() && rate > 0.0) {
                        continue;
                    }
                    let edge = Edge {
                        rate,
                        status: edge.status.worst(own.status),
                        ..edge
                    };
                    self.prefer(&mut best, edge);
                    if best.is_some_and(|best| best.row == edge.row) {
                        via = Some(REFERENCES[reference]);
                    }
                }
                best.map(|edge| UsdRate {
                    rate: edge.rate,
                    status: edge.status,
                    route: Route::Cross,
                    source: Some(edge),
                    via,
                })
            })
            .collect()
    }

    /// Makes `best` `edge` when that comes first: available before stale,
    /// then the most traded, then by its scope, market and price field.
    fn prefer(&self, best: &mut Option<Edge>, edge: Edge) {
        let identity = |edge: &Edge| {
            let row = &self.rows[edge.row];
            (
                self.feed(row).scope.partition.id.as_str(),
                self.market(row).market_id.as_str(),
                edge.field.as_str(),
            )
        };
        let first = best.as_ref().is_none_or(|best| {
            let rank = |edge: &Edge| edge.status != Derived::Available;
            rank(&edge)
                .cmp(&rank(best))
                .then_with(|| best.volume_rank.total_cmp(&edge.volume_rank))
                .then_with(|| identity(&edge).cmp(&identity(best)))
                == Ordering::Less
        });
        if first {
            *best = Some(edge);
        }
    }

    /// The preferred usable price of the row at `at`, an active perpetual,
    /// as a rate of its base.
    fn edge(&self, at: usize) -> Option<Edge> {
        let row = &self.rows[at];
        let (feed, market) = (self.feed(row), self.market(row));
        if !market.active
            || market.product != Product::Perp
            || market.exchange.trim().is_empty()
            || market.market_id.trim().is_empty()
        {
            return None;
        }
        let (volume_state, volume) = quote_volume(feed, market, self.evaluated_at);
        let volume_usable = matches!(volume_state, FieldState::Available | FieldState::Stale);
        let reported = volume_usable
            && market
                .fields
                .volume24h
                .as_ref()
                .and_then(|field| field.value.as_ref())
                .is_some_and(|value| value.quote_volume.is_some());
        let in_quote_asset = has_quote_asset_volume(market);
        // A market reporting volume in another unit, or none at all, is
        // not trusted for a rate.
        if reported && (!in_quote_asset || volume.is_none_or(|volume| volume <= 0.0)) {
            return None;
        }
        // An unusable price falls through to the next field.
        PRICE_PREFERENCE.into_iter().find_map(|field| {
            let price = market.fields.price(field)?.value.as_ref()?;
            let state = feed.effective(market, field, self.evaluated_at);
            if !matches!(state, FieldState::Available | FieldState::Stale)
                || price.base_asset != market.base
                || price.quote_asset != market.quote
            {
                return None;
            }
            let rate = price
                .amount
                .as_str()
                .parse::<f64>()
                .ok()
                .filter(|rate| rate.is_finite() && *rate > 0.0)?;
            Some(Edge {
                row: at,
                field,
                rate,
                status: Derived::of(state),
                volume_rank: volume
                    .filter(|_| in_quote_asset && volume_usable)
                    .unwrap_or(0.0),
            })
        })
    }

    /// Where `asset`'s `rate` came from, for a tooltip.
    fn provenance(&self, asset: &str, rate: &UsdRate) -> String {
        let status = match rate.status {
            Derived::Available => "available",
            Derived::Stale => "stale",
            Derived::Unavailable => "unavailable",
        };
        let mut lines = vec![format!("{asset} rate: {} USD ({status})", rate.rate)];
        match rate.source {
            None => lines.push("Source: assumed USD-equivalent anchor".to_owned()),
            Some(Edge { row, field, .. }) => {
                let row = &self.rows[row];
                let market = self.market(row);
                let price = market.fields.price(field);
                lines.push(format!(
                    "Source: {} {}",
                    self.feed(row).scope.partition.id,
                    market.symbol
                ));
                lines.push(format!(
                    "Price field: {}; Price: {}",
                    field.as_str(),
                    price
                        .and_then(|price| price.value.as_ref())
                        .map_or("unknown", |price| price.amount.as_str())
                ));
                lines.push(format!(
                    "Received: {}",
                    format::iso_time(price.and_then(|price| price.received_timestamp))
                ));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
