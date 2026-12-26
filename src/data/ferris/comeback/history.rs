//! The bars before the oldest: how far back they are asked for, in what
//! pieces, and what a failure or a cut among them does.

use super::*;

/// The app with its first history there, over a venue whose bars begin long
/// ago.
fn with_history(markets: usize, arrange: impl FnOnce(&Server)) -> (Headless, Server) {
    let (mut app, server) = start(markets, arrange);
    secs(&mut app, 2);
    server.stream_bar(0, 0.5, 3.0);
    secs(&mut app, 1);
    server.api().asked.clear();
    (app, server)
}

/// The ranges asked for since, in minutes since [`START`].
fn ranges(server: &Server) -> Vec<(i64, i64)> {
    let api = server.api();
    let minute = |body: &Value, name: &str| {
        (body[name].as_i64().unwrap_or(0) - START * 1_000).div_euclid(60_000)
    };
    let asked = api.asked("fetchOHLCV");
    asked
        .iter()
        .map(|body| (minute(body, "since"), minute(body, "until")))
        .collect()
}

/// Answers the request kept as number `at`.
fn answer_held(server: &Server, at: usize, fails: bool) {
    let mut api = server.api();
    let (request, reply) = api.held.remove(at);
    if fails {
        api.failing.insert("fetchOHLCV", 1);
    }
    api.answer(&request, reply);
}

#[test]
fn what_is_wanted_comes_by_itself_and_nothing_beyond_it() {
    let (mut app, server) = with_history(1, |_| ());
    shows(&app, "1600 kept, 0 after.");
    app.press("id:want-4000").unwrap();
    secs(&mut app, 3);
    // No bar came in after the newest: a view on any of them stays there.
    shows(&app, "5600 kept, 0 after.");
    assert_eq!(ranges(&server).len(), 4);
    secs(&mut app, 600);
    assert_eq!(ranges(&server).len(), 4);
    shows(&app, &super::bars(-7, 0, &[(0, 0.5)]));
}

#[test]
fn a_chart_is_filled_to_the_bound_and_no_further() {
    let (mut app, server) = with_history(1, |_| ());
    app.press("id:want-30000").unwrap();
    secs(&mut app, 20);
    shows(&app, "25000 kept, 0 after.");
    assert_eq!(ranges(&server).len(), 24);
    server.stream_bar(1, 1.5, 1.0);
    secs(&mut app, 60);
    shows(&app, "25000 kept, 1 after.");
    assert_eq!(ranges(&server).len(), 24);
}

#[test]
fn what_is_not_wanted_any_more_is_not_asked_for() {
    let (mut app, server) = with_history(1, |_| ());
    server.api().holding = true;
    app.press("id:want-30000").unwrap();
    secs(&mut app, 1);
    shows(&app, "1600 kept, asking for older");
    // Two, until their replies tell whether they come side by side.
    assert_eq!(ranges(&server).len(), 2);
    app.press("id:want-0").unwrap();
    secs(&mut app, 1);
    shows(&app, "1600 kept, 0 after.");
    let held = server.api().held.len();
    for _ in 0..held {
        answer_held(&server, 0, false);
    }
    server.api().holding = false;
    secs(&mut app, 30);
    shows(&app, "1600 kept, 0 after.");
    assert_eq!(ranges(&server).len(), 2);
}

#[test]
fn pieces_land_in_any_order_and_one_that_fails_leaves_no_hole() {
    let (mut app, server) = with_history(1, |_| ());
    // Their lane has been seen to answer side by side.
    app.press("id:want-3000").unwrap();
    secs(&mut app, 3);
    shows(&app, "4600 kept, 0 after.");
    server.api().holding = true;
    app.press("id:want-4000").unwrap();
    secs(&mut app, 1);
    assert_eq!(server.api().held.len(), 4);
    // The oldest first, then the newest; the second one fails.
    answer_held(&server, 3, false);
    secs(&mut app, 1);
    shows(&app, "4600 kept, asking for older");
    answer_held(&server, 0, false);
    secs(&mut app, 1);
    shows(&app, "5600 kept, asking for older");
    answer_held(&server, 0, true);
    answer_held(&server, 0, false);
    server.api().holding = false;
    app.run_for(Duration::from_millis(500)).unwrap();
    // The two older than it are there, and do not show over the hole.
    shows(&app, "5600 kept, 0 after.");
    secs(&mut app, 1);
    shows(&app, "8600 kept, 0 after.");
    let asked = ranges(&server);
    assert_eq!(asked[asked.len() - 1], asked[asked.len() - 4]);
}

#[test]
fn a_venue_with_small_replies_is_asked_for_as_much_as_they_hold() {
    let (mut app, server) = with_history(1, |server| server.api().cap = Some(300));
    app.press("id:want-4000").unwrap();
    secs(&mut app, 5);
    shows(&app, "5800 kept, 0 after.");
    // The first history showed what a reply holds: no piece is larger.
    let asked = ranges(&server);
    let largest = asked.iter().map(|(since, until)| until - since + 1).max();
    assert_eq!(largest, Some(300), "{asked:?}");
}

#[test]
fn a_venue_without_older_bars_is_asked_once() {
    let (mut app, server) = with_history(1, |server| server.api().oldest = Some(-1_700));
    app.press("id:want-30000").unwrap();
    secs(&mut app, 5);
    shows(&app, "1701 kept, 0 after.");
    let asked = ranges(&server).len();
    assert!(asked <= 5, "{asked} requests");
    for slots in ["id:want-4000", "id:want-0", "id:want-30000"] {
        app.press(slots).unwrap();
        secs(&mut app, 30);
    }
    assert_eq!(ranges(&server).len(), asked);
}

#[test]
fn a_cut_in_the_middle_only_delays_the_rest() {
    let (mut app, server) = with_history(1, |_| ());
    server.api().holding = true;
    app.press("id:want-4000").unwrap();
    secs(&mut app, 1);
    let lost = std::mem::take(&mut server.api().held);
    server.api().holding = false;
    server.go_offline();
    for (request, reply) in lost {
        server.api().answer(&request, reply);
    }
    secs(&mut app, 120);
    shows(&app, "1600 kept");
    server.api().newest = 2;
    server.come_back();
    secs(&mut app, 12);
    // What the cut left out, and everything that was wanted, without a hole.
    shows(&app, "5602 kept, 2 after.");
    shows(&app, &super::bars(-5, 2, &[(0, 0.5)]));
}

#[test]
fn older_bars_wait_for_the_newest_of_another_chart() {
    let (mut app, server) = with_history(2, |_| ());
    server.go_offline();
    secs(&mut app, 180);
    server.api().newest = 3;
    server.api().holding = true;
    server.come_back();
    secs(&mut app, 9);
    // Both charts fetch what they missed; the wish for older bars waits.
    server.api().asked.clear();
    app.press("id:want-4000").unwrap();
    secs(&mut app, 1);
    assert_eq!(ranges(&server), []);
    server.api().holding = false;
    while !server.api().held.is_empty() {
        answer_held(&server, 0, false);
    }
    secs(&mut app, 5);
    shows(&app, "5603 kept, 3 after.");
}
