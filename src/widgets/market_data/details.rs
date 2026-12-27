//! What the Market Data shows of its market's contract under the statistics,
//! where its settings ask for it: up to four blocks ([`Detail`]), in the
//! settings' order, of what the exchange says ([`Contract`]).
//!
//! - **Contract**: its tick, its smallest order, its funding's interval and
//!   cap, when it was listed and when it goes, and what the fund that insures
//!   it holds. A fact the exchange does not publish is a dash whose tooltip
//!   says so.
//! - **Leverage tiers**: up to what worth (or size) how much leverage, and
//!   the share of its worth a position must keep.
//! - **Index**: the exchanges its index is made of, with their weights.
//! - **Liquidation**: an entry, a size and a leverage are typed, and the price
//!   at which a long and a short with a margin of their own would be
//!   liquidated is read ([`crate::data::margin`]). What is typed is the
//!   session's: another tab leaves it, another market takes the price and the
//!   size away.
//!
//! A block the exchange publishes nothing for says so. While there is no reply
//! at all, one strip says why instead of the blocks.

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use super::settings::MarketDataSettings;
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris, MarketSelection, MarketType,
            contract::{Contract, ContractOf, ContractTier, ContractUnit, IndexPart, TierUnit},
        },
        margin::{Opening, Unliquidated},
        markets::{Finder, MarketId, Markets},
        portfolio::Direction,
    },
    exchanges, format, theme, ui,
    widgets::common::{
        access::{Voice, strip_when},
        figures::NONE,
        orders::typed,
        request::{self, Standing, Words},
        stats::heading,
    },
};

/// What its test ids start with.
const ID: &str = "market-data";
/// A block's title with its lines, and a fact's line.
const TITLE_HEIGHT: f32 = 29.0;
const LINE_HEIGHT: f32 = 28.0;
const PADDING: f32 = 12.0;
/// The space between a line's cells, and how wide the tiers' columns and the
/// names of the fields to fill in are.
const GAP: f32 = 12.0;
const COLUMN_WIDTH: f32 = 56.0;
const NAME_WIDTH: f32 = 78.0;

pub(super) const UNAVAILABLE: &str = "Contract details are not available from Lattice's server.";
const LOADING: &str = "Loading contract details…";
/// What the Liquidation block reads where the exchange's tiers do not say.
pub(super) const NOT_AVAILABLE: &str = "Not available for this contract";
/// What it reads until it is filled in.
pub(super) const UNWRITTEN: &str = "Enter an entry price, a size and a leverage";

/// A block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    Contract,
    Tiers,
    Index,
    Liquidation,
}

impl Detail {
    pub const ALL: [Self; 4] = [Self::Contract, Self::Tiers, Self::Index, Self::Liquidation];

    /// What settings and test ids call it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Contract => "contract",
            Self::Tiers => "tiers",
            Self::Index => "index",
            Self::Liquidation => "liquidation",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|detail| detail.id() == id)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Contract => "Contract",
            Self::Tiers => "Leverage tiers",
            Self::Index => "Index",
            Self::Liquidation => "Liquidation",
        }
    }
}

/// A line of a block: a name, and what it reads or why it reads nothing.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub name: String,
    pub value: Option<String>,
    pub hint: String,
}

/// The day a time is on.
fn day(ms: f64) -> String {
    let time = format::iso_time(Some(ms));
    time.get(..10).unwrap_or(&time).to_owned()
}

/// A fraction as percent, no finer than anybody publishes one.
fn percent(fraction: f64) -> String {
    let text = format!("{:.6}", fraction * 100.0);
    format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
}

/// An amount in a short form: `150M`, `2.6M`.
fn short(amount: f64) -> String {
    let text = format::compact_usd(amount);
    let text = text.trim_start_matches('$');
    let digits = text.trim_end_matches(|unit: char| unit.is_ascii_alphabetic());
    let unit = &text[digits.len()..];
    let digits = match digits.contains('.') {
        true => digits.trim_end_matches('0').trim_end_matches('.'),
        false => digits,
    };
    format!("{digits}{unit}")
}

/// Why there is none of `part`, Ferris's name of what holds it.
fn lacking(exchange: &str, contract: &Contract, part: &str) -> String {
    if contract.failed(part) {
        format!("Could not be read from {exchange}")
    } else {
        format!("Not published by {exchange}")
    }
}

/// Why `part` is missing, or stops where it does, in the words of who knows;
/// nothing where nobody says.
fn because(contract: &Contract, part: &str) -> String {
    let why = contract.reason(part);
    why.map_or_else(String::new, |why| format!(" {why}."))
}

/// Whether `market` is settled in its own coin, as its catalog says.
fn coin_margined(market: &MarketSelection) -> bool {
    let settled = market.settle.as_deref();
    market.category.as_deref() == Some("inverse")
        || settled.is_some_and(|settle| settle.eq_ignore_ascii_case(&market.base))
        || matches!(market.detail().as_deref(), Some("COIN-M" | "INVERSE"))
}

/// The Contract block's lines.
pub(super) fn facts(contract: &Contract, market: &MarketSelection) -> Vec<Line> {
    let exchange = exchanges::display_name(&market.exchange);
    let line = |name: &str, part: &str, value: Option<String>, said: &str| Line {
        name: name.to_owned(),
        hint: match &value {
            Some(_) => said.to_owned(),
            None => format!(
                "{}.{}",
                lacking(exchange, contract, part),
                because(contract, part)
            ),
        },
        value,
    };
    let span = contract.funding_interval_ms.map(|ms| {
        let hours = ms / 3_600_000.0;
        format!("{}h", format::quantity(hours))
    });
    // What one contract counts. An older Ferris does not say, and of a
    // coin-margined contract it is not the base: it is left unnamed.
    let unit = match contract.contract_unit {
        Some(ContractUnit::Base) => Some(&market.base),
        Some(ContractUnit::Quote) => Some(&market.quote),
        None => (!coin_margined(market)).then_some(&market.base),
    };
    let counted = |amount: f64| match unit {
        Some(unit) => format!("{amount} {unit}"),
        None => format!("{amount}"),
    };
    // An order is counted in contracts, which are said where one is not one
    // of what it counts.
    let lots = contract
        .contract_size
        .filter(|size| *size != 1.0 || unit.is_none());
    let mut lines = vec![
        line(
            "Tick",
            "tickSize",
            contract
                .tick_size
                .map(|tick| format!("{tick} {}", market.quote)),
            "The smallest step of its price.",
        ),
        line(
            "Smallest order",
            "minOrderSize",
            contract.min_order_size.map(|least| match lots {
                Some(_) => format!("{least}"),
                None => counted(least),
            }),
            "The least an order may be for.",
        ),
    ];
    if let Some(size) = lots {
        lines.push(line(
            "Contract size",
            "contractSize",
            Some(counted(size)),
            "How much one contract is.",
        ));
    }
    lines.extend([
        line(
            "Funding interval",
            "fundingIntervalMs",
            span.clone(),
            "How often funding is paid.",
        ),
        line(
            "Funding cap",
            "fundingCap",
            contract.funding_cap.map(|cap| match &span {
                Some(span) => format!("±{} per {span}", percent(cap)),
                None => format!("±{} an interval", percent(cap)),
            }),
            "The most funding can be.",
        ),
        line(
            "Listed",
            "listedAt",
            contract.listed_at.map(day),
            "The day it was listed, UTC.",
        ),
        line(
            "Delists",
            "delistsAt",
            contract.delists_at.map(day),
            "The day it stops trading, UTC.",
        ),
        line(
            "Insurance fund",
            "insuranceFund",
            contract.insurance.as_ref().map(|held| {
                let held = held
                    .iter()
                    .map(|held| format!("{} {}", short(held.amount), held.asset));
                held.collect::<Vec<_>>().join(", ")
            }),
            "What the fund of the exchange, or of the pool this contract is in, holds: not this \
             contract's alone.",
        ),
    ]);
    lines
}

/// Up to where `tier` goes, in `unit` (a currency, or a coin).
pub(super) fn bound(tier: &ContractTier, unit: &str) -> String {
    match tier.to {
        Some(to) => format!("Up to {} {unit}", short(to)),
        None if tier.from > 0.0 => format!("Above {} {unit}", short(tier.from)),
        None => "Any size".to_owned(),
    }
}

/// What is typed into the Liquidation block.
#[derive(Clone, Copy)]
pub(super) struct Writing {
    pub entry: Signal<String>,
    pub size: Signal<String>,
    pub leverage: Signal<String>,
}

/// Where a position facing `direction`, with a margin of its own, would be
/// liquidated by `contract`'s tiers; why there is no price. What is typed is
/// in `written`: its entry, size and leverage.
pub(super) fn liquidation(
    contract: &Contract,
    kind: MarketType,
    direction: Direction,
    written: [&str; 3],
) -> Result<f64, String> {
    let derived = matches!(kind, MarketType::Perp | MarketType::Future);
    let tiers = contract.margin().filter(|_| derived);
    let tiers = tiers.ok_or(NOT_AVAILABLE)?;
    let [entry, size, leverage] = written.map(|text| typed(text.trim_end_matches(['x', 'X'])));
    let (Some(entry), Some(size), Some(leverage)) = (entry, size, leverage) else {
        return Err(UNWRITTEN.to_owned());
    };
    let opening = Opening {
        direction,
        entry,
        size,
        leverage,
    };
    tiers.isolated(opening).map_err(|why| match why {
        Unliquidated::PastTiers(..) => format!("{}{}", why.sentence(), because(contract, "tiers")),
        _ => why.sentence(),
    })
}

/// What there is to ask about the market shown.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    /// No block is shown: nothing is asked.
    Nothing,
    Ask(ContractOf),
    Awaited,
    Failed,
    Unlisted,
}

/// The blocks' part of the widget's session.
#[derive(Clone, Copy)]
pub(super) struct Details {
    pub shown: Memo<Vec<Detail>>,
    pub contract: Memo<Option<Rc<Contract>>>,
    /// What is loading, and what is wrong.
    pub loading: Memo<bool>,
    pub trouble: Memo<Option<String>>,
    pub writing: Writing,
}

impl Details {
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: Markets,
        settings: Signal<MarketDataSettings>,
        market: Memo<MarketSelection>,
    ) -> Self {
        let shown = computed(move || settings.with(|settings| settings.details().to_vec()));
        // The catalogs are held only once a block shows: they say the id of a
        // market saved without one.
        let finder: Rc<RefCell<Option<Rc<Finder>>>> = Rc::default();
        let held = signal(false);
        {
            let finder = finder.clone();
            effect(move || {
                let wants = shown.with(|shown| !shown.is_empty());
                if wants == held.get_untracked() {
                    return;
                }
                if wants {
                    let made = scope.run(|| Rc::new(markets.finder()));
                    *finder.borrow_mut() = Some(made);
                }
                held.set(wants);
                if !wants {
                    // Nothing reads it any more. Let go once the cell is free.
                    let gone = finder.borrow_mut().take();
                    drop(gone);
                }
            });
        }
        let wanted = computed(move || {
            let finder = held.get().then(|| finder.borrow().clone()).flatten();
            let Some(finder) = finder else {
                return Wanted::Nothing;
            };
            market.with(|market| match finder.market_id(market) {
                MarketId::Known(market_id) => Wanted::Ask(ContractOf {
                    exchange: market.exchange.clone(),
                    market_id,
                    name: market.symbol.clone(),
                }),
                MarketId::Awaited => Wanted::Awaited,
                MarketId::Failed => Wanted::Failed,
                MarketId::Unlisted => Wanted::Unlisted,
            })
        });
        let asked = computed(move || match wanted.get() {
            Wanted::Ask(of) => Some(of),
            _ => None,
        });
        let feed = request::follow_some(scope, asked, move |of| ferris.watch_contract(of));
        let standing = computed(move || Standing::read(feed.get(), |held: &Contract| held.stale));
        let loading = computed(move || match wanted.get() {
            Wanted::Ask(_) => standing.get() == Standing::Loading,
            Wanted::Awaited => true,
            _ => false,
        });
        let trouble = computed(move || {
            let exchange =
                market.with(|market| exchanges::display_name(&market.exchange).to_owned());
            let unserved = || {
                feed.get().is_some_and(|state| {
                    state.with(|state| {
                        state.data.is_none() && state.error.as_ref().is_some_and(request::unserved)
                    })
                })
            };
            match wanted.get() {
                Wanted::Nothing | Wanted::Awaited => None,
                Wanted::Failed => Some(format!("Could not load {exchange}'s markets.")),
                Wanted::Unlisted => Some(format!(
                    "{exchange} {} is not among the markets Lattice's server lists.",
                    market.with(|market| market.symbol.clone())
                )),
                Wanted::Ask(_) if unserved() => Some(UNAVAILABLE.to_owned()),
                Wanted::Ask(_) => standing.with(|standing| {
                    let words = Words {
                        source: &exchange,
                        last: "these are the last",
                        kept: "showing them as they last came",
                    };
                    standing.warning(&words, "contract details")
                }),
            }
        });
        let contract = computed(move || {
            // Another market's are not this one's while it is asked for.
            asked
                .with(Option::is_some)
                .then(|| request::data_of(feed.get()))?
        });

        let writing = Writing {
            entry: signal(String::new()),
            size: signal(String::new()),
            leverage: signal(String::new()),
        };
        effect(move || {
            market.with(|_| ());
            untracked(|| {
                writing.entry.set(String::new());
                writing.size.set(String::new());
            });
        });
        Self {
            shown,
            contract,
            loading,
            trouble,
            writing,
        }
    }

    /// The blocks, `height` being told how much room they take.
    pub(super) fn view(self, market: Memo<MarketSelection>, height: Signal<f32>) -> View {
        let Self {
            shown,
            contract,
            loading,
            trouble,
            writing,
        } = self;
        let blocks = dynamic(move || {
            let shown = shown.get();
            let contract = contract.get()?;
            let market = market.get();
            let blocks: Vec<View> = shown
                .iter()
                .map(|detail| match detail {
                    Detail::Contract => block(*detail, fact_lines(&contract, &market)),
                    Detail::Tiers => block(*detail, tier_lines(&contract, &market)),
                    Detail::Index => block(*detail, index_lines(&contract, &market)),
                    Detail::Liquidation => {
                        block(*detail, vec![calculator(&contract, &market, writing)])
                    }
                })
                .collect();
            Some(view().flex_col().children(blocks))
        });
        view()
            .test_id(&format!("{ID}-details"))
            .w_full()
            .flex_none()
            .flex_col()
            .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height.0))
            .style_when(move || shown.with(Vec::is_empty), |s| s.hidden())
            .child(
                strip_when(
                    move || loading.get().then(|| LOADING.to_owned()),
                    Voice::Plain,
                )
                .border_t_1(),
            )
            .child(strip_when(move || trouble.get(), Voice::Waiting).border_t_1())
            .child(blocks)
    }
}

/// A block: its title over `lines`. The tiers' says what its columns are.
fn block(detail: Detail, lines: Vec<View>) -> View {
    let columns = (detail == Detail::Tiers).then(|| {
        let column = |name| heading(name).w(px(COLUMN_WIDTH)).flex_none().text_right();
        view()
            .flex_none()
            .flex_row()
            .gap(px(GAP))
            .child(column("Max"))
            .child(column("Maint."))
    });
    view()
        .test_id(&format!("{ID}-block-{}", detail.id()))
        .w_full()
        .flex_none()
        .flex_col()
        .child(
            view()
                .h(px(TITLE_HEIGHT))
                .w_full()
                .flex_row()
                .items_center()
                .px(px(PADDING))
                .bg(theme::SURFACE)
                .border_t_1()
                .border_b_1()
                .border_color(theme::BORDER)
                .child(heading(detail.title()).flex_1())
                .children(columns),
        )
        .children(lines)
}

/// A line of a block, its `cells` in a row.
fn line(cells: Vec<Text>) -> View {
    view()
        .h(px(LINE_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .px(px(PADDING))
        .text_size(px(11.0))
        .children(cells)
}

/// What a line reads at its far edge.
fn value(content: String) -> Text {
    text(content)
        .min_w(px(0.0))
        .truncate()
        .text_right()
        .tabular_nums()
        .select_text()
}

/// What a line is called.
fn named(content: String) -> Text {
    text(content)
        .flex_1()
        .min_w(px(0.0))
        .truncate()
        .text_color(theme::TEXT_MUTED)
}

/// The one line of a block there is nothing for.
fn nothing(why: String) -> Vec<View> {
    vec![line(vec![
        text(why).truncate().text_color(theme::TEXT_FAINT),
    ])]
}

/// The one line of a block whose `part` there is none of, with why where that
/// is said.
fn missing(exchange: &str, contract: &Contract, part: &str) -> Vec<View> {
    let lacks = lacking(exchange, contract, part);
    let hint = format!("{lacks}.{}", because(contract, part));
    let lines = nothing(lacks).into_iter();
    lines
        .map(|line| {
            let hint = hint.clone();
            line.tooltip(ui::hint(move || hint.clone()))
        })
        .collect()
}

fn fact_lines(contract: &Contract, market: &MarketSelection) -> Vec<View> {
    let facts = facts(contract, market);
    if facts.iter().all(|fact| fact.value.is_none()) {
        let exchange = exchanges::display_name(&market.exchange);
        return nothing(lacking(exchange, contract, "contract"));
    }
    facts
        .into_iter()
        .map(
            |Line {
                 name,
                 value: read,
                 hint,
             }| {
                let read = match read {
                    Some(read) => value(read),
                    None => value(NONE.to_owned()).text_color(theme::TEXT_FAINT),
                };
                let name = text(name)
                    .flex_none()
                    .number_of_lines(1)
                    .text_color(theme::TEXT_MUTED);
                line(vec![name, read.flex_1()]).tooltip(ui::hint(move || hint.clone()))
            },
        )
        .collect()
}

fn tier_lines(contract: &Contract, market: &MarketSelection) -> Vec<View> {
    let Some(tiers) = &contract.tiers else {
        let exchange = exchanges::display_name(&market.exchange);
        return missing(exchange, contract, "tiers");
    };
    let unit = match contract.tier_unit {
        Some(TierUnit::Quote) => market.quote.as_str(),
        Some(TierUnit::Base) => market.base.as_str(),
        None => "",
    };
    let exchange = exchanges::display_name(&market.exchange).to_owned();
    let fee = contract.liquidation_fee_rate.filter(|fee| *fee > 0.0);
    let added = fee.map_or_else(String::new, |fee| {
        format!(" {exchange} adds {} for closing it.", percent(fee))
    });
    tiers
        .iter()
        .map(|tier| {
            let leverage = tier.max_leverage.map_or_else(
                || NONE.to_owned(),
                |most| format!("{}x", format::quantity(most)),
            );
            let kept = tier.maintenance_rate.map(percent);
            let hint = match &kept {
                Some(kept) => format!(
                    "A position of this size may be opened with {leverage} at most and is \
                     liquidated at a maintenance rate of {kept}.{added}"
                ),
                None => format!("{exchange} does not publish the maintenance rate."),
            };
            let kept = kept.unwrap_or_else(|| NONE.to_owned());
            line(vec![
                named(bound(tier, unit)),
                value(leverage).w(px(COLUMN_WIDTH)).flex_none(),
                value(kept).w(px(COLUMN_WIDTH)).flex_none(),
            ])
            .tooltip(ui::hint(move || hint.clone()))
        })
        .collect()
}

/// `Binance BTCUSDT`.
fn part_name(part: &IndexPart) -> String {
    let exchange = exchanges::display_name(&part.exchange);
    match &part.symbol {
        Some(symbol) => format!("{exchange} {symbol}"),
        None => exchange.to_owned(),
    }
}

fn index_lines(contract: &Contract, market: &MarketSelection) -> Vec<View> {
    let exchange = exchanges::display_name(&market.exchange).to_owned();
    let Some(parts) = &contract.index else {
        return missing(&exchange, contract, "index");
    };
    parts
        .iter()
        .map(|part| match part.weight {
            Some(weight) => line(vec![
                named(part_name(part)),
                value(format!("{}%", format::grouped(weight * 100.0, 2))).flex_none(),
            ]),
            None => {
                let hint = format!("{exchange} does not publish the weights.");
                line(vec![
                    named(part_name(part)),
                    value(NONE.to_owned())
                        .flex_none()
                        .text_color(theme::TEXT_FAINT),
                ])
                .tooltip(ui::hint(move || hint.clone()))
            }
        })
        .collect()
}

/// The Liquidation block: three fields over the two prices.
fn calculator(contract: &Rc<Contract>, market: &MarketSelection, writing: Writing) -> View {
    let kind = market.kind;
    // A contract it cannot be told of takes nothing to fill in.
    let unread = liquidation(contract, kind, Direction::Long, ["", "", ""]);
    if unread == Err(NOT_AVAILABLE.to_owned()) {
        let exchange = exchanges::display_name(&market.exchange);
        let hint = format!(
            "It takes the maintenance rate of every tier of a contract settled in what it is \
             quoted in, as {exchange} publishes it.{}",
            because(contract, "tiers")
        );
        return view()
            .children(nothing(NOT_AVAILABLE.to_owned()))
            .tooltip(ui::hint(move || hint.clone()));
    }
    let field =
        |name: &'static str, placeholder: &'static str, held: Signal<String>, unit: String| {
            let id = name.to_lowercase();
            view()
                .h(ui::ROW_HEIGHT)
                .w_full()
                .flex_row()
                .items_center()
                .text_size(px(11.0))
                .border_b_1()
                .border_color(theme::BORDER)
                .child(
                    text(name)
                        .w(px(NAME_WIDTH))
                        .flex_none()
                        .pl(px(PADDING))
                        .text_color(theme::TEXT_MUTED),
                )
                .child(
                    ui::text_field(held)
                        .flex_1()
                        .placeholder(placeholder)
                        .label(format!("Liquidation {id}"))
                        .keyboard_type(KeyboardType::Decimal)
                        .test_id(&format!("{ID}-liquidation-{id}")),
                )
                .child(
                    text(unit)
                        .flex_none()
                        .px(px(PADDING))
                        .text_color(theme::TEXT_FAINT),
                )
        };
    let side = |name: &'static str, id: &str, direction: Direction, color: theme::Role| {
        let contract = contract.clone();
        let at = computed(move || {
            let (entry, size) = (writing.entry.get(), writing.size.get());
            let leverage = writing.leverage.get();
            liquidation(&contract, kind, direction, [&entry, &size, &leverage])
        });
        let why = move || at.with(|at| at.as_ref().err().cloned().unwrap_or_default());
        line(vec![
            text(name).flex_none().text_color(color),
            text(why)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_FAINT),
            text(move || {
                at.with(|at| match at {
                    Ok(price) => format::price_text(*price),
                    Err(_) => NONE.to_owned(),
                })
            })
            .flex_none()
            .tabular_nums()
            .select_text()
            .font_weight(FontWeight::MEDIUM),
        ])
        .test_id(&format!("{ID}-liquidation-{id}"))
        .tooltip(ui::hint(move || {
            let why = why();
            if why.is_empty() {
                "Of a position with a margin of its own, before fees and funding. An exchange \
                 that holds back what closing costs liquidates a little sooner."
                    .to_owned()
            } else {
                why
            }
        }))
    };
    view()
        .w_full()
        .flex_col()
        .child(field(
            "Entry",
            "Entry price",
            writing.entry,
            market.quote.clone(),
        ))
        .child(field("Size", "Size", writing.size, market.base.clone()))
        .child(field(
            "Leverage",
            "Leverage",
            writing.leverage,
            "x".to_owned(),
        ))
        .child(side("Long", "long", Direction::Long, theme::POSITIVE))
        .child(side("Short", "short", Direction::Short, theme::NEGATIVE))
}
