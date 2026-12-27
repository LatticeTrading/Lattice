//! The Options Chain's open interest view: the plot of what is open at each
//! strike ([`XyPlot`]), calls up and puts down, with a line at the forward
//! and one at max pain.
//!
//! Over it two badges pick what the bars are (open interest or volume) and
//! what they are in, and two lines of figures read the whole of it: what is
//! open, the puts for each call and max pain, then the calls and the puts in
//! the bars' colors. The strikes from half the forward to twice it show, the
//! wheel zooms, and what lies past an edge is written there.

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use super::{
    interest::{Interest, figure, price_text},
    session::OptionsChainSession,
    settings::{MEASURE, OptionsChainSettings, UNIT},
};
use crate::{
    format,
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            Shared,
            choice::choice_badge,
            figures::NONE,
            plot::{self, HEADER_ORIGIN},
            xy_plot::{Aim, Hit, Readout, XyLook, XyPlot},
        },
    },
};

const ID: &str = "options-chain-interest";
/// The room the plot leaves for the badges and the figures over it.
const HEAD: f32 = 56.0;

/// What the box says of the strike under the pointer.
fn read(interest: &Interest, hit: &Hit) -> Readout {
    let Some(row) = interest.strikes.get(hit.item) else {
        return Readout::default();
    };
    let side = |name: &str, amount: Option<f64>, ink: Role| {
        let said = amount.map_or_else(|| NONE.to_owned(), |amount| interest.amount.text(amount));
        (name.to_owned(), said, ink)
    };
    Readout {
        title: format!("Strike {}", price_text(row.strike)),
        rows: vec![
            side("Calls", row.calls, theme::POSITIVE),
            side("Puts", row.puts, theme::NEGATIVE),
        ],
    }
}

/// The view of `session`, as its tab's settings say.
pub(super) fn interest_view(
    session: &Rc<OptionsChainSession>,
    tab: &TabContext<OptionsChainSettings>,
) -> View {
    let (feed, interest) = (session.feed, session.interest);
    let drawn = computed(move || interest.with(|interest| Shared::new(figure(&interest.0))));
    let plot = XyPlot::new(drawn);
    // Another chain or expiry has strikes of its own.
    let of = computed(move || interest.with(|interest| interest.0.of.clone()));
    let last = RefCell::new(of.get_untracked());
    effect(move || {
        let of = of.get();
        if last.replace(of.clone()) != of {
            plot.fit();
        }
    });
    let status = computed(move || {
        let said = feed.said();
        SharedString::from(said.unwrap_or_else(|| interest.with(|interest| interest.0.nothing())))
    });
    let shown = plot.view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || {
            interest.with(|interest| format!("Options by strike: {} in all", total(&interest.0)))
        }),
        status,
        aim: Aim::Across,
        read: Box::new(move |hit| interest.with(|interest| read(&interest.0, hit))),
        press: None,
        zoom: true,
        edges: Some(Box::new(move |shown| {
            interest.with(|interest| interest.0.edges(shown))
        })),
    });
    let (left, top) = HEADER_ORIGIN;
    let badges = view()
        .flex_row()
        .gap(px(6.0))
        .child(choice_badge(
            tab,
            &format!("{ID}-measure"),
            &MEASURE,
            signal(false),
        ))
        .child(choice_badge(
            tab,
            &format!("{ID}-unit"),
            &UNIT,
            signal(false),
        ));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(shown)
        .child(
            view()
                .absolute()
                .left(px(left))
                .top(px(top))
                .flex_col()
                .items_start()
                .text_size(px(11.0))
                .child(badges)
                .child(figures(interest)),
        )
}

fn total(interest: &Interest) -> String {
    let (calls, puts) = interest.sums();
    interest.amount.text(calls + puts)
}

/// The figures under the badges, in two lines.
fn figures(interest: Signal<Shared<Interest>>) -> View {
    let of = move |read: fn(&Interest) -> String| move || interest.with(|all| read(&all.0));
    let plain = || theme::TEXT.get();
    let line = || view().flex_row().gap(px(12.0));
    let pain = plot::figure(
        "Max pain",
        of(|interest| interest.max_pain.map(price_text).unwrap_or_default()),
        || theme::WARNING.get(),
    )
    .tooltip(ui::hint(|| {
        "The strike where the options open now would pay out least. Not a forecast.".to_owned()
    }))
    .test_id(&format!("{ID}-pain"))
    .style_when(
        move || interest.with(|interest| interest.0.max_pain.is_none()),
        |s| s.hidden(),
    );
    view()
        .flex_col()
        .mt(px(4.0))
        .test_id(&format!("{ID}-figures"))
        .style_when(
            move || interest.with(|interest| interest.0.is_empty()),
            |s| s.hidden(),
        )
        .child(
            line()
                .child(plot::figure("Total", of(total), plain))
                .child(plot::figure(
                    "Put/call",
                    of(|interest| {
                        let ratio = interest.put_call();
                        ratio.map_or_else(|| NONE.to_owned(), |ratio| format::grouped(ratio, 2))
                    }),
                    plain,
                ))
                .child(pain),
        )
        .child(
            line()
                .child(plot::figure(
                    "Calls",
                    of(|interest| interest.amount.text(interest.sums().0)),
                    || theme::POSITIVE.get(),
                ))
                .child(plot::figure(
                    "Puts",
                    of(|interest| interest.amount.text(interest.sums().1)),
                    || theme::NEGATIVE.get(),
                )),
        )
}
