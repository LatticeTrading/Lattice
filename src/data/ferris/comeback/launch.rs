//! What a launch shows of the app's last run before Ferris answers, and
//! what it does with it then. Each test runs the app twice over one server
//! and one cache directory; what the disk does takes real time, during which
//! the app's clock stands still.

use std::{fs, path::PathBuf};

use super::*;
use crate::data::net::Health;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;

/// A cache directory of a test's own, gone with it.
struct Cache(PathBuf);

impl Cache {
    fn new() -> Self {
        let nth = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("lattice-launch-{}-{nth}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    /// The files in it, wherever the engine has the app's.
    fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut dirs = vec![self.0.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    dirs.push(entry.path());
                } else {
                    files.push(entry.path());
                }
            }
        }
        files
    }

    /// What each entry says it is.
    fn heads(&self) -> Vec<String> {
        let read = self
            .files()
            .into_iter()
            .filter_map(|file| fs::read(file).ok());
        read.filter_map(|entry| {
            let head = entry.split(|byte| *byte == b'\n').next()?;
            Some(String::from_utf8_lossy(head).into_owned())
        })
        .collect()
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One chart's candles as a chart draws them and as everything else reads
/// them, and the markets listed.
#[component]
fn Launched() -> impl IntoElement {
    let server = Server::of_this_app();
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "wss://ferris.test/v1/ws".to_owned(),
        transport: Some(server.socket.transport()),
        ..FerrisConfig::production()
    });
    let told = signal(0_u64);
    let tell = move || told.update(|told| *told += 1);
    let directory = services.markets.lease().release_on_cleanup();
    let chart = Rc::new(services.ferris.candles(&market(0), Timeframe::M1, tell));
    let read = chart.clone();
    let drawn = move || {
        told.get();
        let live = if read.of_last_run() {
            "last run"
        } else {
            "live"
        };
        read.with_shown(|bars| match bars {
            [first, .., last] => format!("{live} {} to {}.", shown(first), shown(last)),
            [only] => format!("{live} only {}.", shown(only)),
            [] => format!("{live} nothing."),
        })
    };
    let read = chart.clone();
    let taken = move || {
        told.get();
        let whole =
            read.with_candles(|bars| bars.windows(2).all(|two| two[1].time - two[0].time == 60.0));
        let count = read.with_candles(<[Candle]>::len);
        format!(
            "taken {count} whole {whole} failed {} added {}.",
            chart.history_failed(),
            chart.appended()
        )
    };
    let markets = move || {
        let listed = directory.with(|directory| {
            let markets = directory
                .0
                .exchanges
                .iter()
                .flat_map(|listed| &listed.markets);
            markets
                .map(|market| market.selection.base.clone())
                .collect::<Vec<_>>()
        });
        format!("markets {}.", listed.join(" "))
    };
    let requests = move || {
        let sources = services.status.sources().into_iter();
        let mut health = sources
            .filter(|source| source.id == "ferris.queries")
            .map(|source| source.health);
        format!("requests {:?}.", health.next_back().unwrap_or(Health::Idle))
    };
    view()
        .child(text(requests))
        .child(text(drawn))
        .child(text(taken))
        .child(text(markets))
}

/// The app's run `at` seconds after [`START`].
fn launch(server: &Server, at: u64, cache: &Cache) -> Headless {
    let mut app = run(
        server,
        nsh_testing::windowed_root::<Launched>(),
        at,
        Some(&cache.0),
    );
    app.pause_clock().unwrap();
    app
}

/// Lets the app draw, which what is read after the first frame waits for,
/// until a text on screen has `text` in it: a frame of its clock at a time,
/// with real time between them for the disk.
#[track_caller]
fn comes_later(app: &mut Headless, text: &str) {
    app.resume_clock().unwrap();
    for _ in 0..120 {
        app.run_for(Duration::from_millis(17)).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        if app
            .screen()
            .texts()
            .iter()
            .any(|shown| shown.contains(text))
        {
            return app.pause_clock().unwrap();
        }
    }
    panic!("no `{text}` in {:#?}", app.screen().texts());
}

/// Waits, in real time, until a text on screen has `text` in it.
#[track_caller]
fn comes(app: &mut Headless, text: &str) {
    let found = app.wait_until(text, Duration::from_secs(10), |screen| {
        screen.texts().iter().any(|shown| shown.contains(text))
    });
    found.unwrap();
}

/// A run that begins half a minute into the minute `at`, sees the venue's
/// bars up to it, and ends; what it was asked is forgotten.
fn ran(server: &Server, at: i64, cache: &Cache) {
    server.api().newest = at;
    let mut app = launch(server, at as u64 * MINUTE + 30, cache);
    comes(&mut app, &format!("to {at}:"));
    comes(&mut app, "taken 1600 whole true");
    drop(app);
    let mut api = server.api();
    api.asked.clear();
}

/// Answers what was held back.
fn answer_all(server: &Server) {
    let mut api = server.api();
    api.holding = false;
    for (request, reply) in std::mem::take(&mut api.held) {
        api.answer(&request, reply);
    }
}

/// From when to when each history asked for goes, in minutes after
/// [`START`].
fn histories(server: &Server) -> Vec<(i64, i64)> {
    let minute =
        |body: &Value, name: &str| (body[name].as_i64().unwrap() / 1_000 - START).div_euclid(60);
    let api = server.api();
    let asked = api.asked("fetchOHLCV");
    asked
        .iter()
        .map(|body| (minute(body, "since"), minute(body, "until")))
        .collect()
}

#[test]
fn a_launch_draws_the_last_runs_closed_candles_as_not_live_until_the_new_ones_join_them() {
    let (cache, server) = (Cache::new(), Server::new(1));
    ran(&server, 100, &cache);

    server.api().newest = 160;
    // Corrected since, and what forms now.
    server.api().bars.insert(98, (7.5, 1.0));
    server.api().holding = true;
    let mut app = launch(&server, 160 * MINUTE + 30, &cache);
    // The bar of minute 100 was forming when it was seen.
    comes(&mut app, "last run -1439:-1439 to 99:99.");
    // Nothing but a chart that says so is given them.
    shows(&app, "taken 0 whole true failed false added 0.");

    answer_all(&server);
    comes(&mut app, "live -1439:-1439 to 160:160.");
    comes(&mut app, "whole true failed false added 61.");
    // The bars since, a few before them to compare, and nothing else.
    assert_eq!(histories(&server), [(88, 161)]);
    let app = {
        app.resume_clock().unwrap();
        app
    };
    drop(app);

    // The API's bar is the one kept from now on.
    server.api().holding = true;
    let mut app = launch(&server, 160 * MINUTE + 40, &cache);
    comes(&mut app, "last run");
    drop(app);
    let entry = cache
        .files()
        .into_iter()
        .filter_map(|file| fs::read(file).ok());
    let corrected = 7.5_f64.to_le_bytes();
    assert!(
        entry
            .into_iter()
            .any(|entry| entry.windows(8).any(|bytes| bytes == corrected))
    );
}

#[test]
fn a_bar_still_forming_is_not_kept_by_a_machine_whose_clock_is_ahead() {
    let (cache, server) = (Cache::new(), Server::new(1));
    // The venue is still in minute 100 when this machine is in 101.
    server.api().newest = 100;
    let mut app = launch(&server, 101 * MINUTE + 5, &cache);
    comes(&mut app, "to 100:100.");
    comes(&mut app, "whole true failed false");
    drop(app);
    server.api().holding = true;
    let mut app = launch(&server, 101 * MINUTE + 30, &cache);
    comes(&mut app, "to 99:99.");
}

#[test]
fn a_series_that_is_another_one_now_is_replaced_whole() {
    let (cache, server) = (Cache::new(), Server::new(1));
    ran(&server, 100, &cache);

    // Every price is another since: the market was redenominated.
    server.api().newest = 160;
    for at in -2_000..=160 {
        server.api().bars.insert(at, (5_000.0 + at as f64, 1.0));
    }
    let mut app = launch(&server, 160 * MINUTE + 30, &cache);
    comes(&mut app, "live -1439:3561 to 160:5160.");
    shows(&app, "taken 1600 whole true");
}

#[test]
fn after_a_long_time_the_newest_candles_come_first_and_none_is_joined_over_the_gap() {
    let (cache, server) = (Cache::new(), Server::new(1));
    ran(&server, 100, &cache);

    server.api().newest = 820;
    server.api().holding = true;
    let mut app = launch(&server, 820 * MINUTE + 30, &cache);
    comes(&mut app, "last run -779:-779 to 99:99.");
    answer_all(&server);
    comes(&mut app, "live -779:-779 to 820:820.");
    comes(&mut app, "taken 1600 whole true");
    assert_eq!(histories(&server)[0], (319, 821));

    // Longer than a chart looks back: there is nothing to draw.
    server.api().holding = true;
    let mut app = launch(&server, 2 * 24 * HOUR, &cache);
    comes(&mut app, "live nothing.");
    app.wait(Duration::from_millis(100)).unwrap();
    shows(&app, "live nothing.");
}

#[test]
fn offline_the_last_runs_candles_stay_and_are_not_live_and_live_ones_go_first() {
    let (cache, server) = (Cache::new(), Server::new(1));
    ran(&server, 100, &cache);

    server.go_offline();
    let mut app = launch(&server, 160 * MINUTE + 30, &cache);
    comes(&mut app, "failed true");
    shows(&app, "last run -1439:-1439 to 99:99.");
    shows(&app, "taken 0");
    // The capabilities are asked for as if there were none, not when the
    // last run's would be due again.
    app.resume_clock().unwrap();
    secs(&mut app, 60);
    assert!(server.api().asked("capabilities").len() >= 5);

    // The stream is back before the history: what is live is drawn, and
    // nothing is joined to it over the hole.
    server.api().newest = 165;
    server.socket.restore(true);
    secs(&mut app, 10);
    server.stream_bar(162, 162.0, 1.0);
    secs(&mut app, 1);
    shows(&app, "live only 162:162.");

    server.come_back();
    secs(&mut app, 60);
    shows(&app, "live -1439:-1439 to 163:163.");
    shows(&app, "whole true failed false");
}

#[test]
fn a_market_that_has_no_candles_any_more_draws_none() {
    let (cache, server) = (Cache::new(), Server::new(1));
    ran(&server, 100, &cache);

    // It was delisted: the history is there, and empty.
    server.api().newest = -10_000;
    let mut app = launch(&server, 160 * MINUTE + 30, &cache);
    comes(&mut app, "live nothing.");
    app.wait(Duration::from_millis(100)).unwrap();
    shows(&app, "live nothing.");
    shows(&app, "taken 0 whole true failed false");
}

#[test]
fn the_last_runs_capabilities_let_requests_out_at_once_but_refuse_none() {
    let (cache, server) = (Cache::new(), Server::new(1));
    server.api().ohlcv = Some("supported");
    ran(&server, 100, &cache);

    server.api().holding = true;
    let mut app = launch(&server, 101 * MINUTE + 30, &cache);
    comes(&mut app, "last run");
    // What is known from the last run is no word from this one's server.
    shows(&app, "requests Pending.");
    // Asked beside the capabilities, not after them.
    let asked = |server: &Server| server.api().asked("fetchOHLCV").len();
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(
        (asked(&server), server.api().asked("capabilities").len()),
        (1, 1)
    );
    server.api().ohlcv = Some("unsupported");
    answer_all(&server);
    comes(&mut app, "live");
    drop(app);

    // Kept as unsupported, and supported again: this run's say counts.
    let (cache, server) = (Cache::new(), Server::new(1));
    server.api().ohlcv = Some("unsupported");
    let app = &mut launch(&server, 100 * MINUTE, &cache);
    comes(app, "failed true");
    app.resume_clock().unwrap();
    app.run_for(Duration::from_secs(31)).unwrap();
    app.pause_clock().unwrap();
    wait_until(|| {
        cache
            .heads()
            .iter()
            .any(|head| head.ends_with(" capabilities"))
    });
    server.api().asked.clear();
    server.api().ohlcv = Some("supported");
    server.api().holding = true;
    server.api().newest = 160;
    let mut app = launch(&server, 160 * MINUTE + 30, &cache);
    app.wait(Duration::from_millis(100)).unwrap();
    assert_eq!(asked(&server), 0);
    answer_all(&server);
    comes(&mut app, "to 160:160.");
}

/// Waits, in real time, until `done`.
#[track_caller]
fn wait_until(done: impl Fn() -> bool) {
    for _ in 0..1_000 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("it never came");
}

#[test]
fn markets_are_listed_at_once_and_asked_for_when_they_are_due() {
    let (cache, server) = (Cache::new(), Server::new(1));
    server.api().ohlcv = Some("supported");
    server.api().listed = vec!["BTC", "OLD"];
    server.api().newest = 100;
    let mut app = launch(&server, 100 * MINUTE + 30, &cache);
    comes_later(&mut app, "markets BTC OLD.");
    comes(&mut app, "taken 1600");
    drop(app);
    server.api().asked.clear();
    server.api().listed = vec!["BTC", "NEW"];

    // Ten minutes later they are good for another half hour.
    let mut app = launch(&server, 110 * MINUTE, &cache);
    comes_later(&mut app, "markets BTC OLD.");
    comes(&mut app, "live");
    app.resume_clock().unwrap();
    app.run_for(Duration::from_secs(30 * MINUTE)).unwrap();
    assert!(server.api().asked("fetchMarkets").is_empty());
    app.run_for(Duration::from_secs(6 * MINUTE)).unwrap();
    assert_eq!(server.api().asked("fetchMarkets").len(), 1);
    shows(&app, "markets BTC NEW.");
    drop(app);

    // Half a day later they are asked for at once, and shown meanwhile; an
    // answer that fails leaves them.
    server.api().asked.clear();
    server.api().listed = vec!["BTC"];
    server.api().failing.insert("fetchMarkets", 1);
    let mut app = launch(&server, 12 * HOUR, &cache);
    comes_later(&mut app, "markets BTC NEW.");
    comes_later(&mut app, "requests Degraded.");
    shows(&app, "markets BTC NEW.");
    app.resume_clock().unwrap();
    app.run_for(Duration::from_secs(MINUTE)).unwrap();
    // The market delisted meanwhile is gone.
    shows(&app, "markets BTC.");
}

#[test]
fn whatever_is_wrong_with_the_files_the_launch_is_a_first_one() {
    let (cache, server) = (Cache::new(), Server::new(1));
    server.api().listed = vec!["BTC"];
    server.api().newest = 100;
    let mut app = launch(&server, 100 * MINUTE + 30, &cache);
    comes(&mut app, "taken 1600");
    comes_later(&mut app, "markets BTC.");
    drop(app);
    assert_eq!(cache.files().len(), 4);
    for (nth, file) in cache.files().into_iter().enumerate() {
        let mut entry = fs::read(&file).unwrap();
        match nth {
            0 => entry.truncate(entry.len() / 2),
            1 => *entry.last_mut().unwrap() ^= 1,
            _ => entry = b"lattice-shelf 2 from a newer version".to_vec(),
        }
        fs::write(&file, entry).unwrap();
    }
    server.api().holding = true;
    let mut app = launch(&server, 101 * MINUTE, &cache);
    app.wait(Duration::from_millis(200)).unwrap();
    shows(&app, "live nothing.");
    shows(&app, "markets .");
    answer_all(&server);
    comes(&mut app, "to 100:100.");
}

#[test]
fn nothing_is_kept_but_capabilities_catalogs_and_closed_candles() {
    let (cache, server) = (Cache::new(), Server::new(1));
    server.api().ohlcv = Some("supported");
    server.api().listed = vec!["BTC"];
    // An app with trades too, for long enough to write a few times.
    let root = nsh_testing::windowed_root::<Following>();
    let mut app = run(&server, root, 30, Some(&cache.0));
    server.api().prints.push(("a".to_owned(), 0, 5.0));
    for minute in 1..20 {
        server.api().newest = minute;
        server.stream_bar(minute, minute as f64, 1.0);
        server.stream_print(&format!("p{minute}"), minute * 60_000, 5.0);
        secs(&mut app, 60);
    }
    drop(app);
    let mut kinds: Vec<String> = cache
        .heads()
        .iter()
        .map(|head| {
            let key = head.splitn(6, ' ').nth(5).unwrap();
            let key = key.strip_prefix(FERRIS).unwrap().trim();
            key.split([' ', '{']).next().unwrap().to_owned()
        })
        .collect();
    kinds.sort();
    kinds.dedup();
    assert!(
        kinds.iter().all(|kind| {
            // And whether the line was quick, which is nothing of the market.
            ["candles", "capabilities", "ferris:fetchMarkets:", "line"].contains(&kind.as_str())
        }),
        "{kinds:?}"
    );
    assert!(kinds.len() >= 2, "{kinds:?}");
}
