//! What an exchange says a contract is, through Ferris
//! (`GET /v1/contract`): its steps, its funding, its leverage tiers, what its
//! index is made of and what insures it.
//!
//! - Ferris keeps a market's for ten minutes, so a watched one is asked again
//!   as often.
//! - What an exchange does not publish is `None`; what it publishes and could
//!   not be read this time is `None` too, and named ([`Contract::failed`]).
//! - Rates are fractions. A tier's bounds are worths in the quote currency,
//!   or sizes in the base ([`TierUnit`]); where a position is liquidated is
//!   told of linear contracts alone ([`Contract::margin`]).
//! - An older Ferris leaves out what a contract counts and how KuCoin tells a
//!   tier: nothing is made of what it does not say.

use std::{collections::HashMap, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{number, stale, string},
};
use crate::data::{
    margin::{Measure, Tier, Tiers},
    net::{ApiError, QuerySpec, Subject, Watch},
};

const REFRESH: Duration = Duration::from_secs(10 * 60);
const RETRY: Duration = Duration::from_secs(60);

/// The market asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractOf {
    pub exchange: String,
    /// Its catalog id.
    pub market_id: String,
    /// What the connection panel calls it.
    pub name: String,
}

/// What a tier's bounds are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TierUnit {
    /// The quote currency: what a position is worth.
    Quote,
    /// The base: how large it is.
    Base,
}

/// What a contract is an amount of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractUnit {
    /// The base: a linear contract's.
    Base,
    /// The quote currency: a coin-margined contract's.
    Quote,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContractTier {
    pub from: f64,
    /// `None` for one without an end.
    pub to: Option<f64>,
    pub max_leverage: Option<f64>,
    pub maintenance_rate: Option<f64>,
    pub deduction: Option<f64>,
}

/// An exchange whose price is in a contract's index.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexPart {
    /// Its id where Ferris knows it, else its name.
    pub exchange: String,
    pub symbol: Option<String>,
    /// Its share, as a fraction; `None` where only names are published.
    pub weight: Option<f64>,
}

/// What an insurance fund holds of one asset.
#[derive(Clone, Debug, PartialEq)]
pub struct Insured {
    pub asset: String,
    pub amount: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contract {
    /// One of its sources did not answer: this is Ferris's last copy.
    pub stale: bool,
    pub tick_size: Option<f64>,
    /// In contracts.
    pub min_order_size: Option<f64>,
    /// How much one contract is, in [`Self::contract_unit`].
    pub contract_size: Option<f64>,
    pub contract_unit: Option<ContractUnit>,
    pub funding_interval_ms: Option<f64>,
    /// The most funding an interval can be, as a fraction.
    pub funding_cap: Option<f64>,
    pub listed_at: Option<f64>,
    pub delists_at: Option<f64>,
    pub tiers: Option<Vec<ContractTier>>,
    pub tier_unit: Option<TierUnit>,
    /// What the exchange adds to the maintenance rate where it works out a
    /// liquidation price, as a fraction.
    pub liquidation_fee_rate: Option<f64>,
    /// Whether a position stays in the tier of its opening worth; `None` when
    /// that is not known.
    tier_stays: Option<bool>,
    pub index: Option<Vec<IndexPart>>,
    /// The exchange's fund, or the pool's this contract is in: never this
    /// contract's alone.
    pub insurance: Option<Vec<Insured>>,
    /// The parts that could not be read, by Ferris's names of them.
    failed: Vec<String>,
    /// Why a part is missing, or stops where it does, by the same names.
    reasons: HashMap<String, String>,
}

/// The entries of the list `value` holds as `name`; `None` when it has none,
/// or one that does not read: a list that leaves one out would read as whole.
fn list<T>(value: &Value, name: &str, read: impl Fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    let listed = value.get(name)?.as_array()?;
    let read: Option<Vec<T>> = listed.iter().map(read).collect();
    read.filter(|read| !read.is_empty())
}

impl Contract {
    pub(crate) fn read(reply: &Value) -> Result<Self, ApiError> {
        let exchange = reply.get("exchange").and_then(Value::as_str);
        let exchange =
            exchange.ok_or_else(|| ApiError::invalid_response("the reply is no contract"))?;
        let said = |name: &str| reply.get(name).filter(|value| !value.is_null());
        let fee = number(reply, "liquidationFeeRate").filter(|fee| *fee >= 0.0);
        let tier_stays = match said("tierBy").map(Value::as_str) {
            // What is not read is not known.
            _ if said("liquidationFeeRate").is_some() != fee.is_some() => None,
            // KuCoin's formula has both; an older Ferris does not say so.
            Some(Some("entry")) if fee.is_some() || exchange != "kucoin" => Some(true),
            Some(Some("value")) if fee.is_some() || exchange != "kucoin" => Some(false),
            None if exchange != "kucoin" => Some(false),
            _ => None,
        };
        let reasons = reply.get("reasons").and_then(Value::as_object);
        let above_zero = |name| number(reply, name).filter(|number| *number > 0.0);
        let tier = |tier: &Value| {
            Some(ContractTier {
                from: number(tier, "from")?,
                to: match tier.get("to") {
                    None | Some(Value::Null) => None,
                    Some(_) => Some(number(tier, "to")?),
                },
                max_leverage: number(tier, "maxLeverage"),
                maintenance_rate: number(tier, "maintenanceRate"),
                deduction: number(tier, "deduction"),
            })
        };
        let part = |part: &Value| {
            Some(IndexPart {
                exchange: string(part, "exchange")?,
                symbol: string(part, "symbol"),
                weight: number(part, "weight"),
            })
        };
        let insured = |held: &Value| {
            Some(Insured {
                asset: string(held, "asset")?,
                amount: number(held, "amount")?,
            })
        };
        let failed = reply.get("failed").and_then(Value::as_array);
        Ok(Self {
            stale: stale(reply),
            tick_size: above_zero("tickSize"),
            min_order_size: above_zero("minOrderSize"),
            contract_size: above_zero("contractSize"),
            contract_unit: match said("contractUnit").and_then(Value::as_str) {
                Some("base") => Some(ContractUnit::Base),
                Some("quote") => Some(ContractUnit::Quote),
                _ => None,
            },
            funding_interval_ms: above_zero("fundingIntervalMs"),
            funding_cap: above_zero("fundingCap"),
            listed_at: above_zero("listedAt"),
            delists_at: above_zero("delistsAt"),
            tiers: list(reply, "tiers", tier),
            tier_unit: match reply.get("tierUnit").and_then(Value::as_str) {
                Some("quote") => Some(TierUnit::Quote),
                Some("base") => Some(TierUnit::Base),
                _ => None,
            },
            liquidation_fee_rate: fee,
            tier_stays,
            index: list(reply, "index", part),
            insurance: reply
                .get("insuranceFund")
                .and_then(|fund| list(fund, "balances", insured)),
            failed: failed
                .into_iter()
                .flatten()
                .filter_map(|part| Some(part.as_str()?.to_owned()))
                .collect(),
            reasons: reasons
                .into_iter()
                .flatten()
                .filter_map(|(part, why)| Some((part.clone(), why.as_str()?.to_owned())))
                .collect(),
        })
    }

    /// Whether the part Ferris calls `part` could not be read.
    pub fn failed(&self, part: &str) -> bool {
        self.failed.iter().any(|failed| failed == part)
    }

    /// Why there is none of the part Ferris calls `part`, or no more of it,
    /// where that is said: a sentence without its period.
    pub fn reason(&self, part: &str) -> Option<&str> {
        self.reasons.get(part).map(String::as_str)
    }

    /// Its tiers as they say where a position is liquidated: those of a
    /// linear contract whose every maintenance rate is known, each up to
    /// where the next begins, with what the exchange adds to the rate. A
    /// contract with bounds in its base may be a coin-margined one: it is
    /// taken for linear only where it is said to be.
    pub fn margin(&self) -> Option<Tiers> {
        let tiers = self.tiers.as_ref()?;
        let joined = tiers
            .windows(2)
            .all(|pair| pair[0].to.is_none_or(|to| to == pair[1].from));
        let measure = match (self.tier_unit?, self.contract_unit, self.tier_stays?) {
            (_, Some(ContractUnit::Quote), _) | (TierUnit::Base, None, _) => return None,
            (TierUnit::Base, Some(ContractUnit::Base), _) => Measure::Size,
            (TierUnit::Quote, _, true) => Measure::Opened,
            (TierUnit::Quote, _, false) => Measure::Worth,
        };
        if !joined {
            return None;
        }
        let fee = self.liquidation_fee_rate.unwrap_or(0.0);
        let read = |tier: &ContractTier| {
            Some(Tier {
                from: tier.from,
                max_leverage: tier.max_leverage,
                maintenance_rate: tier.maintenance_rate? + fee,
                deduction: tier.deduction?,
            })
        };
        let listed: Option<Vec<Tier>> = tiers.iter().map(read).collect();
        Tiers::new(listed?, tiers.last()?.to).map(|tiers| tiers.by(measure))
    }
}

impl Ferris {
    /// Watches what `of` is: one request shared by everything showing it.
    pub fn watch_contract(&self, of: &ContractOf) -> Watch<Contract> {
        self.queries().watch(self.contract_query(of))
    }

    fn contract_query(&self, of: &ContractOf) -> QuerySpec<Contract> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("exchange", &of.exchange);
        query.append_pair("marketId", &of.market_id);
        let path = format!("/v1/contract?{}", query.finish());
        self.get_query(format!("ferris:{path}"), Ok(path), Contract::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .keep_equal()
            .subject(Subject {
                exchange: of.exchange.clone(),
                name: of.name.clone(),
                detail: "Contract details".to_owned(),
            })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;
    use crate::data::{
        margin::{Opening, Unliquidated},
        portfolio::Direction,
    };

    /// `CONTRACT.md`'s example.
    pub(crate) fn example() -> Value {
        json!({
            "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz/trade/BTC",
            "fetchedAt": 1_798_344_970_000_u64, "stale": false,
            "exchange": "hyperliquid",
            "marketId": "[\"hyperliquid\",\"perp\",null,\"\",\"BTC\"]", "assetClass": "crypto",
            "tickSize": null, "minOrderSize": 0.00001, "contractSize": 1,
            "fundingIntervalMs": 3_600_000, "fundingCap": null, "listedAt": null,
            "delistsAt": null,
            "tiers": [
                { "from": 0, "to": 150_000_000, "maxLeverage": 40, "initialRate": 0.025,
                  "maintenanceRate": 0.0125, "deduction": 0 },
                { "from": 150_000_000, "to": null, "maxLeverage": 20, "initialRate": 0.05,
                  "maintenanceRate": 0.025, "deduction": 1_875_000 }
            ],
            "tierUnit": "quote", "index": null, "insuranceFund": null, "failed": []
        })
    }

    #[test]
    fn the_example_reads_and_liquidates() {
        let contract = Contract::read(&example()).unwrap();
        assert_eq!(contract.tick_size, None);
        assert_eq!(contract.funding_interval_ms, Some(3_600_000.0));
        let long = Opening {
            direction: Direction::Long,
            entry: 49_000.0,
            size: 1.0,
            leverage: 20.0,
        };
        let at = contract.margin().unwrap().isolated(long).unwrap();
        assert!((at - 47_139.24).abs() < 0.005, "{at}");
        assert!(Contract::read(&json!({ "code": "x" })).is_err());
    }

    #[test]
    fn what_is_not_certain_liquidates_nothing() {
        let without = |change: fn(&mut Value)| {
            let mut reply = example();
            change(&mut reply);
            Contract::read(&reply).unwrap().margin()
        };
        let changes: [fn(&mut Value); 8] = [
            |reply| reply["contractUnit"] = json!("quote"),
            // An inverse contract, a unit nobody said, no tiers.
            |reply| reply["tierUnit"] = json!("base"),
            |reply| reply["tierUnit"] = Value::Null,
            |reply| reply["tiers"] = Value::Null,
            // A rate, a deduction or a bound that is missing, and a gap.
            |reply| reply["tiers"][1]["maintenanceRate"] = Value::Null,
            |reply| reply["tiers"][1]["deduction"] = Value::Null,
            |reply| reply["tiers"][1]["from"] = Value::Null,
            |reply| reply["tiers"][0]["to"] = json!(100_000_000),
        ];
        for (at, change) in changes.into_iter().enumerate() {
            assert_eq!(without(change), None, "{at}");
        }
    }

    fn long(entry: f64, size: f64, leverage: f64) -> Opening {
        Opening {
            direction: Direction::Long,
            entry,
            size,
            leverage,
        }
    }

    #[test]
    fn kucoins_own_example_is_liquidated_where_it_says() {
        let mut reply = example();
        for (member, value) in [
            ("exchange", json!("kucoin")),
            ("contractUnit", json!("base")),
            ("liquidationFeeRate", json!(0.0006)),
            ("tierBy", json!("entry")),
            (
                "tiers",
                json!([
                    { "from": 0, "to": 250_000, "maxLeverage": 125, "maintenanceRate": 0.004,
                      "deduction": 0 },
                    { "from": 250_000, "to": 600_000, "maxLeverage": 100,
                      "maintenanceRate": 0.005, "deduction": 0 },
                ]),
            ),
        ] {
            reply[member] = value;
        }
        let at = |reply: &Value, opening| {
            let tiers = Contract::read(reply).unwrap().margin()?;
            Some((tiers.isolated(opening).unwrap() * 10.0).round() / 10.0)
        };
        assert_eq!(at(&reply, long(30_000.0, 1.0, 50.0)), Some(29_535.9));
        // Opened at 252,000 in the second tier, it is out of it at 249,000 and
        // still of it.
        let second = (30_000.0 - 600.0) / (1.0 - 0.005 - 0.0006);
        assert_eq!(
            at(&reply, long(30_000.0, 8.4, 50.0)),
            Some((second * 10.0_f64).round() / 10.0)
        );
        // An older Ferris says neither; one of the two is no better, nor is
        // what does not read.
        for (member, value) in [
            ("liquidationFeeRate", Value::Null),
            ("liquidationFeeRate", json!("0.0006")),
            ("tierBy", Value::Null),
            ("tierBy", json!("moon")),
        ] {
            let mut older = reply.clone();
            older[member] = value;
            assert_eq!(at(&older, long(30_000.0, 1.0, 50.0)), None, "{member}");
        }
    }

    #[test]
    fn tiers_of_a_size_are_a_linear_contracts_or_nobodys() {
        // Phoenix's BTC: 40x up to 1,065.8936 BTC, and no more known.
        let mut reply = example();
        reply["tierUnit"] = json!("base");
        reply["tiers"] = json!([{ "from": 0, "to": 1_065.893_6, "maxLeverage": 40,
                                  "maintenanceRate": 0.0125, "deduction": 0 }]);
        assert_eq!(Contract::read(&reply).unwrap().margin(), None);
        reply["contractUnit"] = json!("quote");
        assert_eq!(Contract::read(&reply).unwrap().margin(), None);
        reply["contractUnit"] = json!("base");
        let tiers = Contract::read(&reply).unwrap().margin().unwrap();
        let at = tiers.isolated(long(49_000.0, 1.0, 20.0)).unwrap();
        assert!((at - 47_139.24).abs() < 0.005, "{at}");
        assert_eq!(
            tiers.isolated(long(49_000.0, 1_066.0, 20.0)),
            Err(Unliquidated::PastTiers(1_065.893_6, Measure::Size))
        );
    }

    #[test]
    fn a_part_that_failed_is_told_from_one_not_published() {
        let mut reply = example();
        reply["failed"] = json!(["index"]);
        reply["insuranceFund"] =
            json!({ "scope": "exchange", "balances": [{ "asset": "USDT", "amount": 1.5 }] });
        let contract = Contract::read(&reply).unwrap();
        assert!(contract.failed("index") && !contract.failed("tiers"));
        assert_eq!(contract.index, None);
        assert_eq!(contract.insurance.unwrap()[0].amount, 1.5);
    }
}
