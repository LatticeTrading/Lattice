//! The wallet card ([`WalletCard`]): what one wallet is, wherever it was
//! pressed. The app has one, which the shell provides and shows over the
//! workspace; anything that shows a wallet opens it with the wallet's
//! account ([`opens_card`]), and pressing another wallet moves the card to
//! that one.
//!
//! Top to bottom:
//!
//! - the wallet's name, a field whose every change is kept
//!   ([`WalletNames`]);
//! - its exchange and its whole address, with the cell that copies it;
//! - how the report of its positions stands, while there is something to
//!   say of it: that it is loading, or the exchange's error;
//! - what its account is worth, and its open positions, the one worth the
//!   most first ([`Portfolio::watch_margin`], the request every widget that
//!   watches the account shares; it is held while the card shows it);
//! - `Linked`, on an exchange where an owner's accounts are addresses of
//!   their own ([`links`]): the wallet's master, its sub-accounts and the
//!   agents it approved, each of which a press moves the card to;
//! - `Add to group`, a checklist of the address groups with the name of one
//!   to make under it, and `Open in…`, a menu of the widgets that show an
//!   account
//!   ([`Widget::WITH_ACCOUNT`](crate::widgets::host::Widget::WITH_ACCOUNT)):
//!   picking one adds a pane of it with this account to the page shown, and
//!   closes the card.

use std::rc::Rc;

use nsh_core::{
    overlay::{Align, Placement},
    prelude::*,
};

use super::{
    Standing, Tone,
    frame::{note, venue_name},
    groups::{AddressGroups, NAME_LENGTH, WalletNames},
    made, shown,
};
use crate::{
    data::{
        Portfolio,
        net::Watch,
        portfolio::{Account, Direction, MarginAccount, Position},
    },
    format, layout,
    storage::StoredWorkspace,
    theme,
    ui::{self, Tone as Reads},
    widgets::{
        WidgetKind, WidgetSettings,
        common::{LogoStyle, exchange_logo},
    },
};

mod links;
#[cfg(test)]
mod tests;

const TITLE: &str = "Wallet card";
/// The widest the card is.
const PANEL_WIDTH: f32 = 480.0;
/// How wide the cell after the address is.
const COPY_WIDTH: f32 = 60.0;
/// The label column of the account's value, and the list's fixed columns:
/// the widest value and profit of an account of hundreds of millions.
const LABEL_WIDTH: Points = px(110.0);
const VALUE_WIDTH: f32 = 116.0;
const PNL_WIDTH: f32 = 192.0;
/// The height of the list's titles, with the line under them, and of a
/// position's line.
const TITLE_HEIGHT: f32 = 29.0;
const LINE_HEIGHT: f32 = 28.0;
/// How high the list of positions is, whatever it holds, so the card does
/// not grow as they arrive: [`LINES`] lines, the last without the line under
/// it (the card's controls draw that seam), and less in a window too short
/// for the rest of the card ([`AROUND_LIST`]) with it.
const LINES: usize = 8;
const LIST_HEIGHT: f32 = LINES as f32 * LINE_HEIGHT - 1.0;
const AROUND_LIST: f32 = 300.0;
/// A menu's row, and the tallest the groups' list grows before it scrolls.
const MENU_ROW: f32 = 30.0;
const GROUPS_HEIGHT: f32 = 224.0;
/// How the card draws the exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The app's wallet card: whose it is, while it is open.
#[derive(Clone, Copy)]
pub(crate) struct WalletCard(Signal<Option<Account>>);

impl WalletCard {
    /// Makes the card under the current owner (the shell) and provides it to
    /// everything made under it from now on.
    pub(crate) fn provide() -> Self {
        let card = Self(signal(None));
        provide_context(card);
        card
    }

    /// The card the shell provided, or `None` outside the shell (a
    /// component rendered on its own, as some tests do).
    pub(crate) fn try_get() -> Option<Self> {
        use_context::<Self>()
    }

    /// Opens it on `account`, or moves it there when it is open.
    pub(crate) fn open(self, account: Account) {
        self.0.set(Some(account));
    }

    fn close(self) {
        self.0.set(None);
    }

    /// The card while it is open, over accounts `portfolio` reports; what
    /// `Open in…` picks is added to `workspace`.
    pub(crate) fn view(
        self,
        workspace: Signal<StoredWorkspace>,
        portfolio: Portfolio,
    ) -> impl IntoElement {
        let open = computed(move || self.0.with(Option::is_some));
        dynamic(move || {
            let portfolio = portfolio.clone();
            open.get().then(|| {
                // Another wallet's is made in the same panel, which stays
                // where it was dragged.
                let body = dynamic(move || {
                    let account = self.0.get()?;
                    Some(body(self, workspace, &portfolio, &account))
                });
                let width = px((window().width.0 - 16.0).clamp(320.0, PANEL_WIDTH));
                ui::centered_panel(width, TITLE, move || self.close(), body)
            })
        })
    }
}

/// `block`, which shows the wallet of `account` and is called `named` for
/// assistive tech, as a button that opens the wallet's card.
pub(crate) fn opens_card(
    block: View,
    account: &Account,
    named: impl Fn() -> String + 'static,
) -> View {
    let account = account.clone();
    wallet_button(block, named, move |card| card.open(account.clone()))
}

/// [`opens_card`] for a wallet that may not be known until it is asked
/// for: `press` hears a press, with the card to open.
pub(crate) fn wallet_button(
    block: View,
    named: impl Fn() -> String + 'static,
    press: impl Fn(WalletCard) + 'static,
) -> View {
    let block = block.label(named);
    let Some(card) = WalletCard::try_get() else {
        return block.role(AccessibilityRole::Text);
    };
    block
        .role(AccessibilityRole::Button)
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .on_press(move || press(card))
}

/// The card of `account`'s wallet, under its title bar.
fn body(
    card: WalletCard,
    workspace: Signal<StoredWorkspace>,
    portfolio: &Portfolio,
    account: &Account,
) -> View {
    let exchange = venue_name(portfolio, &account.venue);
    let watched = portfolio
        .watch_margin(account)
        .map(Watch::release_on_cleanup);
    let standing = computed(move || match &watched {
        Ok(state) => state.with(Standing::of),
        Err(unavailable) => Standing::Unavailable(*unavailable),
    });
    let report = move || match &watched {
        Ok(state) => state.with(|state| state.data.clone()),
        Err(_) => None,
    };
    let worth = move || report().and_then(|report| report.equity);
    let lines = computed(move || report().map(|report| lines_of(&report)));

    let value = ui::sized_label_column_row("Account value", LABEL_WIDTH)
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id("wallet-card-value")
        .tooltip(ui::hint(move || {
            match (report().is_some(), worth()) {
                (true, None) => "The exchange does not report what this account is worth",
                (false, _) => "No report of this account yet",
                _ => "The margin account: its collateral, with what its open positions have made",
            }
            .to_owned()
        }))
        .child(
            text(move || shown(worth(), format::usd))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM),
        );
    let links = links::linked(card, portfolio, account);
    let around = AROUND_LIST + if links.is_some() { links::HEIGHT } else { 0.0 };
    let venue = {
        let exchange = exchange.clone();
        computed(move || exchange.clone())
    };
    view()
        .test_id("wallet-card")
        .flex_col()
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .child(name_field(account))
        .child(address_row(account, exchange))
        .child(note(venue, standing, "positions"))
        .child(value)
        .child(positions(lines, around))
        .children(links)
        .child(actions(card, workspace, account))
}

/// The wallet's name. Every change of it is kept as it is typed, so there
/// is nothing to confirm and nothing to lose by closing the card.
fn name_field(account: &Account) -> impl IntoElement {
    let names = WalletNames::get();
    let address = account.address.clone();
    let named = untracked(|| names.name_of(&address));
    // What it calls itself is what to call it while it has no other name.
    let asks = {
        let address = address.clone();
        move || {
            let called = names.public_name(&address);
            called.map_or_else(
                || "Name this wallet".to_owned(),
                |public| format!("Name this wallet ({} on Hyperliquid)", public.name),
            )
        }
    };
    let draft = signal(named.unwrap_or_default());
    ui::text_field(draft)
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .placeholder(asks)
        .label("Wallet name")
        .test_id("wallet-card-name")
        .max_length(NAME_LENGTH as u32)
        .on_change(move |typed: &str| names.rename(&address, typed))
}

/// The wallet's exchange and its whole address, with the cell that copies
/// it.
fn address_row(account: &Account, exchange: String) -> View {
    let address = account.address.clone();
    let whole = address.clone();
    let copied = signal(false);
    let copy = {
        let address = address.clone();
        dynamic(move || {
            let address = address.clone();
            let says = if copied.get() { "Copied" } else { "Copy" };
            Some(
                ui::button(says, Reads::Normal)
                    .w(px(COPY_WIDTH))
                    .flex_none()
                    .justify_center()
                    .border_l_1()
                    .border_color(theme::BORDER)
                    .label("Copy the wallet's address")
                    .test_id("wallet-card-copy")
                    .on_press(move || {
                        let written = set_clipboard_text(address.clone());
                        // Said only once the clipboard took it.
                        spawn(async move {
                            copied.set(written.await != ClipboardWrite::Failed);
                        });
                    }),
            )
        })
    };
    view()
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .tooltip(ui::hint(move || whole.clone()))
                .child(exchange_logo(&account.venue, LOGO))
                .child(text(exchange).flex_none().number_of_lines(1))
                .child(
                    text(address)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .tabular_nums()
                        .select_text()
                        .text_color(theme::TEXT_MUTED),
                ),
        )
        .child(copy)
}

/// An open position as the card lists it.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    instrument: String,
    direction: Direction,
    /// How many times its margin it may be worth (`20x`), empty when not
    /// reported.
    leverage: String,
    value: String,
    pnl: String,
    /// What colors [`Self::pnl`]; `None` when it is not reported.
    tone: Option<Tone>,
}

/// The positions of `report`, the one worth the most first and those of
/// unknown worth last.
fn lines_of(report: &MarginAccount) -> Vec<Line> {
    let mut held: Vec<&Position> = report.positions.iter().collect();
    let worth = |position: &Position| position.value.unwrap_or(f64::NEG_INFINITY);
    held.sort_by(|a, b| worth(b).total_cmp(&worth(a)));
    held.into_iter()
        .map(|position| Line {
            instrument: position.instrument.clone(),
            direction: position.direction,
            leverage: position.leverage.map_or_else(String::new, |leverage| {
                format!("{}x", format::quantity(leverage.value))
            }),
            value: shown(position.value, format::usd),
            pnl: made(position),
            tone: position.unrealized_pnl.map(Tone::of),
        })
        .collect()
}

/// What a list of the card's, or a column of one, is titled.
fn title(name: &'static str) -> Text {
    text(name)
        .number_of_lines(1)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// The list of open positions under its titles; that there are none, once a
/// report says so (`lines` is `None` before one has arrived). `around` is how
/// high the rest of the card is.
fn positions(lines: Memo<Option<Vec<Line>>>, around: f32) -> View {
    // A window too narrow for the card keeps the market and its profit.
    let narrow = computed(|| window().width.0 < PANEL_WIDTH + 16.0);
    let titles = row(
        TITLE_HEIGHT,
        narrow,
        view()
            .test_id("wallet-card-count")
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(title("Open positions"))
            .child(
                // How many, since the list may go on out of sight.
                text(move || {
                    lines.with(|lines| match lines {
                        Some(lines) if !lines.is_empty() => lines.len().to_string(),
                        _ => String::new(),
                    })
                })
                .text_size(px(10.0))
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
            )
            .into_element(),
        title("Value").into_element(),
        title("PnL (ROE)").into_element(),
    )
    .bg(theme::SURFACE);
    let list = dynamic(move || {
        let lines = lines.get()?;
        // The last of a list that fills its room ends on the controls' line.
        let fills = lines.len() >= LINES;
        let last = lines.len().saturating_sub(1);
        Some(if lines.is_empty() {
            view()
                .test_id("wallet-card-empty")
                .px(px(10.0))
                .py(px(10.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Text)
                .child(text("No open positions"))
        } else {
            view()
                .test_id("wallet-card-positions")
                .w_full()
                .flex_col()
                .role(AccessibilityRole::List)
                .label("Open positions")
                .children(
                    lines
                        .iter()
                        .enumerate()
                        .map(|(at, held)| {
                            let line = line(held, narrow);
                            if fills && at == last {
                                line.border_b(px(0.0))
                            } else {
                                line
                            }
                        })
                        .collect::<Vec<_>>(),
                )
        })
    });
    view().w_full().flex_none().flex_col().child(titles).child(
        scroll()
            .w_full()
            .flex_none()
            .h(move || px((window().height.0 - around).clamp(LINE_HEIGHT, LIST_HEIGHT)))
            .child(view().w_full().flex_col().child(list)),
    )
}

/// A row of the list, `height` high with the line under it: the market,
/// then what it is worth (not while the card is `narrow`) and what it has
/// made, at the right of their columns.
fn row(
    height: f32,
    narrow: Memo<bool>,
    market: AnyElement,
    value: AnyElement,
    pnl: AnyElement,
) -> View {
    let figure = |width: f32| {
        view()
            .h_full()
            .w(px(width))
            .flex_none()
            .flex_row()
            .items_center()
            .justify_end()
            .px(px(10.0))
            .border_l_1()
            .border_color(theme::BORDER)
    };
    view()
        .h(px(height))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .child(market),
        )
        .child(
            figure(VALUE_WIDTH)
                .style_when(move || narrow.get(), |style| style.hidden())
                .child(value),
        )
        .child(figure(PNL_WIDTH).child(pnl))
}

/// The line of the position `held`.
fn line(held: &Line, narrow: Memo<bool>) -> View {
    let side = match held.direction {
        Direction::Long => theme::POSITIVE,
        Direction::Short => theme::NEGATIVE,
    };
    let figure = |figure: &str| {
        text(figure.to_owned())
            .number_of_lines(1)
            .tabular_nums()
            .select_text()
    };
    let whole = held.instrument.clone();
    let market = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            text(held.instrument.clone())
                .min_w(px(0.0))
                .truncate()
                .select_text()
                .font_weight(FontWeight::SEMIBOLD)
                .tooltip(ui::hint(move || whole.clone())),
        )
        .child(
            text(held.direction.label())
                .flex_none()
                .number_of_lines(1)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.6))
                .uppercase()
                .text_color(side),
        )
        .child(
            text(held.leverage.clone())
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_FAINT),
        );
    let tone = held.tone;
    row(
        LINE_HEIGHT,
        narrow,
        market.into_element(),
        figure(&held.value).into_element(),
        figure(&held.pnl)
            .text_color(move || Tone::color(tone))
            .into_element(),
    )
}

/// The card's two controls, as equal halves, each with the menu it opens.
fn actions(card: WalletCard, workspace: Signal<StoredWorkspace>, account: &Account) -> View {
    let (grouping, opening) = (signal(false), signal(false));
    let (group_anchor, open_anchor) = (element_ref(), element_ref());
    let half = |says: &'static str, id: &str, open: Signal<bool>, anchor: &ElementRef| {
        ui::button(says, Reads::Normal)
            .element_ref(anchor)
            .flex_1()
            .justify_center()
            .label(says)
            .test_id(id)
            .accessibility_state(move || AccessibilityState {
                expanded: Some(open.get()),
                has_popup: true,
                ..Default::default()
            })
            .style_when(move || open.get(), |style| style.text_color(theme::ACCENT))
            .on_press(move || open.update(|open| *open = !*open))
    };
    let groups = {
        let accounts: Rc<[Account]> = Rc::new([account.clone()]);
        dynamic(move || {
            grouping
                .get()
                .then(|| menu(&group_anchor, Align::Start, grouping, group_list(&accounts)))
        })
    };
    let widgets = {
        let account = account.clone();
        dynamic(move || {
            opening.get().then(|| {
                let list = widget_list(card, workspace, &account);
                menu(&open_anchor, Align::End, opening, list)
            })
        })
    };
    view()
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(half(
            "Add to group",
            "wallet-card-group",
            grouping,
            &group_anchor,
        ))
        .child(
            half("Open in…", "wallet-card-open", opening, &open_anchor)
                .border_l_1()
                .border_color(theme::BORDER),
        )
        .child(groups)
        .child(widgets)
}

/// The box of a menu that hangs from its half (`anchor`) while `open`: in
/// an overlay, so it takes its presses wherever it hangs. What it lists is
/// the caller's to put in it.
fn menu(anchor: &ElementRef, align: Align, open: Signal<bool>, content: View) -> Overlay {
    overlay()
        .anchor(anchor)
        .placement(Placement::Bottom)
        .align(align)
        .offset(px(0.0))
        .on_press_outside(move |_: &Point<Points>| open.set(false))
        .on_cancel(move || open.set(false))
        .child(
            content
                .w(px(PANEL_WIDTH / 2.0))
                .flex_col()
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT),
        )
}

/// What `Add to group` opens: the address groups, those that watch every one
/// of `accounts` checked (a press adds them or takes them out), over the name
/// of one to make with them in.
fn group_list(accounts: &Rc<[Account]>) -> View {
    let groups = AddressGroups::get();
    let names = computed(move || {
        groups.with(|groups| {
            groups
                .all()
                .iter()
                .map(|group| group.name.clone())
                .collect::<Vec<_>>()
        })
    });
    let none = computed(move || names.with(Vec::is_empty));
    let list = {
        let accounts = accounts.clone();
        dynamic(move || {
            let rows = names.get().into_iter().enumerate().map(|(at, name)| {
                let (row, accounts) = ((name.clone(), accounts.clone()), accounts.clone());
                let holds = computed(move || {
                    let (name, accounts) = &row;
                    groups.with(|groups| accounts.iter().all(|one| groups.holds(name, one)))
                });
                ui::check_row(
                    name.clone(),
                    move || holds.get(),
                    || false,
                    move || {
                        let on = !holds.get_untracked();
                        groups.update(|groups| {
                            for account in accounts.iter() {
                                groups.hold(&name, account, on);
                            }
                        });
                    },
                )
                .test_id(&format!("wallet-card-group-{at}"))
            });
            Some(
                view()
                    .w_full()
                    .flex_col()
                    .py(px(4.0))
                    .children(rows.collect::<Vec<_>>()),
            )
        })
    };

    let draft = signal(String::new());
    let make: Rc<dyn Fn()> = {
        let accounts = accounts.clone();
        Rc::new(move || {
            let typed = draft.get_untracked();
            let mut made = false;
            groups.update(|groups| {
                // One of that name is used instead of made again.
                if let Some(name) = groups.add(&typed) {
                    for account in accounts.iter() {
                        groups.hold(&name, account, true);
                    }
                    made = true;
                }
            });
            if made {
                draft.set(String::new());
            }
        })
    };
    let (submit, press) = (make.clone(), make);
    view()
        .test_id("wallet-card-groups")
        .role(AccessibilityRole::Menu)
        .label("Address groups")
        .child(
            scroll()
                .w_full()
                .max_h(px(GROUPS_HEIGHT))
                .style_when(move || none.get(), |style| style.hidden())
                .child(view().w_full().flex_col().child(list)),
        )
        .child(
            view()
                .h(ui::ROW_HEIGHT)
                .w_full()
                .flex_none()
                .flex_row()
                .style_when(
                    move || !none.get(),
                    |style| style.border_t_1().border_color(theme::BORDER),
                )
                .child(
                    ui::text_field(draft)
                        .flex_1()
                        // With no group yet, a name is all there is to give.
                        .auto_focus(none.get_untracked())
                        .placeholder("New group")
                        .label("New group name")
                        .test_id("wallet-card-group-name")
                        .max_length(NAME_LENGTH as u32)
                        .on_submit(move |_: &str| submit()),
                )
                .child(
                    ui::button("Add", Reads::Normal)
                        .w(px(COPY_WIDTH))
                        .flex_none()
                        .justify_center()
                        .border_l_1()
                        .border_color(theme::BORDER)
                        .label("Make the group with this wallet")
                        .test_id("wallet-card-group-add")
                        .on_press(move || press()),
                ),
        )
}

/// What `Open in…` opens: every widget that shows an account. A press adds
/// a pane of it with `account` to the page shown and closes the card.
fn widget_list(card: WalletCard, workspace: Signal<StoredWorkspace>, account: &Account) -> View {
    let rows = WidgetKind::ALL
        .iter()
        .filter_map(|kind| WidgetSettings::showing(*kind, account))
        .map(|settings| {
            let kind = settings.kind();
            view()
                .h(px(MENU_ROW))
                .w_full()
                .flex_row()
                .items_center()
                .px(px(10.0))
                .role(AccessibilityRole::Menuitem)
                .label(format!("Open in {}", kind.title()))
                .test_id(&format!("wallet-card-open-{}", kind.id()))
                .hover(|style| style.bg(theme::SURFACE))
                .active(|style| style.bg(theme::BORDER))
                .on_press(move || {
                    let settings = settings.clone();
                    batch(|| {
                        card.close();
                        workspace.update(|state| {
                            layout::spawn_with(state, settings);
                            layout::persist(state);
                        });
                    });
                })
                .child(text(kind.title()).number_of_lines(1))
        });
    view()
        .test_id("wallet-card-widgets")
        .py(px(4.0))
        .role(AccessibilityRole::Menu)
        .label("Open in")
        .children(rows.collect::<Vec<_>>())
}
