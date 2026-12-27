//! What the tests of the widgets that draw order books share: books as
//! the old tests gave them ([`book`]), colors that tell the series apart
//! ([`colors`], [`palette`]), a canvas's drawing read back ([`Record`]),
//! what an app's canvases say ([`Canvases`]), and a `fetchOrderBook` a test
//! answers ([`FERRIS`], [`stub_book`]).

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex},
};

use nsh_core::{
    Color, MountItem, NodeId,
    canvas::{CanvasOp, Drawing, Num, Paint, PathOp},
    prelude::*,
};
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubResponse};
use serde_json::json;

use super::{Colors, Palette, Patch};
use crate::data::ferris::{BookLevel, BookTraits, OrderBook};

/// One side as the old tests gave it: prices and amounts from the best
/// price outward, with their running amounts.
pub(crate) fn side(rows: &[(f64, f64)]) -> Vec<BookLevel> {
    let mut cumulative = 0.0;
    rows.iter()
        .map(|&(price, amount)| {
            cumulative += amount;
            BookLevel {
                price,
                amount,
                total: price * amount,
                cumulative,
                width: 0.0,
            }
        })
        .collect()
}

/// A book that has arrived.
pub(crate) fn book(bids: &[(f64, f64)], asks: &[(f64, f64)]) -> Option<Rc<OrderBook>> {
    Some(Rc::new(OrderBook {
        bids: side(bids),
        asks: side(asks),
        timestamp: 1.0,
        traits: BookTraits::default(),
    }))
}

/// Opaque colors that tell the series apart.
pub(crate) fn palette() -> Palette {
    Palette {
        bid: [0.0, 1.0, 0.0, 1.0].into(),
        ask: [1.0, 0.0, 0.0, 1.0].into(),
        pair_bid: [0.0, 0.0, 1.0, 1.0].into(),
        pair_ask: [1.0, 1.0, 0.0, 1.0].into(),
    }
}

/// The overlay's colors, each its own.
pub(crate) fn colors() -> Colors {
    let shade = |hue: f32| hsla(hue, 1.0, 0.5, 1.0);
    Colors {
        text: shade(0.0),
        dim: shade(0.1),
        grid: shade(0.2),
        panel: shade(0.3),
        bid: shade(0.4),
        ask: shade(0.5),
        accent: shade(0.6),
        amber: shade(0.7),
    }
}

/// A text of a drawing: where it was written (and from which origin, when
/// it is turned on its side), and in what color.
#[derive(Clone, Debug)]
pub(crate) struct Written {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub origin: (f32, f32),
    pub color: Hsla,
}

/// A stroked line of a drawing: where it starts, and how it is drawn.
#[derive(Clone, Debug)]
pub(crate) struct Ruled {
    pub from: (f32, f32),
    pub color: Hsla,
    pub dashed: bool,
}

/// What a drawing wrote, ruled and filled, in order.
#[derive(Default)]
pub(crate) struct Record {
    pub texts: Vec<Written>,
    pub lines: Vec<Ruled>,
    /// Filled rectangles: left, top, width, height.
    pub boxes: Vec<([f32; 4], Hsla)>,
    /// Other filled shapes: their corners, in order round them.
    pub areas: Vec<(Vec<(f32, f32)>, Hsla)>,
}

impl Record {
    pub fn of(drawing: &Drawing) -> Self {
        #[derive(Clone)]
        struct State {
            origin: (f32, f32),
            fill: Hsla,
            stroke: Hsla,
            dashed: bool,
        }
        let number = |num: &Num| match num {
            Num::Const(value) => *value,
            _ => panic!("the overlay draws no animated value"),
        };
        let paint = |paint: &Paint| match paint {
            Paint::Color(color) => Hsla::from(*color),
            _ => panic!("the overlay paints plain colors"),
        };
        let mut record = Self::default();
        let mut state = State {
            origin: (0.0, 0.0),
            fill: Hsla::default(),
            stroke: Hsla::default(),
            dashed: false,
        };
        let mut saved = Vec::new();
        let mut at = (0.0, 0.0);
        let mut path = Vec::new();
        for op in &drawing.ops {
            match op {
                CanvasOp::Save => saved.push(state.clone()),
                CanvasOp::Restore => state = saved.pop().expect("a save for every restore"),
                CanvasOp::Translate(x, y) => {
                    state.origin = (state.origin.0 + number(x), state.origin.1 + number(y));
                }
                CanvasOp::FillStyle(fill) => state.fill = paint(fill),
                CanvasOp::StrokeStyle(stroke) => state.stroke = paint(stroke),
                CanvasOp::LineDash(dashes) => state.dashed = !dashes.is_empty(),
                CanvasOp::BeginPath => path.clear(),
                CanvasOp::Path(PathOp::MoveTo(x, y)) => at = (number(x), number(y)),
                CanvasOp::Path(PathOp::LineTo(x, y)) => {
                    path.push(at);
                    at = (number(x), number(y));
                }
                CanvasOp::Stroke(None) => {
                    record.lines.extend(path.iter().map(|from| Ruled {
                        from: *from,
                        color: state.stroke,
                        dashed: state.dashed,
                    }));
                }
                CanvasOp::Fill(None, _) => {
                    let corners = path.iter().copied().chain([at]).collect();
                    record.areas.push((corners, state.fill));
                }
                CanvasOp::FillRect(rect) => {
                    record.boxes.push((rect.each_ref().map(number), state.fill));
                }
                CanvasOp::FillText { text, x, y, .. } => record.texts.push(Written {
                    text: text.to_string(),
                    x: number(x),
                    y: number(y),
                    origin: state.origin,
                    color: state.fill,
                }),
                _ => {}
            }
        }
        assert!(saved.is_empty(), "a restore for every save");
        record
    }

    /// What `patches` drew, then what `self` did.
    pub fn over<'a>(self, patches: impl IntoIterator<Item = &'a Patch>) -> Self {
        let mut under = Self::default();
        for patch in patches {
            under.extend(Self::of(&patch.drawing));
        }
        under.extend(self);
        under
    }

    fn extend(&mut self, other: Self) {
        self.texts.extend(other.texts);
        self.lines.extend(other.lines);
        self.boxes.extend(other.boxes);
        self.areas.extend(other.areas);
    }

    /// Every text, in the order written.
    pub fn words(&self) -> Vec<&str> {
        self.texts.iter().map(|text| text.text.as_str()).collect()
    }

    pub fn count(&self, text: &str) -> usize {
        self.texts
            .iter()
            .filter(|written| written.text == text)
            .count()
    }

    pub fn find(&self, text: &str) -> &Written {
        self.texts
            .iter()
            .find(|written| written.text == text)
            .unwrap_or_else(|| panic!("no {text:?} among {:?}", self.words()))
    }

    /// The lines ruled in `color`.
    pub fn ruled(&self, color: Hsla) -> Vec<&Ruled> {
        self.lines
            .iter()
            .filter(|line| same(line.color, color))
            .collect()
    }
}

pub(crate) fn same(left: Hsla, right: Hsla) -> bool {
    Color::from(left) == Color::from(right)
}

/// What an app shows on its canvases and its shaders' tiles.
#[derive(Clone, Default)]
pub(crate) struct Canvases(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    /// What each canvas says now, and how often it was drawn.
    canvases: HashMap<NodeId, (Vec<String>, usize)>,
    /// The uniforms of the last tile drawn.
    tile: Vec<f32>,
}

impl Canvases {
    /// What `app` shows from now on: it takes the place of the app's
    /// observer.
    pub fn of(app: &mut Headless) -> Self {
        let canvases = Self::default();
        let seen = canvases.0.clone();
        app.observe(move |_, batch| {
            let mut seen = seen.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::Canvas { id, drawing } => {
                        let record = Record::of(drawing);
                        let (said, drawn) = seen.canvases.entry(*id).or_default();
                        *said = record.words().into_iter().map(str::to_owned).collect();
                        *drawn += 1;
                    }
                    MountItem::Shader {
                        layer: Some(layer), ..
                    } => {
                        let words = layer.uniforms.iter().map(|word| f32::from_bits(*word));
                        seen.tile = words.collect();
                    }
                    _ => {}
                }
            }
        });
        canvases
    }

    /// How often `text` is written on them.
    pub fn count(&self, text: &str) -> usize {
        let seen = self.0.lock().unwrap();
        let words = seen.canvases.values().flat_map(|(words, _)| words);
        words.filter(|word| *word == text).count()
    }

    pub fn writes(&self, text: &str) -> bool {
        self.count(text) > 0
    }

    /// How often the one canvas that says `text` was drawn.
    pub fn drawn(&self, text: &str) -> usize {
        let seen = self.0.lock().unwrap();
        let says = |(words, _): &&(Vec<String>, usize)| words.iter().any(|word| word == text);
        let mut saying = seen.canvases.values().filter(says);
        let (_, drawn) = saying
            .next()
            .unwrap_or_else(|| panic!("no canvas says {text:?}"));
        assert!(saying.next().is_none(), "one canvas says {text:?}");
        *drawn
    }

    /// The `word`th uniform of the last tile drawn.
    pub fn uniform(&self, word: usize) -> Option<f32> {
        self.0.lock().unwrap().tile.get(word).copied()
    }
}

/// Answers `fetchOrderBook` as [`stub_book`] does, but with ten times the
/// amounts once 50 levels are asked for: another book at the same prices.
pub(crate) fn stub_books(request: HttpRequest, reply: StubReply) {
    let shallow = match &request.body {
        HttpBody::Bytes(bytes) => {
            serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|body| body["limit"] == 50)
        }
        _ => false,
    };
    answer(reply, if shallow { 10.0 } else { 1.0 });
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
pub(crate) const FERRIS: &str = "https://ferris.test";

/// Answers `fetchOrderBook` with two levels a side about 100.25.
pub(crate) fn stub_book(_: HttpRequest, reply: StubReply) {
    answer(reply, 1.0);
}

/// The book of [`stub_book`] with `times` its amounts.
fn answer(reply: StubReply, times: f64) {
    let book = json!({
        "bids": [[100.0, 2.0 * times], [99.5, 4.0 * times]],
        "asks": [[100.5, times], [101.0, 3.0 * times]],
        "timestamp": 1_700_000_000_000_i64,
        "nonce": null,
        "symbol": "BTC/USDT:USDT",
    });
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&book).expect("a book is JSON");
    reply.send(response);
}
