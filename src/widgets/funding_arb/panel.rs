//! The Funding Arb Finder's settings panel, laid out as the other widgets'
//! (`ui::settings_panel`, a row per setting: its name on the left, its
//! control on the right). The pane's gear opens it for the active tab;
//! every change is saved in the tab record at once.
//!
//! - Link Color: none or one of the five link colors, the same choice as
//!   the pane header's link button ([`crate::link`]).
//! - Pairs: two perpetuals, spot against a perpetual, or both.
//! - Rank by: what is left after costs, or what the pairs paid over 7 or 30
//!   days; and whether the columns of the latter show.
//! - Fees: each exchange's own, or a total of the user's own; that total is
//!   then the row under it, Fee (bps), what opening and closing both legs
//!   costs.
//! - Size: what each leg is opened with, which its slippage is measured for.
//! - Hold (days): how long a pair is held, which its cost is spread over.
//! - Minimum volume: the least a leg trades a day.
//! - Largest price gap (bps): how far apart a pair's mark prices may be.
//! - Assets: the base assets shown, apart by commas; empty is every asset.
//! - Exchanges: a row per exchange that serves funding for all its
//!   perpetuals, checked while a leg can be on it; then the exchanges that
//!   serve none, which can never be one, and those that say nothing of what
//!   their perpetuals trade, which a minimum volume leaves out.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::{Checked, prelude::*};

use super::{
    calc::Window,
    session::Arb,
    settings::{
        FEE_BPS, FEES, FundingArbSettings, GAP_BPS, HOLD_DAYS, MIN_VOLUME, OWN_FEE_BPS, PAIRS,
        RANK_BY, SIZE,
    },
};
use crate::{
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{LogoStyle, choice::choice_row, exchange_logo, number_field},
    },
};

/// The settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";
/// How an exchange's row draws its logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(arb: &Rc<Arb>, tab: TabContext<FundingArbSettings>) -> Overlay {
    let body = view()
        .test_id("funding-arb-settings")
        .flex_col()
        .py(px(4.0))
        .child(link_row(tab.clone()))
        .child(choice_row(&tab, &PAIRS))
        .child(choice_row(&tab, &RANK_BY))
        .child(paid_row(tab.clone(), "Show Paid 7D", Window::Week))
        .child(paid_row(tab.clone(), "Show Paid 30D", Window::Month))
        .child(choice_row(&tab, &FEES))
        .child(fee_row(tab.clone()))
        .child(choice_row(&tab, &SIZE))
        .child(hold_row(tab.clone()))
        .child(choice_row(&tab, &MIN_VOLUME))
        .child(gap_row(tab.clone()))
        .child(assets_row(tab.clone()))
        .child(venues(arb, tab.clone()));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Funding Arb Finder settings",
        close,
        body,
    )
}

/// "Link Color": the link color the widget is linked to, or none.
fn link_row(tab: TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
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

/// `name`: whether the column of what pairs paid over `window` shows.
fn paid_row(tab: TabContext<FundingArbSettings>, name: &'static str, window: Window) -> View {
    let saved = tab.settings;
    let check = ui::check_box(
        name,
        move || saved.with(|settings| settings.shows_paid(window)),
        move || {
            let settings = saved.get_untracked();
            let on = !settings.shows_paid(window);
            tab.save(&settings.with_paid(window, on));
        },
    );
    ui::label_edge_row(name).child(check)
}

/// "Fee (bps)": the user's own total for opening and closing both legs, in
/// basis points of the position; hidden while the fees are the exchanges'.
fn fee_row(tab: TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || {
            saved
                .with(FundingArbSettings::own_fee_bps)
                .unwrap_or(OWN_FEE_BPS)
        },
        FEE_BPS,
        1,
        move |next| tab.save(&saved.get_untracked().with_own_fee_bps(next)),
    )
    .label("Fee (bps)")
    .hint("0 to 1000 basis points for opening and closing both legs")
    .test_id("funding-arb-fee");
    ui::label_edge_row("Fee (bps)")
        .style_when(
            move || saved.with(|settings| settings.own_fee_bps().is_none()),
            |s| s.hidden(),
        )
        .child(field)
}

/// "Hold (days)": how long a pair is held, which its cost is spread over.
fn hold_row(tab: TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || saved.with(FundingArbSettings::hold_days),
        HOLD_DAYS,
        1,
        move |next| tab.save(&saved.get_untracked().with_hold_days(next)),
    )
    .label("Hold (days)")
    .hint("1 to 365 days the cost is spread over")
    .test_id("funding-arb-hold");
    ui::label_edge_row("Hold (days)").child(field)
}

/// "Largest price gap (bps)": how far apart a pair's mark prices may be.
fn gap_row(tab: TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || saved.with(FundingArbSettings::max_gap_bps),
        GAP_BPS,
        10,
        move |next| tab.save(&saved.get_untracked().with_max_gap_bps(next)),
    )
    .label("Largest price gap (bps)")
    .hint("Pairs marked further apart are often two coins of one name")
    .test_id("funding-arb-gap");
    ui::label_edge_row("Largest price gap (bps)").child(field)
}

/// "Assets": the base assets shown, typed apart by commas. Enter or
/// leaving the field saves what is typed, and the field then shows the
/// assets as they were read.
fn assets_row(tab: TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
    let shown = computed(move || saved.with(FundingArbSettings::assets_text));
    let draft = signal(shown.get_untracked());
    effect(move || draft.set(shown.get()));
    let commit = move || {
        let typed = draft.get_untracked();
        tab.save(&saved.get_untracked().with_assets_text(&typed));
        draft.set(shown.get_untracked());
    };
    let (submit, blur) = (commit.clone(), commit);
    let field = ui::text_field(draft)
        .w(px(170.0))
        .h(px(24.0))
        .flex_none()
        .px(px(6.0))
        .text_size(px(11.0))
        .bg(theme::SURFACE)
        .border_1()
        .border_color(theme::BORDER)
        .hover(|s| s.border_color(theme::TEXT_FAINT))
        .focus(|s| s.border_color(theme::ACCENT))
        .placeholder("All assets")
        .label("Assets")
        .hint("Base assets apart by commas (BTC, ETH); empty for all")
        .test_id("funding-arb-assets")
        .on_submit(move |_: &str| submit())
        .on_blur(blur);
    ui::label_edge_row("Assets").child(field)
}

/// A line of small muted text in the panel.
fn note(said: String) -> View {
    view()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .child(text(said))
}

/// "Exchanges": the exchanges a leg can be on, a row each, then those that
/// serve no funding.
fn venues(arb: &Rc<Arb>, tab: TabContext<FundingArbSettings>) -> View {
    let listed = arb.venues;
    let title = view()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_FAINT)
        .child(text("Exchanges"));
    let rows = dynamic(move || {
        let rows: Vec<View> = match listed.get() {
            None => vec![note("Loading exchanges…".to_owned())],
            Some(venues) => {
                let mut rows: Vec<View> = venues
                    .offered
                    .iter()
                    .map(|exchange| venue_row(tab.clone(), exchange.clone()))
                    .collect();
                if venues.offered.is_empty() {
                    rows.push(note("No exchange reports funding statistics.".to_owned()));
                }
                if !venues.unserved.is_empty() {
                    let names: Vec<&str> = venues
                        .unserved
                        .iter()
                        .map(|id| exchanges::display_name(id))
                        .collect();
                    rows.push(
                        note(format!("No funding statistics: {}.", names.join(", ")))
                            .test_id("funding-arb-unserved"),
                    );
                }
                let silent: Vec<&str> = venues
                    .without_volume
                    .iter()
                    .map(|id| exchanges::display_name(id))
                    .collect();
                if !silent.is_empty() {
                    rows.push(note(format!(
                        "No 24h volume, so left out unless Minimum volume is Off: {}.",
                        silent.join(", ")
                    )));
                }
                rows
            }
        };
        view()
            .w_full()
            .flex_col()
            .role(AccessibilityRole::List)
            .label("Exchanges")
            .children(rows)
    });
    view().w_full().flex_col().child(title).child(rows)
}

/// One exchange: its logo, its name and a check mark while a leg can be on
/// it. Pressing it takes the exchange in or leaves it out.
fn venue_row(tab: TabContext<FundingArbSettings>, exchange: String) -> View {
    let saved = tab.settings;
    let name = exchanges::display_name(&exchange).to_owned();
    let checked = {
        let exchange = exchange.clone();
        computed(move || saved.with(|settings| !settings.excluded().contains(&exchange)))
    };
    let mark = view()
        .size(px(12.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(move || {
            if checked.get() {
                theme::ACCENT.get()
            } else {
                theme::TEXT_FAINT.get()
            }
        })
        .bg(move || {
            if checked.get() {
                theme::ACCENT.get()
            } else {
                theme::BACKGROUND.get()
            }
        })
        .text_size(px(9.0))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::BACKGROUND)
        .child(text(move || {
            if checked.get() { "✓" } else { "" }.to_owned()
        }));
    let logo = exchange_logo(&exchange, LOGO);
    view()
        .h(px(28.0))
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Checkbox)
        .label(name.clone())
        .test_id(&format!("funding-arb-venue-{exchange}"))
        .accessibility_state(move || AccessibilityState {
            checked: Some(if checked.get() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .on_press(move || {
            let settings = saved.get_untracked();
            let on = settings.excluded().contains(&exchange);
            tab.save(&settings.with_venue(&exchange, on));
        })
        .child(logo)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(text(name).number_of_lines(1)),
        )
        .child(mark)
}
