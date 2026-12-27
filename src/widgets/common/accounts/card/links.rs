//! The card's `Linked` ([`linked`]): the accounts linked to its wallet's
//! ([`Portfolio::watch_links`]), under a title with `Add all to group`, which
//! follows the wallet, its master and its sub-accounts together. Agents are
//! no part of that: they sign for an account and hold nothing.
//!
//! Its list keeps one height, whatever it holds, so what is under it stays
//! where it is while they arrive; it says while there is nothing in it why.

use std::rc::Rc;

use nsh_core::{overlay::Align, prelude::*};

use super::{LINE_HEIGHT, TITLE_HEIGHT, WalletCard, group_list, menu, title, wallet_button};
use crate::{
    data::{
        Portfolio,
        net::{QueryState, Watch},
        portfolio::{Account, Link, LinkKind, Links},
    },
    format,
    shell::clock::{Clock, format_date},
    theme,
    ui::{self, Tone},
    widgets::common::accounts::{WalletNames, shown},
};

/// How many of them show at once, and how high the list is with that: the
/// last without the line under it, which is the controls'.
const LINES: usize = 4;
const LIST_HEIGHT: f32 = LINES as f32 * LINE_HEIGHT - 1.0;
/// How high the whole part is, with the line over its title.
pub(super) const HEIGHT: f32 = 1.0 + TITLE_HEIGHT + LIST_HEIGHT;
/// The column that says what a linked account is.
const KIND_WIDTH: f32 = 84.0;

/// What the card calls a linked account.
const fn kind(kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Master => "Master",
        LinkKind::SubAccount => "Sub-account",
        LinkKind::Agent => "Agent",
    }
}

/// The accounts `Add all to group` follows: the card's own `account` unless
/// it is an agent, with its master and its sub-accounts.
fn followed(account: &Account, links: &Links) -> Rc<[Account]> {
    let own = (!links.is_agent).then(|| account.clone());
    let linked = links
        .linked
        .iter()
        .filter(|link| link.kind != LinkKind::Agent)
        .map(|link| Account {
            venue: account.venue.clone(),
            address: link.address.clone(),
        });
    own.into_iter().chain(linked).collect()
}

/// What the part says while it lists nothing.
fn said(state: &QueryState<Links>) -> Option<String> {
    match (&state.data, &state.error) {
        (Some(links), _) if !links.linked.is_empty() => None,
        (Some(_), _) => Some("No linked accounts".to_owned()),
        (None, None) => Some("Loading linked accounts…".to_owned()),
        (None, Some(error)) => Some(format!("Could not load linked accounts: {}", error.message)),
    }
}

/// The part for the wallet of `account`; none on an exchange that links no
/// addresses.
pub(super) fn linked(card: WalletCard, portfolio: &Portfolio, account: &Account) -> Option<View> {
    let state = portfolio
        .watch_links(account)
        .map(Watch::release_on_cleanup)
        .ok()?;
    let links = move || state.with(|state| state.data.clone());
    let all = {
        let account = account.clone();
        move || links().map(|links| followed(&account, &links))
    };
    // One alone is what `Add to group` under it adds.
    let several = {
        let all = all.clone();
        computed(move || all().is_some_and(|all| all.len() > 1))
    };

    let open = signal(false);
    let anchor = element_ref();
    let add = ui::button("Add all to group", Tone::Normal)
        .element_ref(&anchor)
        .flex_none()
        .label("Add all to group")
        .test_id("wallet-card-group-all")
        .tooltip(ui::hint(|| {
            "Follows the wallet with its master and its sub-accounts".to_owned()
        }))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(open.get()),
            has_popup: true,
            ..Default::default()
        })
        .style_when(move || !several.get(), |style| style.hidden())
        .style_when(move || open.get(), |style| style.text_color(theme::ACCENT))
        .on_press(move || open.update(|open| *open = !*open));
    let groups = dynamic(move || {
        if !open.get() {
            return None;
        }
        Some(menu(&anchor, Align::End, open, group_list(&all()?)))
    });
    let heading = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_between()
        .pl(px(10.0))
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(title("Linked"))
                .child(
                    // How many, since the list may go on out of sight.
                    text(move || match links() {
                        Some(links) if !links.linked.is_empty() => links.linked.len().to_string(),
                        _ => String::new(),
                    })
                    .text_size(px(10.0))
                    .tabular_nums()
                    .text_color(theme::TEXT_MUTED),
                ),
        )
        .child(add)
        .child(groups);

    let venue = account.venue.clone();
    let list = dynamic(move || {
        if let Some(said) = state.with(said) {
            return Some(
                view()
                    .test_id("wallet-card-unlinked")
                    .px(px(10.0))
                    .py(px(7.0))
                    .text_color(theme::TEXT_MUTED)
                    .role(AccessibilityRole::Text)
                    .child(text(said)),
            );
        }
        let links = links()?;
        let fills = links.linked.len() >= LINES;
        let last = links.linked.len().saturating_sub(1);
        let lines = links.linked.iter().enumerate().map(|(at, link)| {
            let line = line(card, &venue, link).test_id(&format!("wallet-card-link-{at}"));
            if fills && at == last {
                line.border_b(px(0.0))
            } else {
                line
            }
        });
        Some(
            view()
                .test_id("wallet-card-links")
                .w_full()
                .flex_col()
                .role(AccessibilityRole::List)
                .label("Linked accounts")
                .children(lines.collect::<Vec<_>>()),
        )
    });
    Some(
        view()
            .w_full()
            .flex_none()
            .flex_col()
            .border_t_1()
            .border_color(theme::BORDER)
            .child(heading)
            .child(
                scroll()
                    .w_full()
                    .flex_none()
                    .h(px(LIST_HEIGHT))
                    .child(view().w_full().flex_col().child(list)),
            ),
    )
}

/// The line of `link`, an account on `venue`: what it is, what it is called,
/// and what it is worth, or until when it is an agent. A press moves `card`
/// to it.
fn line(card: WalletCard, venue: &str, link: &Link) -> View {
    let names = WalletNames::get();
    let clock = use_context::<Clock>();
    let link = Rc::new(link.clone());
    let called = {
        let link = link.clone();
        move || names.called_or(&link.address, link.name.as_deref())
    };
    let figure = {
        let link = link.clone();
        move || match (link.kind, link.until_ms) {
            (LinkKind::SubAccount, _) => shown(link.value, format::usd),
            (LinkKind::Agent, Some(until)) => {
                let prefs = clock.map(Clock::get).unwrap_or_default();
                #[expect(clippy::cast_possible_truncation)]
                let until = (until / 1000.0) as i64;
                format!("until {}", format_date(until, prefs))
            }
            _ => String::new(),
        }
    };
    let whole = {
        let link = link.clone();
        move || {
            let spelled = names.spelled(&link.address);
            match &link.name {
                Some(name) => format!("{spelled}\nCalled {name} by its master"),
                None => spelled,
            }
        }
    };
    let account = Account {
        venue: venue.to_owned(),
        address: link.address.clone(),
    };
    let (label, reads) = (called.clone(), called.clone());
    let what = kind(link.kind);
    let block = view()
        .h(px(LINE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            text(what)
                .w(px(KIND_WIDTH))
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT_FAINT),
        )
        .child(
            text(move || reads().text)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .tabular_nums()
                .text_color(move || called().color()),
        )
        .child(
            text(figure)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        );
    wallet_button(
        block,
        move || format!("{what} {}", label().text),
        move |_| card.open(account.clone()),
    )
    .tooltip(ui::hint(whole))
}
