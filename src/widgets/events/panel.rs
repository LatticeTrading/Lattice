//! The Events' settings panel, which the pane's gear opens for the active tab;
//! every change is saved in the tab record at once.
//!
//! - View and Importance: what the list is of, and the least that matters;
//! - Notify before a high one, and of new ones;
//! - Link Color: whose markets' coins it follows;
//! - Kinds and Exchanges: what shows. The last exchange cannot be unchecked.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    ID,
    session::EventsSession,
    settings::{BEFORE, EventsSettings, LEAST, LIST},
    view::kind_label,
};
use crate::{
    data::ferris::{VENUES, events::Kind},
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{LogoStyle, choice::choice_row, exchange_logo},
    },
};

/// As wide as the other widgets' panels.
const PANEL_WIDTH: Points = px(340.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";
const NEWS: &str = "Notify of new ones";
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(_session: &Rc<EventsSession>, tab: &TabContext<EventsSettings>) -> Overlay {
    let body = view()
        .test_id(&format!("{ID}-settings"))
        .flex_col()
        .child(
            view()
                .flex_col()
                .py(px(4.0))
                .child(choice_row(tab, &LIST))
                .child(choice_row(tab, &LEAST))
                .child(choice_row(tab, &BEFORE))
                .child(news_row(tab))
                .child(link_row(tab)),
        )
        .child(section("Kinds").children(Kind::ALL.map(|kind| kind_row(tab, kind))))
        .child(section("Exchanges").children(VENUES.iter().map(|venue| venue_row(tab, venue.id))));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Events settings",
        close,
        body,
    )
}

/// A part of the panel under its `name`.
fn section(name: &'static str) -> View {
    view()
        .flex_col()
        .pb(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .label(name)
        .child(
            view()
                .h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Header)
                .child(text(name)),
        )
}

/// "Notify of new ones": its checkbox.
fn news_row(tab: &TabContext<EventsSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let check = ui::check_box(
        NEWS,
        move || saved.with(EventsSettings::news),
        move || {
            let settings = saved.get_untracked();
            let on = !settings.news();
            tab.save(&settings.with_news(on));
        },
    );
    ui::label_edge_row(NEWS).child(check)
}

/// "Link Color": the color whose markets it follows, or none.
fn link_row(tab: &TabContext<EventsSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let select = ui::compact_dropdown(
        || {
            std::iter::once(SelectItem::new(UNLINKED, "None"))
                .chain(
                    LinkColor::ALL
                        .iter()
                        .map(|color| SelectItem::new(color.id(), color.label())),
                )
                .collect()
        },
        move || {
            SharedString::from(
                saved.with(|settings| settings.link().map_or(UNLINKED, LinkColor::id)),
            )
        },
        move || saved.with(|settings| settings.link().map_or("None", LinkColor::label).to_owned()),
        move |id| {
            let color = LinkColor::from_id(id);
            if color.is_some() || id == UNLINKED {
                tab.save(&saved.get_untracked().with_link(color));
            }
        },
        "Link Color",
    );
    ui::label_edge_row("Link Color").child(select)
}

fn kind_row(tab: &TabContext<EventsSettings>, kind: Kind) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    ui::check_row(
        kind_label(kind),
        move || saved.with(|settings| settings.shows_kind(kind)),
        || false,
        move || tab.save(&saved.get_untracked().toggled_kind(kind)),
    )
    .test_id(&format!("{ID}-kind-{}", kind.id()))
}

fn venue_row(tab: &TabContext<EventsSettings>, venue: &'static str) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let toggled = move |settings: &EventsSettings| {
        let offered: Vec<&str> = VENUES.iter().map(|venue| venue.id).collect();
        settings.toggled_venue(venue, &offered)
    };
    ui::icon_check_row(
        exchange_logo(venue, LOGO),
        exchanges::display_name(venue),
        move || saved.with(|settings| settings.shows_venue(venue)),
        move || saved.with(|settings| toggled(settings).is_none()),
        move || {
            if let Some(next) = toggled(&saved.get_untracked()) {
                tab.save(&next);
            }
        },
    )
    .test_id(&format!("{ID}-venue-{venue}"))
}
