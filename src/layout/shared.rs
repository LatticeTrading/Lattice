//! Layouts that go to others and come from them.
//!
//! - [`shareable`] is what leaves the device: one page or all of them, with
//!   everything left out that is the user's own ([`LEFT_OUT`], a wallet's
//!   address wherever it stands, what a widget this build does not know
//!   saved).
//! - [`Asked::read`] is what somebody meant by what they pasted: a backup code,
//!   or a shared layout by its code, its name in links or its link.
//! - [`open`] puts a shared layout in the workspace as pages of its own. It
//!   replaces nothing.
//!
//! A document from Ferris was written by a stranger, and is taken for nothing
//! but that: it goes through the same repair as a pasted code
//! ([`super::normalize`]) and through the same cleaning as one that leaves, so
//! nothing that may not be shared arrives either, whatever the server sent. One
//! past what Ferris takes ([`checked`]) is not opened at all.
//!
//! The cleaning goes by what a member is called and what it reads, not by which
//! widget saved it: a widget added later that watches an account is covered
//! without a line here, as long as it saves the account as the others do or
//! writes the address out.

use std::collections::HashSet;

use serde::Deserialize as _;
use serde_json::Value;

use super::{
    grid::{Grid, TabWidget},
    import_code, normalize, open_page,
};
use crate::{
    data::net::sanitize,
    storage::{StoredPage, StoredWorkspace},
    widgets::WidgetSettings,
};

/// The members no widget's settings are shared with: whose account it shows,
/// which prices its user waits for, what they drew, and that the Trade Panel
/// sends an order at the first press.
const LEFT_OUT: [&str; 5] = ["account", "accounts", "alerts", "drawings", "confirmOrders"];
/// Letters and digits in a row that are an address, or a key: `0x` and forty
/// more, or base58's 32 to 44. No series or name has as many, and of a market
/// only [`MARKET_IDS`] do.
const ADDRESS_RUN: usize = 32;
/// The members of a saved market
/// ([`MarketSelection`](crate::data::ferris::MarketSelection)) that the
/// exchange names it by. Some name it by a contract's address (Extended, the
/// asset it settles in), without which the widget would show no market.
const MARKET_IDS: [&str; 3] = ["marketId", "exchangeMarketId", "settlementAssetId"];
/// How deep settings are read. The deepest a widget saves is a handful.
const DEPTH: usize = 16;
/// The longest the kind of a widget this build does not know is kept.
const KIND_LIMIT: usize = 64;

// What Ferris takes at most.
const MOST_PAGES: usize = 10;
const MOST_PANES: usize = 60;
const MOST_TABS: usize = 20;
const LAST_ROW: u32 = 5_000;
/// Less than its 256 KB, which the name and the description are in too.
const MOST_BYTES: usize = 250 * 1024;
/// The most widgets of a page, fewer than Ferris takes: each is made as the
/// page opens, and a page of a thousand would open again at every start.
const MOST_WIDGETS: usize = 200;

/// The document that shares the page `page` of `workspace`, or with `None` all
/// of them: what [`crate::data::ferris::NewLayout::layout`] is. An error, for
/// people, when no widget is on them, or they hold more than can be shared.
pub(crate) fn shareable(workspace: &StoredWorkspace, page: Option<usize>) -> Result<Value, String> {
    let grids = workspace
        .pages
        .iter()
        .filter(|saved| page.is_none_or(|page| page == saved.id))
        .map(|saved| cleaned(saved.grid.clone()))
        .filter(|grid| !grid.is_blank())
        .collect::<Vec<_>>();
    if grids.is_empty() {
        return Err(match page {
            Some(_) => "There is no widget on this page to share.",
            None => "There is no widget to share.",
        }
        .to_owned());
    }
    checked(&grids).map_err(|over| format!("This is too much to share: {over}."))?;
    let pages = grids
        .into_iter()
        .enumerate()
        .map(|(index, grid)| StoredPage {
            id: index + 1,
            grid,
        });
    let pages: Vec<_> = pages.collect();
    let document = serde_json::to_value(StoredWorkspace {
        active_page_id: 1,
        next_page_id: pages.len() + 1,
        pages,
        ..StoredWorkspace::default()
    })
    .map_err(|error| error.to_string())?;
    if document.to_string().len() > MOST_BYTES {
        return Err("This is too large to share. Share fewer pages.".to_owned());
    }
    Ok(document)
}

/// Adds the pages of the shared layout `document` to `workspace` as new ones,
/// using the active page when it is empty, and shows the first. An error, for
/// people, with nothing changed, when it is no layout that can be opened.
pub(crate) fn open(workspace: &mut StoredWorkspace, document: &Value) -> Result<(), String> {
    let mut first = None;
    for grid in read(document)? {
        open_page(workspace, grid);
        first.get_or_insert(workspace.active_page_id);
    }
    if let Some(first) = first {
        workspace.active_page_id = first;
    }
    Ok(())
}

/// How many widgets of the shared layout `document` this build does not know:
/// a newer Lattice's. None of one that cannot be read, which [`open`] says.
pub(crate) fn unknown_widgets(document: &Value) -> usize {
    let grids = read(document).unwrap_or_default();
    let tabs = grids
        .iter()
        .flat_map(|grid| grid.layouts.iter().flatten())
        .flat_map(|pane| &pane.tabs);
    let unknown: HashSet<_> = tabs
        .filter(|tab| tab.kind().is_none())
        .map(|tab| tab.widget)
        .collect();
    unknown.len()
}

/// The pages of a shared layout that have a widget, as they may be opened: one
/// at least.
fn read(document: &Value) -> Result<Vec<Grid>, String> {
    const DAMAGED: &str = "This layout is damaged and cannot be opened.";
    match document.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        Some(2..) => return Err("This layout needs a newer Lattice.".to_owned()),
        _ => return Err(DAMAGED.to_owned()),
    }
    let mut stored = StoredWorkspace::deserialize(document).map_err(|_| DAMAGED)?;
    // Before the repair, which would cut it down to what a workspace holds.
    let over = |over: String| format!("This layout is too large to be opened: {over}.");
    counted(stored.pages.iter().map(|page| &page.grid)).map_err(over)?;
    normalize(&mut stored);
    let grids: Vec<_> = stored
        .pages
        .into_iter()
        .map(|page| cleaned(page.grid))
        .filter(|grid| !grid.is_blank())
        .collect();
    if grids.is_empty() {
        return Err("There is no widget in this layout.".to_owned());
    }
    checked(&grids).map_err(over)?;
    Ok(grids)
}

/// Whether `grids` are no more than Ferris takes; what there is too much of,
/// for people, when they are not.
fn checked(grids: &[Grid]) -> Result<(), String> {
    counted(grids.iter())?;
    let mut panes = grids.iter().flat_map(|grid| grid.layouts.iter().flatten());
    if panes.any(|pane| pane.rect.y + pane.rect.h > LAST_ROW) {
        return Err("a page reaches too far down".to_owned());
    }
    Ok(())
}

/// [`checked`] for what is only counted, which holds before a repair too.
fn counted<'a>(grids: impl ExactSizeIterator<Item = &'a Grid>) -> Result<(), String> {
    if grids.len() > MOST_PAGES {
        return Err(format!("it has more than {MOST_PAGES} pages"));
    }
    for layout in grids.flat_map(|grid| &grid.layouts) {
        if layout.len() > MOST_PANES {
            return Err(format!("a page has more than {MOST_PANES} panes"));
        }
        if layout.iter().any(|pane| pane.tabs.len() > MOST_TABS) {
            return Err(format!("a pane has more than {MOST_TABS} tabs"));
        }
        if layout.iter().map(|pane| pane.tabs.len()).sum::<usize>() > MOST_WIDGETS {
            return Err(format!("a page has more than {MOST_WIDGETS} widgets"));
        }
    }
    Ok(())
}

/// `grid` with nothing in it that is somebody's own: each tab titled as its
/// kind is, with the settings that may be shared; no empty pane; and its panes
/// and tabs numbered from one.
fn cleaned(mut grid: Grid) -> Grid {
    for layout in &mut grid.layouts {
        layout.retain(|pane| !pane.tabs.is_empty());
        for tab in layout.iter_mut().flat_map(|pane| &mut pane.tabs) {
            match &mut tab.settings {
                TabWidget::Known(settings) => {
                    settings.kind().title().clone_into(&mut tab.title);
                    if !settings.is_default() {
                        let kept = carried(&settings.to_value(), DEPTH).unwrap_or_default();
                        *settings = WidgetSettings::read(settings.kind(), kept);
                    }
                }
                TabWidget::Unknown { kind, settings } => {
                    *kind = sanitize(kind, KIND_LIMIT);
                    kind.clone_into(&mut tab.title);
                    *settings = None;
                }
            }
        }
    }
    grid.renumber();
    grid
}

/// What of the settings' member `value` may be shared, `depth` levels of it.
fn carried(value: &Value, depth: usize) -> Option<Value> {
    let within = depth.checked_sub(1)?;
    match value {
        Value::String(text) => (!names_a_wallet(text)).then(|| value.clone()),
        Value::Array(items) => {
            let kept = items.iter().filter_map(|item| carried(item, within));
            Some(Value::Array(kept.collect()))
        }
        // An account, by any name.
        Value::Object(members)
            if members.contains_key("venue") && members.contains_key("address") =>
        {
            None
        }
        Value::Object(members) => {
            let market = members.contains_key("exchange") && members.contains_key("requestSymbol");
            let kept = members
                .iter()
                .filter(|(name, _)| !LEFT_OUT.contains(&name.as_str()) && !names_a_wallet(name))
                .filter_map(|(name, member)| {
                    let id = market && member.is_string() && MARKET_IDS.contains(&name.as_str());
                    let kept = if id {
                        Some(member.clone())
                    } else {
                        carried(member, within)
                    };
                    Some((name.clone(), kept?))
                });
            Some(Value::Object(kept.collect()))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Some(value.clone()),
    }
}

/// Whether `text` holds a wallet's address, or names somebody by one (an Ethos
/// userkey: `address:0x…`).
fn names_a_wallet(text: &str) -> bool {
    text.starts_with("address:")
        || text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= ADDRESS_RUN)
}

/// Where the app is on the web, whose links lead to a layout. Relative ones
/// are read as its.
const SITE: &str = "https://www.latticeterminal.com";
const HOSTS: [&str; 2] = ["www.latticeterminal.com", "latticeterminal.com"];
/// The letters and digits a code is made of, and how many: none that is taken
/// for another.
const CODE_LETTERS: &str = "23456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 6;
/// The longest a name in links is.
const SLUG_LIMIT: usize = 48;

/// What somebody asked for by what they pasted, or by the link they came by.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// A `LATTICE1.` code: a whole workspace, which replaces the user's.
    Backup(Box<StoredWorkspace>),
    /// A shared layout, by the id Ferris knows it by: a code in capitals
    /// (`K7QX2M`), or a name in links (`scalping-desk`). One written as both
    /// can be is as it was written (`k7q-x2m`: [`code_in`]).
    Layout(String),
}

impl Asked {
    /// What `text` asks for; an error, for people, when it is nothing of ours.
    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.starts_with("LATTICE1.") {
            return import_code(text).map(|workspace| Self::Backup(Box::new(workspace)));
        }
        let id = if text.contains(['/', '?', ':']) {
            linked(text).ok_or("This is not a link to a Lattice layout.")?
        } else {
            named(text).ok_or(
                "This is not a layout\u{2019}s code or link. A code looks like K7QX2M; a backup \
                 starts with LATTICE1.",
            )?
        };
        Ok(Self::Layout(id))
    }
}

/// The link to the shared layout `id` names, which [`Asked::read`] reads.
pub(crate) fn link_to(id: &str) -> String {
    format!("{SITE}/l/{id}")
}

/// The id in `link`, when it is one to a layout of this site.
fn linked(link: &str) -> Option<String> {
    let url = if link.starts_with(['/', '?']) {
        url::Url::parse(SITE).ok()?.join(link)
    } else if link.contains("://") {
        url::Url::parse(link)
    } else {
        url::Url::parse(&format!("https://{link}"))
    }
    .ok()?;
    let host = url.host_str()?;
    let mut path = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty());
    let (first, second, more) = (path.next(), path.next(), path.next());
    match (url.scheme(), first, second, more) {
        // Its host is what comes first: `lattice://layout/K7QX2M`.
        ("lattice", Some(id), None, None) if host.eq_ignore_ascii_case("layout") => named(id),
        ("http" | "https", ..) if !HOSTS.contains(&host) || url.port().is_some() => None,
        ("http" | "https", Some("l"), Some(id), None) => named(id),
        ("http" | "https", None, None, None) => url
            .query_pairs()
            .find(|(name, _)| name == "layout")
            .and_then(|(_, id)| named(&id)),
        _ => None,
    }
}

/// The id `text` is, in one of the ways people write one down.
fn named(text: &str) -> Option<String> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || is_dash(c));
    // Hyphens are a name's own, so `my-desk` is not the code MYDESK; what has
    // spaces or none of either is no name but a code.
    let slug = text.to_ascii_lowercase();
    let is_slug = !slug.is_empty()
        && slug.len() <= SLUG_LIMIT
        && !slug.contains("--")
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if is_slug && slug.contains('-') {
        return Some(slug);
    }
    code_in(text).or(is_slug.then_some(slug))
}

/// The code `text` is, without the spaces and hyphens in it and in capitals.
/// `k7q-x2m` may be a name in links as well: whoever looks it up asks for that
/// first, and for the code when nothing is called so.
pub(crate) fn code_in(text: &str) -> Option<String> {
    let letters = text.chars().filter(|c| !c.is_whitespace() && !is_dash(*c));
    let mut code = String::with_capacity(CODE_LENGTH);
    for letter in letters.map(|c| c.to_ascii_uppercase()) {
        if code.len() == CODE_LENGTH || !CODE_LETTERS.contains(letter) {
            return None;
        }
        code.push(letter);
    }
    (code.len() == CODE_LENGTH).then_some(code)
}

/// A hyphen, or what a phone makes of one.
fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}')
}

#[cfg(test)]
mod tests;
