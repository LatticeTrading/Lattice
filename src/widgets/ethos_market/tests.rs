use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{self, Choice, EMPTY, LOADING, Readout, UNAVAILABLE},
    settings::{DEFAULT_MARKET, EthosMarketSettings, Style},
    view,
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
            ethos::Standing,
            ethos_bench::{asked, start, start_losing, trust_range, workspace_of},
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
    assert!(defaults.grid());
    let written = json!({
        "market": 14, "interval": "1h", "side": "trust", "style": "line", "showGrid": true,
    });
    assert_eq!(EthosMarketSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({
        "market": 20, "interval": "1w", "side": "distrust", "style": "candles",
        "showGrid": false,
    });
    let settings = EthosMarketSettings::from(saved.clone());
    assert_eq!(settings.market(), 20);
    assert_eq!(
        (settings.interval(), settings.side(), settings.style()),
        (Interval::Week, Side::Distrust, Style::Candles)
    );
    assert!(!settings.grid());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_market(DEFAULT_MARKET)
                .with_interval(Interval::Hour)
                .with_side(Side::Trust)
                .with_style(Style::Line)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, or of the wrong type, is the default.
    let damaged = EthosMarketSettings::from(json!({
        "market": "20", "interval": "1m", "side": "both", "style": null, "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(EthosMarketSettings::from(json!({ "market": -3 })), defaults);
    assert_eq!(EthosMarketSettings::from(json!(20)), defaults);
    assert!(
        Style::ALL
            .iter()
            .all(|style| Style::from_id(style.id()) == Some(*style))
    );
    // Every interval has a label of its own in the menus, not the route's
    // id.
    assert!(
        Interval::ALL
            .iter()
            .all(|interval| view::interval_label(*interval) != interval.id())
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

    assert_eq!(session::mode_of(Style::Line), Mode::Signed);
    assert_eq!(session::mode_of(Style::Area), Mode::SignedArea);
    assert_eq!(session::mode_of(Style::Candles), Mode::Candles);

    // What the plot says with nothing to plot.
    assert_eq!(session::said(&Standing::Loading, false), LOADING);
    assert_eq!(
        session::said(&Standing::Failed(String::new()), false),
        UNAVAILABLE
    );
    assert_eq!(session::said(&Standing::Ready, false), EMPTY);
    assert_eq!(session::said(&Standing::Stale, true), "");
}

fn list() -> Markets {
    Markets::read(&json!({
        "whufUsd": 0.5,
        "markets": [
            { "id": 20,
              "subject": { "userkey": "profileId:21086", "displayName": "Brandon S",
                  "username": "TrenchmadeB", "score": 1406.0, "level": "known" },
              "trustPrice": 0.41449915801499737, "distrustPrice": 0.5855008419850026,
              "backing": 48.56468005517073, "volume24h": 28.990352557441973,
              "volumeTotal": 7081.040208629957 },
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
        .map(|choice: &Choice| (choice.id, choice.name.as_str(), choice.handle.as_str()))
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

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:ethos-market-{id} >> text:{read}"))
        .unwrap()
}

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
    let (mut app, network) = start(nsh_testing::windowed_root::<Charting>());

    // Trust in Ethos, an hour a bar, by default: the latest price, how far
    // it moved over the two weeks of bars, and what its market holds.
    app.wait_for("id:ethos-market-value >> text:0.9120")
        .unwrap();
    assert!(reads(&app, "value", "WHUF"));
    app.wait_for("id:ethos-market-market >> text:Ethos")
        .unwrap();
    assert!(reads(&app, "interval", "1H"));
    assert!(reads(&app, "side", "Trust"));
    assert!(reads(&app, "change", "14D"));
    assert!(
        reads(&app, "change", &moved(14, false)),
        "{}",
        moved(14, false)
    );
    assert!(reads(
        &app,
        "details",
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
    assert!(reads(&app, "interval", "1W"));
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
    assert!(reads(&app, "side", "Distrust"));
    assert!(
        reads(&app, "change", &moved(14, true)),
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
    assert!(reads(&app, "value", "0.9120"));
    // A series asked for before is not asked for again.
    let weekly = asked(&network)
        .into_iter()
        .filter(|request| request.ends_with("interval=1w&side=trust"))
        .count();
    assert_eq!(weekly, 1);
}

#[test]
fn the_market_badge_opens_the_picker_which_lists_and_narrows_the_markets() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Charting>());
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
    assert!(reads(&app, "market", "Brandon S"));
    assert!(
        reads(&app, "change", &moved(20, false)),
        "{}",
        moved(20, false)
    );
    assert!(reads(
        &app,
        "details",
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
    let (mut app, _network) = start(nsh_testing::windowed_root::<Untraded>());
    app.wait_for(EMPTY).unwrap();
    app.wait_for("id:ethos-market-market >> text:Market 31")
        .unwrap();
    assert!(reads(&app, "value", NONE));
    assert!(reads(&app, "details", "Backing 0.00 WHUF"));

    let (mut app, _network) = start(nsh_testing::windowed_root::<Unknown>());
    app.wait_for(EMPTY).unwrap();
    app.wait_for("id:ethos-market-details >> text:Ethos lists no such market")
        .unwrap();
    assert!(reads(&app, "market", "Market 99"));
}

#[test]
fn a_history_or_a_list_ethos_lost_is_a_failure_that_says_so() {
    // A market Ethos does not have answers with no bars: a `404` on its
    // bars is Ethos losing them.
    let (mut app, _network) = start_losing(
        nsh_testing::windowed_root::<Charting>(),
        "markets/*/candles*",
        Duration::ZERO,
    );
    app.wait_for(
        "id:ethos-market-warning >> text:Could not load the price history: not found on Ethos",
    )
    .unwrap();
    app.wait_for(UNAVAILABLE).unwrap();

    // The markets lost, the strip and the picker say so.
    let (mut app, _network) = start_losing(
        nsh_testing::windowed_root::<Charting>(),
        "markets?*",
        Duration::ZERO,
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
