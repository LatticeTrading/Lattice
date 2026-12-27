use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{DragOptions, WAIT};
use serde_json::json;

use super::{
    session::{self, EMPTY, LOADING, MarketChoice, Readout, UNAVAILABLE},
    settings::{Below, DEFAULT_MARKET, EthosMarketSettings, Style},
};
use crate::{
    data::ferris::{
        Candle,
        ethos::{Interval, Markets, Side},
    },
    format,
    widgets::{
        WidgetKind,
        common::{
            choice::Choice,
            ethos_bench::{self, trust_range},
            ferris_bench::{asked, asked_times, reads, start, start_manual, workspace_of},
            figures::{NONE, Sign},
            plot::Mode,
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: Ethos's own market, trust, an hour a bar, a
    // line, with the grid.
    let defaults = EthosMarketSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(defaults.market(), DEFAULT_MARKET);
    assert_eq!(
        (defaults.interval(), defaults.side(), defaults.style()),
        (Interval::Hour, Side::Trust, Style::Line)
    );
    assert_eq!(defaults.below(), Below::Trades);
    assert!(defaults.grid());
    let written = json!({
        "market": 14, "interval": "1h", "side": "trust", "style": "line", "list": "trades",
        "showGrid": true,
    });
    assert_eq!(EthosMarketSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({
        "market": 20, "interval": "1w", "side": "distrust", "style": "candles",
        "list": "holders", "showGrid": false,
    });
    let settings = EthosMarketSettings::from(saved.clone());
    assert_eq!(settings.market(), 20);
    assert_eq!(
        (settings.interval(), settings.side(), settings.style()),
        (Interval::Week, Side::Distrust, Style::Candles)
    );
    assert_eq!(settings.below(), Below::Holders);
    assert!(!settings.grid());
    let bare = EthosMarketSettings::from(json!({ "list": "none" }));
    assert_eq!(bare.below(), Below::Nothing);
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_market(DEFAULT_MARKET)
                .with_interval(Interval::Hour)
                .with_side(Side::Trust)
                .with_style(Style::Line)
                .with_below(Below::Trades)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, or of the wrong type, is the default.
    let damaged = EthosMarketSettings::from(json!({
        "market": "20", "interval": "1m", "side": "both", "style": null, "list": "all",
        "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(EthosMarketSettings::from(json!({ "market": -3 })), defaults);
    assert_eq!(EthosMarketSettings::from(json!(20)), defaults);
    assert!(
        Style::ALL
            .iter()
            .all(|style| Style::from_id(style.id()) == Some(*style))
    );
    // No two intervals or sides are saved, or asked for, under one id.
    assert!(
        Interval::ALL
            .into_iter()
            .all(|interval| Interval::from_id(interval.id()) == Some(interval))
    );
    assert!(
        Side::ALL
            .into_iter()
            .all(|side| Side::from_id(side.id()) == Some(side))
    );
}

/// Bars closing at `closes`, `step` seconds apart.
fn bars(closes: &[f64], step: f64) -> Vec<Candle> {
    closes
        .iter()
        .enumerate()
        .map(|(at, close)| Candle {
            time: 1_000_000.0 + at as f64 * step,
            open: *close,
            high: *close,
            low: *close,
            close: *close,
            volume: None,
        })
        .collect()
}

#[test]
fn the_readout_says_the_latest_price_and_how_far_it_moved_over_the_series() {
    // The latest price to four decimals, and the change over what is
    // plotted, named by how far back that reaches.
    let readout = Readout::of(&bars(&[0.5, 0.45, 0.4145], 3600.0 * 24.0 * 7.0));
    assert_eq!(
        (readout.price.as_str(), readout.reach.as_str()),
        ("0.4145", "14D")
    );
    assert_eq!(readout.change, format::signed_percent(0.4145 / 0.5 - 1.0));
    assert_eq!(readout.sign, Sign::Down);
    let rose = Readout::of(&bars(&[0.8, 0.912], 3600.0));
    assert_eq!(
        (rose.reach.as_str(), rose.change.as_str(), rose.sign),
        ("1H", "+14.00%", Sign::Up)
    );
    assert_eq!(session::reach_of(&bars(&[0.5; 48], 3600.0)), "47H");
    assert_eq!(session::reach_of(&bars(&[0.5; 49], 3600.0)), "2D");
    // One bar, a series that began at nothing, or no bar: no change.
    let lone = Readout::of(&bars(&[0.5], 3600.0));
    assert_eq!(
        (
            lone.price.as_str(),
            lone.reach.as_str(),
            lone.change.as_str()
        ),
        ("0.5000", "Change", NONE)
    );
    let born = Readout::of(&bars(&[0.0, 0.5], 3600.0));
    assert_eq!((born.change.as_str(), born.sign), (NONE, Sign::Flat));
    let nothing = Readout::of(&[]);
    assert_eq!(
        (nothing.price.as_str(), nothing.change.as_str()),
        (NONE, NONE)
    );

    assert_eq!(Style::Line.mode(), Mode::Signed);
    assert_eq!(Style::Area.mode(), Mode::SignedArea);
    assert_eq!(Style::Candles.mode(), Mode::Candles);
}

/// The stubbed list's market 20 beside two of its own that know less: one
/// with nothing but its person's score and its trust price, one with
/// nothing at all.
fn list() -> Markets {
    Markets::read(&json!({
        "whufUsd": 0.5,
        "markets": [
            ethos_bench::listed(20),
            { "id": 14,
              "subject": { "userkey": "profileId:1", "displayName": "Ethos",
                  "username": "ethos_network", "score": 2386.0 },
              "trustPrice": 0.912 },
            { "id": 31 },
        ],
    }))
    .unwrap()
}

#[test]
fn the_strip_and_the_picker_say_what_the_markets_list_knows() {
    let list = list();
    let market = list.market(20).unwrap();
    assert_eq!(
        session::market_line(market),
        "24h vol 28.99 WHUF · Backing 48.56 WHUF · Score 1,406 Known"
    );
    assert_eq!(
        session::market_detail(market, list.whuf_usd),
        "Trust 0.4145\nDistrust 0.5855\n24h volume 28.99 WHUF ($14.50)\n\
         Total volume 7,081 WHUF ($3.541K)\nBacking 48.56 WHUF ($24.28)"
    );
    // No rate: WHUF alone. What the list lacks is left out, or a dash.
    assert!(session::market_detail(market, None).ends_with("Backing 48.56 WHUF"));
    assert_eq!(
        session::market_line(list.market(14).unwrap()),
        "Score 2,386"
    );
    assert_eq!(session::market_line(list.market(31).unwrap()), "");
    assert!(
        session::market_detail(list.market(31).unwrap(), Some(0.5))
            .starts_with(&format!("Trust {NONE}"))
    );

    // The picker lists every market as the list has them, and narrows
    // them to the people a search names.
    let choices = session::choices_of(&list, "");
    let read: Vec<(u64, &str, &str)> = choices
        .iter()
        .map(|choice: &MarketChoice| (choice.id, choice.name.as_str(), choice.handle.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            (20, "Brandon S", "@TrenchmadeB"),
            (14, "Ethos", "@ethos_network"),
            (31, "Market 31", ""),
        ]
    );
    assert_eq!((choices[1].trust, choices[2].trust), (Some(0.912), None));
    let found = session::choices_of(&list, " ETHOS_net ");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, 14);
    assert!(session::choices_of(&list, "zzz").is_empty());
}

/// One charting its default market.
#[component]
fn Charting() -> impl IntoElement {
    workspace_of(WidgetKind::EthosMarket, None)
}

/// One charting a market Ethos lists with no price history.
#[component]
fn Untraded() -> impl IntoElement {
    workspace_of(WidgetKind::EthosMarket, Some(json!({ "market": 31 })))
}

/// One charting a market Ethos does not list.
#[component]
fn Unknown() -> impl IntoElement {
    workspace_of(WidgetKind::EthosMarket, Some(json!({ "market": 99 })))
}

const TRADES: &str = "/v1/ethos/markets/14/trades?limit=50";
const HOLDERS: &str = "/v1/ethos/markets/14/holders?limit=50";

/// How far the stubbed market `id`'s trust price moved over its bars, as
/// the widget writes it; its distrust price's move with `distrust`.
fn moved(id: u64, distrust: bool) -> String {
    let (first, last) = trust_range(id).expect("the market has bars");
    format::signed_percent(if distrust {
        (1.0 - last) / (1.0 - first) - 1.0
    } else {
        last / first - 1.0
    })
}

#[test]
fn the_plot_shows_the_series_its_badges_and_settings_pick() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );

    // Trust in Ethos, an hour a bar, by default: the latest price, how far
    // it moved over the two weeks of bars, and what its market holds.
    app.wait_for("id:ethos-market-value >> text:0.9120")
        .unwrap();
    assert!(reads(&app, "ethos-market-value", "WHUF"));
    app.wait_for("id:ethos-market-market >> text:Ethos")
        .unwrap();
    assert!(reads(&app, "ethos-market-interval", "1H"));
    assert!(reads(&app, "ethos-market-side", "Trust"));
    assert!(reads(&app, "ethos-market-change", "14D"));
    assert!(
        reads(&app, "ethos-market-change", &moved(14, false)),
        "{}",
        moved(14, false)
    );
    assert!(reads(
        &app,
        "ethos-market-details",
        "24h vol 12.50 WHUF · Backing 1,200 WHUF · Score 2,386 Distinguished"
    ));
    assert!(
        app.screen()
            .matches("id:ethos-market-credit >> text:Ethos")
            .unwrap()
    );
    assert!(app.screen().matches("label:Open Ethos").unwrap());
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
    assert!(!app.shows("Could not load") && !app.shows("Ethos is not answering"));
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(
        requests,
        [
            "/v1/ethos/markets/14/candles?interval=1h&side=trust",
            TRADES,
            "/v1/ethos/markets?limit=1000",
        ]
    );

    // Another interval is another request: a week a bar.
    app.press("id:ethos-market-interval").unwrap();
    app.wait_for("id:ethos-market-interval-menu").unwrap();
    app.press("id:ethos-market-interval-1w").unwrap();
    app.wait_for_gone("id:ethos-market-interval-menu", WAIT)
        .unwrap();
    app.wait_for("id:ethos-market-change >> text:63D").unwrap();
    assert!(reads(&app, "ethos-market-interval", "1W"));
    assert!(
        asked(&network).contains(&"/v1/ethos/markets/14/candles?interval=1w&side=trust".to_owned()),
        "{:?}",
        asked(&network)
    );

    // The other side is what distrust costs: one less the trust price.
    app.press("id:ethos-market-side").unwrap();
    app.wait_for("id:ethos-market-side-menu").unwrap();
    app.press("id:ethos-market-side-distrust").unwrap();
    app.wait_for("id:ethos-market-value >> text:0.0880")
        .unwrap();
    assert!(reads(&app, "ethos-market-side", "Distrust"));
    assert!(
        reads(&app, "ethos-market-change", &moved(14, true)),
        "{}",
        moved(14, true)
    );
    assert!(
        asked(&network)
            .contains(&"/v1/ethos/markets/14/candles?interval=1w&side=distrust".to_owned())
    );

    // And from the settings panel: back to trust, as candles.
    app.press("Widget settings").unwrap();
    app.wait_for("id:ethos-market-settings").unwrap();
    app.press("id:ethos-market-settings >> label:Price")
        .unwrap();
    app.press("role:option[Trust]").unwrap();
    app.wait_for("id:ethos-market-value >> text:0.9120")
        .unwrap();
    app.press("id:ethos-market-settings >> label:Style")
        .unwrap();
    app.press("role:option[Candles]").unwrap();
    app.press("label:Close Ethos Market settings").unwrap();
    app.wait_for_gone("id:ethos-market-settings", WAIT).unwrap();
    assert!(reads(&app, "ethos-market-value", "0.9120"));
    // A series asked for before is not asked for again.
    let weekly = asked(&network)
        .into_iter()
        .filter(|request| request.ends_with("interval=1w&side=trust"))
        .count();
    assert_eq!(weekly, 1);
}

#[test]
fn the_market_badge_opens_the_picker_which_lists_and_narrows_the_markets() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    app.wait_for("id:ethos-market-value >> text:0.9120")
        .unwrap();

    // The picker lists every market, the one charted marked.
    app.press("id:ethos-market-market").unwrap();
    app.wait_for("id:ethos-market-picker").unwrap();
    const FIELD: &str = "id:ethos-market-picker >> label:Search markets";
    app.wait_for("label:Chart Brandon S").unwrap();
    assert!(app.screen().matches("label:Chart Ethos").unwrap());
    assert!(
        app.screen()
            .matches("id:ethos-market-pick-20 >> text:@TrenchmadeB")
            .unwrap()
    );
    assert!(
        app.screen()
            .matches("id:ethos-market-pick-20 >> text:0.4145")
            .unwrap()
    );
    assert!(app.screen().matches("id:ethos-market-pick-31").unwrap());

    // A search narrows them, and asks for nothing.
    let before = asked(&network).len();
    app.type_text(FIELD, "serpin").unwrap();
    app.wait_for_gone("id:ethos-market-pick-20", WAIT).unwrap();
    assert!(app.screen().matches("id:ethos-market-pick-5").unwrap());
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "zzz").unwrap();
    app.wait_for("No market found.").unwrap();
    assert_eq!(asked(&network).len(), before);

    // Emptied, it lists them all again; a pick charts it and closes the
    // picker.
    app.clear(FIELD).unwrap();
    app.wait_for("id:ethos-market-pick-20").unwrap();
    app.press("id:ethos-market-pick-20").unwrap();
    app.wait_for_gone("id:ethos-market-picker", WAIT).unwrap();
    app.wait_for("id:ethos-market-value >> text:0.4145")
        .unwrap();
    assert!(reads(&app, "ethos-market-market", "Brandon S"));
    assert!(
        reads(&app, "ethos-market-change", &moved(20, false)),
        "{}",
        moved(20, false)
    );
    assert!(reads(
        &app,
        "ethos-market-details",
        "24h vol 28.99 WHUF · Backing 48.56 WHUF · Score 1,406 Known"
    ));
    assert!(
        asked(&network).contains(&"/v1/ethos/markets/20/candles?interval=1h&side=trust".to_owned()),
        "{:?}",
        asked(&network)
    );
}

#[test]
fn a_market_with_no_history_or_that_is_not_listed_says_so() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Untraded>(),
        ethos_bench::routes(),
    );
    app.wait_for(EMPTY).unwrap();
    app.wait_for("id:ethos-market-market >> text:Market 31")
        .unwrap();
    assert!(reads(&app, "ethos-market-value", NONE));
    assert!(reads(&app, "ethos-market-details", "Backing 0.00 WHUF"));

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Unknown>(),
        ethos_bench::routes(),
    );
    app.wait_for(EMPTY).unwrap();
    app.wait_for("id:ethos-market-details >> text:Ethos lists no such market")
        .unwrap();
    assert!(reads(&app, "ethos-market-market", "Market 99"));
}

#[test]
fn a_history_or_a_list_ethos_lost_is_a_failure_that_says_so() {
    // A market Ethos does not have answers with no bars: a `404` on its
    // bars is Ethos losing them.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::losing("markets/*/candles*", Duration::ZERO),
    );
    app.wait_for(
        "id:ethos-market-warning >> text:Could not load the price history: not found on Ethos",
    )
    .unwrap();
    app.wait_for(UNAVAILABLE).unwrap();

    // The markets lost, the strip and the picker say so.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::losing("markets?*", Duration::ZERO),
    );
    app.wait_for("id:ethos-market-warning >> text:Could not load the markets: not found on Ethos")
        .unwrap();
    app.press("id:ethos-market-market").unwrap();
    app.wait_for(
        "id:ethos-market-picker-said >> text:Could not load the markets: not found on Ethos",
    )
    .unwrap();
    assert!(!app.shows("Loading markets…"));
}

#[test]
fn only_the_open_tabs_list_is_asked_for_again() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    let trades = "id:ethos-market-trades-table";
    let holders = "id:ethos-market-holders-table";
    app.wait_for(&format!("{trades} >> text:Brandon S"))
        .unwrap();
    for said in ["Bought", "Trust", "1,406", "4.00", "0.5000", "Sold"] {
        app.wait_for(&format!("{trades} >> text:{said}")).unwrap();
    }
    assert_eq!(asked_times(&network, HOLDERS), 0);
    app.run_for(Duration::from_secs(65)).unwrap();
    let before = asked_times(&network, TRADES);
    assert!(before >= 3, "{before}");

    // The holders' tab: their part of their side, and what it is worth.
    app.press("id:ethos-market-lists-tab-holders").unwrap();
    app.wait_for(&format!("{holders} >> text:Serpin Taxt"))
        .unwrap();
    for said in ["250.00", "25%", "228.00", "Distrust", "8.80"] {
        app.wait_for(&format!("{holders} >> text:{said}")).unwrap();
    }
    assert!(reads(
        &app,
        "ethos-market-lists-note",
        "Value at the current price, in WHUF"
    ));
    let before = asked_times(&network, TRADES);
    app.run_for(Duration::from_secs(130)).unwrap();
    assert_eq!(asked_times(&network, TRADES), before);
    let held = asked_times(&network, HOLDERS);
    assert!(held >= 3, "{held}");

    // Back at the trades, the holders are let go; with no list, both are.
    app.press("id:ethos-market-lists-tab-trades").unwrap();
    app.wait_for(&format!("{trades} >> text:Brandon S"))
        .unwrap();
    app.run_for(Duration::from_secs(130)).unwrap();
    assert_eq!(asked_times(&network, HOLDERS), held);
    app.press("Widget settings").unwrap();
    app.wait_for("id:ethos-market-settings").unwrap();
    app.press("id:ethos-market-settings >> label:Below Plot")
        .unwrap();
    app.press("role:option[None]").unwrap();
    app.wait_for_gone(trades, WAIT).unwrap();
    let before = asked_times(&network, TRADES);
    app.run_for(Duration::from_secs(130)).unwrap();
    assert_eq!(asked_times(&network, TRADES), before);
    assert_eq!(asked_times(&network, HOLDERS), held);
}

#[test]
fn the_next_page_is_asked_for_at_the_end_of_the_rows() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    let table = "id:ethos-market-trades-table";
    app.wait_for(&format!("{table} >> text:Brandon S")).unwrap();
    let older = |cursor: u64| format!("{TRADES}&cursor={cursor}");
    // Scrolls to the end until the wallet of the trade `last` shows there.
    let to_the_end = |app: &mut nsh_testing::Headless, last: &str| {
        for _ in 0..100 {
            app.wheel("id:ethos-market-trades-table", point(px(0.0), px(1.0e6)))
                .unwrap();
            app.wait(Duration::from_millis(20)).unwrap();
            if app.shows(last) {
                return;
            }
        }
        panic!("{last} never showed");
    };
    assert_eq!(asked_times(&network, &older(71)), 0);
    // The last of the 120 trades is two pages on, and names no other page.
    to_the_end(&mut app, "0x0000…0077");
    to_the_end(&mut app, "0x0000…0077");
    let pages = asked(&network)
        .into_iter()
        .filter(|asked| asked.contains("cursor"))
        .collect::<Vec<_>>();
    assert_eq!(pages, [older(71), older(21)]);
}

#[test]
fn a_press_on_a_person_opens_their_page_and_a_wallet_is_no_button() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    let table = "id:ethos-market-trades-table";
    app.wait_for(&format!("{table} >> text:Brandon S")).unwrap();
    app.press(&format!("{table} >> text:Brandon S")).unwrap();
    app.wait_until("the page", WAIT, |screen| {
        screen.opened_urls() == ["https://app.ethos.network/profile/x/TrenchmadeB"]
    })
    .unwrap();
    // The two people's rows; the wallets' are plain rows.
    assert_eq!(
        app.screen().count(&format!("{table} >> role:button")),
        Ok(2)
    );
}

#[test]
fn a_short_pane_is_all_plot_and_asks_for_no_list() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    app.wait_for("id:ethos-market-trades-table >> text:Brandon S")
        .unwrap();
    app.drag(
        "id:pane-resize-1",
        point(px(0.0), px(-1000.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_for_gone("id:ethos-market-trades-table", WAIT)
        .unwrap();
    let before = asked_times(&network, TRADES);
    app.run_for(Duration::from_secs(90)).unwrap();
    assert_eq!(asked_times(&network, TRADES), before);
}

#[test]
fn a_market_nobody_traded_and_trades_ethos_lost_say_so() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Untraded>(),
        ethos_bench::routes(),
    );
    app.wait_for("No trades yet.").unwrap();
    app.press("id:ethos-market-lists-tab-holders").unwrap();
    app.wait_for("No holders yet.").unwrap();

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::losing("markets/*/trades*", Duration::ZERO),
    );
    app.wait_for("id:ethos-market-warning >> text:Could not load the trades: not found on Ethos")
        .unwrap();
    app.wait_for("Trades are unavailable.").unwrap();
    // The other list has none of its trouble.
    app.press("id:ethos-market-lists-tab-holders").unwrap();
    app.wait_for("id:ethos-market-holders-table >> text:Serpin Taxt")
        .unwrap();
    assert!(!app.shows("Could not load the trades"));
}
