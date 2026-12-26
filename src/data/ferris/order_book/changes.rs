//! A book from what changed in it. Where Ferris offers it
//! ([`Capabilities::book_changes`](crate::data::ferris::Capabilities::book_changes)),
//! a topic's first frame is the whole book (`"mode":"snapshot"`) and each
//! later one only the levels whose amount is another (`"mode":"delta"`; an
//! amount of zero: the level is gone), with the members beside them that
//! differ. A frame has its `revision`, a delta also the `previousRevision` it
//! applies to.
//!
//! [`Base`] is the live book as last sent. A delta that does not fit it (of
//! another revision, a gone level it does not have, levels out of order, a
//! number that is none) gives no book at all: a wrong one must never show.

use std::{cmp::Ordering, rc::Rc};

use serde_json::{Map, Value};

use super::{BookLevel, BookTraits, OrderBook, number, record_of, stamped, summed};

/// What a delta applies to: the last live book, and the members beside its
/// levels as they were sent, before the feed made anything of them.
pub(super) struct Base {
    revision: u64,
    book: Rc<OrderBook>,
    timestamp: Option<f64>,
    traits: BookTraits,
}

/// A live frame's book and what it said of itself.
pub(super) struct Reading {
    pub book: OrderBook,
    /// When the venue made it; `None` when the frame does not say.
    pub timestamp: Option<f64>,
    /// Its revision; `None` from a server that sends whole books only.
    revision: Option<u64>,
}

impl Reading {
    /// A whole book's frame (`now` where it has no time).
    pub fn whole(envelope: &Value, payload: &Value, now: f64) -> Option<Self> {
        Some(Self {
            book: OrderBook::from_value(payload, now)?,
            timestamp: record_of(payload).and_then(stamped),
            revision: envelope.get("revision").and_then(Value::as_u64),
        })
    }

    /// A delta's frame applied to `base`; `None` when it does not fit.
    pub fn changed(envelope: &Value, payload: &Value, base: &Base, now: f64) -> Option<Self> {
        let revision = |name: &str| envelope.get(name).and_then(Value::as_u64);
        if revision("previousRevision") != Some(base.revision) {
            return None;
        }
        let record = payload.as_object()?;
        // A member that is absent is as it was.
        let timestamp = if record.contains_key("timestamp") {
            stamped(record)
        } else {
            base.timestamp
        };
        let traits = if record.contains_key("amountUnit") {
            BookTraits::from_record(record)
        } else {
            base.traits.clone()
        };
        Some(Self {
            book: OrderBook {
                bids: side(&base.book.bids, record, "bids", |a, b| b.total_cmp(&a))?,
                asks: side(&base.book.asks, record, "asks", |a, b| a.total_cmp(&b))?,
                timestamp: timestamp.unwrap_or(now),
                traits,
            },
            timestamp,
            revision: Some(revision("revision")?),
        })
    }

    /// What the next delta applies to: `book`, a reading's as the feed keeps
    /// it, and what that reading's frame `said`. `None` when no delta can
    /// follow.
    pub fn base(book: &Rc<OrderBook>, said: Said) -> Option<Base> {
        Some(Base {
            revision: said.revision?,
            book: book.clone(),
            timestamp: said.timestamp,
            traits: said.traits,
        })
    }

    /// What it said beside its levels.
    pub fn said(&self) -> Said {
        Said {
            revision: self.revision,
            timestamp: self.timestamp,
            traits: self.book.traits.clone(),
        }
    }
}

/// What a frame said beside its levels ([`Reading::said`]).
pub(super) struct Said {
    revision: Option<u64>,
    timestamp: Option<f64>,
    traits: BookTraits,
}

/// `kept` with the changes `record` lists under `name`, both from the best
/// price outward as `outward` orders them.
fn side(
    kept: &[BookLevel],
    record: &Map<String, Value>,
    name: &str,
    outward: fn(f64, f64) -> Ordering,
) -> Option<Vec<BookLevel>> {
    let changes = record.get(name)?.as_array()?;
    let mut levels = Vec::with_capacity(kept.len() + changes.len());
    let mut kept = kept
        .iter()
        .map(|level| (level.price, level.amount))
        .peekable();
    let mut last = None::<f64>;
    for change in changes {
        let change = change.as_array()?;
        let (price, amount) = (number(change.first())?, number(change.get(1))?);
        let follows = last.is_none_or(|last| outward(last, price).is_lt());
        if !follows || price <= 0.0 || amount < 0.0 {
            return None;
        }
        last = Some(price);
        while let Some(level) = kept.next_if(|level| outward(level.0, price).is_lt()) {
            levels.push(level);
        }
        let replaced = kept.next_if(|level| level.0 == price).is_some();
        if amount > 0.0 {
            levels.push((price, amount));
        } else if !replaced {
            return None;
        }
    }
    levels.extend(kept);
    Some(summed(levels))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: f64 = 5.0;

    /// Holds a book as the feed does, a frame at a time.
    #[derive(Default)]
    struct Held(Option<Base>);

    impl Held {
        /// The book after `frame`, or `None` when it does not fit.
        fn after(&mut self, frame: &Value) -> Option<Rc<OrderBook>> {
            let data = &frame["data"];
            let reading = if frame["mode"] == "delta" {
                Reading::changed(frame, data, self.0.as_ref()?, NOW)?
            } else {
                Reading::whole(frame, data, NOW)?
            };
            let said = reading.said();
            let book = Rc::new(reading.book);
            self.0 = Reading::base(&book, said);
            Some(book)
        }
    }

    fn whole(revision: u64, data: &Value) -> Value {
        json!({ "mode": "snapshot", "revision": revision, "data": data })
    }

    fn delta(revision: u64, data: &Value) -> Value {
        json!({ "mode": "delta", "previousRevision": revision - 1, "revision": revision,
                "data": data })
    }

    #[test]
    fn a_book_built_from_changes_is_the_one_a_whole_frame_gives() {
        let first = json!({
            "bids": [[100.1, 0.1], [100, 0.2], [99.9, 0.3]],
            "asks": [[100.2, "0.7"], ["100.3", 0.1]],
            "timestamp": 1_700_000_000_000_i64,
            "nonce": 4, "amountUnit": "base", "amountCurrency": "BTC",
            "liquidityKind": "orderBook",
        });
        // Each step: what changed, and the whole book it makes.
        let steps = [
            // An amount, a level gone, one in the middle, a new best and last.
            (
                json!({ "bids": [[100.15, 1.5], [100.1, 0.4], [100, 0.0], [99.95, 2]],
                        "asks": [["100.35", "3"]], "timestamp": 1_700_000_000_100_i64 }),
                json!({ "bids": [[100.15, 1.5], [100.1, 0.4], [99.95, 2], [99.9, 0.3]],
                        "asks": [[100.2, 0.7], [100.3, 0.1], [100.35, 3]],
                        "timestamp": 1_700_000_000_100_i64,
                        "amountUnit": "base", "amountCurrency": "BTC",
                        "liquidityKind": "orderBook" }),
            ),
            // Nothing, a crossed book, and an empty side.
            (
                json!({ "bids": [], "asks": [] }),
                json!({ "bids": [[100.15, 1.5], [100.1, 0.4], [99.95, 2], [99.9, 0.3]],
                        "asks": [[100.2, 0.7], [100.3, 0.1], [100.35, 3]],
                        "timestamp": 1_700_000_000_100_i64,
                        "amountUnit": "base", "amountCurrency": "BTC",
                        "liquidityKind": "orderBook" }),
            ),
            (
                json!({ "bids": [[100.25, 9]], "asks": [] }),
                json!({ "bids": [[100.25, 9], [100.15, 1.5], [100.1, 0.4], [99.95, 2], [99.9, 0.3]],
                        "asks": [[100.2, 0.7], [100.3, 0.1], [100.35, 3]],
                        "timestamp": 1_700_000_000_100_i64,
                        "amountUnit": "base", "amountCurrency": "BTC",
                        "liquidityKind": "orderBook" }),
            ),
            // A side that empties, a time and a unit that are no longer known.
            (
                json!({ "bids": [], "asks": [[100.2, 0], [100.3, 0], [100.35, 0]],
                        "timestamp": null, "amountUnit": "unknown", "amountCurrency": null,
                        "liquidityKind": "unknown" }),
                json!({ "bids": [[100.25, 9], [100.15, 1.5], [100.1, 0.4], [99.95, 2], [99.9, 0.3]],
                        "asks": [], "timestamp": null, "amountUnit": "unknown",
                        "amountCurrency": null, "liquidityKind": "unknown" }),
            ),
            (
                json!({ "bids": [], "asks": [[100.3, 1]] }),
                json!({ "bids": [[100.25, 9], [100.15, 1.5], [100.1, 0.4], [99.95, 2], [99.9, 0.3]],
                        "asks": [[100.3, 1]], "timestamp": null, "amountUnit": "unknown",
                        "amountCurrency": null, "liquidityKind": "unknown" }),
            ),
        ];
        let mut held = Held::default();
        assert!(held.after(&whole(1, &first)).is_some());
        for (index, (changes, expected)) in steps.iter().enumerate() {
            let book = held.after(&delta(index as u64 + 2, changes));
            let expected = OrderBook::from_value(expected, NOW);
            assert_eq!(book.as_deref(), expected.as_ref(), "step {index}");
        }
    }

    #[test]
    fn changes_that_do_not_fit_give_no_book() {
        let held = || {
            let mut held = Held::default();
            let book = json!({ "bids": [[100, 1], [99, 1]], "asks": [[101, 1]] });
            held.after(&whole(3, &book)).expect("a whole book");
            held
        };
        let sound = json!({ "bids": [[100, 2]], "asks": [] });
        assert!(held().after(&delta(4, &sound)).is_some());
        for unfit in [
            // Another revision, or none.
            delta(5, &sound),
            delta(3, &sound),
            json!({ "mode": "delta", "revision": 4, "data": sound }),
            json!({ "mode": "delta", "previousRevision": 3, "data": sound }),
            // A gone level it does not have, a price twice, out of order.
            delta(4, &json!({ "bids": [[98, 0]], "asks": [] })),
            delta(4, &json!({ "bids": [[100, 2], [100, 3]], "asks": [] })),
            delta(4, &json!({ "bids": [[99, 2], [100, 3]], "asks": [] })),
            // No levels at all.
            delta(4, &json!({ "bids": [["x", 2]], "asks": [] })),
            delta(4, &json!({ "bids": [[100, -1]], "asks": [] })),
            delta(4, &json!({ "bids": [[0, 1]], "asks": [] })),
            delta(4, &json!({ "bids": [100, 1], "asks": [] })),
            delta(4, &json!({ "bids": [[100, 2]] })),
            delta(4, &json!(null)),
        ] {
            assert!(held().after(&unfit).is_none(), "{unfit}");
        }
        // Whole books without a revision have none that can follow.
        let mut plain = Held::default();
        let book = json!({ "data": { "bids": [[100, 1]], "asks": [] } });
        assert!(plain.after(&book).is_some());
        assert!(plain.after(&delta(1, &sound)).is_none());
    }
}
