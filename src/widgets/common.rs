//! Building blocks several widgets use: the market picker, exchange logos,
//! market tags, a settings panel's market box, the compact number field,
//! what a press in a list acts on and how a market pressed is sent to a link
//! color ([`sends`]), the picker a badge opens to pick what a widget shows
//! ([`search_picker`]), one of a few things its settings pick between,
//! with the settings row, the bar's select and the badge over a plot that
//! pick it ([`choice`]), double clicks, wheel steps, the frames a view that
//! follows the pointer asks for ([`PointerFrames`]), a canvas pen, the
//! strip under a widget that ends in the credit of an outside source of
//! data ([`credit_strip`], [`source_credit`]), what the widgets that draw
//! order books share ([`books`]), what the ones that plot a series over
//! time do ([`plot`]), a plot whose x axis is something else
//! ([`xy_plot`]), what the ones that show an account do ([`accounts`]), and for the ones that show an outside
//! source's data: how a request watched through Ferris is followed and
//! stands ([`request`]), what perpetuals have paid in funding
//! ([`funding_paid`]), how a figure there is none of reads and how one
//! that says a change is colored ([`figures`]), the color of one on a heat
//! scale ([`heat`]), the cell that says what a color of a plot stands for
//! ([`brick()`]), a grid of figures' cells
//! ([`stats`]), how two series of returns move together ([`correlation`]),
//! a sortable table of a list's rows ([`table`]), how the figures of the
//! published series are written ([`units`]) and their newest values
//! compared with earlier ones ([`latest`]), which options chain a widget
//! shows and the selects that pick it ([`options`]), and what
//! only the ones on Bitcoin's network ([`bitcoin`]) or on Ethos Network
//! ([`ethos`]) share (their tests share [`ferris_bench`], a stubbed
//! Ferris each source's bench gives its routes to: [`defillama`],
//! [`ethos_bench`], `bitcoin::testing`). Then the rows that connect a
//! wallet and enable an exchange for it, with the strips a widget says
//! something in ([`access`], the Everything Bar's wallet panel's too), and
//! how an order is typed and said wherever one is sent from ([`orders`];
//! the tests of the widgets that send one share [`trade_bench`]).
//! [`Shared`] (signals of big values) and [`Keyed`] (watches and leases kept
//! in step with what is wanted) are the data layer's, named here too for
//! the widgets that use them. What every widget needs (app-wide controls,
//! panels, list scrolling) is in `crate::ui`.

pub(crate) mod access;
pub(crate) mod accounts;
pub(crate) mod bitcoin;
pub(crate) mod books;
mod brick;
pub(crate) mod choice;
mod clicks;
pub(crate) mod correlation;
#[cfg(test)]
pub(crate) mod defillama;
pub(crate) mod ethos;
#[cfg(test)]
pub(crate) mod ethos_bench;
mod exchange_logo;
#[cfg(test)]
pub(crate) mod ferris_bench;
pub(crate) mod figures;
pub(crate) mod funding_paid;
#[cfg(test)]
pub(crate) mod gpu_bench;
pub(crate) mod heat;
pub(crate) mod intervals;
pub(crate) mod latest;
mod market_bar;
mod market_chooser;
mod market_picker;
mod market_tags;
mod number_field;
pub(crate) mod options;
pub(crate) mod orders;
mod pen;
pub(crate) mod plot;
mod pointer_frames;
mod pressing;
pub(crate) mod request;
pub(crate) mod search_picker;
mod source_credit;
pub(crate) mod stats;
pub(crate) mod table;
#[cfg(test)]
pub(crate) mod trade_bench;
pub(crate) mod units;
mod wheel;
#[allow(
    dead_code,
    unused_imports,
    reason = "the Futures Curve, the Yield Curve, the options and the positioning quadrant draw \
              with what the Rotation does not"
)]
pub(crate) mod xy_plot;

pub(crate) use self::{
    brick::brick,
    clicks::{CLICK_SLOP, Clicks},
    exchange_logo::{LogoStyle, bound_exchange_logo, exchange_logo},
    market_bar::{market_named, opens_picker},
    market_chooser::{empty_market_chooser, market_chooser, market_name},
    market_picker::MarketPicker,
    market_tags::{market_tags, tag_segment, tag_text},
    number_field::number_field,
    pen::{FONT, Pen, SMALL_FONT, width_of},
    pointer_frames::PointerFrames,
    pressing::{Ground, aimed, pressable, sends},
    source_credit::{credit_strip, foot_strip, opens_page, source_cell, source_credit, strip_cell},
    wheel::{wheel_factor, wheel_steps},
};
pub(crate) use crate::data::{Keyed, Shared};
