//! An address's open positions as GMX writes them (`/v1/positions`), and as
//! the portfolio reads them.
//!
//! - Every position is isolated: its margin is its own collateral, after
//!   the borrowing and funding fees it owes (`remainingCollateralUsd`). An
//!   address may hold several in one market, one for each token its margin
//!   can be.
//! - `sizeInUsd` is what the position was worth when it was entered, not
//!   what it is worth now: its size is that over its entry price, and its
//!   worth its size at the mark price.
//! - Prices here are US dollars for one whole token (times 10^30), unlike an
//!   order's ([`super::orders`]).

use serde::Deserialize;

use super::{markets::Directory, usd};
use crate::data::{
    net::{ApiError, Figure},
    portfolio::{Direction, Leverage, MarginAccount, MarginMode, Position},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OpenPosition {
    pub market_address: String,
    pub collateral_token_address: String,
    pub is_long: bool,
    pub size_in_usd: Figure,
    pub entry_price: Figure,
    mark_price: Option<Figure>,
    /// `None` when GMX can tell none.
    liquidation_price: Option<Figure>,
    /// Before fees.
    pnl: Option<Figure>,
    /// [`Self::pnl`] over the margin it was opened with, in hundredths of a
    /// percent.
    pnl_percentage: Option<Figure>,
    remaining_collateral_usd: Option<Figure>,
    /// Times 10^4.
    leverage: Option<Figure>,
    /// What closing it now would give back, before what closing costs.
    net_value: Option<Figure>,
}

impl OpenPosition {
    /// The position, in `directory`'s market of it.
    fn read(&self, directory: &Directory) -> Result<Position, ApiError> {
        let market = directory.known(&self.market_address)?;
        let price = |figure: Option<Figure>| {
            figure
                .map(|figure| usd(figure) * market.multiple)
                .filter(|price| *price > 0.0)
        };
        let entry = price(Some(self.entry_price)).ok_or_else(|| {
            ApiError::invalid_response(format!("GMX gives {} no entry price", market.name))
        })?;
        let size = usd(self.size_in_usd) / entry;
        let mark = price(self.mark_price);
        Ok(Position {
            instrument: market.name.clone(),
            direction: match self.is_long {
                true => Direction::Long,
                false => Direction::Short,
            },
            size,
            entry_price: Some(entry),
            mark_price: mark,
            value: mark.map(|mark| size * mark),
            unrealized_pnl: self.pnl.map(usd),
            return_on_equity: self.pnl_percentage.map(|Figure(points)| points / 1e4),
            liquidation_price: price(self.liquidation_price),
            margin_used: self.remaining_collateral_usd.map(usd),
            leverage: self.leverage.map(|Figure(leverage)| Leverage {
                // GMX's own site says it to two places.
                value: (leverage / 1e2).round() / 1e2,
                mode: MarginMode::Isolated,
            }),
        })
    }
}

/// `open` as one margin account, which is worth what its positions are:
/// GMX holds nothing else of an address. What it does not say (what can be
/// taken out, what funding has paid) is left unsaid.
pub(super) fn margin(
    open: &[OpenPosition],
    directory: &Directory,
) -> Result<MarginAccount, ApiError> {
    let positions = open
        .iter()
        .map(|position| position.read(directory))
        .collect::<Result<Vec<_>, _>>()?;
    // A sum that leaves a position out would read as the whole.
    let sum = |read: fn(&Position) -> Option<f64>| positions.iter().map(read).sum::<Option<f64>>();
    Ok(MarginAccount {
        equity: open
            .iter()
            .map(|position| position.net_value.map(usd))
            .sum(),
        unrealized_pnl: sum(|position| position.unrealized_pnl),
        position_value: sum(|position| position.value),
        margin_used: sum(|position| position.margin_used),
        positions,
        ..MarginAccount::default()
    })
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};

    use super::{
        super::markets::tests::{ETH, PEPE, USDC, WETH, directory},
        *,
    };

    /// `0x9dd1497FF0775bab1FAEb45ea270F66b11496dDf` as GMX answered about it
    /// on 2026-12-27, less what is not read.
    pub(in crate::data::gmx) fn short() -> Value {
        json!({
            "marketAddress": ETH,
            "collateralTokenAddress": WETH,
            "sizeInUsd": "2740036319804276261773871239793317290",
            "sizeInTokens": "799909837986426323532",
            "isLong": false,
            "pnl": "1465058303041097433194566849495345890",
            "indexName": "ETH/USD",
            "poolName": "WETH-USDC",
            "markPrice": "1593902157738950000000000000000000",
            "entryPrice": "3425431454501965957944114681305370",
            "liquidationPrice": "9782747406344889154540413732415830",
            "collateralUsd": "936927227499636427799338333150309350",
            "remainingCollateralUsd": "737274494598725001268898284548015980",
            "leverage": "12441",
            "pnlPercentage": "15636",
            "netValue": "2202332797639822434463465134043361870",
        })
    }

    fn read(positions: Value) -> Result<MarginAccount, ApiError> {
        let open: Vec<OpenPosition> = serde_json::from_value(positions).unwrap();
        margin(&open, &directory())
    }

    fn near(read: Option<f64>, expected: f64) {
        let read = read.expect("it is reported");
        assert!((read - expected).abs() < 0.005, "{read} is not {expected}");
    }

    #[test]
    fn a_recorded_short_reads_as_gmx_shows_it() {
        let account = read(json!([short()])).unwrap();
        let [position] = &account.positions[..] else {
            panic!("one position");
        };
        let recorded = short();
        let name = |member: &str| recorded[member].as_str().unwrap().to_owned();
        assert_eq!(
            position.instrument,
            format!("{} [{}]", name("indexName"), name("poolName"))
        );
        assert_eq!(position.direction, Direction::Short);
        near(Some(position.size), 799.91);
        near(position.entry_price, 3_425.43);
        near(position.liquidation_price, 9_782.75);
        near(position.mark_price, 1_593.90);
        // Its worth now, not what it was entered at.
        near(position.value, 799.909_838 * 1_593.902_158);
        near(position.unrealized_pnl, 1_465_058.30);
        near(position.return_on_equity, 1.5636);
        near(position.margin_used, 737_274.49);
        let leverage = position.leverage.unwrap();
        assert_eq!(
            (leverage.value, leverage.mode),
            (1.24, MarginMode::Isolated)
        );

        near(account.equity, 2_202_332.80);
        near(account.margin_used, 737_274.49);
        // What GMX does not say is not said to be nothing.
        assert_eq!(account.maintenance_margin, None);
        assert_eq!(account.withdrawable, None);
        assert_eq!(account.funding, None);
    }

    #[test]
    fn two_pools_of_one_market_are_two_instruments() {
        let mut other = short();
        other["marketAddress"] = json!("0xe7");
        let account = read(json!([short(), other])).unwrap();
        let names: Vec<&str> = account
            .positions
            .iter()
            .map(|position| position.instrument.as_str())
            .collect();
        assert_eq!(names, ["ETH/USD [WETH-USDC]", "ETH/USD [WETH-WETH]"]);
        near(account.equity, 2.0 * 2_202_332.797_64);
    }

    #[test]
    fn a_token_traded_by_the_thousand_is_counted_in_thousands() {
        // `0xeC2Fa403980185f9Afac64eEBeaf6ef4D374ADe6`, on the same day.
        let account = read(json!([{
            "marketAddress": PEPE, "collateralTokenAddress": USDC, "isLong": true,
            "sizeInUsd": "5481893862103646398628446632000000",
            "sizeInTokens": "1390164234097501799972826191",
            "entryPrice": "3943342612078137665597057",
            "markPrice": "3815833000000000000000000",
            "liquidationPrice": null
        }]))
        .unwrap();
        let position = &account.positions[0];
        assert!((position.size - 1_390_164.234).abs() < 0.01);
        assert!((position.entry_price.unwrap() - 0.003_943_342_6).abs() < 1e-9);
        assert_eq!(position.liquidation_price, None);
        // A figure GMX leaves out leaves its sum out.
        assert_eq!((position.margin_used, account.equity), (None, None));
    }

    #[test]
    fn nothing_open_is_an_account_with_nothing_and_an_unknown_market_no_account() {
        let account = read(json!([])).unwrap();
        assert_eq!(account.equity, Some(0.0));
        assert!(account.positions.is_empty());
        let mut unknown = short();
        unknown["marketAddress"] = json!("0x0123");
        assert!(read(json!([unknown])).is_err());
    }
}
