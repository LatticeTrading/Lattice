use serde_json::Value;

use super::{testing::*, *};
use crate::data::ferris::StatsSnapshot;

/// A moment while everything received at [`RECEIVED`] is fresh.
const NOW: f64 = RECEIVED + 1_000.0;

type Feed = (Rc<MarketStatsScope>, Rc<StatsSnapshot>);

fn feed(id: &str, markets: Vec<Value>) -> Feed {
    (scope(id), snapshot(markets))
}

fn failed() -> ApiError {
    ApiError::api(Some(502), "BAD_GATEWAY", "No answer.")
}

fn snap((scope, snapshot): &Feed, error: Option<ApiError>) -> FeedSnap {
    FeedSnap::new(scope.clone(), Some(snapshot.clone()), error)
}

fn build(feeds: &[Feed], now: f64) -> Universe {
    Universe::build(feeds.iter().map(|feed| snap(feed, None)).collect(), now)
}

/// The volume in US dollars of the market with the pair `symbol`.
fn volume(universe: &Universe, symbol: &str) -> (Option<f64>, Derived) {
    let volume = row(universe, symbol).usd_volume;
    (volume.value, volume.status)
}

fn row<'a>(universe: &'a Universe, symbol: &str) -> &'a Row {
    let of = |row: &&Row| universe.market(row).symbol == symbol;
    universe.rows.iter().find(of).expect("the market")
}

/// A market sold for `quote`, worth one of it, whose volume tells what
/// `quote` was taken to be worth.
fn quoted_in(quote: &str) -> Value {
    traded("aster", "THING", quote, "1", 100.0)
}

#[test]
fn a_volume_is_converted_at_the_best_market_of_its_quote_asset() {
    // Of two fresh markets the most traded, of two scopes.
    let universe = build(
        &[
            feed(
                "bybit:linear-perp",
                vec![
                    traded("bybit", "EURX", "USDT", "1.10", 5.0),
                    traded("bybit", "EURX", "USDC", "1.20", 7.0),
                    // Bases and quotes are told apart whatever their case.
                    traded("bybit", "eurx", "usdt", "1.30", 6.0),
                ],
            ),
            feed(
                "aster:perp",
                vec![
                    quoted_in("EURX"),
                    // Traded more, and no measure: not a perpetual's price in
                    // an anchor, no volume to trust, no price.
                    traded("aster", "EURX", "GBPX", "9", 900.0),
                    traded("aster", "EURX", "USD", "9", 0.0),
                    traded("aster", "EURX", "USDT0", "nothing", 900.0),
                ],
            ),
        ],
        NOW,
    );
    assert_eq!(
        volume(&universe, "THING/EURX"),
        (Some(120.0), Derived::Available)
    );
    // An anchor's volume is dollars; one no market prices is unknown.
    assert_eq!(
        volume(&universe, "EURX/USDC"),
        (Some(7.0), Derived::Available)
    );
    assert_eq!(volume(&universe, "EURX/GBPX"), (None, Derived::Unavailable));
}

#[test]
fn rates_tie_by_their_scope_then_their_market_and_a_fresh_one_comes_first() {
    let named = |market: Value, id: &str| {
        let mut market = market;
        market["marketId"] = id.into();
        market
    };
    let rival = |mark: &str, id: &str| named(traded("x", "EURX", "USDT", mark, 5.0), id);
    let thing = || feed("aster:perp", vec![quoted_in("EURX")]);
    let bybit = || feed("bybit:linear-perp", vec![rival("3", "b"), rival("2", "a")]);
    let binance = || feed("binance:linear-perp", vec![rival("5", "z")]);
    // `binance:…` before `bybit:…`, whichever is listed first.
    for feeds in [[thing(), bybit(), binance()], [binance(), bybit(), thing()]] {
        let universe = build(&feeds, NOW);
        assert_eq!(volume(&universe, "THING/EURX").0, Some(500.0));
    }
    // Then `a` before `b`.
    let universe = build(&[thing(), bybit()], NOW);
    assert_eq!(volume(&universe, "THING/EURX").0, Some(200.0));

    // The price it was first by goes stale: a fresh one is preferred,
    // however little it trades, and a stale one still says so.
    let old = priced(
        traded("bybit", "EURX", "USDT", "1", 900.0),
        "markPrice",
        "7",
        RECEIVED - STALE_AFTER,
    );
    let fresh = traded("bybit", "EURX", "USDC", "2", 1.0);
    let both = [thing(), feed("bybit:linear-perp", vec![old.clone(), fresh])];
    assert_eq!(
        volume(&build(&both, NOW), "THING/EURX"),
        (Some(200.0), Derived::Available)
    );
    let alone = [thing(), feed("bybit:linear-perp", vec![old])];
    assert_eq!(
        volume(&build(&alone, NOW), "THING/EURX"),
        (Some(700.0), Derived::Stale)
    );
}

#[test]
fn an_asset_with_no_dollar_market_is_converted_through_bitcoin_or_ether_once() {
    let feeds = [feed(
        "aster:perp",
        vec![
            quoted_in("TOKEN"),
            traded("aster", "THING", "FARTHER", "1", 100.0),
            traded("aster", "BTC", "USDT", "50000", 1e9),
            traded("aster", "ETH", "USDT", "2000", 1e9),
            // Quoted in both: the most traded of the two markets.
            traded("aster", "TOKEN", "BTC", "0.001", 3.0),
            traded("aster", "TOKEN", "ETH", "0.02", 4.0),
            // Only through TOKEN, which is no reference.
            traded("aster", "FARTHER", "TOKEN", "2", 5.0),
        ],
    )];
    let universe = build(&feeds, NOW);
    assert_eq!(
        volume(&universe, "THING/TOKEN"),
        (Some(4_000.0), Derived::Available)
    );
    assert_eq!(
        volume(&universe, "THING/FARTHER"),
        (None, Derived::Unavailable)
    );
    assert_eq!(volume(&universe, "TOKEN/BTC").0, Some(150_000.0));

    // Ether itself priced in bitcoin alone is a cross, and no reference.
    let feeds = [feed(
        "aster:perp",
        vec![
            quoted_in("TOKEN"),
            quoted_in("ETH"),
            traded("aster", "BTC", "USDT", "50000", 1e9),
            traded("aster", "ETH", "BTC", "0.04", 9.0),
            traded("aster", "TOKEN", "ETH", "0.02", 4.0),
        ],
    )];
    let universe = build(&feeds, NOW);
    assert_eq!(volume(&universe, "THING/ETH").0, Some(200_000.0));
    assert_eq!(volume(&universe, "THING/TOKEN").0, None);
}

#[test]
fn a_stale_reference_makes_its_crosses_stale_and_ranks_them_by_volume_alone() {
    let stale = |market: Value| {
        let mark = market["fields"]["markPrice"]["value"]["amount"].clone();
        let mark = mark.as_str().expect("a price").to_owned();
        priced(market, "markPrice", &mark, RECEIVED - STALE_AFTER)
    };
    let token = |quote: &str, mark: &str, volume: f64| {
        let mut market = traded("aster", "TOKEN", quote, mark, volume);
        market["marketId"] = mark.into();
        market
    };
    let feeds = |bitcoin: Value| {
        [feed(
            "aster:perp",
            vec![
                quoted_in("TOKEN"),
                bitcoin,
                token("BTC", "0.001", 3.0),
                stale(token("BTC", "0.002", 8.0)),
            ],
        )]
    };
    let bitcoin = traded("aster", "BTC", "USDT", "50000", 1e9);
    // The fresh market, while bitcoin's own price is fresh.
    assert_eq!(
        volume(&build(&feeds(bitcoin.clone()), NOW), "THING/TOKEN"),
        (Some(5_000.0), Derived::Available)
    );
    assert_eq!(
        volume(&build(&feeds(stale(bitcoin)), NOW), "THING/TOKEN"),
        (Some(10_000.0), Derived::Stale)
    );
}

#[test]
fn a_tooltip_tells_the_route_and_the_markets_a_volume_was_converted_by() {
    let feeds = [
        feed("aster:perp", vec![quoted_in("TOKEN"), quoted_in("NOONE")]),
        feed(
            "bybit:linear-perp",
            vec![
                traded("bybit", "BTC", "USDT", "50000.0", 1e9),
                traded("bybit", "TOKEN", "BTC", "0.00100", 3.0),
            ],
        ),
    ];
    let universe = build(&feeds, NOW);
    let detail = |symbol: &str| universe.usd_detail(row(&universe, symbol));
    let received = format::iso_time(Some(RECEIVED));
    assert_eq!(
        detail("THING/TOKEN"),
        format!(
            "Estimated USD volume\n\
             Quote volume: 100 TOKEN\n\
             Route: cross · TOKEN/BTC → BTC/USDT → TOKEN/USD\n\
             TOKEN rate: 50 USD (available)\n\
             Source: bybit:linear-perp TOKEN/BTC\n\
             Price field: markPrice; Price: 0.00100\n\
             Received: {received}\n\
             Intermediate:\n\
             BTC rate: 50000 USD (available)\n\
             Source: bybit:linear-perp BTC/USDT\n\
             Price field: markPrice; Price: 50000.0\n\
             Received: {received}"
        )
    );
    assert_eq!(
        detail("BTC/USDT"),
        "Estimated USD volume\n\
         Quote volume: 1000000000 USDT\n\
         Route: anchor\n\
         USDT rate: 1 USD (available)\n\
         Source: assumed USD-equivalent anchor"
    );
    assert_eq!(
        detail("THING/NOONE"),
        "Estimated USD volume\n\
         Quote volume: 100 NOONE\n\
         Route: unavailable\n\
         No USD rate for NOONE."
    );
}

/// All a universe says.
fn said(universe: &Universe) -> String {
    let rows: Vec<_> = universe
        .rows
        .iter()
        .map(|row| {
            let states = StatsFieldName::ALL.map(|field| universe.effective(row, field));
            let symbol = &universe.market(row).symbol;
            (row, symbol, states, universe.usd_detail(row))
        })
        .collect();
    format!(
        "{rows:#?} {:?} {:?} {} {}",
        universe.next_change, universe.messages, universe.waiting, universe.answered
    )
}

/// The part kept with `feed`'s snapshot.
fn kept((_, snapshot): &Feed) -> Rc<Part> {
    snapshot.part.0.borrow().clone().expect("a part")
}

#[test]
fn a_scope_is_read_again_only_when_it_answers_goes_stale_or_fails() {
    let late = RECEIVED + 20_000.0;
    let bybit = || {
        vec![
            traded("bybit", "EURX", "USDT", "1.10", 5.0),
            priced(
                traded("bybit", "EURX", "USDC", "1.20", 4.0),
                "markPrice",
                "1.20",
                late,
            ),
        ]
    };
    let aster = || vec![quoted_in("EURX"), traded("aster", "BTC", "USDT", "5", 6.0)];
    let mut feeds = [
        feed("bybit:linear-perp", bybit()),
        feed("aster:perp", aster()),
    ];
    // What is kept says what the same statistics read anew do.
    let read = |feeds: &[Feed; 2], error: Option<ApiError>, now: f64| {
        let universe = |feeds: &[Feed; 2]| {
            let errors = [error.clone(), None];
            let snaps = feeds.iter().zip(errors).map(|(feed, e)| snap(feed, e));
            Universe::build(snaps.collect(), now)
        };
        let anew = [
            feed("bybit:linear-perp", bybit()),
            feed("aster:perp", vec![]),
        ];
        let anew = [
            anew[0].clone(),
            (
                feeds[1].0.clone(),
                snapshot(if feeds[1].1.markets.len() == 2 {
                    aster()
                } else {
                    vec![quoted_in("EURX")]
                }),
            ),
        ];
        let shown = universe(feeds);
        assert_eq!(said(&shown), said(&universe(&anew)), "at {now}");
        shown
    };

    let first = read(&feeds, None, NOW);
    let parts = [kept(&feeds[0]), kept(&feeds[1])];
    assert!(first.holds(NOW) && first.holds(NOW + 58_999.0));
    assert!(!first.holds(NOW + 59_000.0) && !first.holds(NOW - 1.0));
    // Later, all still fresh: the same parts, for any universe of them.
    read(&feeds, None, NOW + 5_000.0);
    assert!(Rc::ptr_eq(&kept(&feeds[0]), &parts[0]));
    assert!(Rc::ptr_eq(&kept(&feeds[1]), &parts[1]));

    // One scope answers: the other's rows are not read again, and its
    // volumes still follow what the answer changed.
    feeds[1].1 = snapshot(vec![quoted_in("EURX")]);
    read(&feeds, None, NOW + 6_000.0);
    assert!(Rc::ptr_eq(&kept(&feeds[0]), &parts[0]));

    // A refresh fails: every value of the scope is stale, until one
    // succeeds.
    let failure = read(&feeds, Some(failed()), NOW + 7_000.0);
    assert_eq!(volume(&failure, "EURX/USDT"), (Some(5.0), Derived::Stale));
    assert_eq!(volume(&failure, "THING/EURX").1, Derived::Stale);
    let again = read(&feeds, None, NOW + 8_000.0);
    assert_eq!(volume(&again, "EURX/USDT").1, Derived::Available);

    // The moment a value turns stale, and the moment the next one does.
    let due = RECEIVED + STALE_AFTER;
    assert_eq!(again.next_change, Some(due));
    let before = read(&feeds, None, due - 1.0);
    assert_eq!(volume(&before, "EURX/USDC").1, Derived::Available);
    let after = read(&feeds, None, due);
    assert_eq!(volume(&after, "EURX/USDC").1, Derived::Stale);
    assert_eq!(after.next_change, Some(late + STALE_AFTER));
    assert_eq!(read(&feeds, None, late + STALE_AFTER).next_change, None);
    // The clock set back: fresh again.
    let back = read(&feeds, None, NOW);
    assert_eq!(volume(&back, "EURX/USDC").1, Derived::Available);
}

#[test]
fn open_interest_read_market_by_market_outlasts_the_prices_beside_it() {
    let at = |id: &str, kind: &str, now: f64| {
        let mut market = with(
            traded("binance", "BTC", "USDT", "60000", 5.0),
            "openInterest",
            serde_json::json!({ "openInterestAmount": 9.0 }),
            RECEIVED,
        );
        market["type"] = kind.into();
        let universe = build(&[(swept(id), snapshot(vec![market]))], now);
        let states = [StatsFieldName::OpenInterest, StatsFieldName::MarkPrice]
            .map(|field| universe.effective(&universe.rows[0], field));
        (states, universe.next_change)
    };
    use FieldState::{Available, Stale};
    let perp = |now| at("binance:linear-perp", "perp", now);
    let due = RECEIVED + SWEPT_STALE_AFTER;
    assert_eq!(
        perp(NOW),
        ([Available, Available], Some(RECEIVED + STALE_AFTER))
    );
    // Five minutes old: the price is stale, the open interest is not, and
    // the next thing to change is that it will be.
    assert_eq!(perp(RECEIVED + 300_000.0), ([Available, Stale], Some(due)));
    assert_eq!(perp(due), ([Stale, Stale], None));
    // Options are not read that way, though the exchange names the field.
    assert_eq!(
        at("binance:option", "option", RECEIVED + STALE_AFTER),
        ([Stale, Stale], None)
    );
}

#[test]
fn a_market_listed_twice_keeps_its_place_and_its_last_statistics() {
    let mut inactive = traded("aster", "OFF", "USDT", "1", 9.0);
    inactive["active"] = false.into();
    let universe = build(
        &[feed(
            "aster:perp",
            vec![
                traded("aster", "A", "USDT", "1", 1.0),
                inactive,
                traded("aster", "B", "USDT", "1", 2.0),
                traded("aster", "A", "USDT", "1", 3.0),
            ],
        )],
        NOW,
    );
    let rows: Vec<_> = universe
        .rows
        .iter()
        .map(|row| (row.market, row.usd_volume.value))
        .collect();
    assert_eq!(rows, [(3, Some(3.0)), (2, Some(2.0))]);
}
