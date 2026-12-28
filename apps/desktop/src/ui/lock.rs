use super::*;
use argon2::{Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier};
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
const VAULT: &str = "Cannot read the app lock. Check macOS Keychain and retry.";
#[cfg(windows)]
const SAVE: &str = "Windows could not save this change. The previous lock still applies.";
#[cfg(target_os = "macos")]
const SAVE: &str = "macOS could not save this change. The previous lock still applies.";
#[cfg(windows)]
const NO_HELLO: &str = "Windows Hello is unavailable. Use the app password.";
#[cfg(target_os = "macos")]
const NO_HELLO: &str = "Biometric unlock is unavailable. Use the app password.";
const WRONG: &str = "Incorrect app password. Try again.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum BiometricResult {
    #[cfg(any(windows, test))]
    Verified,
    #[cfg(any(windows, test))]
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
            #[cfg(any(windows, test))]
            BiometricResult::Verified => Ok(Self {
                locked: false,
                record: self.record.clone(),
            }),
            #[cfg(any(windows, test))]
            BiometricResult::Canceled => {
                #[cfg(windows)]
                {
                    Err("Windows Hello canceled. Koma is still locked.")
                }
                #[cfg(target_os = "macos")]
                {
                    Err("Biometric unlock canceled. Koma is still locked.")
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

fn vault() -> Outcome<keyring::Entry> {
    keyring::Entry::new("Koma", "app-lock").map_err(|_| VAULT)
}

fn load() -> Gate {
    Gate::restore(vault().and_then(|entry| match entry.get_secret() {
        Ok(data) => Ok(Some(data)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(VAULT),
    }))
}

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
async fn hello_available() -> Outcome<()> {
    Err(NO_HELLO)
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
            self.commands.update(cx, |field, c| field.set("", w, c));
            self.focus.focus(w, cx);
        }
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
                let result = gate.hello(BiometricResult::Unavailable);
                self.finish_lock(generation, result, w, cx);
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
        if !w.is_window_active() {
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
            Operation::EnableHello => "Windows Hello enabled.",
            Operation::DisableHello => "Windows Hello turned off.",
            _ => "",
        };
        if was_locked && !self.lock.locked() {
            self.unlocked(w, cx);
        }
        cx.notify();
    }

    pub(super) fn render_lock(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut panel = column()
            .w(px(360.))
            .gap(px(12.))
            .child(mark(self.lib.dark, 128., false))
            .child(heading("Koma is locked", 24.));
        if self.lock.gate.record.is_err() {
            panel = panel.child(meta(VAULT, t)).child(self.button(
                cx,
                "lock-retry",
                ButtonKind::Primary,
                "Retry",
                |s, w, c| {
                    s.lock.gate = load();
                    s.lock.message = "";
                    if !s.lock.locked() {
                        s.unlocked(w, c);
                    }
                },
            ));
        } else if self.lock.pending.is_none() {
            let mut buttons = row().child(self.button(
                cx,
                "lock-unlock",
                ButtonKind::Primary,
                "Unlock",
                |s, w, c| s.lock_action(Operation::Unlock, w, c),
            ));
            if self.lock.gate.uses_hello() {
                buttons = buttons.child(self.button(
                    cx,
                    "lock-hello",
                    ButtonKind::Secondary,
                    "Windows Hello",
                    |s, w, c| s.lock_action(Operation::Hello, w, c),
                ));
            }
            panel = panel
                .child(
                    div()
                        .on_key_down(cx.listener(|s, event: &KeyDownEvent, w, c| {
                            if event.keystroke.key == "enter" {
                                c.stop_propagation();
                                s.lock_action(Operation::Unlock, w, c);
                            }
                        }))
                        .child(self.lock.current.clone()),
                )
                .child(buttons);
        }
        div()
            .size_full()
            .bg(rgb(t.stage))
            .flex()
            .items_center()
            .justify_center()
            .child(panel.child(meta(self.lock.message, t)))
            .into_any_element()
    }

    pub(super) fn lock_settings(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut body = column().gap(px(8.)).child(heading("App lock", 18.));
        if self.lock.pending.is_some() {
            return body.child(meta(self.lock.message, t)).into_any_element();
        }
        let enabled = self.lock.gate.enabled();
        if enabled {
            let (hello, label) = if self.lock.gate.uses_hello() {
                (Operation::DisableHello, "Turn off Windows Hello")
            } else {
                (Operation::EnableHello, "Enable Windows Hello")
            };
            let hint = "Koma locks on launch and when you switch away. Enter the current app password to change these settings.";
            body = body
                .child(meta(hint, t))
                .child(div().max_w(px(360.)).child(self.lock.current.clone()))
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "lock-now",
                            ButtonKind::Primary,
                            "Lock now",
                            Self::lock_background,
                        ))
                        .child(self.button(
                            cx,
                            "lock-toggle-hello",
                            ButtonKind::Secondary,
                            label,
                            move |s, w, c| s.lock_action(hello, w, c),
                        ))
                        .child(self.button(
                            cx,
                            "lock-remove",
                            ButtonKind::Danger,
                            "Turn off app lock",
                            |s, w, c| s.lock_action(Operation::Remove, w, c),
                        )),
                );
        } else {
            let hint = "Set a password to lock Koma on launch and when you switch away. This does not encrypt your books.";
            body = body.child(meta(hint, t));
        }
        body.child(meta(
            "Use at least 8 characters. Keep the password safe. Koma cannot recover it.",
            t,
        ))
        .child(div().max_w(px(360.)).child(self.lock.new_password.clone()))
        .child(div().max_w(px(360.)).child(self.lock.repeat.clone()))
        .child(
            row()
                .flex_wrap()
                .child(self.button(
                    cx,
                    "lock-set",
                    ButtonKind::Secondary,
                    if enabled {
                        "Change password"
                    } else {
                        "Set app password"
                    },
                    |s, w, c| s.lock_action(Operation::Set, w, c),
                ))
                .child(meta(self.lock.message, t)),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests;
