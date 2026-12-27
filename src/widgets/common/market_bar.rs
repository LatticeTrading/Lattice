//! The market a widget is of, as its own top bar names it ([`market_named`])
//! and as the press that picks another ([`opens_picker`]).

use nsh_core::prelude::*;

use super::{LogoStyle, exchange_logo, market_name};
use crate::{data::ferris::MarketSelection, exchanges, theme, ui};

/// How the bar draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// What names the market in its bar: its exchange's logo, its pair, its
/// exchange, and the mark of what opens a list.
pub(crate) fn market_named(market: &MarketSelection) -> View {
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .px(px(8.0))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(exchanges::display_name(&market.exchange).to_owned())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED),
        )
        .child(text("▾").flex_none().text_color(theme::TEXT_FAINT))
}

/// `cell` as what opens the market picker: its whole block takes the press
/// and lights up. Its test id is `<id>-market`.
pub(crate) fn opens_picker(
    cell: View,
    id: &str,
    market: &MarketSelection,
    picking: Signal<bool>,
) -> View {
    let name = market_name(market);
    let hint = name.clone();
    cell.role(AccessibilityRole::Button)
        .label(format!("Change market: {name}"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            has_popup: true,
            ..Default::default()
        })
        .test_id(&format!("{id}-market"))
        .tooltip(ui::hint(move || hint.clone()))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || picking.set(true))
}
