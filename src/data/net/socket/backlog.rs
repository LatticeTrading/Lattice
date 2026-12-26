//! The messages that arrived and were not handled yet: after the app was held
//! up, or from a server that sends faster than they can be. They keep their
//! order, and nothing is lost but what its protocol says a newer message
//! replaces ([`super::SocketProtocol::REPLACED_BY`]), which is dropped unread.

use std::collections::VecDeque;

/// What a message is replaced by: a newer one for which this gives the same
/// text. `None`: nothing replaces it.
pub type ReplacedBy = fn(&str) -> Option<&str>;

/// Something that arrived, and its text if it is a text message.
pub(super) trait Arrived {
    fn text(&self) -> Option<&str>;
}

/// What arrived and was not handled yet, oldest first.
pub(super) struct Backlog<T> {
    waiting: VecDeque<T>,
    replaced_by: Option<ReplacedBy>,
}

impl<T: Arrived> Backlog<T> {
    pub(super) fn new(replaced_by: Option<ReplacedBy>) -> Self {
        Self {
            waiting: VecDeque::new(),
            replaced_by,
        }
    }

    /// Adds what arrived last, in place of the message it replaces.
    pub(super) fn push(&mut self, arrived: T) {
        if let Some(replaced_by) = self.replaced_by
            && !self.waiting.is_empty()
            && let Some(newer) = arrived.text().and_then(replaced_by)
            && let Some(older) = self
                .waiting
                .iter()
                .rposition(|waiting| waiting.text().and_then(replaced_by) == Some(newer))
        {
            self.waiting.remove(older);
        }
        self.waiting.push_back(arrived);
    }

    pub(super) fn pop(&mut self) -> Option<T> {
        self.waiting.pop_front()
    }

    /// Whether a newer message could take the place of the next one.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn next_may_be_replaced(&self) -> bool {
        let text = self.waiting.front().and_then(Arrived::text);
        self.replaced_by
            .zip(text)
            .is_some_and(|(replaced_by, text)| replaced_by(text).is_some())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn len(&self) -> usize {
        self.waiting.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Arrived for &str {
        fn text(&self) -> Option<&str> {
            Some(self)
        }
    }

    /// `book A 1` is replaced by `book A 2`, and nothing else is.
    fn book(message: &str) -> Option<&str> {
        message.strip_prefix("book ")?.split(' ').next()
    }

    fn drained(replaced_by: Option<ReplacedBy>, arrived: &[&'static str]) -> Vec<&'static str> {
        let mut backlog = Backlog::new(replaced_by);
        for message in arrived {
            backlog.push(*message);
        }
        std::iter::from_fn(|| backlog.pop()).collect()
    }

    #[test]
    fn a_newer_book_takes_the_place_of_the_one_waiting_and_all_else_keeps_its_order() {
        let arrived = [
            "book A 1", "trade 1", "book B 1", "book A 2", "trade 2", "book A 3", "trade 3",
        ];
        assert_eq!(
            drained(Some(book), &arrived),
            ["trade 1", "book B 1", "trade 2", "book A 3", "trade 3"]
        );
        assert_eq!(drained(None, &arrived), arrived);
    }
}
