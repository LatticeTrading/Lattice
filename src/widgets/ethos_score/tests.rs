use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::WAIT;
use serde_json::json;

use super::{
    coin::{self, Charted, UNSERVED},
    session::{self, EMPTY, LOADING, PersonChoice, Readout, Reviewed, UNAVAILABLE, UNKNOWN},
    settings::{DEFAULT_USER, EthosScoreSettings},
};
use crate::{
    data::ferris::{
        MarketSelection,
        ethos::{
            Markets, People, Person, Reviews, Role, ScoreHistory, ScorePoint, Span, TokenAccounts,
        },
    },
    layout,
    link::LinkColor,
    widgets::{
        WidgetKind, WidgetSettings,
        common::{
            choice::Choice,
            ethos_bench::{self, UNPROFILED, score_began},
            ferris_bench::{
                FERRIS, Routes, answer, asked, asked_times, reads, start, workspace_of,
            },
            figures::{NONE, Sign},
            plot::Style,
            search_picker::Found,
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: Ethos's own profile, a year, a line, with the
    // levels and the grid.
    let defaults = EthosScoreSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(defaults.user(), Some(DEFAULT_USER));
    // A tab saved before it had a link color is linked to none.
    assert_eq!((defaults.link(), defaults.token()), (None, None));
    assert_eq!(
        (defaults.span(), defaults.style()),
        (Span::Year, Style::Line)
    );
    assert!(defaults.levels() && defaults.grid());
    let written = json!({
        "user": "profileId:1", "span": "1y", "style": "line", "showLevels": true,
        "showGrid": true,
    });
    assert_eq!(EthosScoreSettings::from(written), defaults);

    // Each choice under its id; a userkey is kept as it is written.
    let saved = json!({
        "user": "service:x.com:295218901", "span": "all", "style": "area",
        "showLevels": false, "showGrid": false,
    });
    let settings = EthosScoreSettings::from(saved.clone());
    assert_eq!(settings.user(), Some("service:x.com:295218901"));
    assert_eq!(
        (settings.span(), settings.style()),
        (Span::All, Style::Area)
    );
    assert!(!settings.levels() && !settings.grid());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    assert_eq!(
        settings.clone().with_user(" x:VitalikButerin ").user(),
        Some("x:VitalikButerin")
    );
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_user(DEFAULT_USER)
                .with_span(Span::Year)
                .with_style(Style::Line)
                .with_levels(true)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, or of the wrong type, is the default.
    let damaged = EthosScoreSettings::from(json!({
        "user": 8, "span": "5y", "style": null, "showLevels": "no", "showGrid": 0,
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(EthosScoreSettings::from(json!("profileId:8")), defaults);
    assert_eq!(defaults.clone().with_user("  "), defaults);
    assert_eq!(defaults.clone().with_user(&"x".repeat(200)), defaults);
    assert!(
        Style::ALL
            .iter()
            .all(|style| Style::from_id(style.id()) == Some(*style))
    );
    // No two spans are saved, or asked for, under one id.
    assert!(
        Span::ALL
            .into_iter()
            .all(|span| Span::from_id(span.id()) == Some(span))
    );
}

const DAY: f64 = 86_400_000.0;

/// A history whose points are `points` (days since some day, scores).
fn history_of(score: Option<f64>, level: Option<&str>, points: &[(f64, f64)]) -> ScoreHistory {
    ScoreHistory {
        score,
        level: level.map(str::to_owned),
        points: points
            .iter()
            .map(|(day, score)| ScorePoint {
                time_ms: day * DAY,
                score: *score,
            })
            .collect(),
        ..ScoreHistory::default()
    }
}

#[test]
fn the_readout_says_the_score_its_level_and_how_many_points_it_moved() {
    let history = history_of(
        Some(2386.0),
        Some("distinguished"),
        &[(0.0, 2232.0), (7.0, 2411.0), (14.0, 2386.0)],
    );
    // A bar a point, whole seconds, one value each.
    let bars = session::bars_of(&history.points);
    assert_eq!(bars.len(), 3);
    assert_eq!((bars[1].time, bars[1].close), (7.0 * 86_400.0, 2411.0));
    assert!(
        bars.iter()
            .all(|bar| bar.open == bar.close && bar.high == bar.low)
    );
    let readout = Readout::of(Some(&history), Reviewed::Yes, &bars);
    assert_eq!(
        (
            readout.score.as_str(),
            readout.level.as_str(),
            readout.change.as_str(),
            readout.sign
        ),
        ("2,386", "Distinguished", "+154", Sign::Up)
    );
    // With no score of its own the last point is it, in the level Ferris
    // would name.
    let fell = history_of(None, None, &[(0.0, 1483.0), (7.0, 1406.0)]);
    let readout = Readout::of(Some(&fell), Reviewed::Yes, &session::bars_of(&fell.points));
    assert_eq!(
        (
            readout.score.as_str(),
            readout.level.as_str(),
            readout.change.as_str(),
            readout.sign
        ),
        ("1,406", "Known", "-77", Sign::Down)
    );
    // One point, or a score that did not move: no change to color.
    let lone = history_of(Some(1230.0), Some("neutral"), &[(0.0, 1230.0)]);
    let bars = session::bars_of(&lone.points);
    let readout = Readout::of(Some(&lone), Reviewed::Yes, &bars);
    assert_eq!((readout.change.as_str(), readout.sign), (NONE, Sign::Flat));
    let still = session::bars_of(&history_of(None, None, &[(0.0, 5.0), (1.0, 5.0)]).points);
    assert_eq!(Readout::of(None, Reviewed::Yes, &still).change, "0");
    // Where Ethos starts everybody is no level of theirs, and none is said
    // before it is known.
    let level = |reviewed| Readout::of(Some(&lone), reviewed, &[]).level;
    assert_eq!(level(Reviewed::No), "No reviews");
    assert_eq!(level(Reviewed::Awaited), "");
    let nothing = Readout::of(None, Reviewed::No, &[]);
    assert_eq!(
        (
            nothing.score.as_str(),
            nothing.level.as_str(),
            nothing.change.as_str()
        ),
        (NONE, "", NONE)
    );
    assert_eq!(session::signed_points(1186.0), "+1,186");
    assert_eq!(session::signed_points(-0.2), "0");
}

#[test]
fn the_plot_makes_room_for_the_levels_its_scores_are_in() {
    // From where the lowest score's level begins to where the next one
    // after the highest's does.
    assert_eq!(session::room_of(2232.0, 2411.0), (2200.0, 2600.0));
    assert_eq!(session::room_of(1406.0, 1483.0), (1400.0, 1600.0));
    // A score on a level's first point is in it.
    assert_eq!(session::room_of(1400.0, 1400.0), (1400.0, 1600.0));
    // The lowest level begins at nothing, the highest ends at the most.
    assert_eq!(session::room_of(120.0, 640.0), (0.0, 800.0));
    assert_eq!(session::room_of(2623.0, 2700.0), (2600.0, 2800.0));
    assert_eq!(session::room_of(-20.0, 2900.0), (0.0, 2900.0));
}

#[test]
fn the_strip_and_the_picker_say_who_ethos_knows() {
    let person = Person {
        name: "Brandon S".to_owned(),
        username: Some("TrenchmadeB".to_owned()),
        reviews: Some(Reviews {
            positive: 1204,
            neutral: 1,
            negative: 3,
        }),
        ..Person::default()
    };
    assert_eq!(
        session::person_line(&person, Vec::new()),
        "@TrenchmadeB · Reviews 1,204 positive, 1 neutral, 3 negative"
    );
    let unreviewed = Person {
        reviews: Some(Reviews {
            positive: 0,
            neutral: 0,
            negative: 0,
        }),
        ..Person::default()
    };
    assert_eq!(
        session::person_line(&unreviewed, vec!["Founder ann 9".to_owned()]),
        "Founder ann 9 · No reviews"
    );
    // What Ethos did not say is not said to be none.
    assert_eq!(session::person_line(&Person::default(), Vec::new()), "");

    // A search's people, as Ethos ranks them; one with no userkey cannot
    // be asked for.
    let found = People::read(&json!({ "total": 3, "users": [
        { "userkey": "service:x.com:295218901", "displayName": "vitalik.eth",
          "username": "VitalikButerin", "score": 2623.0 },
        { "userkey": "profileId:51799", "displayName": "vitalik" },
        { "displayName": "No key" },
    ] }))
    .unwrap();
    let choices = session::choices_of(&found);
    let read: Vec<(&str, &str, &str, Option<f64>)> = choices
        .iter()
        .map(|choice: &PersonChoice| {
            (
                choice.userkey.as_str(),
                choice.name.as_str(),
                choice.handle.as_str(),
                choice.score,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (
                "service:x.com:295218901",
                "vitalik.eth",
                "@VitalikButerin",
                Some(2623.0)
            ),
            ("profileId:51799", "vitalik", "", None),
        ]
    );

    // Before anything is typed: the people with a market, each once.
    let person = |userkey: &str, name: &str| json!({ "userkey": userkey, "displayName": name });
    let list = Markets::read(&json!({ "markets": [
        { "id": 20, "subject": person("profileId:21086", "Brandon S") },
        { "id": 14, "subject": person("profileId:1", "Ethos") },
        { "id": 15, "subject": person("profileId:1", "Ethos") },
        { "id": 31 },
    ] }))
    .unwrap();
    let offered: Vec<String> = session::market_choices(&list)
        .into_iter()
        .map(|choice| choice.userkey)
        .collect();
    assert_eq!(offered, ["profileId:21086", "profileId:1"]);
}

/// One charting its default person.
#[component]
fn Charting() -> impl IntoElement {
    workspace_of(WidgetKind::EthosScore, None)
}

/// One charting a person whose score Ferris has only its last copy of.
#[component]
fn Stale() -> impl IntoElement {
    workspace_of(
        WidgetKind::EthosScore,
        Some(json!({ "user": "profileId:8" })),
    )
}

/// One charting a person Ethos has no score history of.
#[component]
fn Unscored() -> impl IntoElement {
    workspace_of(
        WidgetKind::EthosScore,
        Some(json!({ "user": "profileId:51799" })),
    )
}

/// One charting a userkey Ethos knows nobody under.
#[component]
fn Unknown() -> impl IntoElement {
    workspace_of(
        WidgetKind::EthosScore,
        Some(json!({ "user": "profileId:999" })),
    )
}

/// One charting a person whose profile Ferris fails to get.
#[component]
fn Unprofiled() -> impl IntoElement {
    workspace_of(WidgetKind::EthosScore, Some(json!({ "user": UNPROFILED })))
}

/// How many points a stubbed person now at `score` moved over the span
/// `duration` names, as the widget writes it.
fn moved(score: f64, duration: &str) -> String {
    session::signed_points(score - score_began(duration))
}

#[test]
fn the_plot_shows_the_span_its_settings_pick_with_its_levels() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );

    // A year of Ethos's own score by default: the score now with its
    // level, how many points it moved, and who it is.
    app.wait_for("id:ethos-score-value >> text:2,386 Distinguished")
        .unwrap();
    app.wait_for("id:ethos-score-person >> text:Ethos").unwrap();
    assert!(reads(&app, "ethos-score-span", "1Y"));
    assert!(reads(&app, "ethos-score-change", "1Y"));
    assert!(
        reads(&app, "ethos-score-change", &moved(2386.0, "1y")),
        "{}",
        moved(2386.0, "1y")
    );
    assert!(reads(
        &app,
        "ethos-score-person-details",
        "@ethos_network · Reviews 1,204 positive, 31 neutral, 12 negative"
    ));
    assert!(
        app.screen()
            .matches("id:ethos-score-credit >> text:Ethos")
            .unwrap()
    );
    assert!(app.screen().matches("label:Open Ethos").unwrap());
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
    assert!(!app.shows("Could not load") && !app.shows("Ethos is not answering"));
    // The levels on either side of the score are named at their lines.
    app.wait_for("Distinguished 2,200").unwrap();
    assert!(
        app.screen()
            .matches("id:ethos-score-level-distinguished")
            .unwrap()
    );
    assert!(app.shows("Revered 2,400"));
    assert!(!app.shows("Known 1,400") && !app.shows("Renowned 2,600"));
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(
        requests,
        [
            "/v1/ethos/users/profileId%3A1",
            "/v1/ethos/users/profileId%3A1/score-history?duration=1y",
        ]
    );

    // Another span is another request.
    app.press("id:ethos-score-span").unwrap();
    app.wait_for("id:ethos-score-span-menu").unwrap();
    app.press("id:ethos-score-span-30d").unwrap();
    app.wait_for_gone("id:ethos-score-span-menu", WAIT).unwrap();
    app.wait_for(&format!(
        "id:ethos-score-change >> text:{}",
        moved(2386.0, "30d")
    ))
    .unwrap();
    assert!(reads(&app, "ethos-score-span", "30D") && reads(&app, "ethos-score-change", "30D"));
    assert!(
        asked(&network)
            .contains(&"/v1/ethos/users/profileId%3A1/score-history?duration=30d".to_owned()),
        "{:?}",
        asked(&network)
    );
    // And from the settings panel: all of it, which began levels lower.
    app.press("Widget settings").unwrap();
    app.wait_for("id:ethos-score-settings").unwrap();
    app.press("id:ethos-score-settings >> label:Span").unwrap();
    app.press("role:option[All]").unwrap();
    app.wait_for(&format!(
        "id:ethos-score-change >> text:{}",
        moved(2386.0, "all")
    ))
    .unwrap();
    app.wait_for("Known 1,400").unwrap();
    // The levels' lines are a setting.
    app.press("id:ethos-score-settings >> label:Show Levels")
        .unwrap();
    app.wait_for_gone("Known 1,400", WAIT).unwrap();
    app.press("label:Close Ethos Score settings").unwrap();
    app.wait_for_gone("id:ethos-score-settings", WAIT).unwrap();
    // The person was asked for once.
    let people = asked(&network)
        .into_iter()
        .filter(|request| request == "/v1/ethos/users/profileId%3A1")
        .count();
    assert_eq!(people, 1);
}

#[test]
fn the_person_badge_opens_the_picker_which_offers_markets_people_and_searches() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::routes(),
    );
    app.wait_for("id:ethos-score-value >> text:2,386 Distinguished")
        .unwrap();

    // The picker lists the people with a market until something is typed.
    app.press("id:ethos-score-person").unwrap();
    app.wait_for("id:ethos-score-picker").unwrap();
    const FIELD: &str = "id:ethos-score-picker >> label:Search people";
    app.wait_for("label:Chart Brandon S").unwrap();
    assert!(
        app.screen()
            .matches("id:ethos-score-pick-profileId:1 >> text:2,386")
            .unwrap()
    );
    assert!(app.screen().matches("label:Chart Serpin Taxt").unwrap());

    // One character is too little for Ethos to search by: nothing is
    // asked.
    app.type_text(FIELD, "v").unwrap();
    app.wait_for("Type two characters or more.").unwrap();
    // A search asks once typing has stopped.
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "vitalik").unwrap();
    app.wait_for("label:Chart vitalik.eth").unwrap();
    assert!(app.screen().matches("label:Chart vitalik").unwrap());
    assert!(!app.screen().matches("label:Chart Brandon S").unwrap());
    let searches: Vec<String> = asked(&network)
        .into_iter()
        .filter(|request| request.contains("search="))
        .collect();
    assert_eq!(searches, ["/v1/ethos/users?search=vitalik&limit=20"]);
    // Nobody found says so.
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "zzz").unwrap();
    app.wait_for("Nobody found.").unwrap();

    // A pick charts them, by the userkey Ethos gave, and closes the
    // picker.
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "vitalik").unwrap();
    app.wait_for("label:Chart vitalik.eth").unwrap();
    app.press("label:Chart vitalik.eth").unwrap();
    app.wait_for_gone("id:ethos-score-picker", WAIT).unwrap();
    app.wait_for("id:ethos-score-value >> text:2,623 Renowned")
        .unwrap();
    app.wait_for("id:ethos-score-person >> text:vitalik.eth")
        .unwrap();
    assert!(reads(&app, "ethos-score-change", &moved(2623.0, "1y")));
    assert!(reads(
        &app,
        "ethos-score-person-details",
        "@VitalikButerin · Reviews 1,159 positive, 15 neutral, 3 negative"
    ));
    let requests = asked(&network);
    for asked in [
        "/v1/ethos/users/service%3Ax.com%3A295218901",
        "/v1/ethos/users/service%3Ax.com%3A295218901/score-history?duration=1y",
        "/v1/ethos/markets?limit=1000",
    ] {
        assert!(
            requests.contains(&asked.to_owned()),
            "{asked}: {requests:?}"
        );
    }
    // The same text typed again asked for nothing.
    let searches = requests
        .iter()
        .filter(|request| request.contains("search=vitalik"))
        .count();
    assert_eq!(searches, 1);
}

#[test]
fn a_stale_copy_hints_and_a_person_with_no_history_or_unknown_says_so() {
    // Ferris's last good copy is a hint over the plot, not an error.
    let (mut app, _network) = start(nsh_testing::windowed_root::<Stale>(), ethos_bench::routes());
    app.wait_for("id:ethos-score-value >> text:2,000 Exemplary")
        .unwrap();
    app.wait_for("id:ethos-score-warning >> text:Ethos is not answering: this is the last copy of the score Lattice's backend has.")
        .unwrap();
    assert!(!app.shows("Could not load"));

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Unscored>(),
        ethos_bench::routes(),
    );
    app.wait_for(EMPTY).unwrap();
    app.wait_for("id:ethos-score-value >> text:1,230 No reviews")
        .unwrap();
    assert!(reads(&app, "ethos-score-change", NONE));

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Unknown>(),
        ethos_bench::routes(),
    );
    app.wait_for(UNKNOWN).unwrap();
    // Until Ethos names them, they go by their userkey.
    assert!(reads(&app, "ethos-score-person", "profileId:999"));
    assert!(reads(&app, "ethos-score-value", NONE));
    assert!(!app.screen().matches("id:ethos-score-warning").unwrap());
}

#[test]
fn a_person_who_failed_to_load_is_warned_of_while_their_score_plots() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Unprofiled>(),
        ethos_bench::routes(),
    );
    app.wait_for("id:ethos-score-value >> text:1,500 Known")
        .unwrap();
    app.wait_for("id:ethos-score-warning >> text:Could not load the person: Ethos did not answer")
        .unwrap();
    // Until Ethos names them, they go by their userkey.
    assert!(reads(&app, "ethos-score-person", UNPROFILED));
}

#[test]
fn a_failed_list_of_the_people_with_a_market_says_so_not_that_a_search_failed() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Charting>(), Vec::new());
    app.wait_for("id:ethos-score-person").unwrap();
    app.press("id:ethos-score-person").unwrap();
    app.wait_for("id:ethos-score-picker").unwrap();
    // Nothing was typed, so nothing was searched.
    app.wait_until("the list's failure", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|said| said.starts_with("Could not load the people with a market: "))
    })
    .unwrap();
}

#[test]
fn a_history_ethos_lost_is_a_failure_not_someone_unknown() {
    // The person is there; only their history's route fails, with the
    // `404` Ferris passes on from Ethos.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        ethos_bench::losing("users/*/score-history*", Duration::ZERO),
    );
    app.wait_for("id:ethos-score-warning >> text:Could not load the score: not found on Ethos")
        .unwrap();
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(!app.shows(UNKNOWN));
}

#[test]
fn a_history_missing_before_the_person_answers_is_still_loading() {
    // The history's `404` comes first: until the person's does too, it is
    // not known that Ethos knows nobody under the userkey.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Unknown>(),
        ethos_bench::losing("users/profileId%3A999", Duration::from_secs(1)),
    );
    app.wait(Duration::from_millis(500)).unwrap();
    assert!(app.shows(LOADING));
    assert!(!app.screen().matches("id:ethos-score-warning").unwrap());
    app.wait_for(UNKNOWN).unwrap();
    assert!(!app.screen().matches("id:ethos-score-warning").unwrap());
}

/// A market of `base` as a widget is sent one.
fn market(base: &str) -> MarketSelection {
    MarketSelection {
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        market_id: Some(format!("bybit:{base}")),
        ..MarketSelection::bybit_btc_usdt()
    }
}

#[test]
fn a_market_sent_to_its_color_charts_the_coin_by_the_role_saved() {
    let saved = json!({ "user": "profileId:8", "span": "30d" });
    let settings = EthosScoreSettings::from(saved.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);

    let linked = settings.with_link(Some(LinkColor::Blue));
    // Blue, which other widgets leave out, is saved: left out is none here.
    assert_eq!(serde_json::to_value(&linked).unwrap()["linkColor"], "blue");
    let sent = linked.with_linked_market(market("HYPE"));
    assert_eq!(sent.token().map(|token| token.base.as_str()), Some("HYPE"));
    assert_eq!((sent.user(), sent.role()), (None, Role::Project));
    // An account of the coin's keeps the coin, and its role goes on to the
    // next one. Ethos's own profile is one like any other.
    let founder = sent.with_account(DEFAULT_USER, Role::Founder);
    let read = EthosScoreSettings::from(serde_json::to_value(&founder).unwrap());
    assert_eq!(read, founder);
    assert_eq!(read.user(), Some(DEFAULT_USER));
    let next = founder.with_linked_market(market("SOL"));
    assert_eq!((next.user(), next.role()), (None, Role::Founder));
    // Anybody else ends the coin.
    let other = next.with_user("profileId:8");
    assert_eq!((other.token(), other.user()), (None, Some("profileId:8")));
    assert_eq!(other.link(), Some(LinkColor::Blue));

    let damaged = EthosScoreSettings::from(json!({
        "token": "HYPE", "role": "pet", "linkColor": "mauve",
    }));
    assert_eq!(damaged, EthosScoreSettings::default());
}

#[test]
fn a_coins_accounts_are_picked_by_role_and_named_with_what_is_known() {
    let user = |key: &str, name: &str, positive: u64| {
        json!({ "userkey": key, "displayName": name, "username": name, "score": 1250.0,
                "reviews": { "positive": positive, "neutral": 0, "negative": 0 } })
    };
    let read = |accounts: serde_json::Value| {
        let coin = TokenAccounts::read(&json!({ "accounts": accounts })).unwrap();
        coin.accounts
    };
    let accounts = read(json!([
        { "role": "project", "user": null },
        { "role": "founder", "roleName": "Co-founder", "user": user("x:1", "ann", 0) },
        { "role": "founder", "roleName": "Co-founder", "user": user("x:2", "bob", 3) },
    ]));
    let first = |role| Charted::first("SOL", &accounts, role);
    assert_eq!(first(Role::Founder), Charted::Person("x:1".to_owned()));
    // A founder is not charted as the project Ethos did not answer for.
    assert_eq!(
        first(Role::Project),
        Charted::Nobody("Ethos did not answer for the project account of SOL.".to_owned())
    );
    // A coin with no account of the role shows what it has.
    let founders = &accounts[1..];
    assert_eq!(
        Charted::first("SOL", founders, Role::Project),
        Charted::Person("x:1".to_owned())
    );
    assert_eq!(
        Charted::first("SOL", &[], Role::Project),
        Charted::Nobody("No Ethos account is mapped to SOL.".to_owned())
    );
    assert_eq!(
        coin::others(&accounts, Some("x:2")),
        [
            format!("Project {NONE}"),
            "Co-founder ann 1,250 (no reviews)".to_owned()
        ]
    );

    // The picker: the coin's accounts first, each person once, and with
    // their role where a search finds them under another userkey.
    let coins = coin::offered(&accounts);
    let person = |key: &str, handle: &str| PersonChoice {
        userkey: key.to_owned(),
        name: handle.to_owned(),
        handle: format!("@{handle}"),
        score: None,
        role: None,
    };
    let keys = |found| {
        let listed = session::listed(&coins, &found);
        let keys = listed.into_iter().map(|choice| choice.userkey);
        keys.collect::<Vec<_>>()
    };
    let people = vec![person("profileId:2", "Bob"), person("profileId:9", "eve")];
    assert_eq!(
        keys(Found::Offered(people.clone())),
        ["x:1", "x:2", "profileId:9"]
    );
    assert_eq!(keys(Found::Listed(people)), ["x:2", "profileId:9"]);
    assert_eq!(keys(Found::Waiting), ["x:1", "x:2"]);
}

/// One linked to blue, charting Serpin Taxt, beside a button that sends each
/// market to blue.
#[component]
fn Linked() -> impl IntoElement {
    let builders = MarketSelection {
        dex: Some("xyz".to_owned()),
        ..market("HYPE")
    };
    // As the default markets are: its catalog has its id.
    let unnamed = MarketSelection {
        market_id: None,
        ..market("SOL")
    };
    let sends = [
        ("send HYPE", market("HYPE")),
        ("send PEPE", market("1000PEPE")),
        ("send xyz", builders),
        ("send SOL", unnamed),
    ];
    let services = crate::widgets::common::ferris_bench::services();
    provide_context(crate::shell::clock::Clock::restore());
    let mut saved = crate::storage::StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::EthosScore);
    let widget = layout::widget_ids(&saved).into_iter().next().unwrap();
    let settings = json!({ "user": "profileId:8", "linkColor": "blue" });
    let settings = WidgetSettings::read(WidgetKind::EthosScore, settings);
    assert!(layout::set_tab_settings(&mut saved, widget, &settings));
    let workspace = signal(saved);
    let picker = crate::widgets::picker::Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let buttons = sends.map(|(name, market)| {
        view()
            .px(px(8.0))
            .role(AccessibilityRole::Button)
            .label(name)
            .on_press(move || {
                workspace.update(|saved| {
                    layout::link_market(saved, LinkColor::Blue, &market, None);
                });
            })
            .child(text(name))
    });
    view()
        .size_full()
        .flex_col()
        .child(view().h(px(24.0)).flex_none().flex_row().children(buttons))
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// The Ethos routes of a Ferris that has Bybit's catalog too.
fn listing() -> Routes {
    let route = |route: &str, body: serde_json::Value| {
        let answers = move |_: nsh_engine::HttpRequest, reply: nsh_testing::StubReply| {
            answer(reply, 200, &body);
        };
        (
            format!("{route}*"),
            nsh_testing::StubRoute::Handler(std::sync::Arc::new(answers)),
        )
    };
    let markets = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
    });
    let mut routes = vec![
        route(
            &format!("GET {FERRIS}/v1/capabilities"),
            json!({ "exchanges": [
                { "exchange": "bybit", "features": { "fetchMarkets": markets } },
            ] }),
        ),
        route(
            &format!("POST {FERRIS}/v1/fetchMarkets"),
            json!([{
                "symbol": "SOL/USDT", "base": "SOL", "quote": "USDT", "type": "perp",
                "category": "linear", "active": true, "settle": "USDT",
                "marketId": "bybit:listed:SOL", "exchangeSymbol": "SOLUSDT",
            }]),
        ),
    ];
    routes.extend(ethos_bench::routes());
    routes
}

#[test]
fn a_market_sent_to_its_color_charts_the_projects_score() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), listing());
    app.wait_for("id:ethos-score-value >> text:2,000 Exemplary")
        .unwrap();
    assert!(!asked(&network).iter().any(|path| path.contains("tokens")));

    app.press("label:send HYPE").unwrap();
    app.wait_for("id:ethos-score-value >> text:2,096 Exemplary")
        .unwrap();
    app.wait_for("id:ethos-score-person >> text:Hyperliquid")
        .unwrap();
    app.wait_for(
        "id:ethos-score-person-details >> text:@HyperliquidX · Co-founder jeff 1,997 · Reviews 60 positive, 2 \
         neutral, 1 negative",
    )
    .unwrap();
    let hype = "/v1/ethos/tokens/HYPE?marketId=bybit%3AHYPE";
    assert_eq!(asked_times(&network, hype), 1);

    // The picker lists the coin's accounts first; the founder picked keeps
    // the coin.
    app.press("id:ethos-score-person").unwrap();
    app.wait_for("id:ethos-score-pick-service:x.com:2 >> text:Co-founder · @chameleon_jeff")
        .unwrap();
    app.wait_for("label:Chart Brandon S").unwrap();
    app.press("label:Chart jeff").unwrap();
    app.wait_for("id:ethos-score-value >> text:1,997 Reputable")
        .unwrap();
    app.wait_until("the project beside the founder", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|said| said.contains("· Project Hyperliquid 2,096 ·"))
    })
    .unwrap();

    // The next coin is charted by its founder too, found by the id its
    // catalog has for the market. Nobody reviewed him.
    app.press("label:send SOL").unwrap();
    app.wait_for("id:ethos-score-value >> text:1,250 No reviews")
        .unwrap();
    let sol = "/v1/ethos/tokens/SOL?marketId=bybit%3Alisted%3ASOL";
    assert_eq!(asked_times(&network, sol), 1);
}

#[test]
fn a_coin_nobody_is_known_of_says_so() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), listing());
    app.wait_for("id:ethos-score-value >> text:2,000 Exemplary")
        .unwrap();
    app.press("label:send PEPE").unwrap();
    app.wait_for("No Ethos account is mapped to PEPE.").unwrap();
    // The score before is gone with its person.
    app.wait_for(&format!("id:ethos-score-value >> text:{NONE}"))
        .unwrap();
    assert!(reads(&app, "ethos-score-person", "PEPE"));
    assert!(!app.screen().matches("id:ethos-score-warning").unwrap());

    // A builder's market of a name a coin has is not the coin's.
    let before = asked(&network).len();
    app.press("label:send xyz").unwrap();
    app.wait_for("No Ethos account is mapped to HYPE.").unwrap();
    assert_eq!(asked(&network).len(), before);

    // Somebody picked by hand is charted until the next market.
    app.press("id:ethos-score-person").unwrap();
    app.wait_for("label:Chart Brandon S").unwrap();
    app.press("label:Chart Brandon S").unwrap();
    app.wait_for("id:ethos-score-value >> text:1,406 Known")
        .unwrap();
    assert!(!app.shows("No Ethos account is mapped to HYPE."));
}

#[test]
fn a_server_without_coins_accounts_is_said_to_be() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Linked>(),
        ethos_bench::losing("tokens/*", Duration::ZERO),
    );
    app.wait_for("id:ethos-score-value >> text:2,000 Exemplary")
        .unwrap();
    app.press("label:send HYPE").unwrap();
    app.wait_for(UNSERVED).unwrap();
}
