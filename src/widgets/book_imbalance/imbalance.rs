//! What the Book Imbalance reads from one book ([`Reading`]): its spread,
//! and for each band the depth resting either side of its mid price. Pure
//! arithmetic on a book as the feed holds it, so it is tested without one.
//!
//! - The mid price is halfway between the best bid and the best ask, and
//!   the spread is the best ask less the best bid, in basis points of it
//!   ([`spread_bps`]). A book without both, or with a mid price that is not
//!   above zero, has no reading.
//! - A band's depth ([`side_depth`]) adds up the levels of a side from its
//!   best price to the band's edge (the mid price less or plus the band's
//!   share of it), the edge included.
//! - A feed holds a book's best levels, not every level out to a price: a
//!   side whose last level is still inside the band may have more resting
//!   beyond what was loaded. Its depth is then a floor
//!   ([`SideDepth::reached`] is false), and is shown as one.
//! - A level of a book grouped by price holds a stretch of prices
//!   ([`BookLevel::width`]). One the band's edge falls in counts for as much
//!   of its amount as it has of that stretch inside the band: an estimate
//!   ([`SideDepth::estimated`]), which its tooltip says.
//! - The imbalance of a band is its bids less its asks over their sum
//!   ([`imbalance`]): +1 is all bids, −1 all asks. Both sides are in the
//!   same unit, so it reads the same whatever the book's amounts are in.
//! - Depth in the quote currency is price times amount for a book in the
//!   base asset, and the amount itself for one in the quote currency. A
//!   book in contracts of a size Ferris could not verify has none.

use super::settings::Band;
use crate::{
    data::ferris::{AmountUnit, BookLevel, OrderBook},
    format,
};

/// What a figure that is not known reads.
pub(super) const NONE: &str = "—";

/// What a book's amounts are in, as far as depth is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    /// The base asset: what Ferris converts to, and what a server that
    /// says nothing of its amounts sends.
    Base,
    Quote,
    /// The venue's contracts, whose size Ferris could not verify.
    Contracts,
    Unknown,
}

impl Unit {
    pub fn of(book: &OrderBook) -> Self {
        match book.traits.unit {
            None | Some(AmountUnit::Base) => Self::Base,
            Some(AmountUnit::Quote) => Self::Quote,
            Some(AmountUnit::Contracts) => Self::Contracts,
            Some(AmountUnit::Unknown) => Self::Unknown,
        }
    }
}

/// What rests on one side of a book inside a band.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct SideDepth {
    /// The amounts added up, in the book's unit.
    pub amount: f64,
    /// The same in the quote currency; none for a unit that has no price
    /// in it.
    pub quote: Option<f64>,
    /// The loaded levels go to the band's edge or past it, so the amount
    /// is all that rests in the band and not a floor.
    pub reached: bool,
    /// The band's edge falls within a price group, which was split there.
    pub estimated: bool,
}

impl SideDepth {
    /// The amount as its cell shows it, with `+` after a floor.
    pub fn amount_text(&self) -> String {
        self.marked(amount_text(self.amount))
    }

    /// The depth in the quote currency as its cell shows it, with `+`
    /// after a floor.
    pub fn quote_text(&self) -> String {
        self.quote
            .map_or_else(|| NONE.to_owned(), |quote| self.marked(amount_text(quote)))
    }

    fn marked(&self, figure: String) -> String {
        if self.reached {
            figure
        } else {
            format!("{figure}+")
        }
    }
}

/// Both sides of a book inside one band.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct BandDepth {
    pub bid: SideDepth,
    pub ask: SideDepth,
}

impl BandDepth {
    /// The bids less the asks over their sum; none while nothing rests in
    /// the band.
    pub fn imbalance(&self) -> Option<f64> {
        imbalance(self.bid.amount, self.ask.amount)
    }

    /// The bids' share of what rests in the band, which the bar draws.
    pub fn bid_share(&self) -> Option<f64> {
        self.imbalance().map(|ratio| (ratio + 1.0) / 2.0)
    }

    /// The band's edge is an estimate on a side.
    pub fn estimated(&self) -> bool {
        self.bid.estimated || self.ask.estimated
    }

    /// Both sides were loaded to the band's edge.
    pub fn reached(&self) -> bool {
        self.bid.reached && self.ask.reached
    }
}

/// What one book says: its spread, and its depth in every band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reading {
    pub mid: f64,
    /// The best ask less the best bid, in basis points of the mid price.
    pub spread_bps: f64,
    pub unit: Unit,
    /// Each band's depth, in [`Band::ALL`]'s order.
    pub bands: [BandDepth; 3],
}

impl Reading {
    /// `book`'s reading; none while it lacks a side or has no mid price
    /// above zero.
    pub fn of(book: &OrderBook) -> Option<Self> {
        let (bid, ask) = (book.bids.first()?.price, book.asks.first()?.price);
        let spread_bps = spread_bps(bid, ask)?;
        let mid = (bid + ask) / 2.0;
        let unit = Unit::of(book);
        let bands = Band::ALL.map(|band| BandDepth {
            bid: side_depth(&book.bids, mid * (1.0 - band.fraction()), true, unit),
            ask: side_depth(&book.asks, mid * (1.0 + band.fraction()), false, unit),
        });
        Some(Self {
            mid,
            spread_bps,
            unit,
            bands,
        })
    }

    /// `band`'s depth.
    pub fn band(&self, band: Band) -> &BandDepth {
        &self.bands[band.index()]
    }
}

/// The spread between a best `bid` and a best `ask` in basis points of the
/// price halfway between them; none unless that price is above zero. A
/// crossed book's is below zero.
pub(super) fn spread_bps(bid: f64, ask: f64) -> Option<f64> {
    let mid = (bid + ask) / 2.0;
    let spread = (ask - bid) / mid * 10_000.0;
    (bid.is_finite() && ask.is_finite() && mid > 0.0 && spread.is_finite()).then_some(spread)
}

/// `bid` less `ask` over their sum, from −1 (all asks) to +1 (all bids);
/// none while there is neither.
pub(super) fn imbalance(bid: f64, ask: f64) -> Option<f64> {
    let total = bid + ask;
    (bid >= 0.0 && ask >= 0.0 && total > 0.0 && total.is_finite()).then(|| (bid - ask) / total)
}

/// What rests on one side between its best price and `edge`, the edge
/// included: `levels` from the best price outward, a bid side's falling
/// to the edge and an ask side's rising to it. A level without a price or
/// a positive amount adds nothing.
pub(super) fn side_depth(levels: &[BookLevel], edge: f64, bids: bool, unit: Unit) -> SideDepth {
    let mut depth = SideDepth {
        amount: 0.0,
        quote: matches!(unit, Unit::Base | Unit::Quote).then_some(0.0),
        reached: false,
        estimated: false,
    };
    for level in levels {
        if !level.price.is_finite() {
            continue;
        }
        let (inside, outside) = if bids {
            (level.price >= edge, level.price <= edge)
        } else {
            (level.price <= edge, level.price >= edge)
        };
        // On the edge is both: counted, and far enough.
        depth.reached |= outside;
        // How much of what it holds is inside: some of a group that begins
        // there and ends outside.
        let part = if inside {
            1.0
        } else if level.width > 0.0 {
            let beyond = (edge - level.price).abs();
            1.0 - (beyond / level.width).min(1.0)
        } else {
            0.0
        };
        if part <= 0.0 {
            break;
        }
        depth.estimated |= part < 1.0;
        if !(level.amount.is_finite() && level.amount > 0.0) {
            continue;
        }
        let amount = level.amount * part;
        depth.amount += amount;
        if let Some(quote) = depth.quote.as_mut() {
            *quote += match unit {
                Unit::Quote => amount,
                _ => level.price * amount,
            };
        }
    }
    depth
}

/// `figure` without the sign of a number that rounded to zero.
fn unsigned_zero(figure: String) -> String {
    let zero = !figure.bytes().any(|digit| matches!(digit, b'1'..=b'9'));
    match figure.strip_prefix(['-', '+']) {
        Some(digits) if zero => digits.to_owned(),
        _ => figure,
    }
}

/// A spread in basis points: more decimals the tighter it is (`0.42`,
/// `12.5`, `148`).
pub(super) fn spread_text(bps: f64) -> String {
    if !bps.is_finite() {
        return NONE.to_owned();
    }
    let places = match bps.abs() {
        size if size >= 100.0 => 0,
        size if size >= 10.0 => 1,
        _ => 2,
    };
    unsigned_zero(format!("{bps:.places$}"))
}

/// An imbalance as a signed percentage: `+18.4%`, `-3.0%`, `0.0%`.
pub(super) fn imbalance_text(ratio: f64) -> String {
    if !ratio.is_finite() {
        return NONE.to_owned();
    }
    unsigned_zero(format!("{:+.1}%", ratio * 100.0))
}

/// An amount in four figures: `0.4521`, `6.000`, `12.40`, `596.4`,
/// `1.234K`, `72.84M`; one under a thousandth to six decimals.
pub(super) fn amount_text(value: f64) -> String {
    if !value.is_finite() {
        return NONE.to_owned();
    }
    let size = value.abs();
    if size >= 999.95 {
        return format::compact_usd(value).replacen('$', "", 1);
    }
    let places = match size {
        size if size >= 99.995 => 1,
        size if size >= 9.9995 => 2,
        size if size >= 0.99995 => 3,
        size if size >= 0.001 => 4,
        _ => 6,
    };
    let figure = unsigned_zero(format!("{value:.places$}"));
    if size == 0.0 { "0".to_owned() } else { figure }
}
