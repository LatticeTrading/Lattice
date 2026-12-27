//! The columns of the lists under the plot, and what their cells read. A
//! list comes a page at a time in Ethos's order (the latest trade, the
//! most shares first), so its titles order nothing: they would order what
//! came so far.

use crate::{
    data::{
        ferris::ethos::{Holder, Market, Person, Side, Trade},
        portfolio::short_address,
    },
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        choice::Choice,
        ethos::{price_text, score_text, whuf_text},
        figures::NONE,
        table::{self, By, Tone, none},
    },
};

/// A column of the trades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TradeColumn {
    Time,
    Trader,
    Score,
    Action,
    Side,
    Amount,
    Price,
}

impl Choice for TradeColumn {
    const ALL: &'static [Self] = &[
        Self::Time,
        Self::Trader,
        Self::Score,
        Self::Action,
        Self::Side,
        Self::Amount,
        Self::Price,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Trader => "trader",
            Self::Score => "score",
            Self::Action => "action",
            Self::Side => "side",
            Self::Amount => "amount",
            Self::Price => "price",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Trader => "Trader",
            Self::Score => "Score",
            Self::Action => "Action",
            Self::Side => "Side",
            Self::Amount => "Amount",
            Self::Price => "Price",
        }
    }
}

impl table::Column for TradeColumn {
    type Row = Trade;

    const DEFAULT: Self = Self::Time;
    const NAME: Self = Self::Trader;

    fn hint(self) -> &'static str {
        match self {
            Self::Time => "When the shares were traded",
            Self::Trader => "Who traded; a press opens their Ethos page",
            Self::Score => "The trader's Ethos credibility score now, from 0 to 2,800",
            Self::Action => "Whether the trader bought the shares or sold them",
            Self::Side => "Whether they were shares of trust or of distrust",
            Self::Amount => "What was paid for the shares, or got for them, in WHUF",
            Self::Price => "What a share went for on average, in WHUF",
        }
    }

    fn width(self) -> f32 {
        match self {
            // `Dec 27 02:05 PM`.
            Self::Time => 118.0,
            Self::Trader => 130.0,
            Self::Score | Self::Action => 64.0,
            Self::Side => 72.0,
            Self::Amount | Self::Price => 72.0,
        }
    }

    fn numeric(self) -> bool {
        matches!(self, Self::Score | Self::Amount | Self::Price)
    }

    fn by(self) -> Option<By<Trade>> {
        None
    }
}

/// A column of the holders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HolderColumn {
    Holder,
    Score,
    Side,
    Shares,
    Part,
    Value,
}

impl Choice for HolderColumn {
    const ALL: &'static [Self] = &[
        Self::Holder,
        Self::Score,
        Self::Side,
        Self::Shares,
        Self::Part,
        Self::Value,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Holder => "holder",
            Self::Score => "score",
            Self::Side => "side",
            Self::Shares => "shares",
            Self::Part => "part",
            Self::Value => "value",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Holder => "Holder",
            Self::Score => "Score",
            Self::Side => "Side",
            Self::Shares => "Shares",
            Self::Part => "Of side",
            Self::Value => "Value",
        }
    }
}

impl table::Column for HolderColumn {
    type Row = Holder;

    const DEFAULT: Self = Self::Shares;
    const NAME: Self = Self::Holder;

    fn hint(self) -> &'static str {
        match self {
            Self::Holder => "Who holds the shares; a press opens their Ethos page",
            Self::Score => "The holder's Ethos credibility score, from 0 to 2,800",
            Self::Side => "Whether they are shares of trust or of distrust",
            Self::Shares => "How many shares of the side they hold",
            Self::Part => {
                "Their part of every share of the side. The market holds shares of its own, so \
                 the parts listed add up to less than 100%"
            }
            Self::Value => {
                "The shares at the side's current price, in WHUF. Selling moves the price, so \
                 they would bring less"
            }
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Holder => 130.0,
            Self::Score => 64.0,
            Self::Side | Self::Part => 72.0,
            Self::Shares | Self::Value => 84.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Holder | Self::Side)
    }

    fn by(self) -> Option<By<Holder>> {
        None
    }
}

/// Who traded or holds: their name, the short form of their wallet for one
/// Ethos does not know.
fn who(person: Option<&Person>, address: Option<&str>) -> (String, Tone) {
    match (person, address) {
        (Some(person), _) => (person.name.clone(), Tone::Plain),
        (None, Some(address)) => (short_address(address), Tone::Muted),
        (None, None) => none(),
    }
}

fn score(person: Option<&Person>) -> (String, Tone) {
    plain(person.and_then(|person| person.score).map(score_text))
}

fn side_text(side: Option<Side>) -> (String, Tone) {
    plain(side.map(|side| side.label().to_owned()))
}

/// `text` as a cell reads it; a dash for none.
fn plain(text: Option<String>) -> (String, Tone) {
    text.map_or_else(none, |text| (text, Tone::Plain))
}

/// Shares or WHUF as a cell writes them: some too few to show at the
/// hundredth are said to be, and not to be none.
fn small_text(amount: f64) -> String {
    if amount > 0.0 && amount < 0.005 {
        "<0.01".to_owned()
    } else {
        whuf_text(amount)
    }
}

/// `part` (of one) in percent to a tenth, a whole one without it: `25%`,
/// `76.2%`.
fn part_text(part: f64) -> String {
    let percent = part * 100.0;
    if !percent.is_finite() {
        return NONE.to_owned();
    }
    if percent > 0.0 && percent < 0.05 {
        return "<0.1%".to_owned();
    }
    let text = format!("{percent:.1}");
    format!("{}%", text.strip_suffix(".0").unwrap_or(&text))
}

/// What the cell of `trade` in `column` reads, its time on the clock
/// `prefs` set.
pub(super) fn trade_cell(trade: &Trade, column: TradeColumn, prefs: ClockPrefs) -> (String, Tone) {
    match column {
        TradeColumn::Time => trade.time_ms.map_or_else(none, |ms| {
            let secs = (ms / 1000.0).floor() as i64;
            (clock::format_day_time(secs, prefs), Tone::Muted)
        }),
        TradeColumn::Trader => who(trade.trader.as_ref(), trade.address.as_deref()),
        TradeColumn::Score => score(trade.trader.as_ref()),
        TradeColumn::Action => match trade.bought {
            Some(true) => ("Bought".to_owned(), Tone::Up),
            Some(false) => ("Sold".to_owned(), Tone::Down),
            None => none(),
        },
        TradeColumn::Side => side_text(trade.side),
        TradeColumn::Amount => plain(trade.amount.map(small_text)),
        TradeColumn::Price => plain(trade.price.map(price_text)),
    }
}

/// What the cell of `holder` in `column` reads, of a market as the list of
/// them last had it: without it there is no part and no value.
pub(super) fn holder_cell(
    holder: &Holder,
    column: HolderColumn,
    market: Option<&Market>,
) -> (String, Tone) {
    let of_side = |figure: fn(&Market, Side) -> Option<f64>| figure(market?, holder.side?);
    match column {
        HolderColumn::Holder => who(holder.person.as_ref(), Some(&holder.address)),
        HolderColumn::Score => score(holder.person.as_ref()),
        HolderColumn::Side => side_text(holder.side),
        HolderColumn::Shares => plain(holder.shares.map(small_text)),
        HolderColumn::Part => plain(
            holder
                .shares
                .zip(of_side(Market::supply).filter(|supply| *supply > 0.0))
                .map(|(shares, supply)| part_text(shares / supply)),
        ),
        HolderColumn::Value => plain(
            holder
                .shares
                .zip(of_side(Market::price))
                .map(|(shares, price)| small_text(shares * price)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::data::ferris::ethos::Markets;

    #[test]
    fn a_holder_reads_their_part_of_the_side_and_its_worth_at_its_price() {
        let markets = Markets::read(&json!({ "markets": [
            { "id": 1, "trustPrice": 0.8, "distrustPrice": 0.2,
              "trustSupply": 1000.0, "distrustSupply": 400.0 },
            { "id": 2, "trustSupply": 0.0 },
        ] }))
        .unwrap();
        let holder = |side, shares| Holder {
            address: "0xC333C761F32422684aa70Bf382a8EC2030743e95".to_owned(),
            person: None,
            side,
            shares,
        };
        let read = |holder: &Holder, market| {
            HolderColumn::ALL
                .iter()
                .map(|column| holder_cell(holder, *column, markets.market(market)).0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            read(&holder(Some(Side::Trust), Some(250.0)), 1),
            ["0xC333…3e95", NONE, "Trust", "250.00", "25%", "200.00"]
        );
        // Of its own side's shares, at its own side's price.
        assert_eq!(
            read(&holder(Some(Side::Distrust), Some(50.0)), 1)[2..],
            ["Distrust", "50.00", "12.5%", "10.00"]
        );
        // Too little to show is not nothing.
        assert_eq!(
            read(&holder(Some(Side::Trust), Some(0.004)), 1)[3..],
            ["<0.01", "<0.1%", "<0.01"]
        );
        // What is not known is a dash.
        assert_eq!(
            read(&holder(None, Some(1.0)), 1)[2..],
            [NONE, "1.00", NONE, NONE]
        );
        for market in [2, 3] {
            let holder = holder(Some(Side::Trust), Some(1.0));
            assert_eq!(read(&holder, market)[3..], ["1.00", NONE, NONE]);
        }
    }

    #[test]
    fn a_trade_reads_what_is_known_of_it() {
        let page = Trade::page(&json!({ "trades": [
            { "id": 2, "timestamp": 1_798_304_047_000_u64, "type": "sell", "side": "distrust",
              "amount": 0.382, "price": 0.13228, "trader": { "username": "lambe", "score": 1419 } },
            { "id": 1 },
        ] }))
        .unwrap();
        let read = |at: usize| {
            TradeColumn::ALL
                .iter()
                .map(|column| trade_cell(&page.rows[at], *column, ClockPrefs::default()))
                .collect::<Vec<_>>()
        };
        let texts = |at| {
            read(at)
                .into_iter()
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(0),
            [
                "Dec 26 16:54",
                "lambe",
                "1,419",
                "Sold",
                "Distrust",
                "0.38",
                "0.1323"
            ]
        );
        assert_eq!(read(0)[3].1, Tone::Down);
        assert_eq!(texts(1), [NONE; 7]);
    }
}
