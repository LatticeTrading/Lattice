use std::sync::Arc;

use alloy::{
    primitives::hex,
    signers::{SignerSync, local::PrivateKeySigner},
};
use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubResponse, StubRoute};
use serde_json::json;

use super::*;
use crate::{
    ui::{self, Tone},
    widgets::common::ferris_bench::{FERRIS, answer, services, start},
};

fn summary() -> Value {
    json!({
        "code": "K7QX2M", "slug": "scalping-desk", "name": "Scalping Desk",
        "signedBy": "0x52908400098527886E0F7030069857D2E4169EE7", "description": null, "public": true, "createdAt": 1_798_500_000_000_u64, "uses": 12,
        "usesInPeriod": 3, "pages": 1, "widgets": ["chart", "order-book"], "widgetCount": 4,
        "preview": { "columns": 48, "rows": 42, "panes": [
            { "x": 0, "y": 0, "w": 24, "h": 28, "kind": "chart" },
        ] },
    })
}

#[test]
fn a_list_is_asked_for_by_what_ferris_reads() {
    let path = |order, search: &str, offset| {
        CommunityQuery {
            order,
            search: search.to_owned(),
            offset,
        }
        .path()
    };
    assert_eq!(
        path(LayoutOrder::default(), "", 0),
        "/v1/layouts?sort=popular&period=all&offset=0&limit=24"
    );
    // The newest go by no period, and a text goes without the space around it.
    assert_eq!(
        path(LayoutOrder::New, " order book&x ", 24),
        "/v1/layouts?sort=new&q=order+book%26x&offset=24&limit=24"
    );
    assert_eq!(
        path(LayoutOrder::Popular(Period::Day), "  ", 0),
        "/v1/layouts?sort=popular&period=day&offset=0&limit=24"
    );
    assert_eq!(path_of(" ../admin?x "), "/v1/layouts/..%2Fadmin%3Fx");
}

#[test]
fn a_list_keeps_what_it_can_read_of_a_strangers_layouts() {
    let mut long = summary();
    long["name"] = json!("Desk\n".repeat(100));
    long["slug"] = json!("../../evil");
    long["uses"] = json!("many");
    long["widgets"] = json!(["chart", 7, null]);
    let reply = json!({ "total": 132, "layouts": [
        summary(), long, { "code": "K7QX2M" }, { "name": "No code" },
        { "code": "K7QX2M/use", "name": "A path" }, null,
    ] });
    let list = CommunityLayouts::read(&reply).unwrap();
    assert_eq!((list.layouts.len(), list.total), (2, 132));
    let [first, second] = &list.layouts[..] else {
        unreachable!()
    };
    assert_eq!(
        (first.code.as_str(), first.slug.as_str(), first.uses),
        ("K7QX2M", "scalping-desk", 12)
    );
    assert_eq!((first.uses_in_period, first.widget_count), (Some(3), 4));
    assert_eq!(first.description, None);
    assert!(first.public);
    // A name stays on one line and a link leads nowhere else.
    assert!(second.name.chars().count() <= NAME_LIMIT && !second.name.contains('\n'));
    assert_eq!((second.slug.as_str(), second.uses), ("K7QX2M", 0));
    assert_eq!(second.widgets, ["chart"]);
    assert!(CommunityLayouts::read(&json!({ "layouts": "none" })).is_err());
}

#[test]
fn a_preview_holds_only_the_panes_inside_it() {
    let pane = |x: u64, y: u64, w: u64, h: u64| json!({ "x": x, "y": y, "w": w, "h": h });
    let most = u64::from(u32::MAX);
    let read = |columns: Value, panes: Vec<Value>| {
        LayoutPreview::read(&json!({ "columns": columns, "rows": 42, "panes": panes }))
    };
    let preview = read(
        json!(48),
        vec![
            pane(24, 0, 24, 42),
            pane(25, 0, 24, 42),
            pane(0, 30, 24, 13),
            pane(0, 0, 0, 10),
            pane(most, 0, most, 10),
            pane(0, most + 1, 1, 1),
            json!({ "x": -1, "y": 0, "w": 2, "h": 2 }),
            json!({ "x": 0.5, "y": 0, "w": 2, "h": 2 }),
        ],
    );
    assert_eq!(preview.panes.len(), 1);
    assert_eq!((preview.panes[0].x, preview.panes[0].w), (24, 24));
    assert_eq!(
        read(json!(48), vec![pane(0, 0, 1, 1); 5_000]).panes.len(),
        MOST_PANES
    );
    // Without a size nothing is inside.
    for columns in [json!(0), json!(most), json!("48"), Value::Null] {
        assert_eq!(
            read(columns, vec![pane(0, 0, 1, 1)]),
            LayoutPreview::default()
        );
    }
}

/// A button for each request that is asked once, and what it came to.
#[component]
fn Asking() -> impl IntoElement {
    let ferris = services().ferris;
    let said = signal("-".to_owned());
    let button = move |name: &'static str, ask: fn(Ferris) -> Asked| {
        let ferris = ferris.clone();
        ui::button(name, Tone::Normal).on_press(move || {
            let asked = ask(ferris.clone());
            spawn(async move {
                said.set(asked.await.unwrap_or_else(|error| error.code));
            });
        })
    };
    view()
        .child(text(move || format!("Said {}", said.get())))
        .child(button("Share", |ferris| {
            Box::pin(async move {
                let layout = NewLayout {
                    name: "Scalping Desk".to_owned(),
                    description: None,
                    public: false,
                    layout: RawValue::from_string("{\"version\":1}".to_owned()).unwrap(),
                    signed: None,
                };
                let shared = ferris.share_layout(&layout).await?;
                Ok(format!("{} {}", shared.summary.code, shared.key))
            })
        }))
        .child(button("Fetch", |ferris| {
            Box::pin(async move {
                let layout = ferris.shared_layout("K7QX2M").await?;
                Ok(layout.layout["version"].to_string())
            })
        }))
        .child(button("Use", |ferris| {
            Box::pin(async move {
                ferris.layout_opened("K7QX2M").await?;
                Ok("counted".to_owned())
            })
        }))
        .child(button("Remove", |ferris| {
            Box::pin(async move {
                ferris.remove_layout("K7QX2M", "secret").await?;
                Ok("removed".to_owned())
            })
        }))
        .child(button("Remove by a wrong key", |ferris| {
            Box::pin(async move {
                ferris.remove_layout("K7QX2M", "guess").await?;
                Ok("removed".to_owned())
            })
        }))
}

type Asked = std::pin::Pin<Box<dyn Future<Output = Result<String, ApiError>>>>;

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    let mut headers = request.headers.iter();
    headers
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn a_layout_is_shared_fetched_counted_and_removed() {
    let layouts = format!("{FERRIS}/v1/layouts");
    let route = |route: String, status: u16, body: Value| {
        let handler = move |_: HttpRequest, reply: StubReply| answer(reply, status, &body);
        (route, StubRoute::Handler(Arc::new(handler)))
    };
    let mut shared = summary();
    shared["key"] = json!("secret");
    let mut whole = summary();
    whole["layout"] = json!({ "version": 1 });
    let remove = |request: HttpRequest, reply: StubReply| {
        if header(&request, "authorization") == Some("Bearer secret") {
            let mut response = StubResponse::default();
            // As it comes: with no body at all.
            response.status = 204;
            reply.send(response);
        } else {
            let wrong = json!({ "code": "WRONG_KEY", "message": "This key removes another." });
            answer(reply, 403, &wrong);
        }
    };
    let routes = vec![
        route(format!("POST {layouts}"), 201, shared),
        route(format!("GET {layouts}/K7QX2M"), 200, whole),
        route(
            format!("POST {layouts}/K7QX2M/use"),
            200,
            json!({ "code": "K7QX2M", "uses": 13 }),
        ),
        (
            format!("DELETE {layouts}/K7QX2M"),
            StubRoute::Handler(Arc::new(remove)),
        ),
    ];
    let (mut app, network) = start(nsh_testing::windowed_root::<Asking>(), routes);
    app.wait_for("Said -").unwrap();
    let press = |app: &mut Headless, button: &str, said: &str| {
        app.press(button).unwrap();
        app.wait_for(&format!("Said {said}")).unwrap();
    };
    press(&mut app, "Share", "K7QX2M secret");
    press(&mut app, "Fetch", "1");
    press(&mut app, "Use", "counted");
    press(&mut app, "Remove by a wrong key", WRONG_KEY);
    press(&mut app, "Remove", "removed");

    // Ferris refuses a member it does not know, so what is not said is left
    // out; and a use says all it says by where it goes.
    let requests = network.requests();
    let requests: Vec<_> = requests
        .iter()
        .filter(|request| request.url.starts_with(&layouts))
        .collect();
    let HttpBody::Bytes(body) = &requests[0].body else {
        panic!("the layout is sent as JSON");
    };
    let sent: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(
        sent,
        json!({ "name": "Scalping Desk", "public": false, "layout": { "version": 1 } })
    );
    assert_eq!(header(requests[2], "content-type"), None);
}

/// A layout signed with a throwaway key, which Ferris's tests verify too. What
/// is escaped in it stays as it is written: the text is what is signed.
const SIGNING_KEY: &str = "0x1a77ce1a77ce1a77ce1a77ce1a77ce1a77ce1a77ce1a77ce1a77ce1a77ce0001";
const SIGNED_LAYOUT: &str = r#"{"version":1,"active_page_id":1,"next_page_id":2,"pages":[{"id":1,"grid":{"layouts":[[{"id":1,"rect":{"x":0,"y":0,"w":8,"h":30},"tabs":[{"id":1,"title":"Chart","kind":"chart","settings":{"timeframe":"15m","note":"5\u00b0 \"é\""}}],"active_tab":1}],[{"id":1,"rect":{"x":0,"y":0,"w":16,"h":30},"tabs":[{"id":1,"title":"Chart","kind":"chart","settings":{"timeframe":"15m","note":"5\u00b0 \"é\""}}],"active_tab":1}],[{"id":1,"rect":{"x":0,"y":0,"w":24,"h":30},"tabs":[{"id":1,"title":"Chart","kind":"chart","settings":{"timeframe":"15m","note":"5\u00b0 \"é\""}}],"active_tab":1}],[{"id":1,"rect":{"x":0,"y":0,"w":40,"h":30},"tabs":[{"id":1,"title":"Chart","kind":"chart","settings":{"timeframe":"15m","note":"5\u00b0 \"é\""}}],"active_tab":1}],[{"id":1,"rect":{"x":0,"y":0,"w":48,"h":30},"tabs":[{"id":1,"title":"Chart","kind":"chart","settings":{"timeframe":"15m","note":"5\u00b0 \"é\""}}],"active_tab":1}]],"next_id":1,"next_tab_id":1}}]}"#;
const SIGNATURE: &str = "0x77ef740d8ef4f3fe0acf4dd87ed08b380dff377b3c7bf60826c27b8906d31c7c\
                         31b2a89a0cda167357c9d3e39cb0130c7dbe9d3eaac03caae07435e53c6038c21b";

#[test]
fn a_layout_is_signed_as_the_text_that_is_sent() {
    let key: PrivateKeySigner = SIGNING_KEY.parse().unwrap();
    let mut layout = NewLayout {
        name: "Desk \"Früh\" 1".to_owned(),
        description: None,
        public: true,
        layout: RawValue::from_string(SIGNED_LAYOUT.to_owned()).unwrap(),
        signed: None,
    };
    let time = 1_798_560_000_000;
    let message = layout.message(time);
    let signature = hex::encode_prefixed(
        key.sign_message_sync(message.as_bytes())
            .unwrap()
            .as_bytes(),
    );
    assert_eq!(
        message,
        "Share this layout on Lattice\n\nName: Desk \"Früh\" 1\nListed in Community: yes\nLayout: \
         0xafd620d8434cd72b840668abdd8b69a14ff38be57dd844ce4a8fcf14381a2528\nTime: \
         1798560000000"
    );
    assert_eq!(signature, SIGNATURE);
    assert_eq!(
        key.address().to_string(),
        "0xD608D69109809E934e298285EA969efD74fC08dF"
    );
    layout.signed = Some(Signed {
        address: key.address(),
        time,
        signature,
    });
    let sent = serde_json::to_string(&layout).unwrap();
    assert!(sent.contains(&format!(
        "\"layout\":{SIGNED_LAYOUT},\"signed\":{{\"address\":\"0x"
    )));
    layout.public = false;
    assert!(layout.message(time).contains("\nListed in Community: no\n"));
}
