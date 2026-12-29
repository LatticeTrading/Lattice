//! Layouts that go to others and come from them.
//!
//! - [`shareable`] is what leaves the device: one page or all of them, with
//!   every setting of their widgets but one ([`LEFT_OUT`]). [`Along`] is what of
//!   it people may want to know before it goes.
//! - [`Asked::read`] is what somebody meant by what they pasted: a backup code,
//!   or a shared layout by its code, its name in links or its link.
//! - [`open`] puts a shared layout in the workspace as pages of its own. It
//!   replaces nothing.
//!
//! A document from Ferris was written by a stranger, and is taken for nothing
//! but that: it goes through the same repair as a pasted code
//! ([`super::normalize`]) and through the same cleaning as one that leaves, so
//! no layout turns off the Trade Panel's question, whatever the server sent. One
//! past what Ferris takes ([`checked`], [`MOST_SENT`]) is not opened at all. How
//! much of a list a widget takes from its settings (accounts, alerts, drawings)
//! is its settings' own to say, where they are read.

use std::collections::{BTreeSet, HashSet};

use serde::Deserialize as _;
use serde_json::{Value, value::RawValue};

use super::{
    grid::{Grid, TabWidget},
    import_code, normalize, open_page,
};
use crate::{
    data::{net::sanitize, portfolio::Account},
    storage::{StoredPage, StoredWorkspace},
    widgets::WidgetSettings,
};

/// The one member no widget's settings are shared with, whichever widget saved
/// it: that the Trade Panel sends an order at the first press. Whoever opens a
/// stranger's layout is asked first.
const LEFT_OUT: &str = "confirmOrders";
/// The longest the kind of a widget this build does not know is kept.
const KIND_LIMIT: usize = 64;

// What Ferris takes at most.
const MOST_PAGES: usize = 10;
const MOST_PANES: usize = 60;
const MOST_TABS: usize = 20;
const LAST_ROW: u32 = 5_000;
/// What Ferris takes, and less than that of a layout: the name, the description
/// and the signature are in it too.
const MOST_SENT: usize = 256 * 1024;
const MOST_BYTES: usize = 250 * 1024;
/// The most widgets of a page, fewer than Ferris takes: each is made as the
/// page opens, and a page of a thousand would open again at every start.
const MOST_WIDGETS: usize = 200;

/// The document that shares the page `page` of `workspace`, or with `None` all
/// of them, as the very text that is sent ([`crate::data::ferris::NewLayout`]):
/// a wallet signs that text and no other. An error, for people, when no widget is
/// on them, or they hold more than can be shared.
pub(crate) fn shareable(
    workspace: &StoredWorkspace,
    page: Option<usize>,
) -> Result<Box<RawValue>, String> {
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
    let document = serde_json::value::to_raw_value(&StoredWorkspace {
        active_page_id: 1,
        next_page_id: pages.len() + 1,
        pages,
        ..StoredWorkspace::default()
    })
    .map_err(|error| error.to_string())?;
    if document.get().len() > MOST_BYTES {
        return Err("This is too large to share. Share fewer pages.".to_owned());
    }
    Ok(document)
}

/// What goes along with the pages [`shareable`] shares, as far as it is not only
/// the layout's: whose accounts it shows, and what does not go.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Along {
    /// The addresses its widgets watch, each once, in lower case.
    pub wallets: BTreeSet<String>,
    /// Whether a Trade Panel sends orders without asking, which stays behind.
    pub unasked: bool,
}

impl Along {
    /// What goes along with the page `page` of `workspace`, or with `None` with
    /// all of them.
    pub fn of(workspace: &StoredWorkspace, page: Option<usize>) -> Self {
        let mut along = Self::default();
        let pages = workspace.pages.iter();
        let tabs = pages
            .filter(|saved| page.is_none_or(|page| page == saved.id))
            .flat_map(|saved| saved.grid.layouts.iter().flatten())
            .flat_map(|pane| &pane.tabs);
        for tab in tabs {
            match &tab.settings {
                TabWidget::Known(settings) if !settings.is_default() => {
                    along.add(&settings.to_value());
                }
                TabWidget::Unknown {
                    settings: Some(settings),
                    ..
                } => along.add(settings),
                TabWidget::Known(_) | TabWidget::Unknown { .. } => {}
            }
        }
        along
    }

    /// Adds what is in `settings`, whatever the members are called.
    fn add(&mut self, settings: &Value) {
        match settings {
            Value::Array(items) => items.iter().for_each(|item| self.add(item)),
            Value::Object(members) => {
                if let Some(account) = Account::from_value(settings) {
                    self.wallets.insert(account.address.to_ascii_lowercase());
                }
                self.unasked |= members.get(LEFT_OUT) == Some(&Value::Bool(false));
                members.values().for_each(|member| self.add(member));
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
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
    if document.to_string().len() > MOST_SENT {
        return Err("This layout is too large to be opened.".to_owned());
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

/// `grid` as it goes to others and comes from them: each tab titled as its kind
/// is, with its settings but [`LEFT_OUT`]; no empty pane; and its panes and tabs
/// numbered from one.
fn cleaned(mut grid: Grid) -> Grid {
    for layout in &mut grid.layouts {
        layout.retain(|pane| !pane.tabs.is_empty());
        for tab in layout.iter_mut().flat_map(|pane| &mut pane.tabs) {
            match &mut tab.settings {
                TabWidget::Known(settings) => {
                    settings.kind().title().clone_into(&mut tab.title);
                    let mut kept = settings.to_value();
                    if strip(&mut kept) {
                        *settings = WidgetSettings::read(settings.kind(), kept);
                    }
                }
                TabWidget::Unknown { kind, settings } => {
                    *kind = sanitize(kind, KIND_LIMIT);
                    kind.clone_into(&mut tab.title);
                    if let Some(settings) = settings {
                        strip(settings);
                    }
                }
            }
        }
    }
    grid.renumber();
    grid
}

/// Takes [`LEFT_OUT`] out of `settings`, however deep it is in them; whether it
/// was there. What is read or saved as JSON is 128 levels deep at most.
fn strip(settings: &mut Value) -> bool {
    match settings {
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |found, item| strip(item) | found),
        Value::Object(members) => {
            let found = members.remove(LEFT_OUT).is_some();
            members
                .values_mut()
                .fold(found, |found, member| strip(member) | found)
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    }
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
