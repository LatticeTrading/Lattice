//! What the Volatility Board draws of a chain, by plain functions: the term
//! structure ([`term`]) and the smile ([`Smile`]), with which expiries that
//! is of ([`smiling`]) and how a volatility is written.

use std::collections::BTreeMap;

use super::settings::{Across, Measure};
use crate::{
    data::ferris::options::{OptionContract, OptionExpiry, OptionSide, OptionsChain},
    format,
    theme::{self, Role},
    widgets::common::{
        figures::NONE,
        options::{days_left, expiry_day},
        plot::PALETTE,
        xy_plot::{Axis, Dot, Ends, Figure, Gaps, Layer, Line, Marker, Readout, Scale},
    },
};

const WIDTH: f32 = 1.5;
const DOT: f64 = 3.0;
/// The fewest days an expiry has left to be in a smile nobody picked, and
/// how many of them are.
const A_WEEK: f64 = 7.0;
const FIRST: usize = 3;
/// The least delta, either way, an option of the smile has.
const LEAST_DELTA: f64 = 0.01;

/// A volatility: `58.81%`.
pub(super) fn vol_text(vol: f64) -> String {
    format!("{vol:.2}%")
}

/// A difference of two volatilities, in points: `-8.26`, `+1.00`.
pub(super) fn points_text(points: f64) -> String {
    let text = format!("{points:+.2}");
    if text.bytes().any(|digit| matches!(digit, b'1'..=b'9')) {
        text
    } else {
        "0.00".to_owned()
    }
}

/// A figure as `write` does, or a dash.
pub(super) fn or_none(value: Option<f64>, write: fn(f64) -> String) -> String {
    value.map_or_else(|| NONE.to_owned(), write)
}

impl Measure {
    pub fn of(self, expiry: &OptionExpiry) -> Option<f64> {
        match self {
            Self::Atm => expiry.atm_iv,
            Self::RiskReversal => expiry.risk_reversal25,
            Self::Butterfly => expiry.butterfly25,
        }
    }

    pub fn written(self) -> fn(f64) -> String {
        match self {
            Self::Atm => vol_text,
            Self::RiskReversal | Self::Butterfly => points_text,
        }
    }
}

/// `expiry` with the days it has left: `29 Jan 27 · 33d`.
pub(super) fn expiry_name(expiry: &OptionExpiry) -> String {
    format!(
        "{} · {}d",
        expiry_day(expiry.expiry_ms),
        days_left(expiry.days)
    )
}

/// One standard deviation either side of the forward: `41,453 – 59,093`.
pub(super) fn range_text(range: Option<(f64, f64)>) -> String {
    range.map_or_else(
        || NONE.to_owned(),
        |(low, high)| format!("{} – {}", price(low), price(high)),
    )
}

/// A price of the coin: whole for one in the hundreds or more.
pub(super) fn price(price: f64) -> String {
    let places = if price >= 100.0 {
        0
    } else {
        format::price_places(price)
    };
    format::grouped(price, places)
}

/// `measure` of each of `expiries` by the days it has left. One without it
/// is a gap in the line.
pub(super) fn term(expiries: &[OptionExpiry], measure: Measure) -> Figure {
    let points: Vec<(f64, Option<f64>)> = expiries
        .iter()
        .map(|expiry| (expiry.days, measure.of(expiry)))
        .collect();
    let dots = points.iter().filter_map(|(days, vol)| {
        Some(Dot {
            x: *days,
            y: (*vol)?,
            radius: DOT,
            ink: theme::ACCENT,
            name: None,
            tail: Vec::new(),
        })
    });
    let dots = Layer::Dots(dots.collect());
    Figure {
        across: Axis {
            name: "Days",
            scale: Scale::Sqrt,
            ends: Ends::Fit,
            written: |days| format!("{days:.0}"),
        },
        up: Axis {
            name: match measure {
                Measure::Atm => "ATM",
                Measure::RiskReversal => "RR",
                Measure::Butterfly => "BF",
            },
            scale: Scale::Linear,
            ends: Ends::Fit,
            written: measure.written(),
        },
        layers: vec![
            Layer::Line(Line {
                points,
                ink: theme::ACCENT,
                width: WIDTH,
                dashed: false,
                gaps: Gaps::Left,
            }),
            dots,
        ],
        markers: Vec::new(),
        corners: None,
        grid: true,
    }
}

/// What the box says of `expiry` on the term structure.
pub(super) fn read_expiry(expiry: &OptionExpiry) -> Readout {
    let rows = Measure::ALL_READ.map(|(name, measure)| {
        (
            name.to_owned(),
            or_none(measure.of(expiry), measure.written()),
            theme::TEXT_MUTED,
        )
    });
    Readout {
        title: expiry_name(expiry),
        rows: rows.into(),
    }
}

impl Measure {
    /// Each, by the title of its column.
    const ALL_READ: [(&'static str, Self); 3] = [
        ("ATM", Self::Atm),
        ("RR", Self::RiskReversal),
        ("BF", Self::Butterfly),
    ];
}

/// The expiries of `chain` its smile is of: the `picked` ones it still has,
/// or, with none, the first three at least a week away (the first three
/// there are, where none is).
pub(super) fn smiling<'a>(
    chain: &'a OptionsChain,
    picked: Option<&[u64]>,
) -> Vec<&'a OptionExpiry> {
    let all = || chain.expiries.iter();
    let kept: Vec<_> = all()
        .filter(|expiry| {
            picked.is_some_and(|picked| picked.iter().any(|at| *at as f64 == expiry.expiry_ms))
        })
        .collect();
    if !kept.is_empty() {
        return kept;
    }
    let far: Vec<_> = all()
        .filter(|expiry| expiry.days >= A_WEEK)
        .take(FIRST)
        .collect();
    if far.is_empty() {
        all().take(FIRST).collect()
    } else {
        far
    }
}

/// One line of a smile.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Curve {
    pub name: String,
    pub atm: Option<f64>,
    pub ink: Role,
    /// Each point's contract: its place in the chain.
    pub contracts: Vec<usize>,
}

/// A smile as it is drawn.
#[derive(Clone, Debug)]
pub(super) struct Smile {
    pub figure: Figure,
    /// By the figure's layer.
    pub curves: Vec<Curve>,
}

/// Where `contract` is across a smile by delta: the puts at the left, as
/// their strikes are, from 0 to 1 with the money in the middle.
fn by_delta(contract: &OptionContract) -> Option<f64> {
    let delta = contract.delta?;
    Some(match contract.side {
        OptionSide::Put => -delta,
        OptionSide::Call => 1.0 - delta,
    })
}

/// A place across a smile by delta: `25Δ put`, `50Δ`, `10Δ call`.
fn delta_text(at: f64) -> String {
    let place = (at * 100.0).round();
    if place < 50.0 {
        format!("{place:.0}Δ put")
    } else if place > 50.0 {
        format!("{:.0}Δ call", 100.0 - place)
    } else {
        "50Δ".to_owned()
    }
}

impl Smile {
    /// The smile of `expiries` of `chain`.
    pub fn of(chain: &OptionsChain, expiries: &[&OptionExpiry], across: Across) -> Self {
        let (mut layers, mut curves) = (Vec::new(), Vec::new());
        for (expiry, ink) in expiries.iter().zip(PALETTE) {
            let middle = expiry.forward.or(chain.index_price);
            // By strike, in order: strikes are above zero.
            let mut strikes: BTreeMap<u64, [Option<usize>; 2]> = BTreeMap::new();
            for (at, contract) in chain.contracts.iter().enumerate() {
                if contract.expiry_ms != expiry.expiry_ms || contract.strike <= 0.0 {
                    continue;
                }
                let sides = strikes.entry(contract.strike.to_bits()).or_default();
                sides[usize::from(contract.side == OptionSide::Call)] = Some(at);
            }
            let points = strikes.into_values().filter_map(|[put, call]| {
                let strike = chain.contracts[put.or(call)?].strike;
                // The one out of the money, else the other with a volatility.
                let above = middle.is_none_or(|middle| strike >= middle);
                let sides = if above { [call, put] } else { [put, call] };
                let known = |at: &usize| chain.contracts[*at].mark_iv.is_some();
                let mut listed = sides.into_iter().flatten();
                let first = listed.clone().next()?;
                let at = listed.find(known).unwrap_or(first);
                let contract = &chain.contracts[at];
                if contract
                    .delta
                    .is_some_and(|delta| delta.abs() < LEAST_DELTA)
                {
                    return None;
                }
                let x = match across {
                    Across::Strike => strike,
                    Across::Delta => by_delta(contract)?,
                };
                Some((x, contract.mark_iv, at))
            });
            let mut points: Vec<(f64, Option<f64>, usize)> = points.collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            curves.push(Curve {
                name: expiry_day(expiry.expiry_ms),
                atm: expiry.atm_iv,
                ink,
                contracts: points.iter().map(|(.., at)| *at).collect(),
            });
            layers.push(Layer::Line(Line {
                points: points.iter().map(|(x, vol, _)| (*x, *vol)).collect(),
                ink,
                width: WIDTH,
                dashed: false,
                gaps: Gaps::Left,
            }));
        }
        let index = chain
            .index_price
            .filter(|_| across == Across::Strike)
            .map(|index| Marker {
                x: index,
                label: format!("Index {}", price(index)),
                ink: theme::TEXT_MUTED,
            });
        Self {
            figure: Figure {
                across: Axis {
                    name: match across {
                        Across::Strike => "Strike",
                        Across::Delta => "Delta",
                    },
                    scale: Scale::Linear,
                    ends: match across {
                        Across::Strike => Ends::Fit,
                        Across::Delta => Ends::Fixed(0.0, 1.0),
                    },
                    written: match across {
                        Across::Strike => price,
                        Across::Delta => delta_text,
                    },
                },
                up: Axis {
                    name: "IV",
                    scale: Scale::Linear,
                    ends: Ends::Fit,
                    written: vol_text,
                },
                layers,
                markers: index.into_iter().collect(),
                corners: None,
                grid: true,
            },
            curves,
        }
    }

    /// What the box says of the `item`th point of line `layer`.
    pub fn read(&self, chain: &OptionsChain, layer: usize, item: usize) -> Readout {
        let found = self.curves.get(layer).and_then(|curve| {
            let contract = chain.contracts.get(*curve.contracts.get(item)?)?;
            Some((curve, contract))
        });
        let Some((curve, contract)) = found else {
            return Readout::default();
        };
        let side = match contract.side {
            OptionSide::Call => "call",
            OptionSide::Put => "put",
        };
        let row = |name: &str, says: String| (name.to_owned(), says, theme::TEXT_MUTED);
        Readout {
            title: format!("{} · {} {side}", curve.name, price(contract.strike)),
            rows: vec![
                (
                    "IV".to_owned(),
                    or_none(contract.mark_iv, vol_text),
                    curve.ink,
                ),
                row(
                    "Delta",
                    or_none(contract.delta, |delta| format!("{delta:.2}")),
                ),
                row("Mark", or_none(contract.mark, format::usd)),
            ],
        }
    }
}
