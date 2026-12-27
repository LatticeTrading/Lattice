//! What the Options Chain makes of a chain: which expiry shows
//! ([`expiry_of`]) and its rows, one a strike ([`Board`]).

use std::rc::Rc;

use super::settings::{Column, OptionsChainSettings, Prices};
use crate::{
    data::ferris::options::{OptionContract, OptionExpiry, OptionSide, OptionsChain},
    format,
    widgets::common::{
        figures::NONE,
        table::columns::{Move, Side},
    },
};

/// The fewest days away an expiry is that shows until one is picked.
const AWAY: f64 = 7.0;

/// The expiry of `chain` that shows: the one `picked`, else the first at
/// least a week away, else the last there is.
pub(super) fn expiry_of(chain: &OptionsChain, picked: Option<u64>) -> Option<&OptionExpiry> {
    let mut expiries = chain.expiries.iter();
    picked
        .and_then(|picked| chain.expiry(picked as f64))
        .or_else(|| expiries.find(|expiry| expiry.days >= AWAY))
        .or(chain.expiries.last())
}

/// A column of the table: a figure of a strike's call or put, or the strike
/// between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Place {
    Call(Column),
    Strike,
    Put(Column),
}

impl Place {
    /// The table's columns, `side` being a side's from the strike outward.
    pub fn all(side: &[Column]) -> Vec<Self> {
        let calls = side.iter().rev().map(|column| Self::Call(*column));
        let puts = side.iter().map(|column| Self::Put(*column));
        calls.chain([Self::Strike]).chain(puts).collect()
    }

    fn column(self) -> Option<Column> {
        match self {
            Self::Call(column) | Self::Put(column) => Some(column),
            Self::Strike => None,
        }
    }

    /// What moves the table's titles, by what `save`s a side's order: before
    /// a call is after it from the strike outward.
    pub fn mover(save: Move<Column>) -> Move<Self> {
        Rc::new(move |source: Self, target: Self, side: Side| {
            let Some((source, column)) = source.column().zip(target.column()) else {
                return;
            };
            let side = match (target, side) {
                (Self::Call(_), Side::Before) => Side::After,
                (Self::Call(_), Side::After) => Side::Before,
                (_, side) => side,
            };
            save(source, column, side);
        })
    }
}

/// One strike.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    /// Its expiry and its strike.
    pub key: Rc<str>,
    pub strike: f64,
    pub call: Option<OptionContract>,
    pub put: Option<OptionContract>,
    /// Whether the forward is between it and the strike before it.
    pub at_forward: bool,
    /// Which side is in the money at the forward.
    pub in_money: Option<OptionSide>,
    /// What a price in dollars is divided by to be in the coin; none for
    /// prices in dollars.
    pub per_coin: Option<f64>,
    /// How many decimals a price in dollars has: as many as the forward's,
    /// so that a column's line up.
    pub places: usize,
}

impl Row {
    pub fn contract(&self, place: Place) -> Option<&OptionContract> {
        match place {
            Place::Call(_) => self.call.as_ref(),
            Place::Put(_) => self.put.as_ref(),
            Place::Strike => None,
        }
    }

    /// The figure at `place`; none where it is not known.
    pub fn figure(&self, place: Place) -> Option<f64> {
        let Some(column) = place.column() else {
            return Some(self.strike);
        };
        let one = self.contract(place)?;
        match column {
            Column::Bid => one.bid,
            Column::Mark => one.mark,
            Column::Ask => one.ask,
            Column::BidIv => one.bid_iv,
            Column::Iv => one.mark_iv,
            Column::AskIv => one.ask_iv,
            Column::Delta => one.delta,
            Column::Gamma => one.gamma,
            Column::Vega => one.vega,
            Column::Theta => one.theta,
            Column::OpenInterest => one.open_interest,
            Column::Volume => one.volume,
        }
    }

    /// What its cell at `place` reads.
    pub fn reads(&self, place: Place) -> String {
        let Some(figure) = self.figure(place) else {
            return NONE.to_owned();
        };
        match place.column() {
            None => format::quantity(figure),
            Some(Column::Bid | Column::Mark | Column::Ask) => match self.per_coin {
                Some(coin) => format::grouped(figure / coin, 4),
                None => format::grouped(figure, self.places),
            },
            Some(Column::BidIv | Column::Iv | Column::AskIv) => {
                format!("{}%", format::grouped(figure, 1))
            }
            Some(Column::Delta) => format::grouped(figure, 2),
            Some(Column::Gamma | Column::Vega | Column::Theta) => greek_text(figure),
            Some(Column::OpenInterest | Column::Volume) => format::quantity(figure),
        }
    }
}

/// A greek: to the cent from one on, three figures of it under one, however
/// small (`0.0000461`).
fn greek_text(value: f64) -> String {
    let size = value.abs();
    let places = if size >= 1.0 || size == 0.0 {
        2
    } else {
        // `as` saturates.
        (2 - size.log10().floor() as i32).clamp(2, 12) as usize
    };
    format::grouped(value, places)
}

/// One expiry's rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    /// The expiry, in Unix milliseconds.
    pub expiry: u64,
    pub forward: Option<f64>,
    pub atm_iv: Option<f64>,
    /// By strike, the lowest first.
    pub rows: Rc<Vec<Row>>,
    /// The first row over the forward, or the middle one.
    pub start: usize,
}

impl Board {
    /// The rows of the expiry of `chain` that `settings` show.
    pub fn of(chain: &OptionsChain, settings: &OptionsChainSettings) -> Self {
        let Some(expiry) = expiry_of(chain, settings.expiry()) else {
            return Self::default();
        };
        let coin = settings.prices() == Prices::Coin && chain.settles_in_coin();
        let per_coin = expiry.forward.filter(|_| coin);
        let places = format::price_places(expiry.forward.unwrap_or(1.0));
        let at = expiry.expiry_ms as u64;
        let mut contracts: Vec<&OptionContract> = chain
            .contracts
            .iter()
            .filter(|contract| contract.expiry_ms == expiry.expiry_ms)
            .collect();
        contracts.sort_by(|a, b| a.strike.total_cmp(&b.strike));
        let mut rows: Vec<Row> = Vec::new();
        for contract in contracts {
            let strike = contract.strike;
            if rows.last().is_none_or(|row| row.strike != strike) {
                rows.push(Row {
                    key: format!("{at}:{strike}").into(),
                    strike,
                    call: None,
                    put: None,
                    at_forward: false,
                    in_money: expiry.forward.and_then(|forward| match () {
                        () if strike < forward => Some(OptionSide::Call),
                        () if strike > forward => Some(OptionSide::Put),
                        () => None,
                    }),
                    per_coin,
                    places,
                });
            }
            let row = rows.last_mut().expect("a row was just made");
            match contract.side {
                OptionSide::Call => row.call = Some(contract.clone()),
                OptionSide::Put => row.put = Some(contract.clone()),
            }
        }
        let over = expiry
            .forward
            .and_then(|forward| rows.iter().position(|row| row.strike >= forward));
        if let Some(over) = over {
            rows[over].at_forward = true;
        }
        Self {
            expiry: at,
            forward: expiry.forward,
            atm_iv: expiry.atm_iv,
            start: over.unwrap_or(rows.len() / 2),
            rows: Rc::new(rows),
        }
    }
}

/// `29 Jan 27 · 33d`: the UTC day an expiry is on, which is the same for
/// everybody, and how far away it is: hours on its last day.
pub(super) fn expiry_text(expiry: &OptionExpiry) -> String {
    let left = if expiry.days >= 1.0 {
        format!("{:.0}d", expiry.days.floor())
    } else {
        format!("{:.0}h", (expiry.days * 24.0).floor().max(0.0))
    };
    format!("{} · {left}", day_text(expiry.expiry_ms))
}

fn day_text(ms: f64) -> String {
    let (year, month, day) = format::civil_date((ms / 86_400_000.0).floor() as i64);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[(month - 1).clamp(0, 11) as usize];
    format!("{day} {month} {:02}", year.rem_euclid(100))
}
