//! Integer grid geometry, independent of GPUI. Row height and gaps match lattice-pro.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    data::{WidgetId, ferris::MarketSelection},
    link::LinkColor,
    widgets::{self, WidgetKind, WidgetSettings},
};

pub const GAP: f32 = 8.;
pub const ROW: f32 = 8.;
pub const ROW_STEP: f32 = ROW + GAP;
/// The narrowest a pane is resized to: its header's controls (link, gear,
/// move, close) and, beside them, room for its first tab. The rest of its
/// tabs scroll.
pub const MIN_PANE_WIDTH: f32 = 320.;
/// The fewest and the most rows a pane is resized to.
const PANE_ROWS: (u32, u32) = (6, 4096);

// What a grid holds at most, which nobody comes near by hand: a layout can
// come from a stranger ([`Grid::repair`]).

/// The most panes at one breakpoint: moving one among them stays quick.
const MOST_PANES: usize = 400;
/// The most tabs in the panes of one breakpoint.
const MOST_TABS: usize = 1_000;
/// The lowest row a pane starts at, which that many of the tallest reach.
const LAST_ROW: u32 = MOST_PANES as u32 * PANE_ROWS.1;
/// The largest id a page, a pane or a tab keeps: counting on from it never
/// ends, on a 32-bit platform either.
pub(super) const LAST_ID: usize = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "TabRecord", into = "TabRecord")]
pub struct Tab {
    /// Unique within its page's grid only; the same in every breakpoint.
    pub id: usize,
    pub title: String,
    /// The widget this tab is, which keys its data session. Not saved: a
    /// tab that is loaded, imported or created is a new widget with a fresh
    /// id, whatever page and tab ids it reuses ([`Grid::unify_widgets`]
    /// makes a loaded tab's breakpoint copies share one).
    pub widget: WidgetId,
    /// The widget's kind and settings, the same in every breakpoint's copy.
    /// A tab's kind never changes (another kind would be another widget,
    /// with a new id).
    pub settings: TabWidget,
}

/// What a tab's widget is: one this build knows, with its settings, or one
/// it does not (a newer build's), kept exactly as it was saved so the next
/// save writes it back unchanged. An unknown tab shows as unavailable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabWidget {
    Known(WidgetSettings),
    Unknown {
        /// The saved kind id.
        kind: String,
        /// The saved settings member, if there was one.
        settings: Option<serde_json::Value>,
    },
}

/// What the Protocol TVL's tabs saved as their kind.
const PROTOCOL_TVL: &str = "protocol-tvl";

/// What tabs were called before widgets existed.
const BLANK_TAB_TITLE: &str = "Blank Widget";

impl Tab {
    /// A new tab with `settings`, titled with their kind's name.
    fn new(id: usize, settings: WidgetSettings) -> Self {
        Self {
            id,
            title: settings.kind().title().into(),
            widget: WidgetId::fresh(),
            settings: TabWidget::Known(settings),
        }
    }

    /// Its widget's kind; `None` for a kind this build does not know.
    pub fn kind(&self) -> Option<WidgetKind> {
        match &self.settings {
            TabWidget::Known(settings) => Some(settings.kind()),
            TabWidget::Unknown { .. } => None,
        }
    }
}

/// A tab as it is saved. `kind` is the old app's widget id, left out for
/// a Market Screener, and `settings` is left out while it holds the kind's
/// defaults, so a screener tab saves exactly as it did before kinds and
/// settings existed, and those saves load as screeners. An unknown kind
/// (from a newer build) is kept with its settings as saved
/// ([`TabWidget::Unknown`]) and written back unchanged. A tab of the Protocol
/// TVL, which there was until 0.2.1, is read as the Data Chart of the same.
#[derive(Serialize, Deserialize)]
struct TabRecord {
    id: usize,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<serde_json::Value>,
}

impl From<TabRecord> for Tab {
    fn from(mut record: TabRecord) -> Self {
        if record.kind.as_deref() == Some(PROTOCOL_TVL) {
            let saved = record.settings.take().unwrap_or_default();
            record.settings = Some(widgets::of_protocol_tvl(&saved));
            record.kind = Some(WidgetKind::DataChart.id().to_owned());
        }
        let known = match record.kind.as_deref() {
            None => Some(WidgetKind::UNNAMED),
            Some(id) => WidgetKind::from_id(id),
        };
        let settings = match known {
            Some(kind) => TabWidget::Known(WidgetSettings::read(
                kind,
                record.settings.unwrap_or_default(),
            )),
            None => {
                let kind = record.kind.unwrap_or_default();
                log::warn!(
                    "Lattice: tab {} has unknown widget {kind:?}; kept as unavailable",
                    record.id
                );
                TabWidget::Unknown {
                    kind,
                    settings: record.settings,
                }
            }
        };
        Self {
            id: record.id,
            title: record.title,
            widget: WidgetId::fresh(),
            settings,
        }
    }
}

impl From<Tab> for TabRecord {
    fn from(tab: Tab) -> Self {
        let (kind, settings) = match tab.settings {
            TabWidget::Known(settings) => {
                let kind = settings.kind();
                (
                    (kind != WidgetKind::UNNAMED).then(|| kind.id().to_owned()),
                    (!settings.is_default()).then(|| settings.to_value()),
                )
            }
            TabWidget::Unknown { kind, settings } => (Some(kind), settings),
        };
        Self {
            id: tab.id,
            title: tab.title,
            kind,
            settings,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pane {
    pub id: usize,
    pub rect: Rect,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

impl Pane {
    /// Takes the tab at `index` out. When it was the active one, the tab
    /// that took its place is (the one before it when it was last, none in
    /// a pane left empty).
    fn take_tab(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);
        if self.active_tab == tab.id {
            self.active_tab = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map_or(0, |tab| tab.id);
        }
        tab
    }
}

pub fn breakpoint(width: f32) -> usize {
    [480., 768., 996., 1200.].partition_point(|edge| width >= *edge)
}

pub fn columns(breakpoint: usize) -> u32 {
    [8, 16, 24, 40, 48][breakpoint]
}

pub fn column_step(width: f32, columns: u32) -> f32 {
    ((width + GAP) / columns as f32).max(1.)
}

impl Rect {
    /// The rectangle made to lie within `columns`, with a size a pane can
    /// have; itself, when it does.
    fn within(self, columns: u32) -> Self {
        let w = self.w.clamp(1, columns);
        Self {
            x: self.x.min(columns - w),
            y: self.y.min(LAST_ROW),
            w,
            h: self.h.clamp(PANE_ROWS.0, PANE_ROWS.1),
        }
    }
}

pub fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// Compact in visual order. A resized pane keeps its anchor and pushes colliding
/// neighbours down; there are no overlapping committed panes or pixel drift.
pub fn compact(panes: &mut [Pane], pinned: Option<usize>) {
    let mut order: Vec<_> = (0..panes.len()).collect();
    order.sort_by_key(|&i| {
        (
            Some(panes[i].id) != pinned,
            panes[i].rect.y,
            panes[i].rect.x,
            panes[i].id,
        )
    });
    let mut placed: Vec<Rect> = Vec::new();
    for i in order {
        let mut rect = panes[i].rect;
        if Some(panes[i].id) != pinned {
            rect.y = 0;
        }
        while let Some(bottom) = placed
            .iter()
            .filter(|other| overlaps(rect, **other))
            .map(|other| other.y + other.h)
            .max()
        {
            rect.y = bottom;
        }
        panes[i].rect = rect;
        placed.push(rect);
    }
}

pub fn moved(rect: Rect, dx: f32, dy: f32, width: f32, cols: u32) -> Rect {
    let step = column_step(width, cols);
    Rect {
        x: (rect.x as f32 + dx / step)
            .round()
            .clamp(0., (cols - rect.w) as f32) as u32,
        y: (rect.y as f32 + dy / ROW_STEP).round().max(0.) as u32,
        ..rect
    }
}

pub fn resized(rect: Rect, dx: f32, dy: f32, width: f32, cols: u32) -> Rect {
    // Never wider than the columns right of it, at the narrowest breakpoint.
    let min_w = ((MIN_PANE_WIDTH + GAP) / column_step(width, cols)).ceil() as u32;
    Rect {
        w: (rect.w as f32 + dx / column_step(width, cols))
            .round()
            .clamp(min_w.min(cols - rect.x) as f32, (cols - rect.x) as f32) as u32,
        h: (rect.h as f32 + dy / ROW_STEP)
            .round()
            .clamp(PANE_ROWS.0 as f32, PANE_ROWS.1 as f32) as u32,
        ..rect
    }
}

/// Apply one drag from a stable snapshot. Rebuilding from the snapshot keeps
/// pointer samples from compounding rounding or collision movement.
pub fn dragged(
    before: &[Pane],
    pane_id: usize,
    dx: f32,
    dy: f32,
    width: f32,
    breakpoint: usize,
    resize: bool,
) -> Vec<Pane> {
    let cols = columns(breakpoint);
    let mut layout = before.to_vec();
    let Some(pane) = layout.iter_mut().find(|pane| pane.id == pane_id) else {
        return layout;
    };
    let rect = if resize {
        resized(pane.rect, dx, dy, width, cols)
    } else {
        moved(pane.rect, dx, dy, width, cols)
    };
    // A click, sub-cell movement, or a return to the starting cell must
    // restore the exact snapshot, not compact otherwise untouched panes.
    if rect == pane.rect {
        return layout;
    }
    pane.rect = rect;
    compact(&mut layout, Some(pane_id));
    layout
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub layouts: [Vec<Pane>; 5],
    next_id: usize,
    next_tab_id: usize,
}

impl Grid {
    /// Makes a grid read from outside the app (a saved workspace, a code, a
    /// stranger's layout) one that every operation here holds on: a grid the
    /// app made stays as it is. Every pane lies within its breakpoint's
    /// columns with a size to it, over no other; every pane and tab has an id
    /// of its own, the same at every breakpoint, that can be counted on from;
    /// the active tab is one of its pane's; and there are no more of them than
    /// can be shown.
    pub fn repair(&mut self) {
        for layout in &mut self.layouts {
            layout.truncate(MOST_PANES);
            let mut room = MOST_TABS;
            for pane in layout {
                pane.tabs.truncate(room);
                room -= pane.tabs.len();
            }
        }
        self.part_ids();
        self.repair_counters();
        for (breakpoint, layout) in self.layouts.iter_mut().enumerate() {
            let columns = columns(breakpoint);
            let mut moved = false;
            for pane in layout.iter_mut() {
                let held = pane.rect.within(columns);
                moved |= held != pane.rect;
                pane.rect = held;
            }
            let covered = |(at, pane): (usize, &Pane)| {
                layout[..at]
                    .iter()
                    .any(|other| overlaps(pane.rect, other.rect))
            };
            if moved || layout.iter().enumerate().any(covered) {
                compact(layout, None);
            }
        }
    }

    /// Gives a pane whose id another of its breakpoint has, or is past
    /// [`LAST_ID`], one of its own, and a tab whose id another of the grid has
    /// the same way; each gets the one its copies at the other breakpoints
    /// get. A pane's active tab is then one of its tabs.
    fn part_ids(&mut self) {
        let kept = |ids: &mut dyn Iterator<Item = usize>, last: usize| {
            ids.chain([last])
                .filter(|id| *id <= LAST_ID)
                .max()
                .unwrap_or(0)
        };
        let panes = || self.layouts.iter().flatten();
        let mut last_pane = kept(&mut panes().map(|pane| pane.id), self.next_id);
        let mut last_tab = kept(
            &mut panes().flat_map(|pane| pane.tabs.iter().map(|tab| tab.id)),
            self.next_tab_id,
        );
        (self.next_id, self.next_tab_id) = (last_pane, last_tab);

        // What an id that cannot stay becomes, by the id and which of those
        // that have it: a tab's by its pane too.
        let mut new_panes = HashMap::new();
        let mut new_tabs = HashMap::new();
        // The pane each tab id is of.
        let mut owners = HashMap::new();
        for layout in &mut self.layouts {
            let mut panes = HashMap::new();
            for pane in layout {
                let nth = self::nth(&mut panes, pane.id);
                if nth > 0 || pane.id > LAST_ID {
                    pane.id = *new_panes.entry((pane.id, nth)).or_insert_with(|| {
                        last_pane += 1;
                        last_pane
                    });
                }
                let mut tabs = HashMap::new();
                let mut active = None;
                for tab in &mut pane.tabs {
                    let was = tab.id;
                    let nth = self::nth(&mut tabs, was);
                    let own = nth == 0
                        && was <= LAST_ID
                        && *owners.entry(was).or_insert(pane.id) == pane.id;
                    if !own {
                        tab.id = *new_tabs.entry((pane.id, was, nth)).or_insert_with(|| {
                            last_tab += 1;
                            last_tab
                        });
                    }
                    if nth == 0 && was == pane.active_tab {
                        active = Some(tab.id);
                    }
                }
                let first = pane.tabs.first().map(|tab| tab.id);
                pane.active_tab = active.or(first).unwrap_or(0);
            }
        }
    }

    /// Numbers its panes and its tabs from one, as if they were added in the
    /// order they are in: a grid that says nothing of what was in it before.
    pub fn renumber(&mut self) {
        let (mut panes, mut tabs) = (HashMap::new(), HashMap::new());
        for pane in self.layouts.iter_mut().flatten() {
            let next = panes.len() + 1;
            pane.id = *panes.entry(pane.id).or_insert(next);
            for tab in &mut pane.tabs {
                let next = tabs.len() + 1;
                tab.id = *tabs.entry(tab.id).or_insert(next);
            }
            pane.active_tab = tabs.get(&pane.active_tab).copied().unwrap_or(0);
        }
        (self.next_id, self.next_tab_id) = (panes.len(), tabs.len());
    }

    /// Whether it has no pane at any breakpoint.
    pub fn is_blank(&self) -> bool {
        self.layouts.iter().all(Vec::is_empty)
    }

    /// Repair counters after loading a workspace written by an older build.
    /// Layout contents remain authoritative; IDs are only advanced, never
    /// regenerated, so saved tabs keep their identity.
    pub fn repair_counters(&mut self) {
        self.next_id = self
            .layouts
            .iter()
            .flat_map(|layout| layout.iter().map(|pane| pane.id))
            .max()
            .unwrap_or(0)
            .max(self.next_id);
        self.next_tab_id = self
            .layouts
            .iter()
            .flat_map(|layout| {
                layout
                    .iter()
                    .flat_map(|pane| pane.tabs.iter().map(|tab| tab.id))
            })
            .max()
            .unwrap_or(0)
            .max(self.next_tab_id);
    }

    /// Tabs saved before widgets existed were blank widgets; they are
    /// Market Screeners now, and say so.
    pub fn retitle_blank_tabs(&mut self) {
        for tab in self
            .layouts
            .iter_mut()
            .flatten()
            .flat_map(|pane| &mut pane.tabs)
        {
            if tab.title == BLANK_TAB_TITLE {
                WidgetKind::UNNAMED.title().clone_into(&mut tab.title);
            }
        }
    }

    /// Gives each tab one widget id and one kind and set of settings in
    /// every breakpoint's copy of it. A deserialized tab's copies each got
    /// a fresh id; the first copy's id and settings are kept for all of
    /// them (the settings differ only in a save edited by hand). A tab is known
    /// by its pane and tab ids, as the tab operations find it.
    pub fn unify_widgets(&mut self) {
        let mut first: HashMap<(usize, usize), (WidgetId, TabWidget)> = HashMap::new();
        for pane in self.layouts.iter_mut().flatten() {
            let pane_id = pane.id;
            for tab in &mut pane.tabs {
                let (widget, settings) = first
                    .entry((pane_id, tab.id))
                    .or_insert_with(|| (tab.widget, tab.settings.clone()));
                tab.widget = *widget;
                if tab.settings != *settings {
                    tab.settings = settings.clone();
                }
            }
        }
    }

    /// Saves `settings` in every copy of `widget`'s tab; false when no tab
    /// of this grid is that widget, or it is of another kind.
    pub fn set_settings(&mut self, widget: WidgetId, settings: &WidgetSettings) -> bool {
        let mut found = false;
        for tab in self
            .layouts
            .iter_mut()
            .flatten()
            .flat_map(|pane| &mut pane.tabs)
            .filter(|tab| tab.widget == widget && tab.kind() == Some(settings.kind()))
        {
            tab.settings = TabWidget::Known(settings.clone());
            found = true;
        }
        found
    }

    /// Links `widget`'s tab to `color` (or to none) in every copy of it;
    /// false when no tab of this grid is that widget, or its widget cannot
    /// be linked.
    pub fn set_link(&mut self, widget: WidgetId, color: Option<LinkColor>) -> bool {
        let mut found = false;
        for tab in self.tabs_mut().filter(|tab| tab.widget == widget) {
            if let TabWidget::Known(settings) = &tab.settings
                && let Some(linked) = settings.with_link(color)
            {
                tab.settings = TabWidget::Known(linked);
                found = true;
            }
        }
        found
    }

    /// Shows `market` on every widget of this grid linked to `color` that
    /// takes one (in every copy of its tab) but `except`, adding each to
    /// `sent`.
    pub fn link_market(
        &mut self,
        color: LinkColor,
        market: &MarketSelection,
        except: Option<WidgetId>,
        sent: &mut HashSet<WidgetId>,
    ) {
        for tab in self.tabs_mut().filter(|tab| Some(tab.widget) != except) {
            if let TabWidget::Known(settings) = &tab.settings
                && settings.link() == Some(Some(color))
                && let Some(showing) = settings.with_market(market)
            {
                tab.settings = TabWidget::Known(showing);
                sent.insert(tab.widget);
            }
        }
    }

    /// Adds each widget of this grid that takes a market sent to its link
    /// color to `links`, with the color it is linked to.
    pub fn links(&self, links: &mut HashMap<WidgetId, Option<LinkColor>>) {
        for tab in self.layouts.iter().flatten().flat_map(|pane| &pane.tabs) {
            if let TabWidget::Known(settings) = &tab.settings
                && settings.takes_market()
                && let Some(link) = settings.link()
            {
                links.insert(tab.widget, link);
            }
        }
    }

    /// Every copy of every tab.
    fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.layouts
            .iter_mut()
            .flatten()
            .flat_map(|pane| &mut pane.tabs)
    }

    /// [`Self::spawn_with`] a `kind`'s default settings.
    #[cfg(test)]
    pub fn spawn(&mut self, kind: WidgetKind) -> usize {
        self.spawn_with(WidgetSettings::new(kind))
    }

    /// Adds a pane holding one tab with `settings`, below every other pane.
    pub fn spawn_with(&mut self, settings: WidgetSettings) -> usize {
        self.next_id += 1;
        let id = self.next_id;
        self.next_tab_id += 1;
        let tab = Tab::new(self.next_tab_id, settings);
        for (bp, layout) in self.layouts.iter_mut().enumerate() {
            let y = layout
                .iter()
                .map(|pane| pane.rect.y + pane.rect.h)
                .max()
                .unwrap_or(0);
            layout.push(Pane {
                id,
                rect: Rect {
                    x: 0,
                    y,
                    w: 24.min(columns(bp)),
                    h: 30,
                },
                tabs: vec![tab.clone()],
                active_tab: tab.id,
            });
        }
        id
    }

    pub fn remove_pane(&mut self, pane_id: usize) {
        for layout in &mut self.layouts {
            layout.retain(|pane| pane.id != pane_id);
        }
    }

    /// Adds a tab of `kind` to the pane and makes it the active one.
    pub fn add_tab(&mut self, pane_id: usize, kind: WidgetKind) {
        self.next_tab_id += 1;
        let tab = Tab::new(self.next_tab_id, WidgetSettings::new(kind));
        for layout in &mut self.layouts {
            if let Some(pane) = layout.iter_mut().find(|pane| pane.id == pane_id) {
                pane.tabs.push(tab.clone());
                pane.active_tab = tab.id;
            }
        }
    }

    pub fn activate_tab(&mut self, pane_id: usize, tab_id: usize) {
        for layout in &mut self.layouts {
            if let Some(pane) = layout.iter_mut().find(|pane| pane.id == pane_id)
                && pane.tabs.iter().any(|tab| tab.id == tab_id)
            {
                pane.active_tab = tab_id;
            }
        }
    }

    pub fn close_tab(&mut self, pane_id: usize, tab_id: usize) {
        for layout in &mut self.layouts {
            if let Some(pane) = layout.iter_mut().find(|pane| pane.id == pane_id) {
                let Some(index) = pane.tabs.iter().position(|tab| tab.id == tab_id) else {
                    continue;
                };
                pane.take_tab(index);
            }
        }
    }

    /// Moves a tab to a gap among pane `to`'s tabs, in every breakpoint;
    /// `gap` counts the tabs before it there, the moved tab included while
    /// it is still one of them (past the last tab is after it). Within its
    /// pane the tab changes place and the pane keeps its active tab. In
    /// another pane it becomes the active tab, and the pane it left shows
    /// the tab that took its place; a pane left without tabs stays, empty.
    /// The tab keeps its id, its widget and its settings.
    ///
    /// False, with nothing changed, when the tab is already there, or a
    /// breakpoint lacks the tab or either pane (moved in the others only,
    /// the tab would be in two panes).
    pub fn move_tab(&mut self, from: usize, tab_id: usize, to: usize, gap: usize) -> bool {
        let place = |layout: &[Pane]| {
            let source = layout.iter().position(|pane| pane.id == from)?;
            let index = layout[source]
                .tabs
                .iter()
                .position(|tab| tab.id == tab_id)?;
            let target = layout.iter().position(|pane| pane.id == to)?;
            Some((source, index, target))
        };
        let Some(places) = self
            .layouts
            .iter()
            .map(|layout| place(layout))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let mut moved = false;
        for (layout, (source, index, target)) in self.layouts.iter_mut().zip(places) {
            let gap = gap.min(layout[target].tabs.len());
            if source == target {
                // The gaps either side of the tab are where it is.
                let to = gap - usize::from(index < gap);
                if to == index {
                    continue;
                }
                let tabs = &mut layout[source].tabs;
                let tab = tabs.remove(index);
                tabs.insert(to, tab);
            } else {
                let tab = layout[source].take_tab(index);
                let pane = &mut layout[target];
                pane.active_tab = tab.id;
                pane.tabs.insert(gap, tab);
            }
            moved = true;
        }
        moved
    }
}

/// How many times `id` was seen before, seeing it once more.
fn nth(seen: &mut HashMap<usize, usize>, id: usize) -> usize {
    let times = seen.entry(id).or_default();
    *times += 1;
    *times - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responsive_spawn_is_bounded_and_unique() {
        let mut grid = Grid::default();
        for id in 1..=100 {
            assert_eq!(grid.spawn(WidgetKind::MarketScreener), id);
        }
        for (bp, layout) in grid.layouts.iter().enumerate() {
            for (index, pane) in layout.iter().enumerate() {
                assert!(pane.rect.x + pane.rect.w <= columns(bp));
                assert!(
                    layout[..index]
                        .iter()
                        .all(|other| !overlaps(pane.rect, other.rect))
                );
            }
        }
        for (width, expected) in [(479., 0), (480., 1), (768., 2), (996., 3), (1200., 4)] {
            assert_eq!(breakpoint(width), expected);
        }
    }

    #[test]
    fn move_snaps_and_stays_inside_columns() {
        let rect = Rect {
            x: 8,
            y: 4,
            w: 16,
            h: 20,
        };
        assert_eq!(moved(rect, 10000., -10000., 1264., 48).x, 32);
        assert_eq!(moved(rect, 10000., -10000., 1264., 48).y, 0);
        assert_eq!(moved(rect, 1., 1., 1264., 48), rect);
    }

    #[test]
    fn remove_pane_removes_it_from_every_breakpoint() {
        let mut grid = Grid::default();
        let pane_id = grid.spawn(WidgetKind::MarketScreener);
        grid.spawn(WidgetKind::MarketScreener);
        grid.remove_pane(pane_id);
        assert!(
            grid.layouts
                .iter()
                .all(|layout| layout.iter().all(|pane| pane.id != pane_id))
        );
        assert!(grid.layouts.iter().all(|layout| layout.len() == 1));
    }

    #[test]
    fn tabs_add_activate_and_close_without_removing_the_pane() {
        let mut grid = Grid::default();
        let pane_id = grid.spawn(WidgetKind::MarketScreener);
        let first_tab = grid.layouts[4][0].active_tab;
        grid.add_tab(pane_id, WidgetKind::MarketScreener);
        let second_tab = grid.layouts[4][0].active_tab;
        assert_ne!(first_tab, second_tab);
        assert_eq!(grid.layouts[4][0].tabs.len(), 2);
        grid.activate_tab(pane_id, first_tab);
        assert_eq!(grid.layouts[4][0].active_tab, first_tab);
        grid.close_tab(pane_id, first_tab);
        assert_eq!(grid.layouts[4][0].tabs.len(), 1);
        assert_eq!(grid.layouts[4][0].active_tab, second_tab);
        grid.close_tab(pane_id, second_tab);
        assert!(grid.layouts[4][0].tabs.is_empty());
        assert_eq!(grid.layouts[4][0].active_tab, 0);
    }

    /// The tab ids of a pane, in order, in one breakpoint.
    fn tab_ids(grid: &Grid, breakpoint: usize, pane_id: usize) -> Vec<usize> {
        let pane = grid.layouts[breakpoint]
            .iter()
            .find(|pane| pane.id == pane_id)
            .unwrap();
        pane.tabs.iter().map(|tab| tab.id).collect()
    }

    /// A pane's active tab in one breakpoint.
    fn active(grid: &Grid, breakpoint: usize, pane_id: usize) -> usize {
        let pane = grid.layouts[breakpoint]
            .iter()
            .find(|pane| pane.id == pane_id)
            .unwrap();
        pane.active_tab
    }

    #[test]
    fn a_tab_moves_among_its_panes_tabs_and_into_another_pane() {
        let mut grid = Grid::default();
        let a = grid.spawn(WidgetKind::MarketScreener);
        grid.add_tab(a, WidgetKind::Chart);
        grid.add_tab(a, WidgetKind::MarketScreener);
        let b = grid.spawn(WidgetKind::Chart);
        let [one, two, three] = tab_ids(&grid, 4, a)[..] else {
            panic!("three tabs");
        };
        let four = tab_ids(&grid, 4, b)[0];
        grid.activate_tab(a, two);

        // Within its pane a tab changes place, between the gaps counted
        // with it still there, and the active tab stays.
        let original = grid.clone();
        assert!(grid.move_tab(a, one, a, 3));
        assert_eq!(tab_ids(&grid, 4, a), [two, three, one]);
        assert!(grid.move_tab(a, one, a, 0));
        assert_eq!(grid, original);
        assert!(grid.move_tab(a, three, a, 1));
        assert_eq!(tab_ids(&grid, 4, a), [one, three, two]);
        assert_eq!(active(&grid, 4, a), two);
        // The gaps either side of it, a missing tab and a missing pane
        // change nothing.
        let unchanged = grid.clone();
        for (from, tab, to, gap) in [
            (a, three, a, 1),
            (a, three, a, 2),
            (a, 99, b, 0),
            (99, one, b, 0),
            (a, one, 99, 0),
            (b, one, a, 0),
        ] {
            assert!(
                !grid.move_tab(from, tab, to, gap),
                "{from} {tab} {to} {gap}"
            );
            assert_eq!(grid, unchanged);
        }
        grid = original;

        // Into another pane it goes to the gap, as the same tab, and is the
        // active one there; the pane it left shows the tab that took its
        // place. Every breakpoint moves alike.
        let widget = grid.layouts[4][0].tabs[1].clone();
        assert!(grid.move_tab(a, two, b, 0));
        for breakpoint in 0..5 {
            assert_eq!(tab_ids(&grid, breakpoint, a), [one, three]);
            assert_eq!(tab_ids(&grid, breakpoint, b), [two, four]);
            assert_eq!(active(&grid, breakpoint, a), three);
            assert_eq!(active(&grid, breakpoint, b), two);
            assert_eq!(grid.layouts[breakpoint][1].tabs[0], widget);
        }
        // An inactive tab leaves its pane's active tab alone; a gap past
        // the tabs is after the last.
        assert!(grid.move_tab(a, one, b, 99));
        assert_eq!(tab_ids(&grid, 4, b), [two, four, one]);
        assert_eq!(active(&grid, 4, a), three);
        assert_eq!(active(&grid, 4, b), one);
        // The last tab leaves its pane empty, and comes back.
        assert!(grid.move_tab(a, three, b, 1));
        assert!(tab_ids(&grid, 4, a).is_empty());
        assert_eq!(active(&grid, 4, a), 0);
        assert_eq!(grid.layouts[4].len(), 2);
        assert!(grid.move_tab(b, three, a, 0));
        assert_eq!(tab_ids(&grid, 4, a), [three]);
        assert_eq!(active(&grid, 4, a), three);
        // The active last tab hands over to the one before it.
        assert!(grid.move_tab(b, one, a, 0));
        assert_eq!(active(&grid, 4, b), four);

        // A breakpoint without the destination refuses the move in all.
        grid.layouts[0].retain(|pane| pane.id != a);
        let uneven = grid.clone();
        assert!(!grid.move_tab(b, two, a, 0));
        assert_eq!(grid, uneven);
    }

    #[test]
    fn drag_rebuilds_from_snapshot_and_compacts_neighbours() {
        let mut grid = Grid::default();
        let first = grid.spawn(WidgetKind::MarketScreener);
        grid.spawn(WidgetKind::MarketScreener);
        let before = grid.layouts[4].clone();
        let moved_once = dragged(&before, first, 1000.0, 32.0, 1264.0, 4, false);
        let moved_again = dragged(&before, first, 1000.0, 32.0, 1264.0, 4, false);
        assert_eq!(moved_once, moved_again);
        assert_eq!(moved_once[0].rect.x, 24);
        assert_eq!(moved_once[0].rect.y, 2);
        assert_eq!(moved_once[1].rect.y, 0);
    }

    #[test]
    fn resize_snaps_clamps_and_compacts_neighbours() {
        let mut grid = Grid::default();
        grid.spawn(WidgetKind::MarketScreener);
        grid.spawn(WidgetKind::MarketScreener);
        let layout = &mut grid.layouts[4];
        let original = layout[0].rect;
        layout[0].rect = resized(original, 10000., 32., 1264., 48);
        assert_eq!(layout[0].rect.w, 48);
        assert_eq!(layout[0].rect.h, 32);
        compact(layout, Some(1));
        assert_eq!(layout[1].rect.y, 32);
        layout[0].rect = resized(original, -10000., -10000., 1264., 48);
        // The narrowest pane: the columns that make `MIN_PANE_WIDTH`.
        assert_eq!(layout[0].rect.w, 13);
        assert!(13. * column_step(1264., 48) - GAP >= MIN_PANE_WIDTH);
        assert!(12. * column_step(1264., 48) - GAP < MIN_PANE_WIDTH);
        assert_eq!(layout[0].rect.h, 6);
        // Narrower than that only where the window is: every column left.
        assert_eq!(resized(original, -10000., 0., 240., 8).w, 8);
        compact(layout, Some(1));
        assert_eq!(layout[1].rect.y, 6);
        assert_eq!(resized(original, 1., 1., 1264., 48), original);
    }

    #[test]
    fn compaction_preserves_side_by_side_tiles() {
        let mut panes = [
            Pane {
                id: 1,
                rect: Rect {
                    x: 0,
                    y: 10,
                    w: 24,
                    h: 30,
                },
                tabs: vec![],
                active_tab: 0,
            },
            Pane {
                id: 2,
                rect: Rect {
                    x: 24,
                    y: 20,
                    w: 24,
                    h: 30,
                },
                tabs: vec![],
                active_tab: 0,
            },
        ];
        compact(&mut panes, None);
        assert_eq!(panes[0].rect.y, 0);
        assert_eq!(panes[1].rect.y, 0);
        assert!(!overlaps(panes[0].rect, panes[1].rect));
    }
}
