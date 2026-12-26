//! The closed candles a feed keeps for the app's next run: how they are
//! written down, which of them are read back, and whether they and what the
//! API answers now are one series.
//!
//! A candle is kept once its time has passed and nothing about it is in
//! doubt, so none that was forming is ever read back as if it had closed.
//! The next run draws them only until its own first history arrives, and
//! says that they are not live. The history then begins [`OVERLAP`] bars
//! before the last one kept: where those agree, the kept ones before them
//! are the rest of the series; where they do not (the market was
//! redenominated, its id is another market's now), or none is in both,
//! every kept one is let go.

use super::Candle;

/// How many bars before the last one kept a history begins, to compare.
pub(super) const OVERLAP: u32 = 10;

/// Each of a candle's numbers, as many bytes.
const NUMBER: usize = size_of::<f64>();
/// Its time, four prices and volume.
const ROW: usize = 6 * NUMBER;

/// `bars` as bytes: six numbers a bar, a volume the venue did not say not a
/// number.
pub(super) fn write(bars: &[Candle]) -> Vec<u8> {
    let rows = bars.iter().flat_map(|bar| {
        let volume = bar.volume.unwrap_or(f64::NAN);
        [bar.time, bar.open, bar.high, bar.low, bar.close, volume]
    });
    rows.flat_map(f64::to_le_bytes).collect()
}

/// The bars, `step` seconds long, that were kept in `bytes` at `kept_at`
/// (Unix seconds) and had closed by then, from `oldest` on. `None` when they
/// are not a series of such bars.
pub(super) fn read(bytes: &[u8], kept_at: f64, oldest: f64, step: f64) -> Option<Vec<Candle>> {
    let (rows, more) = bytes.as_chunks::<ROW>();
    if !more.is_empty() {
        return None;
    }
    let bars: Vec<Candle> = rows
        .iter()
        .map(|row| {
            let mut numbers = row
                .as_chunks::<NUMBER>()
                .0
                .iter()
                .map(|bytes| f64::from_le_bytes(*bytes));
            let mut number = || numbers.next().unwrap_or(f64::NAN);
            Candle {
                time: number(),
                open: number(),
                high: number(),
                low: number(),
                close: number(),
                volume: Some(number()).filter(|volume| volume.is_finite()),
            }
        })
        .collect();
    let numbers = bars
        .iter()
        .flat_map(|bar| [bar.time, bar.open, bar.high, bar.low, bar.close]);
    let series = numbers.into_iter().all(f64::is_finite)
        && bars
            .iter()
            .zip(bars.iter().skip(1))
            .all(|(a, b)| a.time < b.time);
    let closed = |bar: &Candle| bar.time >= oldest && bar.time + step <= kept_at;
    series.then(|| bars.into_iter().filter(closed).collect())
}

/// Whether the `kept` bars and the ones `fetched` now are one series: some
/// are in both, and most of those are the same. (The API may have corrected
/// one since; its bars are the ones to use.)
pub(super) fn joins(kept: &[Candle], fetched: &[Candle]) -> bool {
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs());
    let (mut both, mut agree) = (0, 0);
    for new in fetched {
        let Ok(at) = kept.binary_search_by(|bar| bar.time.total_cmp(&new.time)) else {
            continue;
        };
        both += 1;
        agree += usize::from(kept.get(at).is_some_and(|bar| {
            same(bar.open, new.open)
                && same(bar.high, new.high)
                && same(bar.low, new.low)
                && same(bar.close, new.close)
        }));
    }
    both > 0 && 2 * agree >= both
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 60.0;

    fn bar(at: f64, close: f64) -> Candle {
        Candle {
            time: at * STEP,
            open: close - 0.1,
            high: close + 0.2,
            low: close - 0.3,
            close,
            volume: None,
        }
    }

    fn series(from: i32, to: i32) -> Vec<Candle> {
        (from..=to)
            .map(|at| bar(f64::from(at), 100.0 + f64::from(at)))
            .collect()
    }

    #[test]
    fn bars_read_back_as_they_were_written() {
        let mut bars = series(1, 5);
        bars[2].volume = Some(0.1 + 0.2);
        let read = read(&write(&bars), 6.0 * STEP, 0.0, STEP);
        assert_eq!(read, Some(bars));
    }

    #[test]
    fn a_bar_still_forming_when_it_was_kept_is_not_read_however_long_ago() {
        // Kept a second before the fifth bar closed.
        let bytes = write(&series(1, 5));
        assert_eq!(
            read(&bytes, 6.0 * STEP - 1.0, 0.0, STEP),
            Some(series(1, 4))
        );
        // Nor one from before the series wanted.
        assert_eq!(
            read(&bytes, 6.0 * STEP, 3.0 * STEP, STEP),
            Some(series(3, 5))
        );
    }

    #[test]
    fn bytes_that_are_no_series_are_not_read() {
        let bytes = write(&series(1, 3));
        assert_eq!(read(&bytes[1..], 1e9, 0.0, STEP), None);
        let mut turned = series(1, 3);
        turned.swap(0, 1);
        assert_eq!(read(&write(&turned), 1e9, 0.0, STEP), None);
        let mut holes = series(1, 3);
        holes[1].low = f64::NAN;
        assert_eq!(read(&write(&holes), 1e9, 0.0, STEP), None);
    }

    #[test]
    fn a_series_joins_where_most_of_what_is_in_both_is_the_same() {
        let kept = series(1, 20);
        assert!(joins(&kept, &series(10, 30)));
        // One bar corrected since.
        let mut corrected = series(10, 30);
        corrected[3].close += 5.0;
        assert!(joins(&kept, &corrected));
        // The same times at a thousandth of the price.
        let mut redenominated = series(10, 30);
        for bar in &mut redenominated {
            for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
                *price /= 1_000.0;
            }
        }
        assert!(!joins(&kept, &redenominated));
        // Nothing in both says nothing.
        assert!(!joins(&kept, &series(21, 30)));
        assert!(!joins(&kept, &[]) && !joins(&[], &kept));
    }
}
