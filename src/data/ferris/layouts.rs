//! Shared layouts through Ferris: workspaces people share, stored there under
//! a short code (`K7QX2M`) and a name for links (`scalping-desk`).
//!
//! - `GET /v1/layouts` ([`Ferris::community_layouts_query`]): what is listed in
//!   Community, by how often it was opened or by when it was shared, a page at
//!   a time, a shared query.
//! - `GET /v1/layouts/{id}` ([`Ferris::shared_layout`]): one with its layout,
//!   listed or not. An `{id}` is a code or a name for links, in any case.
//! - `POST /v1/layouts` ([`Ferris::share_layout`]): shares one, and answers
//!   with the key that removes it, this once.
//! - `POST /v1/layouts/{id}/use` ([`Ferris::layout_opened`]): counts one as
//!   opened.
//! - `DELETE /v1/layouts/{id}` ([`Ferris::remove_layout`]): removes one, by its
//!   key.
//!
//! What is asked once is asked by the user, who sees how it went: it is no
//! query, and nothing asks again by itself.
//!
//! Everything in a reply was written by a stranger. Replies are read leniently,
//! member by member: a layout without a code or a name is left out of a list,
//! and a preview holds only the panes that lie inside it, [`MOST_PANES`] at
//! most. The layout itself is handed on as it came
//! ([`SharedLayout::layout`]): what of it may be opened is the workspace's to
//! say (`crate::layout::shared`).

use std::{rc::Rc, time::Duration};

use alloy::primitives::{Address, keccak256};
use serde::Serialize;
use serde_json::{Value, value::RawValue};

use super::{
    Ferris,
    reply::{encoded, number, string},
};
use crate::data::net::{ApiError, QuerySpec, Request, Subject, sanitize};

/// How often a watched list is asked again.
pub const REFRESH: Duration = Duration::from_secs(60);
/// How many layouts a page of Community holds.
pub const PAGE: usize = 24;
/// The code Ferris answers `404` with for an id no layout has. Any other `404`
/// is a Ferris older than these routes.
pub const NOT_FOUND: &str = "LAYOUT_NOT_FOUND";
/// The code of a removal with a key that is not the layout's.
pub const WRONG_KEY: &str = "WRONG_KEY";
/// The code of one layout too many from one address, or from everybody.
pub const RATE_LIMITED: &str = "RATE_LIMITED";
/// The code of a layout that is too large to be stored.
pub const TOO_LARGE: &str = "LAYOUT_TOO_LARGE";
/// The code of a signature that is not the address's, or too old.
pub const BAD_SIGNATURE: &str = "BAD_SIGNATURE";
/// The longest a layout's name and its description are, in characters.
pub const NAME_LIMIT: usize = 48;
pub const DESCRIPTION_LIMIT: usize = 280;

/// The most panes a preview draws, which is the most a page can be shared with.
const MOST_PANES: usize = 60;
/// The most columns and rows a preview has.
const MOST_COLUMNS: u32 = 48;
const MOST_ROWS: u32 = 5_000;
/// The most characters of a search that are sent.
const SEARCH_LIMIT: usize = 64;
/// The longest a widget's kind is.
const KIND_LIMIT: usize = 64;

/// The stretch of time a layout's popularity is counted over, back from now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Period {
    Day,
    Week,
    Month,
    #[default]
    All,
}

impl Period {
    pub fn id(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::All => "all",
        }
    }
}

/// What a list of layouts goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutOrder {
    /// The most often opened first.
    Popular(Period),
    /// The last shared first.
    New,
}

impl Default for LayoutOrder {
    fn default() -> Self {
        Self::Popular(Period::default())
    }
}

/// A page of what Community lists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CommunityQuery {
    pub order: LayoutOrder,
    /// What is typed to find one by: part of its name, its code, a widget's
    /// kind or the address that signed it; every layout while there is nothing in it.
    pub search: String,
    /// How many come before the page.
    pub offset: usize,
}

impl CommunityQuery {
    fn path(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        match self.order {
            LayoutOrder::Popular(period) => {
                query.append_pair("sort", "popular");
                query.append_pair("period", period.id());
            }
            LayoutOrder::New => {
                query.append_pair("sort", "new");
            }
        }
        let search = sanitize(&self.search, SEARCH_LIMIT);
        if !search.is_empty() {
            query.append_pair("q", &search);
        }
        query.append_pair("offset", &self.offset.to_string());
        query.append_pair("limit", &PAGE.to_string());
        format!("/v1/layouts?{}", query.finish())
    }
}

/// A pane of a preview, in the preview's columns and rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewPane {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// The kind of the widget it shows, which this build may not know.
    pub kind: String,
}

impl PreviewPane {
    /// The pane `value` is, when it lies inside `columns` by `rows`.
    fn read(value: &Value, columns: u32, rows: u32) -> Option<Self> {
        let [x, y, w, h] = ["x", "y", "w", "h"].map(|name| length(value, name));
        let (x, y, w, h) = (x?, y?, w?, h?);
        let inside = |from: u32, size: u32, all: u32| {
            size > 0 && from.checked_add(size).is_some_and(|end| end <= all)
        };
        (inside(x, w, columns) && inside(y, h, rows)).then(|| Self {
            x,
            y,
            w,
            h,
            kind: words(value, "kind", KIND_LIMIT).unwrap_or_default(),
        })
    }
}

/// Where the widgets of a layout's first page are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutPreview {
    pub columns: u32,
    pub rows: u32,
    pub panes: Vec<PreviewPane>,
}

impl LayoutPreview {
    /// The preview `value` is; an empty one when it says no size.
    fn read(value: &Value) -> Self {
        let size =
            |name: &str, most: u32| length(value, name).filter(|size| (1..=most).contains(size));
        let (Some(columns), Some(rows)) = (size("columns", MOST_COLUMNS), size("rows", MOST_ROWS))
        else {
            return Self::default();
        };
        let panes = value.get("panes").and_then(Value::as_array);
        Self {
            columns,
            rows,
            panes: panes
                .into_iter()
                .flatten()
                .filter_map(|pane| PreviewPane::read(pane, columns, rows))
                .take(MOST_PANES)
                .collect(),
        }
    }
}

/// What a shared layout says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSummary {
    /// The six characters it is found by.
    pub code: String,
    /// Its name in links; its code, for one that says none.
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    /// The wallet that signed it as it was shared, which Ferris checked.
    pub signed_by: Option<Address>,
    /// Whether Community lists it.
    pub public: bool,
    /// When it was shared, in Unix milliseconds.
    pub created_ms: Option<f64>,
    /// How often it was opened: ever, and in the period of a list by one.
    pub uses: u64,
    pub uses_in_period: Option<u64>,
    pub pages: u64,
    /// The kinds of its widgets, each once, and how many widgets it has.
    pub widgets: Vec<String>,
    pub widget_count: u64,
    pub preview: LayoutPreview,
}

impl LayoutSummary {
    /// The layout `value` tells of; `None` without what it is found and called
    /// by.
    fn read(value: &Value) -> Option<Self> {
        let code = string(value, "code").filter(|code| is_id(code))?;
        let widgets = value.get("widgets").and_then(Value::as_array);
        Some(Self {
            slug: string(value, "slug")
                .filter(|slug| is_id(slug))
                .unwrap_or_else(|| code.clone()),
            code,
            name: words(value, "name", NAME_LIMIT)?,
            description: words(value, "description", DESCRIPTION_LIMIT),
            signed_by: string(value, "signedBy").and_then(|address| address.parse().ok()),
            public: value.get("public").and_then(Value::as_bool) == Some(true),
            created_ms: number(value, "createdAt"),
            uses: count(value, "uses").unwrap_or(0),
            uses_in_period: count(value, "usesInPeriod"),
            pages: count(value, "pages").unwrap_or(1),
            widgets: widgets
                .into_iter()
                .flatten()
                .filter_map(|kind| Some(sanitize(kind.as_str()?, KIND_LIMIT)))
                .collect(),
            widget_count: count(value, "widgetCount").unwrap_or(0),
            preview: value
                .get("preview")
                .map(LayoutPreview::read)
                .unwrap_or_default(),
        })
    }

    fn of_reply(reply: &Value) -> Result<Self, ApiError> {
        Self::read(reply).ok_or_else(|| ApiError::invalid_response("the reply names no layout"))
    }
}

/// Whether `text` can be a code or a name in links: what else a reply says
/// would end up in a path or a link.
fn is_id(text: &str) -> bool {
    text.len() <= NAME_LIMIT
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// The text `value` holds as `name`, on one line of `most` characters.
fn words(value: &Value, name: &str, most: usize) -> Option<String> {
    let text = sanitize(value.get(name)?.as_str()?, most);
    (!text.is_empty()).then_some(text)
}

/// The count `value` holds as `name`; a fraction of one is none.
fn count(value: &Value, name: &str) -> Option<u64> {
    // A float to an integer keeps to what the integer can hold.
    number(value, name)
        .filter(|count| *count >= 0.0)
        .map(|count| count as u64)
}

/// The place or size `value` holds as `name`.
fn length(value: &Value, name: &str) -> Option<u32> {
    u32::try_from(value.get(name)?.as_u64()?).ok()
}

/// A page of what Community lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommunityLayouts {
    pub layouts: Vec<Rc<LayoutSummary>>,
    /// How many there are on every page together.
    pub total: u64,
}

impl CommunityLayouts {
    /// The layouts in `reply`; an error when it holds no list.
    fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("layouts")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no layouts"))?;
        let layouts: Vec<_> = rows
            .iter()
            .filter_map(LayoutSummary::read)
            .map(Rc::new)
            .collect();
        Ok(Self {
            total: count(reply, "total").unwrap_or(layouts.len() as u64),
            layouts,
        })
    }
}

/// A shared layout, whole.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedLayout {
    pub summary: LayoutSummary,
    /// The workspace as it came: a stranger's, which only
    /// `crate::layout::shared::open` may put in the user's.
    pub layout: Value,
}

impl SharedLayout {
    fn read(mut reply: Value) -> Result<Self, ApiError> {
        let summary = LayoutSummary::of_reply(&reply)?;
        let layout = reply
            .get_mut("layout")
            .map(Value::take)
            .filter(Value::is_object)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no layout"))?;
        Ok(Self { summary, layout })
    }
}

/// A layout to share.
#[derive(Clone, Debug, Serialize)]
pub struct NewLayout {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether Community lists it; else only its code and its link find it.
    pub public: bool,
    /// What `crate::layout::shared::shareable` made of the workspace: sent as the
    /// text it is, since that is what is signed.
    pub layout: Box<RawValue>,
    /// Who signs it, when somebody does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed: Option<Signed>,
}

/// A wallet's signature of a layout to share.
#[derive(Clone, Debug, Serialize)]
pub struct Signed {
    pub address: Address,
    /// The time in the text that was signed, in Unix milliseconds.
    pub time: u64,
    /// The 65 bytes in hexadecimal.
    pub signature: String,
}

impl NewLayout {
    /// What a wallet signs (`personal_sign`) to sign this layout at `time`, in
    /// Unix milliseconds. Ferris makes the same text of what it is sent.
    pub fn message(&self, time: u64) -> String {
        format!(
            "Share this layout on Lattice\n\nName: {}\nListed in Community: {}\nLayout: {}\nTime: \
             {time}",
            self.name,
            if self.public { "yes" } else { "no" },
            keccak256(self.layout.get()),
        )
    }
}

/// What sharing a layout gave.
#[derive(Clone, PartialEq)]
pub struct Sharing {
    pub summary: LayoutSummary,
    /// The secret that removes it, which Ferris says this once.
    pub key: String,
}

impl Sharing {
    fn read(reply: &Value) -> Result<Self, ApiError> {
        Ok(Self {
            summary: LayoutSummary::of_reply(reply)?,
            key: string(reply, "key")
                .ok_or_else(|| ApiError::invalid_response("the reply holds no key"))?,
        })
    }
}

/// The path of the layout `id` names.
fn path_of(id: &str) -> String {
    format!("/v1/layouts/{}", encoded(id.trim()))
}

impl Ferris {
    /// A page of what Community lists: one request per page asked for, asked
    /// again every [`REFRESH`] while watched and served that long without.
    pub fn community_layouts_query(&self, asked: &CommunityQuery) -> QuerySpec<CommunityLayouts> {
        let path = asked.path();
        self.get_query(
            format!("ferris:layouts:{path}"),
            Ok(path),
            CommunityLayouts::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: "ferris".to_owned(),
            name: "Community layouts".to_owned(),
            detail: match asked.search.trim() {
                "" => String::new(),
                search => format!("\"{search}\""),
            },
        })
    }

    /// Shares `layout`.
    pub async fn share_layout(&self, layout: &NewLayout) -> Result<Sharing, ApiError> {
        let request = Request::post_json("/v1/layouts", layout)?;
        Sharing::read(&self.http.send(request).await?)
    }

    /// The layout `id` names: its code or its name in links.
    pub async fn shared_layout(&self, id: &str) -> Result<SharedLayout, ApiError> {
        SharedLayout::read(self.http.send(Request::get(path_of(id))).await?)
    }

    /// Counts the layout `id` names as opened once more.
    pub async fn layout_opened(&self, id: &str) -> Result<(), ApiError> {
        let request = Request::post(format!("{}/use", path_of(id)));
        self.http.send_unread(request).await
    }

    /// Removes the layout `id` names for everybody, by the `key` sharing it
    /// gave.
    pub async fn remove_layout(&self, id: &str, key: &str) -> Result<(), ApiError> {
        let request = Request::delete(path_of(id)).header("authorization", format!("Bearer {key}"));
        self.http.send_unread(request).await
    }
}

#[cfg(test)]
mod tests;
