//! Widget sessions: a widget's data lives as long as the widget is in the
//! workspace, not as long as it is on screen.
//!
//! A widget's view is made and disposed often: another page is shown, the
//! app starts with the widget on a page nobody opened yet. What it streams
//! and keeps (subscriptions, watches, buffers, sort, selection) must not go
//! with the view, or a hidden widget would stop streaming and start over
//! when shown. So that state lives in the widget's *session*:
//!
//! - One session per widget, keyed by its [`WidgetId`], made the first time
//!   a view of the widget attaches ([`Sessions::attach`]).
//! - A session has an NSH owner of its own (a root under the data services,
//!   so it sees their context), not a view's: what its state makes (signals,
//!   effects, a `Subscription::release_on_cleanup`, a task from `spawn`)
//!   lives as long as the session. The owner's context names the widget
//!   ([`Consumer`]), so the data asked for under it is known to be its.
//! - Views attach and detach; the session knows whether any attached view
//!   is open (its tab is the one its pane shows) and whether anybody can see
//!   it: the app's window may be minimized, on another workspace, or a
//!   browser's tab in the background ([`SessionScope::is_visible`]).
//!   Rendering-only work (frame batching, display clocks, copying data into
//!   view signals) goes in [`SessionScope::while_visible`], which runs it
//!   only while it shows. What the first frame needs when the window comes
//!   back, and would have to be asked for again (a price followed live),
//!   goes in [`SessionScope::while_open`]. What nobody has to look at for it
//!   to matter (alerts, notifications, fills, histories) goes in neither.
//! - The registry follows the workspace ([`Sessions::follow`]): a session
//!   is released when its widget leaves the workspace (tab closed, pane
//!   removed, page cleared or deleted, a layout imported), and disposed once
//!   its last view has detached too. Widgets never release anything.
//!
//! A widget gets its state with [`WidgetView::state`]: get-or-create one
//! value of a type per session, made under the session's owner on first use
//! and the same `Rc` for every later view.

use std::{
    any::{Any, TypeId, type_name},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use nsh_core::{element::create_root, platform::Lifecycle, prelude::*};

use super::net::Consumer;

/// How long the app is in the background before its widgets count as
/// hidden: a window that is away for a moment (some compositors suspend one
/// while they switch workspaces) stops nothing and starts nothing again.
const HIDDEN_AFTER: Duration = Duration::from_secs(2);

/// One widget instance, for this run of the app: what its session is keyed
/// by.
///
/// Not saved. Every tab that enters the workspace (loaded, imported or
/// created) gets a fresh id that no other widget of this run had, so a
/// widget made after an import or a page clear can never inherit an old
/// widget's session, even when the layout reuses page and tab ids. A
/// widget's id must change whenever it stops being the same widget (when
/// tabs get a widget type, changing it makes a new id).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId(u64);

impl WidgetId {
    /// An id no widget of this run had.
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The widget as the data it asks for names it (the connection panel).
impl From<WidgetId> for Consumer {
    fn from(widget: WidgetId) -> Self {
        Self::Widget(widget.0)
    }
}

impl fmt::Display for WidgetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "w{}", self.0)
    }
}

/// Every widget's session. Cloning is cheap and shares the registry.
#[derive(Clone)]
pub struct Sessions(Rc<Registry>);

struct Registry {
    /// What sessions are made under: their roots see its context.
    owner: Owner,
    /// Whether anybody can see the app ([`on_screen`]).
    on_screen: ReadSignal<bool>,
    sessions: RefCell<HashMap<WidgetId, Rc<Core>>>,
    next_view: Cell<u64>,
}

struct Core {
    widget: WidgetId,
    /// Everything the session made; disposed when the session is.
    owner: Owner,
    /// Whether any attached view is open (owned by `owner`).
    open: Signal<bool>,
    /// Whether one is, and the app on screen (owned by `owner`).
    visible: Memo<bool>,
    /// The attached views and whether each is open.
    views: RefCell<Vec<(u64, bool)>>,
    /// The widget's states, one per type.
    states: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
    /// The states being made right now (a state asking for itself).
    making: RefCell<Vec<TypeId>>,
    /// Its widget left the workspace; disposed once no view is attached.
    released: Cell<bool>,
    disposed: Cell<bool>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

impl Sessions {
    /// A registry whose sessions are made under the current owner (the
    /// data services'), and see its context.
    pub fn new() -> Self {
        Self(Rc::new(Registry {
            owner: Owner::current(),
            on_screen: on_screen(),
            sessions: RefCell::new(HashMap::new()),
            next_view: Cell::new(0),
        }))
    }

    /// Attaches a view of `widget` to its session, made now if this is the
    /// widget's first view. `open` (a value, signal or closure) is whether
    /// this view is the one its pane shows; whether anybody can see the
    /// window is not the caller's to say. It is followed under the current
    /// owner (the view's), so call this while making the view. The view
    /// stays attached until the returned handle drops
    /// ([`WidgetView::release_on_cleanup`] ties it to the view).
    pub fn attach(&self, widget: WidgetId, open: impl IntoReactive<bool>) -> WidgetView {
        let core = self.session(widget);
        let id = self.0.next_view.get() + 1;
        self.0.next_view.set(id);
        let open = open.into_reactive();
        let shown = untracked(|| open.get());
        core.views.borrow_mut().push((id, shown));
        core.refresh();
        let weak = Rc::downgrade(&core);
        effect(move || {
            let shown = open.get();
            if let Some(core) = weak.upgrade() {
                untracked(|| core.show(id, shown));
            }
        });
        WidgetView { core, id }
    }

    /// Releases the session of every widget not in `live`.
    pub fn retain(&self, live: &HashSet<WidgetId>) {
        let gone: Vec<Rc<Core>> = self
            .0
            .sessions
            .borrow_mut()
            .extract_if(|widget, _| !live.contains(widget))
            .map(|(_, core)| core)
            .collect();
        // Outside the borrow: disposing runs the sessions' cleanups.
        for core in gone {
            core.release();
        }
    }

    /// Keeps the sessions in step with the workspace: `live` (the widgets
    /// in it) runs now and whenever what it reads changes, and every other
    /// session is released ([`Self::retain`]). Owned by the current owner.
    ///
    /// It is an effect, so it runs after the views of a change were made
    /// again: a closed tab's view has detached by the time its session is
    /// released.
    pub fn follow(&self, live: impl Fn() -> HashSet<WidgetId> + 'static) {
        let sessions = self.clone();
        effect(move || {
            let live = live();
            untracked(|| sessions.retain(&live));
        });
    }

    /// How many sessions there are.
    pub fn len(&self) -> usize {
        self.0.sessions.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether `widget` has a session.
    pub fn contains(&self, widget: WidgetId) -> bool {
        self.0.sessions.borrow().contains_key(&widget)
    }

    /// Whether `widget`'s session has a view that can be seen (tracked);
    /// `None` without a session.
    pub fn is_visible(&self, widget: WidgetId) -> Option<bool> {
        let core = self.0.sessions.borrow().get(&widget).cloned()?;
        Some(core.visible.try_get().unwrap_or(false))
    }

    /// Disposes every session (the app is going away).
    pub(crate) fn shutdown(&self) {
        let all: Vec<Rc<Core>> = self
            .0
            .sessions
            .borrow_mut()
            .drain()
            .map(|(_, core)| core)
            .collect();
        for core in all {
            core.released.set(true);
            core.dispose();
        }
    }

    /// `widget`'s session, made if it has none.
    fn session(&self, widget: WidgetId) -> Rc<Core> {
        if let Some(core) = self.0.sessions.borrow().get(&widget) {
            return core.clone();
        }
        let on_screen = self.0.on_screen;
        let (owner, (open, visible)) = self.0.owner.run(|| {
            create_root(|| {
                // Whatever is asked for under the session is the widget's.
                provide_context(Consumer::from(widget));
                let open = signal(false);
                let visible = computed(move || open.get() && on_screen.try_get().unwrap_or(false));
                (open, visible)
            })
        });
        let core = Rc::new(Core {
            widget,
            owner,
            open,
            visible,
            views: RefCell::new(Vec::new()),
            states: RefCell::new(HashMap::new()),
            making: RefCell::new(Vec::new()),
            released: Cell::new(false),
            disposed: Cell::new(false),
        });
        self.0.sessions.borrow_mut().insert(widget, core.clone());
        log::debug!("Lattice: session of widget {widget} made");
        core
    }
}

/// Whether anybody can see the app, under the current owner: false once it
/// has been in the background for [`HIDDEN_AFTER`], true again at once.
///
/// The background is the platform's word ([`lifecycle`]): the window
/// minimized or hidden, on another workspace or virtual desktop, covered,
/// the session locked, or the page's tab not the browser's active one, each
/// where the system says so. Where it does not (a Wayland compositor that
/// never suspends a window), the app counts as seen.
fn on_screen() -> ReadSignal<bool> {
    let seen = signal(true);
    let away = computed(|| lifecycle() == Lifecycle::Background);
    effect(move || {
        if away.get() {
            // Owned by this run: it ends if the app is back before.
            spawn(async move {
                timer(HIDDEN_AFTER).await;
                seen.try_set(false);
            });
        } else {
            seen.set(true);
        }
    });
    seen.read_only()
}

impl Core {
    fn scope(&self) -> SessionScope {
        SessionScope {
            widget: self.widget,
            owner: self.owner,
            open: self.open.read_only(),
            visible: self.visible,
        }
    }

    /// Whether the session is open, from its views.
    fn refresh(&self) {
        let open = self.views.borrow().iter().any(|(_, shown)| *shown);
        self.open.try_set(open);
    }

    fn show(&self, view: u64, shown: bool) {
        let changed = match self
            .views
            .borrow_mut()
            .iter_mut()
            .find(|(id, _)| *id == view)
        {
            Some((_, was)) if *was != shown => {
                *was = shown;
                true
            }
            _ => false,
        };
        if changed {
            self.refresh();
        }
    }

    fn detach(&self, view: u64) {
        self.views.borrow_mut().retain(|(id, _)| *id != view);
        self.refresh();
        if self.released.get() && self.views.borrow().is_empty() {
            self.dispose();
        }
    }

    fn release(&self) {
        self.released.set(true);
        log::debug!("Lattice: session of widget {} released", self.widget);
        // A view still attached keeps using it until it detaches.
        if self.views.borrow().is_empty() {
            self.dispose();
        }
    }

    fn dispose(&self) {
        if self.disposed.replace(true) {
            return;
        }
        // Its effects, subscriptions and tasks end first, then the states.
        self.owner.dispose();
        let states = std::mem::take(&mut *self.states.borrow_mut());
        drop(states);
    }
}

/// One view's attachment to its widget's session: how the view gets the
/// widget's state. The session outlives every view, but is never disposed
/// while one is attached. Dropping it detaches the view.
#[must_use = "dropping a widget view detaches it at once"]
pub struct WidgetView {
    core: Rc<Core>,
    id: u64,
}

impl WidgetView {
    pub fn widget(&self) -> WidgetId {
        self.core.widget
    }

    /// The widget's state of type `S`: made by `init` under the session's
    /// owner the first time any view asks, and the same value for every
    /// view after, as long as the widget is in the workspace. `init` may
    /// keep `scope` for later (it is `Copy`).
    ///
    /// # Panics
    ///
    /// When `init` asks for the state it is making.
    pub fn state<S: 'static>(&self, init: impl FnOnce(SessionScope) -> S) -> Rc<S> {
        let core = &self.core;
        let ty = TypeId::of::<S>();
        let made = core.states.borrow().get(&ty).cloned();
        if let Some(state) = made.and_then(|state| state.downcast::<S>().ok()) {
            return state;
        }
        assert!(
            !core.making.borrow().contains(&ty),
            "the session state `{}` of widget {} asked for itself while being made",
            type_name::<S>(),
            core.widget
        );
        /// Takes the type off `making`, on a panic in `init` too.
        struct Making<'a>(&'a Core, TypeId);
        impl Drop for Making<'_> {
            fn drop(&mut self) {
                self.0.making.borrow_mut().retain(|ty| *ty != self.1);
            }
        }
        core.making.borrow_mut().push(ty);
        let _making = Making(core, ty);
        let scope = core.scope();
        let state = Rc::new(core.owner.run(|| init(scope)));
        core.states
            .borrow_mut()
            .insert(ty, state.clone() as Rc<dyn Any>);
        state
    }

    /// The session's handle (see [`SessionScope`]).
    pub fn scope(&self) -> SessionScope {
        self.core.scope()
    }

    /// Keeps the view attached until the current owner (the view) is
    /// cleaned up, instead of until this handle drops.
    pub fn release_on_cleanup(self) {
        cleanup(move || drop(self));
    }
}

impl Drop for WidgetView {
    fn drop(&mut self) {
        self.core.detach(self.id);
    }
}

/// A session's handle for its state: which widget, whether it shows, and
/// a place to make what must live as long as the session. `Copy`, so a
/// state can keep it. Once the session is gone, it reads as hidden and
/// what is made under it is disposed at once.
#[derive(Clone, Copy)]
pub struct SessionScope {
    widget: WidgetId,
    owner: Owner,
    open: ReadSignal<bool>,
    visible: Memo<bool>,
}

impl SessionScope {
    pub fn widget(&self) -> WidgetId {
        self.widget
    }

    /// Whether an attached view of the widget is open (tracked), whether or
    /// not anybody can see the app.
    pub fn is_open(&self) -> bool {
        self.open.try_get().unwrap_or(false)
    }

    /// Whether an attached view of the widget can be seen (tracked): it is
    /// open, and the app is on screen.
    pub fn is_visible(&self) -> bool {
        self.visible.try_get().unwrap_or(false)
    }

    /// Runs `work` each time the widget becomes visible, under an owner
    /// disposed when it hides or the session goes: the place for rendering
    /// only work (per-frame batching, display clocks, copying data into
    /// view signals), so a hidden widget keeps its data but does none of it.
    /// `work` runs untracked; what it starts is its own business to stop
    /// with `cleanup`.
    pub fn while_visible(&self, work: impl Fn() + 'static) {
        let scope = *self;
        self.run_while(move || scope.is_visible(), work);
    }

    /// [`Self::while_visible`], and on while the app is out of sight: for
    /// what the widget must have the moment its window comes back and would
    /// have to ask for again. It makes nothing for the view.
    pub fn while_open(&self, work: impl Fn() + 'static) {
        let scope = *self;
        self.run_while(move || scope.is_open(), work);
    }

    /// Runs `work` each time `on` (tracked) comes to say yes, under an owner
    /// disposed when it says no or the session goes, as
    /// [`Self::while_visible`] does: for work that has another reason to go
    /// on than being looked at.
    pub fn run_while(&self, on: impl Fn() -> bool + 'static, work: impl Fn() + 'static) {
        self.owner.run(|| {
            let on = computed(on);
            effect(move || {
                if on.try_get().unwrap_or(false) {
                    let (shown, ()) = create_root(|| ());
                    cleanup(move || shown.dispose());
                    shown.run(&work);
                }
            });
        });
    }

    /// Runs `f` under the session's owner, wherever it is called from (a
    /// view's press handler): what it makes, a new subscription with
    /// `release_on_cleanup` say, lives as long as the session rather than
    /// the view.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        self.owner.run(f)
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::time::Clock;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;

    /// Two widgets, the second's tab hidden, and how often each kind of
    /// work of theirs started and whether it is on: `seen` is
    /// `while_visible`'s, `open` is `while_open`'s, `told` that of a widget
    /// with a reason of its own.
    #[component]
    fn Pane() -> impl IntoElement {
        let sessions = Sessions::new();
        let first = signal(true);
        let row = |name: &'static str, open: Memo<bool>| {
            let widget = sessions.attach(WidgetId::fresh(), open);
            let scope = widget.scope();
            widget.release_on_cleanup();
            let work = |what: &'static str| {
                let (starts, on) = (signal(0_u32), signal(false));
                let said = move || {
                    let on = if on.get() { "on" } else { "off" };
                    format!("{name} {what} {on}, started {}", starts.get())
                };
                let run = move || {
                    starts.update(|starts| *starts += 1);
                    on.set(true);
                    cleanup(move || {
                        on.try_set(false);
                    });
                };
                (said, run)
            };
            let (seen, run) = work("seen");
            scope.while_visible(run);
            let (opened, run) = work("open");
            scope.while_open(run);
            let (told, run) = work("told");
            scope.run_while(move || scope.is_visible() || name == "first", run);
            view()
                .child(text(seen))
                .child(text(opened))
                .child(text(told))
        };
        view()
            .child(row("first", computed(move || first.get())))
            .child(row("second", computed(move || !first.get())))
            .child(
                crate::ui::button("Other tab", crate::ui::Tone::Normal)
                    .on_press(move || first.update(|first| *first = !*first)),
            )
    }

    fn start() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Pane>());
        config.clock = Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Other tab").unwrap();
        app.settle();
        app
    }

    fn goes(app: &mut Headless, lifecycle: Lifecycle) {
        app.set_environment("the window", |env| env.lifecycle = lifecycle)
            .unwrap();
        app.settle();
    }

    #[track_caller]
    fn all_show(app: &Headless, shown: &[&str]) {
        for shown in shown {
            assert!(app.shows(shown), "{shown}: {:?}", app.screen().texts());
        }
    }

    #[test]
    fn a_widget_whose_window_nobody_can_see_does_no_work_for_the_screen() {
        let mut app = start();
        let looked_at = ["first seen on, started 1", "second seen off, started 0"];
        all_show(&app, &looked_at);
        // Another window has the focus: this one is still there to be seen.
        goes(&mut app, Lifecycle::Inactive);
        app.run_for(Duration::from_secs(10)).unwrap();
        all_show(&app, &looked_at);

        // Out of sight, only what shows stops.
        goes(&mut app, Lifecycle::Background);
        app.run_for(Duration::from_secs(3)).unwrap();
        all_show(
            &app,
            &[
                "first seen off, started 1",
                "first open on, started 1",
                "first told on, started 1",
                "second open off, started 0",
            ],
        );
        // Back, without waiting for anything.
        goes(&mut app, Lifecycle::Active);
        all_show(
            &app,
            &[
                "first seen on, started 2",
                "first open on, started 1",
                "first told on, started 1",
                "second seen off, started 0",
            ],
        );
    }

    #[test]
    fn a_window_away_for_a_moment_stops_nothing() {
        let mut app = start();
        for _ in 0..5 {
            goes(&mut app, Lifecycle::Background);
            app.run_for(Duration::from_millis(1_500)).unwrap();
            goes(&mut app, Lifecycle::Active);
            app.run_for(Duration::from_millis(100)).unwrap();
        }
        app.run_for(Duration::from_secs(10)).unwrap();
        all_show(&app, &["first seen on, started 1"]);
    }

    #[test]
    fn a_tab_that_comes_to_show_out_of_sight_waits_for_the_window() {
        let mut app = start();
        goes(&mut app, Lifecycle::Background);
        app.run_for(Duration::from_secs(3)).unwrap();
        app.press("Other tab").unwrap();
        app.settle();
        all_show(
            &app,
            &[
                "first open off, started 1",
                "second open on, started 1",
                "second seen off, started 0",
                "second told off, started 0",
            ],
        );
        goes(&mut app, Lifecycle::Active);
        all_show(
            &app,
            &["first seen off, started 1", "second seen on, started 1"],
        );
    }
}
