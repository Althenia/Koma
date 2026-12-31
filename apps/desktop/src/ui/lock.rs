use super::*;
use argon2::{Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier};
#[cfg(target_os = "macos")]
use koma_provider::vault;
#[cfg(target_os = "macos")]
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool},
};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use windows::{
    Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    },
    Win32::{Foundation::HWND, System::WinRT::IUserConsentVerifierInterop},
    core::{HSTRING, factory},
};
#[cfg(windows)]
use windows_future::IAsyncOperation;
use zeroize::Zeroizing;

type Outcome<T> = Result<T, &'static str>;
#[cfg(windows)]
const VAULT: &str = "Cannot read the app lock. Check Windows Credential Manager and retry.";
#[cfg(target_os = "macos")]
const VAULT: &str = "Cannot read the app lock. Delete app-lock.json in ~/Library/Application Support/Koma and retry.";
#[cfg(windows)]
const SAVE: &str = "Windows could not save this change. The previous lock still applies.";
#[cfg(target_os = "macos")]
const SAVE: &str = "macOS could not save this change. The previous lock still applies.";
#[cfg(windows)]
const NO_HELLO: &str = "Windows Hello is unavailable. Use the app password.";
#[cfg(target_os = "macos")]
const NO_HELLO: &str = "Touch ID is unavailable. Use the app password.";
#[cfg(windows)]
const BIOMETRIC: &str = "Windows Hello";
#[cfg(target_os = "macos")]
const BIOMETRIC: &str = "Touch ID";
#[cfg(windows)]
const USE_BIOMETRIC: &str = "Use Windows Hello";
#[cfg(target_os = "macos")]
const USE_BIOMETRIC: &str = "Use Touch ID";
const WRONG: &str = "Incorrect app password. Try again.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum BiometricResult {
    Verified,
    Canceled,
    Unavailable,
}

#[cfg(windows)]
impl From<UserConsentVerificationResult> for BiometricResult {
    fn from(value: UserConsentVerificationResult) -> Self {
        match value {
            UserConsentVerificationResult::Verified => Self::Verified,
            UserConsentVerificationResult::Canceled => Self::Canceled,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Record {
    verifier: String,
    hello: bool,
}

impl Record {
    fn hash(&self) -> Outcome<PasswordHash> {
        let hash = PasswordHash::new(&self.verifier).map_err(|_| VAULT)?;
        if hash.algorithm.as_str() != "argon2id"
            || hash.version != Some(19)
            || Params::try_from(&hash.params).map_err(|_| VAULT)? != Params::DEFAULT
            || hash
                .hash
                .as_ref()
                .is_none_or(|h| h.len() != Params::DEFAULT_OUTPUT_LEN)
            || hash.salt.is_none()
        {
            return Err(VAULT);
        }
        Ok(hash)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Unlock,
    Set,
    Remove,
    EnableHello,
    DisableHello,
    Hello,
}

#[derive(Clone)]
struct Gate {
    record: Outcome<Option<Record>>,
    locked: bool,
}

impl Gate {
    fn restore(data: Outcome<Option<Vec<u8>>>) -> Self {
        let record = data.and_then(|bytes| {
            bytes
                .map(|raw| {
                    let record: Record = serde_json::from_slice(&raw).map_err(|_| VAULT)?;
                    record.hash()?;
                    Ok(record)
                })
                .transpose()
        });
        Self {
            locked: !matches!(record, Ok(None)),
            record,
        }
    }

    fn locked(&self) -> bool {
        self.locked
    }
    fn enabled(&self) -> bool {
        matches!(self.record, Ok(Some(_)))
    }
    fn uses_hello(&self) -> bool {
        matches!(&self.record, Ok(Some(record)) if record.hello)
    }
    fn background(&mut self) {
        self.locked = !matches!(self.record, Ok(None));
    }

    fn password(&self, action: Operation, current: &str, new: &str, repeat: &str) -> Outcome<Self> {
        let mut next = self.clone();
        let record = next.record.as_mut().map_err(|_| VAULT)?;
        if self.locked != (action == Operation::Unlock) {
            return Err("Unlock Koma first.");
        }
        if let Some(existing) = record {
            Argon2::default()
                .verify_password(current.as_bytes(), &existing.hash()?)
                .map_err(|_| WRONG)?;
        } else if action != Operation::Set {
            return Err(VAULT);
        }
        match action {
            Operation::Unlock => next.locked = false,
            Operation::Set => {
                if new.trim().chars().count() < 8 {
                    return Err("Use at least 8 characters for the app password.");
                }
                if new != repeat {
                    return Err("The new passwords do not match.");
                }
                let verifier = Argon2::default()
                    .hash_password(new.as_bytes())
                    .map_err(|_| SAVE)?
                    .to_string();
                *record = Some(Record {
                    verifier,
                    hello: record.as_ref().is_some_and(|r| r.hello),
                });
            }
            Operation::Remove => *record = None,
            Operation::EnableHello | Operation::DisableHello => {
                record.as_mut().ok_or(VAULT)?.hello = action == Operation::EnableHello
            }
            Operation::Hello => return Err(NO_HELLO),
        }
        Ok(next)
    }

    fn hello(&self, result: BiometricResult) -> Outcome<Self> {
        if !self.locked || !self.uses_hello() {
            return Err(NO_HELLO);
        }
        match result {
            BiometricResult::Verified => Ok(Self {
                locked: false,
                record: self.record.clone(),
            }),
            BiometricResult::Canceled => {
                #[cfg(windows)]
                {
                    Err("Windows Hello canceled. Koma is still locked.")
                }
                #[cfg(target_os = "macos")]
                {
                    Err("Touch ID canceled. Koma is still locked.")
                }
            }
            BiometricResult::Unavailable => Err(NO_HELLO),
        }
    }

    fn apply(
        &mut self,
        next: Self,
        save: impl FnOnce(Option<&[u8]>) -> Outcome<()>,
    ) -> Outcome<()> {
        if self.record != next.record {
            let record = next.record.as_ref().map_err(|_| VAULT)?;
            let encoded = record
                .as_ref()
                .map(serde_json::to_vec)
                .transpose()
                .map_err(|_| SAVE)?;
            save(encoded.as_deref())?;
        }
        *self = next;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn file() -> std::path::PathBuf {
    root().join("app-lock.json")
}

#[cfg(target_os = "macos")]
fn load() -> Gate {
    Gate::restore(
        vault::read(&file())
            .map(|found| found.map(|bytes| bytes.to_vec()))
            .map_err(|_| VAULT),
    )
}

#[cfg(target_os = "macos")]
fn persist(bytes: Option<&[u8]>) -> Outcome<()> {
    vault::replace(&file(), bytes).map_err(|_| SAVE)
}

#[cfg(windows)]
fn vault() -> Outcome<keyring::Entry> {
    keyring::Entry::new("Koma", "app-lock").map_err(|_| VAULT)
}

#[cfg(windows)]
fn load() -> Gate {
    Gate::restore(vault().and_then(|entry| match entry.get_secret() {
        Ok(data) => Ok(Some(data)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(VAULT),
    }))
}

#[cfg(windows)]
fn persist(bytes: Option<&[u8]>) -> Outcome<()> {
    let entry = vault().map_err(|_| SAVE)?;
    match bytes {
        Some(bytes) => entry.set_secret(bytes),
        None => entry.delete_credential(),
    }
    .map_err(|_| SAVE)
}

#[cfg(windows)]
fn hello_prompt(w: &Window) -> Outcome<IAsyncOperation<UserConsentVerificationResult>> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w)
        .map_err(|_| NO_HELLO)?
        .as_raw()
    else {
        return Err(NO_HELLO);
    };
    let verifier =
        factory::<UserConsentVerifier, IUserConsentVerifierInterop>().map_err(|_| NO_HELLO)?;
    unsafe {
        verifier.RequestVerificationForWindowAsync(
            HWND(handle.hwnd.get() as *mut _),
            &HSTRING::from("Unlock Koma"),
        )
    }
    .map_err(|_| NO_HELLO)
}

#[cfg(windows)]
async fn hello_available() -> Outcome<()> {
    factory::<UserConsentVerifier, IUserConsentVerifierInterop>().map_err(|_| NO_HELLO)?;
    let status = UserConsentVerifier::CheckAvailabilityAsync()
        .map_err(|_| NO_HELLO)?
        .await
        .map_err(|_| NO_HELLO)?;
    if status == UserConsentVerifierAvailability::Available {
        Ok(())
    } else {
        Err(NO_HELLO)
    }
}

#[cfg(target_os = "macos")]
#[link(name = "LocalAuthentication", kind = "framework")]
unsafe extern "C" {}

#[cfg(target_os = "macos")]
const BIOMETRICS_ONLY: isize = 1;

#[cfg(target_os = "macos")]
fn touch_context() -> Outcome<Retained<AnyObject>> {
    let class = AnyClass::get(c"LAContext").ok_or(NO_HELLO)?;
    let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
    let ready: bool = unsafe {
        msg_send![
            &*context,
            canEvaluatePolicy: BIOMETRICS_ONLY,
            error: std::ptr::null_mut::<*mut AnyObject>()
        ]
    };
    if ready { Ok(context) } else { Err(NO_HELLO) }
}

#[cfg(target_os = "macos")]
async fn touch(reason: &str) -> BiometricResult {
    const CANCELED: [isize; 4] = [-2, -3, -4, -9];
    let Ok(context) = touch_context() else {
        return BiometricResult::Unavailable;
    };
    let (tx, answer) = async_channel::bounded(1);
    let reply = block2::RcBlock::new(move |verified: Bool, error: *mut AnyObject| {
        let code: isize = if error.is_null() {
            0
        } else {
            unsafe { msg_send![error, code] }
        };
        let _ = tx.try_send(if verified.as_bool() {
            BiometricResult::Verified
        } else if CANCELED.contains(&code) {
            BiometricResult::Canceled
        } else {
            BiometricResult::Unavailable
        });
    });
    let reason = objc2_foundation::NSString::from_str(reason);
    let () = unsafe {
        msg_send![
            &*context,
            evaluatePolicy: BIOMETRICS_ONLY,
            localizedReason: &*reason,
            reply: &*reply
        ]
    };
    answer.recv().await.unwrap_or(BiometricResult::Unavailable)
}

#[cfg(target_os = "macos")]
async fn hello_available() -> Outcome<()> {
    touch_context().map(|_| ())
}

pub(super) struct Lock {
    gate: Gate,
    current: Entity<input::TextInput>,
    new_password: Entity<input::TextInput>,
    repeat: Entity<input::TextInput>,
    pending: Option<Operation>,
    generation: u64,
    message: &'static str,
    retry: Option<Instant>,
    failures: u32,
}

impl Lock {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            gate: load(),
            current: input::password(cx, "App password"),
            new_password: input::password(cx, "New app password"),
            repeat: input::password(cx, "Repeat new password"),
            pending: None,
            generation: 0,
            message: "",
            retry: None,
            failures: 0,
        }
    }
    pub(super) fn enabled(&self) -> bool {
        self.gate.enabled() || self.gate.locked()
    }
    pub(super) fn locked(&self) -> bool {
        self.gate.locked()
    }
    fn clear(&self, w: &Window, cx: &mut App) {
        for field in [&self.current, &self.new_password, &self.repeat] {
            field.update(cx, |input, c| input.set("", w, c));
        }
    }
}

impl Desk {
    pub(super) fn lock_background(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.lock.clear(w, cx);
        self.lock.gate.background();
        if self.lock.pending != Some(Operation::Hello) {
            self.lock.generation += 1;
            self.lock.pending = None;
            self.lock.message = "";
        }
        if self.lock.locked() {
            if let Some(address) = self.opening_link.take() {
                self.after_unlock = Some(address);
                self.cancel_link();
            }
            self.cancel_discovery();
            self.clipboard_link = None;
            self.palette = false;
            self.layer = None;
            self.commands.update(cx, |field, c| field.set("", w, c));
            self.focus.focus(w, cx);
        }
        self.writer.hurry();
        cx.notify();
    }

    fn lock_action(&mut self, action: Operation, w: &mut Window, cx: &mut Context<Self>) {
        if self.lock.pending.is_some() || !w.is_window_active() {
            return;
        }
        if action == Operation::Hello && !self.lock.gate.uses_hello() {
            return;
        }
        if action != Operation::Hello && self.lock.retry.is_some_and(|at| at > Instant::now()) {
            self.lock.message = "Please wait before trying another password.";
            cx.notify();
            return;
        }
        self.lock.pending = Some(action);
        self.lock.message = "Checking…";
        let generation = self.lock.generation;
        let gate = self.lock.gate.clone();
        if action == Operation::Hello {
            self.lock.clear(w, cx);
            #[cfg(windows)]
            {
                let prompt = hello_prompt(w);
                cx.spawn_in(w, async move |this, c| {
                    let result = match prompt {
                        Ok(prompt) => prompt
                            .await
                            .map_err(|_| NO_HELLO)
                            .and_then(|result| gate.hello(result.into())),
                        Err(error) => Err(error),
                    };
                    let _ = this.update_in(c, |s, w, c| s.finish_lock(generation, result, w, c));
                })
                .detach();
            }
            #[cfg(target_os = "macos")]
            {
                let reason = self.tr("unlock Koma");
                cx.spawn_in(w, async move |this, c| {
                    let result = gate.hello(touch(reason).await);
                    let _ = this.update_in(c, |s, w, c| s.finish_lock(generation, result, w, c));
                })
                .detach();
            }
        } else {
            let read = |field: &Entity<input::TextInput>| {
                Zeroizing::new(field.read(cx).content.to_string())
            };
            let current = read(&self.lock.current);
            let new = read(&self.lock.new_password);
            let repeat = read(&self.lock.repeat);
            self.lock.clear(w, cx);
            let task = cx
                .background_executor()
                .spawn(async move { gate.password(action, &current, &new, &repeat) });
            cx.spawn_in(w, async move |this, c| {
                let mut result = task.await;
                if action == Operation::EnableHello
                    && result.is_ok()
                    && let Err(problem) = hello_available().await
                {
                    result = Err(problem);
                }
                let _ = this.update_in(c, |s, w, c| s.finish_lock(generation, result, w, c));
            })
            .detach();
        }
        cx.notify();
    }

    fn finish_lock(
        &mut self,
        generation: u64,
        result: Outcome<Gate>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.lock.generation {
            return;
        }
        let Some(action) = self.lock.pending.take() else {
            return;
        };
        self.lock.message = "";
        let returning = cfg!(target_os = "macos") && action == Operation::Hello;
        if !returning && !w.is_window_active() {
            self.lock_background(w, cx);
            return;
        }
        let was_locked = self.lock.locked();
        let applied = result.and_then(|next| {
            let latest = load();
            if latest.record != self.lock.gate.record {
                if latest.locked() {
                    self.lock.gate = latest;
                }
                return Err("App lock changed in another window. Reopen Koma.");
            }
            self.lock.gate.apply(next, persist)
        });
        if let Err(problem) = applied {
            self.lock.message = problem;
            if problem == WRONG {
                self.lock.failures = (self.lock.failures + 1).min(6);
                self.lock.retry =
                    Some(Instant::now() + Duration::from_secs(1 << (self.lock.failures - 1)));
            }
            cx.notify();
            return;
        }
        self.lock.retry = None;
        self.lock.failures = 0;
        self.lock.message = match action {
            Operation::Set => "App password saved.",
            Operation::Remove => "App lock turned off.",
            Operation::EnableHello => {
                if cfg!(windows) {
                    "Windows Hello enabled."
                } else {
                    "Touch ID enabled."
                }
            }
            Operation::DisableHello => {
                if cfg!(windows) {
                    "Windows Hello turned off."
                } else {
                    "Touch ID turned off."
                }
            }
            _ => "",
        };
        if was_locked && !self.lock.locked() {
            self.unlocked(w, cx);
        }
        cx.notify();
    }

    pub(super) fn render_lock(&self, w: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let mut panel = column()
            .flex_1()
            .min_h_0()
            .w_full()
            .justify_end()
            .bg(rgb(t.raised))
            .p(px(if narrow { 24. } else { 40. }))
            .child(heading("Koma is locked", 44.));
        let line = |text: &'static str| {
            div()
                .mt(px(12.))
                .max_w(px(480.))
                .text_size(px(16.))
                .line_height(px(24.))
                .text_color(rgb(t.second))
                .child(self.tr(text))
        };
        if self.lock.gate.record.is_err() {
            panel = panel
                .child(line(VAULT))
                .child(div().flex().mt(px(24.)).child(self.button(
                    cx,
                    "lock-retry",
                    ButtonKind::Primary,
                    "Try again",
                    |s, w, c| {
                        s.lock.gate = load();
                        s.lock.message = "";
                        if !s.lock.locked() {
                            s.unlocked(w, c);
                        }
                    },
                )));
        } else {
            let message = if self.lock.message.is_empty() {
                "Enter your app password."
            } else {
                self.lock.message
            };
            panel = panel.child(line(message));
            if self.lock.pending.is_none() {
                panel = panel
                    .child(
                        div()
                            .mt(px(26.))
                            .w_full()
                            .max_w(px(380.))
                            .text_size(px(18.))
                            .on_key_down(cx.listener(|s, event: &KeyDownEvent, w, c| {
                                if event.keystroke.key == "enter" {
                                    c.stop_propagation();
                                    s.lock_action(Operation::Unlock, w, c);
                                }
                            }))
                            .child(self.lock.current.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .mt(px(24.))
                            .gap(px(24.))
                            .child(self.button(
                                cx,
                                "lock-unlock",
                                ButtonKind::Primary,
                                "Unlock",
                                |s, w, c| s.lock_action(Operation::Unlock, w, c),
                            ))
                            .when(self.lock.gate.uses_hello(), |d| {
                                d.child(self.button(
                                    cx,
                                    "lock-hello",
                                    ButtonKind::Quiet,
                                    USE_BIOMETRIC,
                                    |s, w, c| s.lock_action(Operation::Hello, w, c),
                                ))
                            }),
                    );
            } else {
                // The password field and submit actions are absent while checking.
                panel = panel.child(div().h(px(26. + 42. + 24. + 40.)));
            }
        }
        let side = column()
            .h_full()
            .min_w_0()
            .flex_basis(px(0.))
            .flex_grow(1.45)
            .gap(px(8.))
            .when(self.viewport.1 >= 700., |d| {
                d.child(tone(t, (90., 0.8)).w_full().h(px(290.)).flex_shrink_0())
            })
            .child(panel);
        column()
            .size_full()
            .child(self.bar(w, vec![], cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(8.))
                    .px(px(self.pad()))
                    .pb(px(32.))
                    .when(!narrow, |d| {
                        d.child(
                            tone(t, (160., 0.9))
                                .h_full()
                                .flex_basis(px(0.))
                                .flex_grow(1.),
                        )
                    })
                    .child(side),
            )
            .into_any_element()
    }

    pub(super) fn lock_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        if self.lock.pending.is_some() {
            return column().child(meta(self.lock.message, t));
        }
        let field = |input: &Entity<input::TextInput>| {
            div().w(px(240.)).child(input.clone()).into_any_element()
        };
        let enabled = self.lock.gate.enabled();
        let mut body = column();
        if enabled {
            let off = self.button(
                cx,
                "lock-remove",
                ButtonKind::Danger,
                "Turn off",
                |s, w, c| s.lock_action(Operation::Remove, w, c),
            );
            let now = self.button(
                cx,
                "lock-now",
                ButtonKind::Secondary,
                "Lock",
                Self::lock_background,
            );
            body = body
                .child(setting_row(
                    "Lock Koma",
                    "When it starts and when you switch to another app",
                    off,
                    t,
                ))
                .child(setting_row("Lock now", "", now, t))
                .child(setting_row(
                    "Current app password",
                    "Needed to change or turn off the lock",
                    field(&self.lock.current),
                    t,
                ));
            let hello = if self.lock.gate.uses_hello() {
                Operation::DisableHello
            } else {
                Operation::EnableHello
            };
            body = body.child(self.toggle_row(
                cx,
                "lock-toggle-hello",
                BIOMETRIC,
                "",
                self.lock.gate.uses_hello(),
                move |s, w, c| s.lock_action(hello, w, c),
            ));
        }
        let set = self.button(
            cx,
            "lock-set",
            ButtonKind::Secondary,
            if enabled { "Change" } else { "Lock Koma" },
            |s, w, c| s.lock_action(Operation::Set, w, c),
        );
        body.child(setting_row(
            "App password",
            "At least 8 characters. Koma cannot bring it back if you forget it.",
            field(&self.lock.new_password),
            t,
        ))
        .child(setting_row(
            "Repeat the password",
            self.lock.message,
            settings::actions()
                .child(field(&self.lock.repeat))
                .child(set)
                .into_any_element(),
            t,
        ))
    }
}

#[cfg(test)]
mod tests;
