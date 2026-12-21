//! What the widgets that show Ethos Network's data share (the Ethos
//! Markets, the Ethos Market and the Ethos Score): the words they warn of
//! a request in ([`WORDS`]; how one is watched and stands is
//! [`super::request`]'s), how they write a price, an
//! amount, a score and a level, and the blocks their views are made of: the
//! warning strip and a badge that opens a menu of choices
//! ([`choice_badge`]).

use std::rc::Rc;

use nsh_core::{
    Checked, LineHeight,
    overlay::{Align, Placement},
    prelude::*,
};

use super::{accounts::menu_badge, figures::NONE, request::Words};
use crate::{format, theme, ui};

/// What the credit calls the source.
pub(crate) const CREDIT: &str = "Ethos";
/// The words the Ethos widgets warn of a request in.
pub(crate) const WORDS: Words = Words {
    source: CREDIT,
    last: "this is the last copy of the",
    kept: "showing the last copy",
};
/// A menu's narrowest, and a row's height (the Chart's timeframe menu's).
const MENU_WIDTH: f32 = 96.0;
const MENU_ROW: f32 = 26.0;

/// What amounts are counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    /// WHUF, as Ethos's markets are traded.
    Whuf,
    /// US dollars, at the rate the markets' reply gives.
    Usd,
}

impl Unit {
    pub const ALL: [Self; 2] = [Self::Whuf, Self::Usd];
    pub const DEFAULT: Self = Self::Whuf;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Whuf => "whuf",
            Self::Usd => "usd",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Whuf => "WHUF",
            Self::Usd => "USD",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.id() == id)
    }
}

/// A price in a market as it is written: WHUF to four decimals (`0.4145`;
/// a price is between 0 and 1).
pub(crate) fn price_text(price: f64) -> String {
    if price.is_finite() {
        format!("{price:.4}")
    } else {
        NONE.to_owned()
    }
}

/// An amount of WHUF as it is written: to the hundredth under a thousand
/// (`48.56`), whole and grouped from there (`7,081`), short from a
/// million (`1.25M`).
pub(crate) fn whuf_text(amount: f64) -> String {
    match amount.abs() {
        _ if !amount.is_finite() => NONE.to_owned(),
        size if size >= 1_000_000.0 => format!("{:.2}M", amount / 1_000_000.0),
        size if size >= 1_000.0 => format::grouped(amount, 0),
        _ => format::grouped(amount, 2),
    }
}

/// `amount` WHUF as `unit` writes it, `rate` being what one WHUF is worth
/// in US dollars: to the cent under a thousand dollars, short from there.
/// A dash for an amount there is none of, or dollars with no rate.
pub(crate) fn amount_text(amount: Option<f64>, unit: Unit, rate: Option<f64>) -> String {
    match (amount, unit) {
        (None, _) => NONE.to_owned(),
        (Some(amount), Unit::Whuf) => whuf_text(amount),
        (Some(amount), Unit::Usd) => match rate.map(|rate| amount * rate) {
            Some(usd) if usd.abs() >= 1_000.0 => format::compact_usd(usd),
            Some(usd) => format::usd(usd),
            None => NONE.to_owned(),
        },
    }
}

/// A score as it is written: whole, its thousands grouped (`1,406`).
pub(crate) fn score_text(score: f64) -> String {
    format::grouped(score, 0)
}

/// A level as it is written: its name capitalized (`Known`).
pub(crate) fn level_label(level: &str) -> String {
    let mut letters = level.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// A strip over a widget's content warning of `content`, with a line under
/// it: the warning color, on a tint of it, behind a thick left edge.
/// Hidden while there is nothing to say. Its test id is `id`'s `-warning`.
pub(crate) fn warning(id: &str, content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_size(px(11.0))
        .text_color(theme::WARNING)
        .role(AccessibilityRole::Alert)
        .test_id(&format!("{id}-warning"))
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// One figure under a plot's header: its name in faint text, then what it
/// reads in `color`, on a line `height` high.
pub(crate) fn figure(
    height: f32,
    name: impl Fn() -> String + 'static,
    read: impl Fn() -> String + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> View {
    view()
        .h(px(height))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            text(name)
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT_FAINT),
        )
        .child(
            text(read)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color),
        )
}

/// A badge over a plot that says which of `choices` (each its id and its
/// label) is picked and opens the menu of them, as the Chart's timeframe
/// badge does. `name` is what the badge and its menu are called, `current`
/// the picked one's id, and `pick` gets the id of the one pressed when it
/// is another. Test ids: `id` for the badge, `id-menu` for the menu and
/// `id-<choice>` for a row.
pub(crate) fn choice_badge(
    id: &'static str,
    name: &'static str,
    choices: &'static [(&'static str, &'static str)],
    current: impl Fn() -> &'static str + Copy + 'static,
    pick: Rc<dyn Fn(&'static str)>,
) -> View {
    let label = move || {
        let current = current();
        choices
            .iter()
            .find(|(choice, _)| *choice == current)
            .map_or(current, |(_, label)| label)
    };
    let open = signal(false);
    let anchor = element_ref();
    let menu = dynamic(move || {
        open.get()
            .then(|| choice_menu(id, name, choices, current, pick.clone(), &anchor, open))
    });
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("{name} {}", label()))
        .test_id(id)
        .tooltip(ui::hint(move || name.to_owned()))
        .child(
            text(move || label().to_owned())
                .number_of_lines(1)
                .tabular_nums(),
        )
        .child(menu)
}

/// The menu of a [`choice_badge`] below `anchor` (the badge), which `open`
/// says is open: in an overlay, so it takes its presses wherever it hangs.
fn choice_menu(
    id: &'static str,
    name: &'static str,
    choices: &'static [(&'static str, &'static str)],
    current: impl Fn() -> &'static str + Copy + 'static,
    pick: Rc<dyn Fn(&'static str)>,
    anchor: &ElementRef,
    open: Signal<bool>,
) -> Overlay {
    let rows = choices.iter().map(move |(choice, label)| {
        let (choice, label, pick) = (*choice, *label, pick.clone());
        let picked = move || current() == choice;
        view()
            .h(px(MENU_ROW))
            .w_full()
            .flex_row()
            .items_center()
            .px(px(10.0))
            .role(AccessibilityRole::Menuitem)
            .label(label)
            .accessibility_state(move || AccessibilityState {
                checked: Some(if picked() {
                    Checked::True
                } else {
                    Checked::False
                }),
                ..Default::default()
            })
            .test_id(&format!("{id}-{choice}"))
            .hover(|s| s.bg(theme::SURFACE))
            .active(|s| s.bg(theme::BORDER))
            .style_when(picked, |s| s.text_color(theme::ACCENT))
            .on_press(move || {
                open.set(false);
                if current() != choice {
                    pick(choice);
                }
            })
            .child(text(label).number_of_lines(1).tabular_nums())
    });
    overlay()
        .anchor(anchor)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(2.0))
        .on_press_outside(move |_: &Point<Points>| open.set(false))
        .on_cancel(move || open.set(false))
        .child(
            view()
                .test_id(&format!("{id}-menu"))
                .min_w(px(MENU_WIDTH))
                .flex_col()
                .py(px(4.0))
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT)
                .role(AccessibilityRole::Menu)
                .label(name)
                .children(rows),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::common::request::Standing;

    #[test]
    fn figures_read_as_the_widgets_write_them() {
        assert_eq!(price_text(0.41449915801499737), "0.4145");
        assert_eq!(price_text(f64::NAN), NONE);
        assert_eq!(whuf_text(48.56468005517073), "48.56");
        assert_eq!(whuf_text(7081.040208629957), "7,081");
        assert_eq!(whuf_text(1_250_000.0), "1.25M");
        assert_eq!(whuf_text(0.0), "0.00");
        assert_eq!(amount_text(Some(48.56), Unit::Whuf, None), "48.56");
        assert_eq!(amount_text(Some(48.56), Unit::Usd, Some(0.5)), "$24.28");
        assert_eq!(amount_text(Some(20_000.0), Unit::Usd, Some(0.5)), "$10.00K");
        // Dollars with no rate, or no amount, is a dash.
        assert_eq!(amount_text(Some(48.56), Unit::Usd, None), NONE);
        assert_eq!(amount_text(None, Unit::Whuf, Some(0.5)), NONE);
        assert_eq!(score_text(1406.0), "1,406");
        assert_eq!(level_label("known"), "Known");
        assert_eq!(level_label(""), "");
        assert!(
            Unit::ALL
                .iter()
                .all(|unit| Unit::from_id(unit.id()) == Some(*unit))
        );
    }

    #[test]
    fn a_warning_reads_in_the_ethos_widgets_words() {
        assert_eq!(
            Standing::Stale.warning(&WORDS, "markets").unwrap(),
            "Ethos is not answering: this is the last copy of the markets Lattice's backend has."
        );
        assert_eq!(
            Standing::Behind("offline".to_owned())
                .warning(&WORDS, "score")
                .unwrap(),
            "Could not refresh the score (offline): showing the last copy."
        );
    }
}
