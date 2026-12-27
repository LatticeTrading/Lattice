//! A widget's plot of a series, as its session keeps it ([`SeriesPlot`]):
//! the plot, what its view says of the series plotted, and the work that
//! draws it while the widget shows.
//!
//! The widget states what it plots ([`Series`]) each time what that is
//! made of changes (a reply, a setting), never for a frame: a pan, a zoom
//! or a resize only frames and shows what it last stated. What the view
//! says of a series is set in the batch that shows its scene, so the two
//! never show a frame apart. The plot starts over on the whole of another
//! series and follows the same one as it grows ([`Refit`]).

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{Mode, Plot, Viewport};
use crate::data::{SessionScope, ferris::Candle};

/// The slots a plot with nothing to draw yet looks at.
const UNFITTED: f64 = 100.0;

/// What a plot makes room for besides the bars that show, given which they
/// are (by number, on past the newest where the plot shows the empty slots
/// after it) and their lowest and highest: the lowest and highest of what
/// else its widget draws there.
pub(crate) type Room = Rc<dyn Fn(Range<usize>, (f64, f64)) -> (f64, f64)>;

/// What a widget plots of what it has, and what its view says of it.
pub(crate) struct Series<K, R> {
    /// What names the series (whose it is, which stretch of it): the plot
    /// starts over on the whole of another one.
    pub key: K,
    /// Its bars, oldest first: made of a reply's points, or a reply's own
    /// as they came.
    pub bars: Rc<dyn AsRef<[Candle]>>,
    /// How they are drawn.
    pub mode: Mode,
    /// What a signed line of them is green above and red below: nothing,
    /// while `None`.
    pub baseline: Option<f64>,
    /// What the plot makes room for besides the bars that show; `None`
    /// fits them alone.
    pub room: Option<Room>,
    /// What the view says of the series.
    pub readout: R,
    /// What the plot says in its middle while the series has no bar.
    pub status: &'static str,
}

/// What a frame draws of a [`Series`].
#[derive(Clone)]
struct Drawn {
    bars: Rc<dyn AsRef<[Candle]>>,
    mode: Mode,
    baseline: Option<f64>,
    room: Option<Room>,
}

/// What the view has yet to be told of a [`Series`]: its key, its readout
/// and its status.
type News<K, R> = (K, R, &'static str);

/// A widget's plot of a series, with what its view says of it.
pub(crate) struct SeriesPlot<R: 'static> {
    /// The plot. Where it looks starts over, on the whole series, when
    /// another one is plotted, and follows the series as it grows until
    /// the user moves it.
    pub plot: Rc<Plot>,
    /// What the view says of the series plotted, updated while it shows.
    pub readout: Signal<R>,
    /// What the plot says in its middle while it has no bar.
    pub status: Signal<&'static str>,
}

impl<R: PartialEq + 'static> SeriesPlot<R> {
    /// A plot of what `series` states, drawn in `mode` and saying
    /// `readout` and `status` until the first one shows. Made under the
    /// session's owner.
    ///
    /// While the widget of `scope` shows, `series` runs again whenever
    /// what it read changes (it is tracked: it reads the session's memos)
    /// and the plot draws what it gave, as [`Plot::drive`] says when.
    /// `None` draws nothing, for a widget whose settings hide its plot. A
    /// hidden widget does none of it.
    pub fn new<K: PartialEq + 'static>(
        scope: SessionScope,
        mode: Mode,
        readout: R,
        status: &'static str,
        series: impl Fn() -> Option<Series<K, R>> + 'static,
    ) -> Self {
        let plot = Plot::new(mode, UNFITTED);
        let (readout, status) = (signal(readout), signal(status));
        // The session's, so a plot is where it was left when it shows
        // again.
        let refit: Rc<Refit<K>> = Rc::default();
        let series = Rc::new(series);
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                // What a frame draws, and what the view has yet to be told
                // of it.
                let drawn: Rc<RefCell<Option<Drawn>>> = Rc::default();
                let news: Rc<Cell<Option<News<K, R>>>> = Rc::default();
                // What the series is made of changed: it is stated again,
                // and the plot draws it.
                {
                    let (plot, series) = (plot.clone(), series.clone());
                    let (drawn, news) = (drawn.clone(), news.clone());
                    effect(move || {
                        let (frame, said) = series()
                            .map(|made| {
                                let frame = Drawn {
                                    bars: made.bars,
                                    mode: made.mode,
                                    baseline: made.baseline,
                                    room: made.room,
                                };
                                (frame, (made.key, made.readout, made.status))
                            })
                            .unzip();
                        drawn.replace(frame);
                        news.set(said);
                        plot.mark();
                    });
                }
                let (shown, refit) = (plot.clone(), refit.clone());
                plot.drive(move || {
                    let plot = &shown;
                    let Some(frame) = drawn.borrow().clone() else {
                        return;
                    };
                    let bars: &[Candle] = (*frame.bars).as_ref();
                    // One batch: a plot that starts over is framed where
                    // it then looks, and what the view says of a series
                    // shows with its scene.
                    batch(|| {
                        let said = news.take().map(|(key, readout, status)| {
                            refit.fit(plot, key, bars.len());
                            (readout, status)
                        });
                        let (held, scene) =
                            plot.frame_with(bars, None, 0, frame.mode, |from, to, fitted| {
                                frame.room.map(|room| room(from..to, fitted))
                            });
                        plot.show(
                            held,
                            match frame.baseline {
                                Some(baseline) => scene.with_baseline(baseline),
                                None => scene,
                            },
                        );
                        if let Some((said, standing)) = said {
                            readout.try_set(said);
                            status.try_set(standing);
                        }
                    });
                });
            });
        }
        Self {
            plot,
            readout,
            status,
        }
    }
}

/// When a plot starts over on the whole of its series: another series
/// (`K` names it) does; the same one grown is followed until the user
/// looks elsewhere.
pub(crate) struct Refit<K>(RefCell<Option<(K, usize, u64)>>);

impl<K> Default for Refit<K> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<K: PartialEq> Refit<K> {
    /// Fits `plot` to the `points` of `series` when it should start over.
    pub fn fit(&self, plot: &Plot, series: K, points: usize) {
        let refit = match &*self.0.borrow() {
            None => true,
            Some((last, had, moves)) => {
                *last != series || (*had != points && *moves == plot.moves())
            }
        };
        if refit {
            *self.0.borrow_mut() = Some((series, points, plot.moves()));
            plot.viewport.set(Viewport::showing(points.max(2) as f64));
        }
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::element::{Runtime, create_root};

    use super::*;

    #[test]
    fn a_plot_follows_its_series_as_it_grows_until_the_user_moves_it() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let (root, ()) = create_root(|| {
            let plot = Plot::new(Mode::Line, UNFITTED);
            let refit = Refit::default();
            let looks = || plot.viewport.get_untracked();
            refit.fit(&plot, "tvl", 10);
            assert_eq!(looks(), Viewport::showing(10.0));
            // Grown, and never moved: the plot follows it.
            refit.fit(&plot, "tvl", 12);
            assert_eq!(looks(), Viewport::showing(12.0));
            // Moved by the user: the plot stays where they left it as the
            // series grows.
            plot.move_view(|view, _| Viewport {
                visible: 5.0,
                ..view
            });
            let left = looks();
            refit.fit(&plot, "tvl", 14);
            assert_eq!(looks(), left);
            // Another series starts over on the whole of it, and is
            // followed again.
            refit.fit(&plot, "fees", 14);
            assert_eq!(looks(), Viewport::showing(14.0));
            refit.fit(&plot, "fees", 15);
            assert_eq!(looks(), Viewport::showing(15.0));
            // A series of one point or none still has a plot to show.
            refit.fit(&plot, "none", 0);
            assert_eq!(looks(), Viewport::showing(2.0));
        });
        root.dispose();
    }
}
