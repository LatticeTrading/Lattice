//! What the widgets that show Ethos Network's data share (the Ethos
//! Markets, the Ethos Market and the Ethos Score): the words they warn of
//! a request in ([`WORDS`]; how one is watched and stands is
//! [`super::request`]'s), and how they write a price, an amount, a score
//! and a level.

use super::{figures::NONE, request::Words};
use crate::format;

/// What the credit calls the source.
pub(crate) const CREDIT: &str = "Ethos";
/// The words the Ethos widgets warn of a request in.
pub(crate) const WORDS: Words = Words {
    source: CREDIT,
    last: "this is the last copy of the",
    kept: "showing the last copy",
};

/// What amounts are counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    /// WHUF, as Ethos's markets are traded.
    Whuf,
    /// US dollars, at the rate the markets' reply gives.
    Usd,
}

impl Unit {
    pub const ALL: [Self; 2] = [Self::Whuf, Self::Usd];
    pub const DEFAULT: Self = Self::Whuf;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Whuf => "whuf",
            Self::Usd => "usd",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Whuf => "WHUF",
            Self::Usd => "USD",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.id() == id)
    }
}

/// A price in a market as it is written: WHUF to four decimals (`0.4145`;
/// a price is between 0 and 1).
pub(crate) fn price_text(price: f64) -> String {
    if price.is_finite() {
        format!("{price:.4}")
    } else {
        NONE.to_owned()
    }
}

/// An amount of WHUF as it is written: to the hundredth under a thousand
/// (`48.56`), whole and grouped from there (`7,081`), short from a
/// million (`1.25M`).
pub(crate) fn whuf_text(amount: f64) -> String {
    match amount.abs() {
        _ if !amount.is_finite() => NONE.to_owned(),
        size if size >= 1_000_000.0 => format!("{:.2}M", amount / 1_000_000.0),
        size if size >= 1_000.0 => format::grouped(amount, 0),
        _ => format::grouped(amount, 2),
    }
}

/// `amount` WHUF as `unit` writes it, `rate` being what one WHUF is worth
/// in US dollars: to the cent under a thousand dollars, short from there.
/// A dash for an amount there is none of, or dollars with no rate.
pub(crate) fn amount_text(amount: Option<f64>, unit: Unit, rate: Option<f64>) -> String {
    match (amount, unit) {
        (None, _) => NONE.to_owned(),
        (Some(amount), Unit::Whuf) => whuf_text(amount),
        (Some(amount), Unit::Usd) => match rate.map(|rate| amount * rate) {
            Some(usd) if usd.abs() >= 1_000.0 => format::compact_usd(usd),
            Some(usd) => format::usd(usd),
            None => NONE.to_owned(),
        },
    }
}

/// A score as it is written: whole, its thousands grouped (`1,406`).
pub(crate) fn score_text(score: f64) -> String {
    format::grouped(score, 0)
}

/// A level as it is written: its name capitalized (`Known`).
pub(crate) fn level_label(level: &str) -> String {
    let mut letters = level.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::common::request::Standing;

    #[test]
    fn figures_read_as_the_widgets_write_them() {
        assert_eq!(price_text(0.41449915801499737), "0.4145");
        assert_eq!(price_text(f64::NAN), NONE);
        assert_eq!(whuf_text(48.56468005517073), "48.56");
        assert_eq!(whuf_text(7081.040208629957), "7,081");
        assert_eq!(whuf_text(1_250_000.0), "1.25M");
        assert_eq!(whuf_text(0.0), "0.00");
        assert_eq!(amount_text(Some(48.56), Unit::Whuf, None), "48.56");
        assert_eq!(amount_text(Some(48.56), Unit::Usd, Some(0.5)), "$24.28");
        assert_eq!(amount_text(Some(20_000.0), Unit::Usd, Some(0.5)), "$10.00K");
        // Dollars with no rate, or no amount, is a dash.
        assert_eq!(amount_text(Some(48.56), Unit::Usd, None), NONE);
        assert_eq!(amount_text(None, Unit::Whuf, Some(0.5)), NONE);
        assert_eq!(score_text(1406.0), "1,406");
        assert_eq!(level_label("known"), "Known");
        assert_eq!(level_label(""), "");
        assert!(
            Unit::ALL
                .iter()
                .all(|unit| Unit::from_id(unit.id()) == Some(*unit))
        );
    }

    #[test]
    fn a_warning_reads_in_the_ethos_widgets_words() {
        assert_eq!(
            Standing::Stale.warning(&WORDS, "markets").unwrap(),
            "Ethos is not answering: this is the last copy of the markets Lattice's backend has."
        );
        assert_eq!(
            Standing::Behind("offline".to_owned())
                .warning(&WORDS, "score")
                .unwrap(),
            "Could not refresh the score (offline): showing the last copy."
        );
    }
}
