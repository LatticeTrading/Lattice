//! Sharing a layout from the Layout Manager's panel, and what this device
//! shared so far.
//!
//! - [`panel`] is the form ([`Manager::begin_sharing`]): what is shared, its
//!   name and what it is for, whether Community lists it, and whether the
//!   connected wallet signs it. Once it is shared the same panel shows its code
//!   and its link, which is copied right away.
//! - [`list`] is what this device shared ([`Manager::open_shares`]), each with
//!   its link to copy and a × that takes it from everybody.
//!
//! Every setting of the layout's widgets goes with it ([`shared::Along`] is what
//! the form says of that), and nobody's name: a wallet may sign it instead. It is
//! asked for before anything is sent, and only while the form shows: leaving it
//! ends the asking, and nothing is shared.
//!
//! The key that removes a layout is said once, in the answer to sharing it. So
//! the request belongs to nobody's view: it goes on when the panel closes, and
//! the first thing done with its answer is to save the key. What came of it is
//! then said wherever the panel is ([`Manager::report`]). Only while the form
//! still shows does its link go to the clipboard: what somebody copied
//! meanwhile is theirs.

use std::{collections::BTreeMap, future::Future, time::Duration};

use alloy::{
    primitives::{Address, hex},
    signers::Signer,
};
use nsh_core::{LineHeight, prelude::*, time::unix_ms};

use super::{BAR_HEIGHT, Face, Manager, PANEL_WIDTH, back_row, page_number};
use crate::{
    data::{
        DataServices,
        ferris::{
            Ferris, LayoutSummary, NewLayout,
            layouts::{
                BAD_SIGNATURE, DESCRIPTION_LIMIT, NAME_LIMIT, NOT_FOUND, RATE_LIMITED, Signed,
                TOO_LARGE, WRONG_KEY,
            },
        },
        net::{ApiError, ErrorKind, TaskHandle, sanitize},
        portfolio::short_address,
        wallet::{Reach, Wallet, describe_signing},
    },
    layout::shared::{self, Along},
    storage::{self, StoredShare, StoredWorkspace},
    theme,
    ui::{self, Side, Tone},
    widgets::common::{
        access::{Voice, stacked, strip},
        accounts::WalletNames,
        bitcoin::counted,
    },
};

/// The description's field: three lines of it.
const DESCRIPTION_HEIGHT: Points = px(68.0);
/// The row of a layout's code, once it is shared.
const CODE_HEIGHT: Points = px(56.0);
/// The cell at a row's far edge.
const END_WIDTH: Points = px(60.0);
/// A layout this device shared: its name and code over how it stands.
const SHARE_HEIGHT: Points = px(44.0);
/// The × that removes one.
const REMOVE_WIDTH: Points = px(36.0);
/// What is above and below what the list scrolls: the shell's padding, the
/// bar, the panel's title, "Back", what is said in two lines, and as much
/// again as the padding under the panel.
const AROUND: f32 = 8.0 + BAR_HEIGHT.0 + 40.0 + ui::ROW_HEIGHT.0 + 44.0 + 12.0;
/// How many of the layouts shared last are asked how often they were opened:
/// each is a request, one after the other.
const MOST_COUNTED: usize = 24;
/// What a server answers that keeps nothing itself, and so no layouts.
const STORE_OFF: &str = "RECORDER_OFF";
const NOT_AVAILABLE: &str = "Shared layouts are not available yet.";
const NO_CONNECTION: &str = "No connection to Lattice's server.";

/// How a layout this device shared stands on the server.
#[derive(Clone, Copy, PartialEq)]
enum Standing {
    /// How often it was opened.
    Opened(u64),
    Gone,
}

/// How far sharing a layout has come: there is one at a time.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The form is being filled.
    Form,
    /// The wallet is asking its user to sign it.
    Signing,
    /// It is on its way, and nothing stops it.
    Sending,
}

/// The form, what was shared with it last, and what this device shared.
#[derive(Clone, Copy)]
pub(super) struct Share {
    /// None for a bar rendered on its own, which can ask nobody.
    ferris: Stored<Option<Ferris>>,
    /// None there too.
    wallet: Stored<Option<Wallet>>,
    /// Whether the bar's wallet panel is open, where one is connected.
    pub(super) wallet_open: Signal<bool>,
    /// The id of the page the form shares; `None` shares them all.
    page: Signal<Option<usize>>,
    name: Signal<String>,
    description: Signal<String>,
    listed: Signal<bool>,
    /// The account it is to be signed by: nobody's until the user says so, nor
    /// another's once the wallet changes accounts.
    signs: Signal<Option<Address>>,
    stage: Signal<Stage>,
    /// The asking of the wallet.
    signing: Stored<Option<TaskHandle>>,
    /// The layout just shared, which the panel shows in place of the form.
    shared: Signal<Option<LayoutSummary>>,
    /// What this device shared, newest first.
    kept: Signal<Vec<StoredShare>>,
    /// By code, as far as the server said.
    standing: Signal<BTreeMap<String, Standing>>,
    /// The code of the one that is asked about before it is removed.
    doubted: Signal<Option<String>>,
    /// The codes of those being removed.
    removing: Signal<Vec<String>>,
    counting: Stored<Option<TaskHandle>>,
}

impl Share {
    pub(super) fn new() -> Self {
        let services = DataServices::try_get();
        Self {
            ferris: stored(services.as_ref().map(|services| services.ferris.clone())),
            wallet: stored(services.map(|services| services.wallet)),
            wallet_open: signal(false),
            page: signal(None),
            name: signal(String::new()),
            description: signal(String::new()),
            listed: signal(false),
            signs: signal(None),
            stage: signal(Stage::Form),
            signing: stored(None),
            shared: signal(None),
            kept: signal(storage::load_shared_layouts()),
            standing: signal(BTreeMap::new()),
            doubted: signal(None),
            removing: signal(Vec::new()),
            counting: stored(None),
        }
    }

    /// The panel shows something else, or nothing. What is typed stays, and
    /// what is on its way goes on; the wallet is no longer waited for.
    pub(super) fn leave(self) {
        self.stop_signing();
        self.shared.set(None);
        self.doubted.set(None);
        drop(self.counting.replace(None));
    }

    /// Waits for the wallet no longer, if it does: nothing is shared.
    fn stop_signing(self) {
        if self.stage.get_untracked() == Stage::Signing {
            self.stage.set(Stage::Form);
        }
        drop(self.signing.replace(None));
    }

    /// How many layouts this device shared (tracked).
    pub(super) fn count(self) -> usize {
        self.kept.with(Vec::len)
    }

    /// The connected account, when it is to sign what is shared (tracked).
    fn signer(self) -> Option<Address> {
        let connected = self.wallet.with(|wallet| wallet.as_ref()?.account())?;
        (self.signs.get() == Some(connected.address)).then_some(connected.address)
    }

    /// Whether the form can be filled, and sent (tracked).
    fn is_open(self) -> bool {
        self.stage.get() == Stage::Form
    }

    /// Empties the form of what was of one layout.
    fn empty(self) {
        self.name.set(String::new());
        self.description.set(String::new());
        self.listed.set(false);
        self.signs.set(None);
    }

    /// Asks how often what this device shared was opened, in place of any
    /// asking before.
    fn ask_standing(self) {
        let Some(ferris) = self.ferris.get() else {
            return;
        };
        let codes: Vec<_> = self.kept.with_untracked(|kept| {
            let codes = kept.iter().map(|share| share.code.clone());
            codes.take(MOST_COUNTED).collect()
        });
        let counting = TaskHandle::spawn(async move {
            for code in codes {
                let standing = match ferris.shared_layout(&code).await {
                    Ok(layout) => Standing::Opened(layout.summary.uses),
                    Err(error) if error.code == NOT_FOUND => Standing::Gone,
                    // It would say the same of the next.
                    Err(_) => return,
                };
                self.standing.update(|known| {
                    known.insert(code, standing);
                });
            }
        });
        self.counting.replace(Some(counting));
    }
}

impl Manager {
    /// Opens the form for the page `page` of `workspace`, or with `None` for
    /// all of them; while a layout is on its way, the form of that one.
    pub(super) fn begin_sharing(self, workspace: &StoredWorkspace, page: Option<usize>) {
        batch(|| {
            self.show(Face::Share);
            let share = self.share;
            if share.stage.get_untracked() == Stage::Sending {
                return;
            }
            if share.page.get_untracked() != page {
                share.empty();
                share.page.set(page);
            }
            // Before anything is typed for a layout that cannot go.
            if let Err(error) = shared::shareable(workspace, page) {
                self.report(true, error);
            }
        });
    }

    /// Opens the list of what this device shared.
    pub(super) fn open_shares(self) {
        batch(|| {
            self.show(Face::Shares);
            self.share.ask_standing();
        });
    }

    /// Shares what the form says, once the wallet signed it when it is to.
    fn send_shared(self, workspace: Signal<StoredWorkspace>) {
        let share = self.share;
        let name = one_line(share.name, NAME_LIMIT);
        if name.is_empty() || !untracked(|| share.is_open()) {
            return;
        }
        let page = share.page.get_untracked();
        let layout = match workspace.with_untracked(|state| shared::shareable(state, page)) {
            Ok(layout) => layout,
            Err(error) => return self.report(true, error),
        };
        let description = one_line(share.description, DESCRIPTION_LIMIT);
        let mut layout = NewLayout {
            name,
            description: (!description.is_empty()).then_some(description),
            public: share.listed.get_untracked(),
            layout,
            signed: None,
        };
        let signs = untracked(|| share.signer());
        let Some(wallet) = share.wallet.get().filter(|_| signs.is_some()) else {
            return self.post(layout);
        };
        batch(|| {
            self.feedback.set(None);
            share.stage.set(Stage::Signing);
        });
        // Dropped as the form is left, so an answer to that shares nothing.
        let signing = TaskHandle::spawn(async move {
            match signature(&wallet, &layout).await {
                Ok(signed) => {
                    layout.signed = Some(signed);
                    self.post(layout);
                }
                Err(why) => batch(|| {
                    share.stage.set(Stage::Form);
                    self.report(true, format!("{why} Nothing was shared."));
                }),
            }
        });
        share.signing.replace(Some(signing));
    }

    /// Sends `layout`, whose answer is waited for whatever becomes of the panel.
    fn post(self, layout: NewLayout) {
        let share = self.share;
        let Some(ferris) = share.ferris.get() else {
            return batch(|| {
                share.stage.set(Stage::Form);
                self.report(true, NO_CONNECTION);
            });
        };
        batch(|| {
            self.feedback.set(None);
            share.stage.set(Stage::Sending);
        });
        outliving(async move {
            let answer = ferris.share_layout(&layout).await;
            // The key first, whatever became of the panel.
            let answer = answer.map(|sharing| {
                let (kept, saved) = keep(&sharing.summary, sharing.key);
                (sharing.summary, kept, saved)
            });
            if self.open.try_get().is_none() {
                return;
            }
            let shows = self.face.get_untracked() == Face::Share;
            match answer {
                Err(error) => batch(|| {
                    share.stage.set(Stage::Form);
                    self.report(true, not_shared(&layout.name, &error));
                }),
                Ok((summary, kept, saved)) => {
                    let (name, code) = (summary.name.clone(), summary.code.clone());
                    let link = link_of(&summary.slug, &code);
                    batch(|| {
                        share.stage.set(Stage::Form);
                        share.empty();
                        share.kept.set(kept);
                        if shows {
                            share.shared.set(Some(summary));
                        }
                        if saved {
                            self.report(false, format!("“{name}” is shared. Its code is {code}."));
                        } else {
                            self.report(true, unsaved(&name));
                        }
                    });
                    if shows {
                        self.copy_shared(&name, &code, link, saved).await;
                    }
                }
            }
        });
    }

    /// Copies the `link` of the layout just shared, and says so, unless there
    /// is worse to say (its key is not `saved`).
    async fn copy_shared(self, name: &str, code: &str, link: String, saved: bool) {
        let written = set_clipboard_text(link).await;
        let shows = self
            .share
            .shared
            .try_get()
            .flatten()
            .is_some_and(|shown| shown.code == code);
        if !shows || !saved {
            return;
        }
        if written == ClipboardWrite::Failed {
            self.report(
                true,
                format!("“{name}” is shared. The clipboard did not take its link; copy it above."),
            );
        } else {
            self.report(false, format!("“{name}” is shared, and its link copied."));
        }
    }

    /// Copies `text`, which is called `what`, and says whether the clipboard
    /// took it.
    fn copy(self, what: String, text: String) {
        let written = set_clipboard_text(text.clone());
        spawn(async move {
            if written.await == ClipboardWrite::Failed {
                self.report(
                    true,
                    format!("The clipboard did not take the {what}. It is {text}"),
                );
            } else {
                self.report(false, format!("Copied the {what}."));
            }
        });
    }

    /// Takes the layout `gone` from everybody, by its key.
    fn remove_shared(self, gone: StoredShare) {
        let share = self.share;
        share.doubted.set(None);
        let Some(ferris) = share.ferris.get() else {
            return self.report(true, NO_CONNECTION);
        };
        batch(|| {
            self.feedback.set(None);
            share
                .removing
                .update(|removing| removing.push(gone.code.clone()));
        });
        outliving(async move {
            let answer = ferris.remove_layout(&gone.code, &gone.key).await;
            let said = match &answer {
                Ok(()) => Ok(format!("“{}” is removed.", gone.name)),
                Err(error) if error.code == NOT_FOUND => {
                    Ok(format!("“{}” was gone already.", gone.name))
                }
                Err(error) => Err(not_removed(&gone.name, error)),
            };
            let kept = said.is_ok().then(|| forget(&gone.code));
            if self.open.try_get().is_none() {
                return;
            }
            batch(|| {
                share
                    .removing
                    .update(|removing| removing.retain(|code| *code != gone.code));
                if let Some(kept) = kept {
                    share.kept.set(kept);
                }
                match said {
                    Ok(said) => self.report(false, said),
                    Err(said) => self.report(true, said),
                }
            });
        });
    }
}

/// The signature of `layout` by the account connected to `wallet`, which asks
/// its user; why there is none, for people.
async fn signature(wallet: &Wallet, layout: &NewLayout) -> Result<Signed, String> {
    let signer = wallet
        .signer()
        .ok_or("The wallet is no longer connected.")?;
    let time = unix_ms() as u64;
    let message = layout.message(time);
    let signature = signer
        .sign_message(message.as_bytes())
        .await
        .map_err(|error| describe_signing(&error))?;
    let address = signer.address();
    // What Ferris would refuse: a contract's wallet signs with another key.
    let signed_by = signature.recover_address_from_msg(message.as_bytes()).ok();
    if signed_by != Some(address) {
        return Err(
            "The signature is not this account's. A contract wallet cannot sign.".to_owned(),
        );
    }
    Ok(Signed {
        address,
        time,
        signature: hex::encode_prefixed(signature.as_bytes()),
    })
}

/// Runs `future` to its end, whatever becomes of the view that started it.
fn outliving(future: impl Future<Output = ()> + 'static) {
    drop(Owner::detached().run(|| spawn(future)));
}

/// The link to a layout: by its name in links, or by its code when it has none.
fn link_of(slug: &str, code: &str) -> String {
    shared::link_to(if slug.is_empty() { code } else { slug })
}

/// What is typed in a field, on one line of `most` characters.
fn one_line(field: Signal<String>, most: usize) -> String {
    let words = field.with_untracked(|text| {
        let words: Vec<_> = text.split_whitespace().collect();
        words.join(" ")
    });
    sanitize(&words, most)
}

/// Saves the layout just shared with its `key`: what this device shared now,
/// and whether that is saved. Another window may have shared since this one
/// started, so what is saved is read again.
fn keep(summary: &LayoutSummary, key: String) -> (Vec<StoredShare>, bool) {
    let mut kept = storage::load_shared_layouts();
    kept.insert(
        0,
        StoredShare {
            code: summary.code.clone(),
            slug: summary.slug.clone(),
            name: summary.name.clone(),
            public: summary.public,
            created: summary.created_ms.unwrap_or_else(unix_ms),
            key,
        },
    );
    let saved = storage::save_shared_layouts(&kept);
    if let Err(error) = &saved {
        log::error!("Lattice: the key of a shared layout is not saved: {error}");
    }
    (kept, saved.is_ok())
}

/// Forgets the layout `code`: what this device shared without it.
fn forget(code: &str) -> Vec<StoredShare> {
    let mut kept = storage::load_shared_layouts();
    kept.retain(|share| share.code != code);
    if let Err(error) = storage::save_shared_layouts(&kept) {
        log::warn!("Lattice: a removed layout is not forgotten: {error}");
    }
    kept
}

fn unsaved(name: &str) -> String {
    format!(
        "“{name}” is shared, but its key could not be saved. To remove it, do so before Lattice \
         closes."
    )
}

/// Whether the server has no shared layouts at all.
fn is_unavailable(error: &ApiError) -> bool {
    error.is_unserved() || error.code == STORE_OFF
}

/// Why the layout `name` was not shared.
fn not_shared(name: &str, error: &ApiError) -> String {
    match error.code.as_str() {
        _ if is_unavailable(error) => NOT_AVAILABLE.to_owned(),
        RATE_LIMITED => {
            let next = error.retry_after.map_or_else(
                || "Try again later.".to_owned(),
                |wait| format!("The next one can go in {}.", in_words(wait)),
            );
            format!("Too many layouts were shared. {next}")
        }
        TOO_LARGE => format!("“{name}” is too large to share."),
        // Its time is this device's.
        BAD_SIGNATURE => "The server did not take the signature. Nothing was shared. Check this \
                          device's clock, and try again."
            .to_owned(),
        // It may have arrived, and only the answer not.
        _ if matches!(error.kind, ErrorKind::Timeout | ErrorKind::InvalidResponse) => {
            format!("Lattice's server gave no clear answer. “{name}” may be shared all the same.")
        }
        _ if error.is_outage() => NO_CONNECTION.to_owned(),
        _ => format!("“{name}” was not shared: {}", error.message),
    }
}

/// Why the layout `name` was not removed.
fn not_removed(name: &str, error: &ApiError) -> String {
    match error.code.as_str() {
        _ if is_unavailable(error) => NOT_AVAILABLE.to_owned(),
        WRONG_KEY => format!("“{name}” was not removed: the server does not take its key."),
        _ if error.is_outage() => NO_CONNECTION.to_owned(),
        _ => format!("“{name}” was not removed: {}", error.message),
    }
}

/// A wait in whole minutes, or hours when it is long, rounded up: who waits
/// that long is let through.
fn in_words(wait: Duration) -> String {
    let minutes = wait.as_secs().div_ceil(60).max(1);
    if minutes <= 90 {
        counted(minutes as f64, "minute", "minutes")
    } else {
        counted(minutes.div_ceil(60) as f64, "hour", "hours")
    }
}

/// The form, or the layout it just shared, below `anchor`.
pub(super) fn panel(
    workspace: Signal<StoredWorkspace>,
    manager: Manager,
    anchor: &ElementRef,
) -> Overlay {
    let shared = manager.share.shared;
    let body = view()
        .test_id("share-layout")
        .flex_col()
        .child(back_row(manager))
        .child(dynamic(move || match shared.get() {
            Some(summary) => done(manager, &summary),
            None => form(workspace, manager),
        }));
    ui::floating_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        "Share Layout",
        move || manager.close(),
        body,
    )
}

fn form(workspace: Signal<StoredWorkspace>, manager: Manager) -> View {
    let share = manager.share;
    let field = |value: Signal<String>, name: &'static str, most: usize| {
        ui::text_field(value)
            .flex_1()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(name)
            .max_length(most as u32)
            .readonly(move || !share.is_open())
            .on_change(move |_: &str| manager.feedback.set(None))
    };
    let row = |name| ui::label_column_row(name).h(ui::ROW_HEIGHT + px(1.0));
    let send = dynamic(move || {
        let stage = share.stage.get();
        let says = match stage {
            Stage::Form => "Share layout",
            Stage::Signing => "Waiting for the wallet…",
            Stage::Sending => "Sharing…",
        };
        ui::button(says, Tone::Accent)
            .h(ui::ROW_HEIGHT)
            .w_full()
            .border_t_1()
            .border_color(theme::BORDER)
            .test_id("share-send")
            .disabled(move || {
                stage != Stage::Form || share.name.with(|name| name.trim().is_empty())
            })
            .on_press(move || manager.send_shared(workspace))
    });
    // The account that was to sign is gone, whatever its wallet still answers.
    effect(move || {
        if share.stage.get() == Stage::Signing && share.signer().is_none() {
            untracked(|| {
                share.stop_signing();
                manager.report(
                    true,
                    "The wallet was disconnected or changed accounts. Nothing was shared.",
                );
            });
        }
    });
    let along = computed(move || {
        let page = share.page.get();
        workspace.with(|state| Along::of(state, page))
    });
    let connected = computed(move || {
        let account = share.wallet.with(|wallet| wallet.as_ref()?.account())?;
        Some(account.address)
    });
    let rows = stacked(vec![
        ui::label_column_row("Shares").child(
            text(move || {
                let page = share.page.get();
                workspace.with(|state| what_is_shared(state, page))
            })
            .flex_1()
            .min_w(px(0.0))
            .px(px(10.0))
            .number_of_lines(1),
        ),
        row("Name").child(
            field(share.name, "Name", NAME_LIMIT)
                .placeholder("Required")
                .test_id("share-name")
                .on_submit(move |_: &str| manager.send_shared(workspace)),
        ),
        row("About").h(DESCRIPTION_HEIGHT + px(1.0)).child(
            field(share.description, "Description", DESCRIPTION_LIMIT)
                .multiline(true)
                .h(DESCRIPTION_HEIGHT)
                .py(px(10.0))
                .placeholder("What it is for, if you like")
                .test_id("share-description"),
        ),
        ui::check_row(
            "List in Community",
            move || share.listed.get(),
            move || !share.is_open(),
            move || share.listed.update(|listed| *listed = !*listed),
        )
        .h(ui::ROW_HEIGHT + px(1.0))
        .tooltip(ui::hint(|| {
            "Everybody can find it there. When off, only people with its code or link can."
                .to_owned()
        })),
    ]);
    let goes = view()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .test_id("share-along")
        .child(
            text(move || along.with(|along| goes_along(along, connected.get())))
                .line_height(LineHeight::Multiple(1.5)),
        );
    view()
        .flex_col()
        .child(rows)
        .child(sign_row(share, connected))
        .child(goes)
        .child(asked(share))
        .child(feedback(manager))
        .child(send)
}

/// The row that has the `connected` account sign what is shared; without one,
/// the row that leads to connecting it. Nothing in a bar on its own.
fn sign_row(share: Share, connected: Memo<Option<Address>>) -> impl IntoElement {
    let names = WalletNames::get();
    dynamic(move || {
        if share.wallet.with(|wallet| wallet.is_none()) {
            return None;
        }
        let row = match connected.get() {
            Some(address) => {
                let text = format!("{address:#x}");
                let called = names.name_of(&text).unwrap_or_else(|| short_address(&text));
                ui::check_row(
                    format!("Sign as {called}"),
                    move || share.signs.get() == Some(address),
                    move || !share.is_open(),
                    move || {
                        share.signs.update(|signs| {
                            *signs = (*signs != Some(address)).then_some(address);
                        });
                    },
                )
                .tooltip(ui::hint(move || {
                    format!(
                        "{address}\nYour wallet signs that you shared it, and everybody sees this \
                         address with it. It costs nothing and sends nothing."
                    )
                }))
            }
            None => view()
                .w_full()
                .flex_row()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .px(px(10.0))
                        .text_size(px(11.0))
                        .text_color(theme::TEXT_MUTED)
                        .child(text("A connected wallet can sign it.").truncate()),
                )
                .child(
                    end_cell("Connect")
                        .label("Connect a wallet to sign the layout")
                        .on_press(move || share.wallet_open.set(true)),
                ),
        };
        Some(
            row.h(ui::ROW_HEIGHT + px(1.0))
                .border_t_1()
                .border_color(theme::BORDER)
                .test_id("share-sign"),
        )
    })
}

/// What the wallet is waited for, while it is.
fn asked(share: Share) -> impl IntoElement {
    dynamic(move || {
        if share.stage.get() != Stage::Signing {
            return None;
        }
        let wallet = share.wallet.get()?;
        let name = wallet.connected()?.wallet.name;
        let asks = match wallet.reach() {
            Reach::Page => format!("Sign the message in {name}."),
            Reach::Browser => format!("Sign the message in {name}, in your browser."),
        };
        Some(
            strip(asks, Voice::Waiting)
                .border_t_1()
                .border_color(theme::BORDER),
        )
    })
}

/// What goes with the layout and what does not, for people; `connected` is the
/// address of the wallet connected here, which its user may not think of.
fn goes_along(along: &Along, connected: Option<Address>) -> String {
    let mut said = "All settings of its widgets go with it.".to_owned();
    let mine = connected.is_some_and(|address| along.wallets.contains(&format!("{address:#x}")));
    let wallets = along.wallets.len();
    if wallets > 0 {
        let counted = counted(wallets as f64, "watched wallet", "watched wallets");
        let go = if wallets == 1 { "goes" } else { "go" };
        let which = match (mine, wallets) {
            (false, _) => "",
            (true, 1) => ": the connected one",
            (true, _) => ", the connected one among them",
        };
        said.push_str(&format!(" {counted} {go} too{which}."));
    }
    if along.unasked {
        said.push_str(" Order confirmation stays on for whoever opens it.");
    }
    said
}

/// What the form shares of `state`, for people.
fn what_is_shared(state: &StoredWorkspace, page: Option<usize>) -> String {
    let Some(id) = page else {
        let all = state.pages.len();
        let filled = state.pages.iter().filter(|page| !page.grid.is_blank());
        return match filled.count() {
            filled if filled == all => format!("All {all} layouts"),
            filled => format!("{filled} of {all} layouts, the others are empty"),
        };
    };
    page_number(state, id).map_or_else(
        || "A layout that is gone".to_owned(),
        |number| format!("Layout {number}"),
    )
}

/// The layout just shared: how it is found, each way with a cell that copies
/// it.
fn done(manager: Manager, summary: &LayoutSummary) -> View {
    let code = summary.code.clone();
    let link = link_of(&summary.slug, &code);
    let shown = link
        .strip_prefix("https://")
        .unwrap_or(link.as_str())
        .to_owned();
    let whole = link.clone();
    let copies = |what: &'static str, copied: String| {
        end_cell("Copy")
            .label(format!("Copy the {what}"))
            .on_press(move || manager.copy(what.to_owned(), copied.clone()))
    };
    let found = if summary.public {
        "It is listed in Community. Anyone with the code or the link can open it too."
    } else {
        "Anyone with the code or the link can open it. It is not listed in Community."
    };
    view()
        .flex_col()
        .child(
            view()
                .h(CODE_HEIGHT)
                .w_full()
                .flex_row()
                .items_center()
                .child(
                    text(code.clone())
                        .flex_1()
                        .min_w(px(0.0))
                        .px(px(10.0))
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .select_text()
                        .test_id("shared-code"),
                )
                .child(copies("code", code)),
        )
        .child(
            view()
                .h(ui::ROW_HEIGHT + px(1.0))
                .w_full()
                .flex_row()
                .items_center()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(
                    text(shown)
                        .flex_1()
                        .min_w(px(0.0))
                        .px(px(10.0))
                        .truncate()
                        .text_size(px(11.0))
                        .select_text()
                        .tooltip(ui::hint(move || whole.clone()))
                        .test_id("shared-link"),
                )
                .child(copies("link", link)),
        )
        .child(
            strip(found, Voice::Plain)
                .border_t_1()
                .border_color(theme::BORDER),
        )
        .child(feedback(manager))
        .child(shares_row(manager))
}

/// The cell at a row's far edge that copies something, or leads somewhere.
fn end_cell(says: &'static str) -> View {
    ui::button(says, Tone::Normal)
        .min_w(END_WIDTH)
        .flex_none()
        .justify_center()
        .border_l_1()
        .border_color(theme::BORDER)
}

/// What came of the last press.
fn feedback(manager: Manager) -> impl IntoElement {
    dynamic(move || {
        manager.feedback.get().map(|feedback| {
            let voice = if feedback.error {
                Voice::Failed
            } else {
                Voice::Passed
            };
            strip(feedback.message, voice)
                .border_t_1()
                .border_color(theme::BORDER)
                .selectable(true)
        })
    })
}

/// The row that leads to the list of what this device shared.
pub(super) fn shares_row(manager: Manager) -> View {
    ui::button("Shared from this device", Tone::Normal)
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Shared from this device")
        .on_press(move || manager.open_shares())
        .child(view().flex_1())
        .child(
            text(move || manager.share.count().to_string())
                .pr(px(10.0))
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        )
        .child(text("›").text_color(theme::TEXT_FAINT))
}

/// What this device shared, below `anchor`.
pub(super) fn list(manager: Manager, anchor: &ElementRef) -> Overlay {
    let share = manager.share;
    let rows = dynamic(move || {
        let kept = share.kept.get();
        if kept.is_empty() {
            return strip("Nothing is shared from this device.", Voice::Plain);
        }
        let doubted = share.doubted.get();
        let mut rows = Vec::with_capacity(kept.len() + 1);
        for entry in kept {
            let asks = doubted.as_ref() == Some(&entry.code);
            rows.push(line(manager, &entry));
            if asks {
                rows.push(question(manager, entry));
            }
        }
        stacked(rows)
    });
    let body = view()
        .test_id("shared-layouts")
        .flex_col()
        .child(back_row(manager))
        .child(
            scroll()
                .max_h(move || px((window().height.0 - AROUND).max(160.0)))
                .role(AccessibilityRole::List)
                .label("Layouts shared from this device")
                .child(rows),
        )
        .child(feedback(manager));
    ui::floating_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        "Shared from This Device",
        move || manager.close(),
        body,
    )
}

/// A layout this device shared: its name and code over how it stands, the
/// cell that copies its link and the one that removes it.
fn line(manager: Manager, entry: &StoredShare) -> View {
    let share = manager.share;
    let StoredShare { code, name, .. } = entry;
    let listed = if entry.public { "listed" } else { "not listed" };
    let stands = {
        let code = code.clone();
        move || {
            if share.removing.with(|removing| removing.contains(&code)) {
                return "Removing…".to_owned();
            }
            match share.standing.with(|known| known.get(&code).copied()) {
                None => listed.to_owned(),
                Some(Standing::Gone) => "no longer there".to_owned(),
                Some(Standing::Opened(0)) => format!("{listed} · not opened yet"),
                Some(Standing::Opened(uses)) => {
                    let uses = counted(uses as f64, "time", "times");
                    format!("{listed} · opened {uses}")
                }
            }
        }
    };
    let copy = {
        let (name, link) = (name.clone(), link_of(&entry.slug, code));
        end_cell("Copy link")
            .label(format!("Copy the link of {name}"))
            .on_press(move || manager.copy(format!("link of “{name}”"), link.clone()))
    };
    let remove = {
        let (code, removed) = (code.clone(), code.clone());
        ui::button("×", Tone::Quiet)
            .w(REMOVE_WIDTH)
            .flex_none()
            .justify_center()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(format!("Remove {name}"))
            .disabled(move || share.removing.with(|removing| removing.contains(&removed)))
            .on_press(move || {
                batch(|| {
                    manager.feedback.set(None);
                    share.doubted.set(Some(code.clone()));
                });
            })
    };
    let whole = name.clone();
    view()
        .h(SHARE_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .test_id(&format!("shared-{code}"))
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .justify_center()
                .gap(px(2.0))
                .px(px(10.0))
                .tooltip(ui::hint(move || whole.clone()))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(11.0))
                        .child(text(name.clone()).flex_1().min_w(px(0.0)).truncate())
                        .child(
                            text(code.clone())
                                .flex_none()
                                .select_text()
                                .text_color(theme::TEXT_MUTED),
                        ),
                )
                .child(
                    text(stands)
                        .truncate()
                        .tabular_nums()
                        .text_size(px(10.0))
                        .text_color(theme::TEXT_MUTED),
                ),
        )
        .child(copy)
        .child(remove)
}

/// Asks before `entry` is taken from everybody.
fn question(manager: Manager, entry: StoredShare) -> View {
    let asks = format!(
        "Remove “{}”? Its code and link stop working for everybody.",
        entry.name
    );
    let half = |label: &'static str, tone| ui::button(label, tone).flex_1().justify_center();
    view()
        .flex_col()
        .flex_none()
        .child(strip(asks, Voice::Waiting).role(AccessibilityRole::Alert))
        .child(
            view()
                .h(ui::ROW_HEIGHT + px(1.0))
                .flex_row()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(
                    half("Cancel", Tone::Normal).on_press(move || manager.share.doubted.set(None)),
                )
                .child(
                    half("Remove layout", Tone::Danger)
                        .border_l_1()
                        .border_color(theme::BORDER)
                        .on_press(move || manager.remove_shared(entry.clone())),
                ),
        )
}

#[cfg(test)]
mod tests;
