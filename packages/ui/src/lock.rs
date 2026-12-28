//! Passphrase lock screen: first-run setup + unlock gate.
//!
//! Rendered as a fullscreen overlay by `App` while `locked` is set. Setup
//! mode (no `keymeta.json` yet) creates the lock via
//! [`Store::setup_lock`](crate::store::Store::setup_lock); unlock mode unwraps
//! the MEK via [`Store::unlock`](crate::store::Store::unlock). Either way a
//! successful step reseeds the view, clears `locked`, and unpauses the sync
//! node (which stays paused while locked so nothing ever leaves the device).

use std::sync::{Arc, Mutex};

use dioxus::prelude::*;
use menstrual_core::model::DayLog;
use menstrual_core::security::{
    BiometricAvailability, BiometricError, BiometricKind, BiometricPromptText, SecurityError,
};
use zeroize::{Zeroize, Zeroizing};

use crate::app::seed_logs;
use crate::focus;
use crate::i18n::t;
use crate::store::{BiometricUnlockPrepError, OpenFailure, Store, StoreError};
use crate::ui::actions::SyncHandleWrapper;
use crate::ui::busy::{painted, Busy, BusyScreen};
use crate::ui::icons::{ProtoIcon, ProtoIconSvg};
use crate::ui::strength::{strength_of, StrengthMeter};
use crate::ui::text_field::TextField;

/// Pointer-equality Dioxus prop wrapper around `Arc<Mutex<AutoLockState>>`.
#[derive(Clone)]
pub(crate) struct AutoLockHandle(pub Arc<Mutex<AutoLockState>>);

impl PartialEq for AutoLockHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Desktop inactivity timeout before auto-locking (5 minutes, docs/09-security.md §9).
pub(crate) const DESKTOP_IDLE_LOCK_SECS: u64 = 5 * 60;
/// Maximum duration (5 minutes) a camera permission prompt or file picker
/// exception may suppress auto-locking on any platform.
pub(crate) const MAX_EXEMPTION_SECS: u64 = DESKTOP_IDLE_LOCK_SECS;

/// Current Unix wall-clock time in seconds (used for recovery copy timestamps).
pub(crate) fn now_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Monotonic, sleep-inclusive clock in seconds for auto-lock timers:
/// - Windows: `GetTickCount64() / 1000` (cannot go backwards and counts time
///   spent in system sleep/suspend).
/// - Linux / Android: `clock_gettime(CLOCK_BOOTTIME)` (cannot go backwards and
///   counts time spent suspended).
/// - Other platforms: falls back to `now_secs()`; [`elapsed_or_expired`] also
///   treats any backward clock jump (`now < since`) as expired.
pub(crate) fn lock_clock_secs() -> u64 {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetTickCount64() -> u64;
        }
        // SAFETY: `GetTickCount64` takes no parameters and is always safe.
        unsafe { GetTickCount64() / 1000 }
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        const CLOCK_BOOTTIME: i32 = 7;
        #[repr(C)]
        struct Timespec {
            tv_sec: isize,
            tv_nsec: isize,
        }
        unsafe extern "C" {
            fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
        }
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid stack pointer for `clock_gettime`.
        if unsafe { clock_gettime(CLOCK_BOOTTIME, &mut ts) } == 0 && ts.tv_sec >= 0 {
            ts.tv_sec as u64
        } else {
            now_secs()
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    {
        now_secs()
    }
}

/// Returns `true` when at least `limit` seconds have elapsed since `since`, OR
/// when `now < since` (clock jumped backwards — treated as expired so setting
/// the system clock back can never keep the app unlocked).
pub(crate) fn elapsed_or_expired(since: u64, now: u64, limit: u64) -> bool {
    now < since || (now - since) >= limit
}

/// Platform auto-lock behavior (docs/09-security.md §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockPlatform {
    /// Android and iOS: lock immediately when the app goes to the background.
    Mobile,
    /// Desktop: lock 5 minutes after the last user input (by timer, even while
    /// minimised or behind other windows), and immediately on OS lock/sleep.
    Desktop,
}

impl LockPlatform {
    pub(crate) const fn current() -> Self {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            Self::Mobile
        } else {
            Self::Desktop
        }
    }
}

/// Lifecycle and activity events evaluated by [`AutoLockState::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoLockEvent {
    /// Periodic timer tick (runs even while minimised or unfocused).
    Tick,
    /// User interacted with the app (pointer, keyboard, touch, wheel, or text input).
    UserInput,
    /// App went to the background (mobile `Suspended` / `document.hidden`).
    Backgrounded,
    /// Window or app returned to the foreground.
    Foregrounded,
    /// Desktop window lost focus or was minimised (does not lock immediately).
    WindowInactive,
    /// Operating system locked the session or entered sleep/suspend.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    SystemLockOrSleep,
    /// Camera permission dialog opened (`true`) or closed (`false`).
    PermissionPrompt(bool),
    /// OS file picker opened (`true`) or closed (`false`).
    FilePicker(bool),
    /// OS biometric prompt opened (`true`) or closed (`false`).
    BiometricPrompt(bool),
}

/// Pure, time-driven auto-lock state machine (docs/09-security.md §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AutoLockState {
    pub(crate) platform: LockPlatform,
    pub(crate) last_input_secs: u64,
    pub(crate) backgrounded: bool,
    pub(crate) permission_prompt_since: Option<u64>,
    pub(crate) file_picker_since: Option<u64>,
    pub(crate) biometric_prompt_since: Option<u64>,
    /// A lock was due but may not have happened yet (the store was busy).
    pub(crate) lock_pending: bool,
}

impl AutoLockState {
    pub(crate) fn new(platform: LockPlatform, now_secs: u64) -> Self {
        Self {
            platform,
            last_input_secs: now_secs,
            backgrounded: false,
            permission_prompt_since: None,
            file_picker_since: None,
            biometric_prompt_since: None,
            lock_pending: false,
        }
    }

    pub(crate) fn permission_prompt_active(&self) -> bool {
        self.permission_prompt_since.is_some()
    }

    pub(crate) fn biometric_prompt_active(&self) -> bool {
        self.biometric_prompt_since.is_some()
    }

    pub(crate) fn is_exempt(&self) -> bool {
        self.permission_prompt_since.is_some()
            || self.file_picker_since.is_some()
            || self.biometric_prompt_since.is_some()
    }

    fn exemption_expired(&self, now_secs: u64) -> bool {
        self.permission_prompt_since
            .is_some_and(|s| elapsed_or_expired(s, now_secs, MAX_EXEMPTION_SECS))
            || self
                .file_picker_since
                .is_some_and(|s| elapsed_or_expired(s, now_secs, MAX_EXEMPTION_SECS))
            || self
                .biometric_prompt_since
                .is_some_and(|s| elapsed_or_expired(s, now_secs, MAX_EXEMPTION_SECS))
    }

    fn clear_exemptions(&mut self) {
        self.permission_prompt_since = None;
        self.file_picker_since = None;
        self.biometric_prompt_since = None;
    }

    /// Reset inactivity clock (called right after a successful unlock).
    pub(crate) fn reset(&mut self, now_secs: u64) {
        self.last_input_secs = now_secs;
        self.backgrounded = false;
        self.lock_pending = false;
        self.clear_exemptions();
    }

    /// Pure decision: advance state for `event` at `now_secs` and return
    /// `true` if the app must lock right now.
    ///
    /// Invariants:
    /// - Clock jumps backwards (`now_secs < since`) are treated as expired.
    /// - Exceptions (`PermissionPrompt`, `FilePicker`) end on explicit close,
    ///   on the next real `UserInput` or `Foregrounded`, and at the latest
    ///   after [`MAX_EXEMPTION_SECS`] (5 minutes) on every platform.
    /// - When an exception ends while a mobile app is still `backgrounded`,
    ///   it locks immediately.
    /// - On desktop, expiry is checked **before** refreshing `last_input_secs`
    ///   on `UserInput` / `Foregrounded`, so returning or pressing a key after
    ///   5 minutes have elapsed can never refresh the timer or expose entries.
    /// - Once a lock is due it stays due, whatever happens next, until the app
    ///   is locked. Callers that cannot tell whether a lock exists because the
    ///   store is busy pass `has_lock = true`; the next event settles it.
    pub(crate) fn step(
        &mut self,
        event: AutoLockEvent,
        now_secs: u64,
        has_lock: bool,
        already_locked: bool,
    ) -> bool {
        if !has_lock || already_locked {
            self.lock_pending = false;
        }
        if self.decide(event, now_secs, has_lock, already_locked) {
            self.lock_pending = true;
        }
        self.lock_pending
    }

    fn decide(
        &mut self,
        event: AutoLockEvent,
        now_secs: u64,
        has_lock: bool,
        already_locked: bool,
    ) -> bool {
        match event {
            AutoLockEvent::PermissionPrompt(true) => {
                self.permission_prompt_since = Some(now_secs);
                return false;
            }
            AutoLockEvent::FilePicker(true) => {
                self.file_picker_since = Some(now_secs);
                return false;
            }
            AutoLockEvent::BiometricPrompt(true) => {
                self.biometric_prompt_since = Some(now_secs);
                return false;
            }
            AutoLockEvent::BiometricPrompt(false) => {
                let was_expired = self.exemption_expired(now_secs);
                self.biometric_prompt_since = None;
                if !has_lock || already_locked {
                    return false;
                }
                if was_expired {
                    self.clear_exemptions();
                    return true;
                }
                if self.is_exempt() {
                    return false;
                }
                if self.platform == LockPlatform::Mobile && self.backgrounded {
                    return true;
                }
                self.last_input_secs = now_secs;
                return false;
            }
            AutoLockEvent::PermissionPrompt(false) => {
                let was_expired = self.exemption_expired(now_secs);
                self.permission_prompt_since = None;
                if !has_lock || already_locked {
                    return false;
                }
                if was_expired {
                    self.clear_exemptions();
                    return true;
                }
                if self.is_exempt() {
                    return false;
                }
                if self.platform == LockPlatform::Mobile && self.backgrounded {
                    return true;
                }
                self.last_input_secs = now_secs;
                return false;
            }
            AutoLockEvent::FilePicker(false) => {
                let was_expired = self.exemption_expired(now_secs);
                self.file_picker_since = None;
                if !has_lock || already_locked {
                    return false;
                }
                if was_expired {
                    self.clear_exemptions();
                    return true;
                }
                if self.is_exempt() {
                    return false;
                }
                if self.platform == LockPlatform::Mobile && self.backgrounded {
                    return true;
                }
                self.last_input_secs = now_secs;
                return false;
            }
            AutoLockEvent::Backgrounded => {
                self.backgrounded = true;
            }
            AutoLockEvent::Foregrounded | AutoLockEvent::UserInput => {
                self.backgrounded = false;
                if self.is_exempt() {
                    let was_expired = self.exemption_expired(now_secs);
                    self.clear_exemptions();
                    if !has_lock || already_locked {
                        self.last_input_secs = now_secs;
                        return false;
                    }
                    if was_expired {
                        return true;
                    }
                    self.last_input_secs = now_secs;
                    return false;
                }
            }
            _ => {}
        }

        if !has_lock || already_locked {
            if matches!(event, AutoLockEvent::UserInput | AutoLockEvent::Foregrounded) {
                self.last_input_secs = now_secs;
            }
            return false;
        }

        if matches!(event, AutoLockEvent::SystemLockOrSleep) {
            self.clear_exemptions();
            return true;
        }

        if self.is_exempt() {
            if !self.exemption_expired(now_secs) {
                return false;
            }
            // Maximum 5-minute exception cap reached (or clock jumped back):
            // end the exception on every platform and enforce the normal rule.
            self.clear_exemptions();
            return match self.platform {
                LockPlatform::Mobile => self.backgrounded,
                LockPlatform::Desktop => true,
            };
        }

        match self.platform {
            LockPlatform::Mobile => {
                self.backgrounded || matches!(event, AutoLockEvent::Backgrounded)
            }
            LockPlatform::Desktop => {
                if elapsed_or_expired(self.last_input_secs, now_secs, DESKTOP_IDLE_LOCK_SECS) {
                    return true;
                }
                if matches!(event, AutoLockEvent::UserInput) {
                    self.last_input_secs = now_secs;
                }
                false
            }
        }
    }
}

/// Zeroize the heap bytes of a `Signal<String>` in place and clear its length.
pub(crate) fn zeroize_string_signal(sig: &mut Signal<String>) {
    sig.write().zeroize();
}

/// User-facing text for a lock/passphrase error. Stable cases are translated;
/// anything unexpected keeps `lock.error` plus the detail for logging/debug.
pub(crate) fn lock_error_text(locale: &str, err: &StoreError) -> String {
    match err {
        StoreError::Security(SecurityError::WrongPin) | StoreError::Locked => {
            t(locale, "lock.wrong")
        }
        StoreError::Security(SecurityError::PassphraseTooShort) => {
            t(locale, "lock.too_short")
        }
        StoreError::Security(SecurityError::RetryAfter(secs)) => {
            crate::i18n::t_plural_count(
                locale,
                "lock.retry_after_one",
                "lock.retry_after_one_n",
                "lock.retry_after_few",
                "lock.retry_after",
                *secs as u64,
            )
        }
        StoreError::Security(SecurityError::Storage | SecurityError::InvalidParams) => {
            t(locale, "recovery.title")
        }
        StoreError::EntriesUnreadable => t(locale, "recovery.title"),
        StoreError::EntriesMissing => t(locale, "recovery.missing_title"),
        other => format!("{}: {other}", t(locale, "lock.error")),
    }
}

/// Errors from `unlock` (or `open`) that mean entries or `keymeta.json` are
/// damaged/missing (including out-of-range Argon2 parameters): route to the
/// recovery screen instead of reporting "wrong passphrase".
pub(crate) fn is_entries_recovery_error(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::EntriesUnreadable
            | StoreError::EntriesMissing
            | StoreError::Security(SecurityError::InvalidParams | SecurityError::Storage)
    )
}

/// Localized human name for the platform's biometric authenticator.
pub(crate) fn biometric_kind_name(locale: &str, kind: BiometricKind) -> String {
    let key = match kind {
        BiometricKind::FaceId => "bio.name.face_id",
        BiometricKind::TouchId => "bio.name.touch_id",
        BiometricKind::Fingerprint => "bio.name.fingerprint",
        BiometricKind::Face => "bio.name.face",
        BiometricKind::Generic => "bio.name.generic",
    };
    t(locale, key)
}

/// Localized OS prompt texts for enabling or unlocking with biometrics.
pub(crate) fn biometric_prompt_texts(
    locale: &str,
    kind: BiometricKind,
    enabling: bool,
) -> BiometricPromptText {
    let name = biometric_kind_name(locale, kind);
    BiometricPromptText {
        title: if enabling {
            t(locale, "lock.bio_switch").replace("{name}", &name)
        } else {
            t(locale, "lock.bio_unlock_prompt")
        },
        subtitle: if enabling {
            t(locale, "lock.bio_enable_prompt").replace("{name}", &name)
        } else {
            String::new()
        },
        cancel: t(locale, "lock.bio_cancel"),
    }
}

/// User-facing explanation for a biometric prompt outcome on the lock screen.
/// Returns `None` on user cancellation so the passphrase field stays calm and
/// immediately usable without an error alert.
pub(crate) fn biometric_error_text(
    locale: &str,
    kind: BiometricKind,
    err: BiometricError,
) -> Option<String> {
    let name = biometric_kind_name(locale, kind);
    match err {
        BiometricError::Cancelled => None,
        BiometricError::Invalidated => {
            Some(t(locale, "lock.bio_invalidated").replace("{name}", &name))
        }
        BiometricError::KeyMissing => Some(t(locale, "lock.bio_missing").replace("{name}", &name)),
        BiometricError::Lockout => Some(t(locale, "lock.bio_lockout")),
        BiometricError::NotEnrolled | BiometricError::Unavailable | BiometricError::Failed => {
            Some(t(locale, "lock.bio_try_failed").replace("{name}", &name))
        }
    }
}

/// How long a finished biometric prompt waits for the app to be in front again.
/// iOS returns the key slightly before it reports the app as active.
const RETURN_TO_FRONT_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Wait briefly until the app is in front again after an OS biometric prompt.
/// Returns `false` if it is still in the background: the key must then be
/// dropped and the app stay (or become) locked.
pub(crate) async fn back_in_front(page_hidden: Signal<bool>, app_paused: Signal<bool>) -> bool {
    let step = std::time::Duration::from_millis(50);
    let mut waited = std::time::Duration::ZERO;
    while *page_hidden.peek() || *app_paused.peek() {
        if waited >= RETURN_TO_FRONT_WAIT {
            return false;
        }
        tokio::time::sleep(step).await;
        waited += step;
    }
    true
}

/// CSS classes for the lock passphrase input. Alternates two identical shake
/// animations on each wrong attempt so the browser replays the animation every
/// time without remounting the input (which would drop focus).
pub(crate) fn pass_field_class(shake_seq: u64, has_error: bool) -> &'static str {
    if shake_seq > 0 && has_error {
        if shake_seq % 2 == 1 {
            "inp lock-pass shake-a"
        } else {
            "inp lock-pass shake-b"
        }
    } else {
        "inp lock-pass"
    }
}

/// Fullscreen passphrase gate (setup when no lock exists, unlock otherwise).
#[component]
pub fn LockScreen(
    store: Signal<Arc<Mutex<Store>>>,
    locked: Signal<bool>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    locale: Signal<String>,
    sync: SyncHandleWrapper,
    auto_lock: AutoLockHandle,
    page_hidden: Signal<bool>,
    app_paused: Signal<bool>,
    on_recover: Callback<OpenFailure>,
    on_unlocked_after: Callback<()>,
    on_biometric_reenroll_needed: Callback<BiometricKind>,
) -> Element {
    let mut pass = use_signal(String::new);
    let mut confirm = use_signal(String::new);
    let error = use_signal(String::new);
    let mut bio_notice = use_signal(String::new);
    let mut bio_prompt_in_flight = use_signal(bool::default);
    let mut bio_auto_tried = use_signal(bool::default);
    let mut bio_disabled_for_session = use_signal(bool::default);
    let mut shake_seq = use_signal(|| 0u64);
    // A passphrase is being saved or checked.
    let mut busy = use_signal(|| None::<Busy>);
    let locale_read = locale().to_string();
    let (setup_mode, device_encrypted, bio_enabled, bio_kind, pending_rotation) = {
        let store = store();
        let guard = store.lock().unwrap();
        let kind = match guard.biometric_availability() {
            Some(
                BiometricAvailability::Available(k) | BiometricAvailability::NotEnrolled(k),
            ) => k,
            _ => BiometricKind::Generic,
        };
        (
            !guard.has_lock(),
            guard.is_device_encrypted(),
            guard.biometrics_enabled(),
            kind,
            guard.has_pending_rotation(),
        )
    };
    let error_text = error().to_string();
    let bio_notice_text = bio_notice().to_string();
    // Zeroize typed passphrases in Rust memory when the lock screen unmounts.
    let mut pass_drop = pass;
    let mut confirm_drop = confirm;
    use_drop(move || {
        zeroize_string_signal(&mut pass_drop);
        zeroize_string_signal(&mut confirm_drop);
    });

    // Shared success path: refresh the view, zeroize inputs, open the gate,
    // resume sync, and notify `MainApp` (resets idle timer + restores any
    // stashed unsaved draft).
    let (
        mut pass_c,
        mut confirm_c,
        mut error_c,
        mut bio_notice_c,
        mut locked_c,
        mut logs_c,
        store_c,
        sync_c,
    ) = (
        pass,
        confirm,
        error,
        bio_notice,
        locked,
        logs,
        store,
        sync.clone(),
    );
    let on_unlocked = Callback::new(move |_| {
        seed_logs(&store_c, &mut logs_c);
        zeroize_string_signal(&mut pass_c);
        zeroize_string_signal(&mut confirm_c);
        error_c.set(String::new());
        bio_notice_c.set(String::new());
        on_unlocked_after.call(());
        sync_c.0.set_paused(false);
        locked_c.set(false);
    });

    // Error sink shared by both buttons (mutations live inside the
    // `Callback`, so the click handlers stay plain `Fn`).
    let mut err_sink = error;
    let report = Callback::new(move |msg: String| {
        err_sink.set(msg);
        shake_seq.set(shake_seq().wrapping_add(1));
        focus::focus_selector(".lock-pass");
    });

    // Biometric unlock: runs off-thread without holding the store mutex or
    // blocking the UI, exempts the OS dialog from auto-lock, and refuses to
    // unlock if the app was sent to the background while waiting.
    let loc_bio = locale_read.clone();
    let sync_bio_recover = sync.clone();
    let auto_lock_bio = auto_lock.clone();
    let trigger_biometric_unlock = Callback::new(move |_: ()| {
        if *bio_prompt_in_flight.peek() || *bio_disabled_for_session.peek() {
            return;
        }
        let prep = {
            let arc = store();
            let guard = arc.lock().unwrap();
            let dir = guard.data_dir().to_path_buf();
            (guard.biometric_unlock_prep(), dir)
        };
        match prep {
            (Ok((backend, rec)), dir) => {
                bio_prompt_in_flight.set(true);
                bio_notice.set(String::new());
                let prompt = biometric_prompt_texts(&loc_bio, bio_kind, false);
                if let Ok(mut st) = auto_lock_bio.0.lock() {
                    let _ = st.step(
                        AutoLockEvent::BiometricPrompt(true),
                        lock_clock_secs(),
                        true,
                        true,
                    );
                }
                let loc_done = loc_bio.clone();
                let sync_done = sync_bio_recover.clone();
                let auto_lock_done = auto_lock_bio.clone();
                spawn(async move {
                    let result = tokio::task::spawn_blocking(move || {
                        backend.unwrap(&rec.id, &rec.sealed, &prompt)
                    })
                    .await;
                    let in_front = back_in_front(page_hidden, app_paused).await;
                    if let Ok(mut st) = auto_lock_done.0.lock() {
                        let _ = st.step(
                            AutoLockEvent::BiometricPrompt(false),
                            lock_clock_secs(),
                            true,
                            true,
                        );
                    }
                    bio_prompt_in_flight.set(false);
                    // If the app went to the background during the prompt, drop
                    // any unwrapped MEK immediately and keep the app locked.
                    if !in_front {
                        drop(result);
                        return;
                    }
                    match result {
                        Ok(Ok(mek)) => {
                            let finish = {
                                let arc = store();
                                let mut guard = arc.lock().unwrap();
                                guard.complete_biometric_unlock(mek)
                            };
                            match finish {
                                Ok(()) => on_unlocked.call(()),
                                Err(e) if is_entries_recovery_error(&e) => {
                                    tracing::error!(
                                        error = %e,
                                        dir = %dir.display(),
                                        "entries need recovery after biometric unlock"
                                    );
                                    sync_done.0.set_paused(true);
                                    on_recover.call(OpenFailure::from_store_error(dir, &e));
                                }
                                Err(StoreError::Locked) => {
                                    bio_disabled_for_session.set(true);
                                    bio_notice.set(t(&loc_done, "lock.bio_needs_passphrase"));
                                    focus::focus_selector(".lock-pass");
                                }
                                Err(e) => {
                                    tracing::error!(error = %e, "biometric unlock failed");
                                    bio_notice.set(lock_error_text(&loc_done, &e));
                                    focus::focus_selector(".lock-pass");
                                }
                            }
                        }
                        Ok(Err(BiometricError::Cancelled)) => {
                            focus::focus_selector(".lock-pass");
                        }
                        Ok(Err(err @ (BiometricError::Invalidated | BiometricError::KeyMissing))) => {
                            bio_disabled_for_session.set(true);
                            on_biometric_reenroll_needed.call(bio_kind);
                            if let Some(msg) = biometric_error_text(&loc_done, bio_kind, err) {
                                bio_notice.set(msg);
                            }
                            focus::focus_selector(".lock-pass");
                        }
                        Ok(Err(err)) => {
                            if let Some(msg) = biometric_error_text(&loc_done, bio_kind, err) {
                                bio_notice.set(msg);
                            }
                            focus::focus_selector(".lock-pass");
                        }
                        Err(_) => {
                            let name = biometric_kind_name(&loc_done, bio_kind);
                            bio_notice.set(
                                t(&loc_done, "lock.bio_try_failed").replace("{name}", &name),
                            );
                            focus::focus_selector(".lock-pass");
                        }
                    }
                });
            }
            (Err(BiometricUnlockPrepError::NeedsPassphrase), _) => {
                bio_disabled_for_session.set(true);
                bio_notice.set(t(&loc_bio, "lock.bio_needs_passphrase"));
                focus::focus_selector(".lock-pass");
            }
            (Err(BiometricUnlockPrepError::Recovery(e)), dir) => {
                tracing::error!(
                    error = %e,
                    dir = %dir.display(),
                    "key metadata needs recovery before biometric unlock"
                );
                sync_bio_recover.0.set_paused(true);
                on_recover.call(OpenFailure::from_store_error(dir, &e));
            }
            (
                Err(
                    BiometricUnlockPrepError::NotEnabled
                    | BiometricUnlockPrepError::NotLocked
                    | BiometricUnlockPrepError::DemoMode,
                ),
                _,
            ) => {}
        }
    });

    // Offer biometrics once automatically (never looping after cancel or
    // failure), or focus the passphrase field right away. Phones lock while
    // going to the background, so wait until the app is in front again.
    let loc_auto = locale_read.clone();
    use_effect(move || {
        if setup_mode || !bio_enabled {
            focus::focus_selector(".lock-pass");
            return;
        }
        if page_hidden() || app_paused() || *bio_auto_tried.peek() {
            return;
        }
        bio_auto_tried.set(true);
        if pending_rotation {
            bio_disabled_for_session.set(true);
            bio_notice.set(t(&loc_auto, "lock.bio_needs_passphrase"));
            focus::focus_selector(".lock-pass");
        } else {
            trigger_biometric_unlock.call(());
        }
    });

    let report_l = report;
    let loc_l = locale_read.clone();
    let sync_recover = sync.clone();
    let recover = on_recover;
    let mut pass_unlock = pass;
    let attempt_unlock = Callback::new(move |_: ()| {
        if busy.peek().is_some() {
            return;
        }
        busy.set(Some(Busy::Unlocking));
        let pw = Zeroizing::new(pass_unlock());
        let (sync_recover, loc_l) = (sync_recover.clone(), loc_l.clone());
        spawn(async move {
            painted().await;
            // Left while waiting: nothing may open in the background.
            if LockPlatform::current() == LockPlatform::Mobile
                && (*page_hidden.peek() || *app_paused.peek())
            {
                busy.set(None);
                return;
            }
            let (res, dir) = {
                let arc = store();
                let mut guard = arc.lock().unwrap();
                let dir = guard.data_dir().to_path_buf();
                let res = guard.unlock(pw.as_bytes());
                (res, dir)
            };
            drop(pw);
            busy.set(None);
            match res {
                Ok(()) => on_unlocked.call(()),
                Err(e) if is_entries_recovery_error(&e) => {
                    zeroize_string_signal(&mut pass_unlock);
                    tracing::error!(
                        error = %e,
                        dir = %dir.display(),
                        "entries or key metadata need recovery"
                    );
                    // Stop background sync before the recovery screen replaces
                    // the app; the old MainApp unmount also shuts the node down.
                    sync_recover.0.set_paused(true);
                    recover.call(OpenFailure::from_store_error(dir, &e));
                }
                Err(e) => {
                    let known = matches!(
                        e,
                        StoreError::Security(
                            SecurityError::WrongPin
                                | SecurityError::PassphraseTooShort
                                | SecurityError::RetryAfter(_)
                        ) | StoreError::Locked
                    );
                    if !known {
                        tracing::error!(error = %e, "unlock failed");
                    }
                    report_l.call(lock_error_text(&loc_l, &e));
                }
            }
        });
    });

    let report_s = report;
    let loc_s = locale_read.clone();
    let attempt_setup = Callback::new(move |_: ()| {
        let pw = Zeroizing::new(pass());
        let cf = Zeroizing::new(confirm());
        if menstrual_core::security::validate_new_passphrase(pw.as_bytes()).is_err() {
            report_s.call(t(&loc_s, "lock.too_short"));
            return;
        }
        if *pw != *cf {
            report_s.call(t(&loc_s, "lock.mismatch"));
            return;
        }
        drop(cf);
        if busy.peek().is_some() {
            return;
        }
        busy.set(Some(Busy::Locking));
        let loc_s = loc_s.clone();
        spawn(async move {
            painted().await;
            // Left while waiting: nothing may open in the background.
            if LockPlatform::current() == LockPlatform::Mobile
                && (*page_hidden.peek() || *app_paused.peek())
            {
                busy.set(None);
                return;
            }
            let res = { store().lock().unwrap().setup_lock(pw.as_bytes()) };
            drop(pw);
            busy.set(None);
            match res {
                Ok(()) => on_unlocked.call(()),
                Err(e) => {
                    tracing::error!(error = %e, "lock setup failed");
                    report_s.call(lock_error_text(&loc_s, &e));
                }
            }
        });
    });

    let title = if setup_mode {
        t(&locale_read, "lock.title_setup")
    } else {
        t(&locale_read, "lock.title_unlock")
    };
    let hint = if setup_mode && device_encrypted {
        t(&locale_read, "lock.hint_setup_phone")
    } else if setup_mode {
        t(&locale_read, "lock.hint_setup")
    } else {
        t(&locale_read, "lock.hint_unlock")
    };
    let pass_ph = t(&locale_read, "lock.passphrase");
    let confirm_ph = t(&locale_read, "lock.confirm");
    let bio_name = biometric_kind_name(&locale_read, bio_kind);
    let bio_btn_label = t(&locale_read, "lock.bio_unlock_btn").replace("{name}", &bio_name);
    let show_bio_btn = !setup_mode && bio_enabled && !bio_disabled_for_session();

    let submit = move |ev: dioxus::html::FormEvent| {
        ev.prevent_default();
        if setup_mode {
            attempt_setup.call(());
        } else {
            attempt_unlock.call(());
        }
    };

    let shake_class = pass_field_class(shake_seq(), !error_text.is_empty());

    rsx! {
        div {
            class: "full lock-full",
            "data-testid": "lock-screen",
            BusyScreen { locale: locale_read.clone(), busy: busy() }
            div {
                class: "lock-inner",
                role: "dialog",
                aria_modal: true,
                aria_label: "{title}",
                tabindex: "-1",
                div { class: "c",
                    div { class: "orb", aria_hidden: "true",
                        ProtoIconSvg { icon: ProtoIcon::Lock }
                    }
                    h1 { class: "hi", style: "margin:0;", "{title}" }
                    p { class: "mu", style: "margin:0;max-width:340px;", "{hint}" }
                    form {
                        class: "lock-form-full",
                        onsubmit: submit,
                        TextField {
                            class: "{shake_class}",
                            "data-testid": "lock-passphrase",
                            r#type: "password",
                            autocomplete: "off",
                            "spellcheck": "false",
                            "autofocus": "true",
                            aria_label: "{pass_ph}",
                            placeholder: "{pass_ph}",
                            text: pass,
                            on_type: move |typed| pass.set(typed),
                        }
                        if setup_mode {
                            StrengthMeter { locale: locale_read.clone(), strength: strength_of(&pass.read()) }
                            TextField {
                                class: "inp lock-pass",
                                "data-testid": "lock-confirm",
                                r#type: "password",
                                autocomplete: "off",
                                "spellcheck": "false",
                                aria_label: "{confirm_ph}",
                                placeholder: "{confirm_ph}",
                                text: confirm,
                                on_type: move |typed| confirm.set(typed),
                            }
                        }
                        if !error_text.is_empty() {
                            p { class: "err-text", role: "alert", "data-testid": "lock-error", "{error_text}" }
                        }
                        if !bio_notice_text.is_empty() {
                            p { class: "mu", role: "status", "data-testid": "lock-bio-notice", style: "margin:2px 0 0;", "{bio_notice_text}" }
                        }
                        if setup_mode {
                            button {
                                class: "btn-proto",
                                r#type: "submit",
                                "data-testid": "lock-setup-submit",
                                style: "margin-top:8px;",
                                "{t(&locale_read, \"lock.setup\")}"
                            }
                            button {
                                class: "btn-proto g",
                                r#type: "button",
                                "data-testid": "lock-skip",
                                style: "margin-top:8px;",
                                onclick: move |_| {
                                    sync.0.set_paused(false);
                                    locked.set(false);
                                },
                                "{t(&locale_read, \"lock.skip\")}"
                            }
                        } else {
                            button {
                                class: "btn-proto",
                                r#type: "submit",
                                "data-testid": "unlock",
                                style: "margin-top:8px;",
                                "{t(&locale_read, \"lock.unlock\")}"
                            }
                            if show_bio_btn {
                                button {
                                    class: "btn-proto g",
                                    r#type: "button",
                                    "data-testid": "unlock-biometric",
                                    disabled: bio_prompt_in_flight(),
                                    style: "margin-top:6px;",
                                    onclick: move |_| trigger_biometric_unlock.call(()),
                                    "{bio_btn_label}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_error_messages_map_passphrase_states() {
        assert_eq!(
            lock_error_text("en", &StoreError::Security(SecurityError::PassphraseTooShort)),
            "At least 6 characters"
        );
        assert_eq!(
            lock_error_text("en", &StoreError::Security(SecurityError::WrongPin)),
            "Wrong passphrase. Try again."
        );
        assert_eq!(
            lock_error_text("en", &StoreError::Security(SecurityError::RetryAfter(5))),
            "Try again in 5 seconds."
        );
        assert_eq!(
            lock_error_text("de", &StoreError::Security(SecurityError::RetryAfter(7))),
            "Versuche es in 7 Sekunden erneut."
        );
        assert_eq!(
            lock_error_text("en", &StoreError::Security(SecurityError::RetryAfter(1))),
            "Try again in 1 second."
        );
        assert_eq!(
            lock_error_text("de", &StoreError::Security(SecurityError::RetryAfter(1))),
            "Versuche es in 1 Sekunde erneut."
        );
    }

    #[test]
    fn mobile_auto_lock_locks_immediately_on_background_unless_exempt() {
        let mut st = AutoLockState::new(LockPlatform::Mobile, 1_000);
        // No lock set -> never locks.
        assert!(!st.step(AutoLockEvent::Backgrounded, 1_001, false, false));
        // Lock set -> locks immediately on background (even 1 second later).
        st.reset(1_000);
        assert!(st.step(AutoLockEvent::Backgrounded, 1_001, true, false));
        // Already locked -> no redundant trigger.
        assert!(!st.step(AutoLockEvent::Backgrounded, 1_002, true, true));

        // Camera permission dialog open: backgrounding does NOT lock, and
        // returning to foreground ends the exception cleanly.
        st.reset(2_000);
        assert!(!st.step(AutoLockEvent::PermissionPrompt(true), 2_001, true, false));
        assert!(st.permission_prompt_active());
        assert!(!st.step(AutoLockEvent::Backgrounded, 2_002, true, false));
        // App returns to foreground (even if close event never fired): ends exception.
        assert!(!st.step(AutoLockEvent::Foregrounded, 2_005, true, false));
        assert!(!st.permission_prompt_active());
        // Next real backgrounding locks immediately.
        assert!(st.step(AutoLockEvent::Backgrounded, 2_006, true, false));

        // If the permission dialog closes while the phone is STILL in the
        // background, lock immediately!
        st.reset(3_000);
        assert!(!st.step(AutoLockEvent::PermissionPrompt(true), 3_001, true, false));
        assert!(!st.step(AutoLockEvent::Backgrounded, 3_002, true, false));
        assert!(st.step(AutoLockEvent::PermissionPrompt(false), 3_010, true, false));

        // If the permission dialog's close is NEVER observed and the app stays
        // in the background, the 5-minute cap ends the exception and locks!
        st.reset(4_000);
        assert!(!st.step(AutoLockEvent::PermissionPrompt(true), 4_001, true, false));
        assert!(!st.step(AutoLockEvent::Backgrounded, 4_002, true, false));
        assert!(!st.step(
            AutoLockEvent::Tick,
            4_001 + MAX_EXEMPTION_SECS - 1,
            true,
            false
        ));
        assert!(st.step(
            AutoLockEvent::Tick,
            4_001 + MAX_EXEMPTION_SECS,
            true,
            false
        ));
        assert!(!st.is_exempt());

        // Same for file picker: ending while still backgrounded locks, and
        // returning / real input ends a stuck picker exception.
        st.reset(5_000);
        assert!(!st.step(AutoLockEvent::FilePicker(true), 5_001, true, false));
        assert!(!st.step(AutoLockEvent::Backgrounded, 5_002, true, false));
        assert!(st.step(AutoLockEvent::FilePicker(false), 5_010, true, false));

        st.reset(6_000);
        assert!(!st.step(AutoLockEvent::FilePicker(true), 6_001, true, false));
        assert!(!st.step(AutoLockEvent::UserInput, 6_010, true, false));
        assert!(!st.is_exempt());
    }

    #[test]
    fn desktop_auto_lock_fires_after_five_minutes_on_timer_and_on_os_lock() {
        let mut st = AutoLockState::new(LockPlatform::Desktop, 10_000);
        // Minimising or losing focus does NOT lock immediately.
        assert!(!st.step(AutoLockEvent::WindowInactive, 10_010, true, false));
        // 4m59s after last input: still unlocked.
        assert!(!st.step(
            AutoLockEvent::Tick,
            10_000 + DESKTOP_IDLE_LOCK_SECS - 1,
            true,
            false
        ));
        // Exactly 5m00s after last input: locks via timer while away!
        assert!(st.step(
            AutoLockEvent::Tick,
            10_000 + DESKTOP_IDLE_LOCK_SECS,
            true,
            false
        ));

        // User activity resets the 5-minute clock.
        st.reset(20_000);
        assert!(!st.step(AutoLockEvent::UserInput, 20_200, true, false));
        assert!(!st.step(
            AutoLockEvent::Tick,
            20_000 + DESKTOP_IDLE_LOCK_SECS,
            true,
            false
        ));
        assert!(st.step(
            AutoLockEvent::Tick,
            20_200 + DESKTOP_IDLE_LOCK_SECS,
            true,
            false
        ));

        // Pressing a key or returning AFTER 5 minutes have elapsed must lock
        // immediately rather than resetting the timer and showing entries.
        st.reset(30_000);
        assert!(st.step(
            AutoLockEvent::UserInput,
            30_000 + DESKTOP_IDLE_LOCK_SECS,
            true,
            false
        ));
        st.reset(30_000);
        assert!(st.step(
            AutoLockEvent::Foregrounded,
            30_000 + DESKTOP_IDLE_LOCK_SECS + 10,
            true,
            false
        ));

        // OS lock or sleep locks immediately even 1 second after input.
        st.reset(40_000);
        assert!(st.step(AutoLockEvent::SystemLockOrSleep, 40_001, true, false));

        // File picker prevents locking briefly, ends on input/return, and
        // NEVER lasts longer than 5 minutes even if its close is missed!
        st.reset(50_000);
        assert!(!st.step(AutoLockEvent::FilePicker(true), 50_005, true, false));
        assert!(!st.step(
            AutoLockEvent::Tick,
            50_005 + MAX_EXEMPTION_SECS - 1,
            true,
            false
        ));
        assert!(st.step(
            AutoLockEvent::Tick,
            50_005 + MAX_EXEMPTION_SECS,
            true,
            false
        ));
        assert!(!st.is_exempt());

        // Real input ends a stuck file-picker exception before 5 minutes.
        st.reset(55_000);
        assert!(!st.step(AutoLockEvent::FilePicker(true), 55_005, true, false));
        assert!(!st.step(AutoLockEvent::UserInput, 55_020, true, false));
        assert!(!st.is_exempt());
        assert!(st.step(
            AutoLockEvent::Tick,
            55_020 + DESKTOP_IDLE_LOCK_SECS,
            true,
            false
        ));

        // Backward clock jump (`now < last_input_secs`) MUST be treated as
        // expired (locks immediately instead of keeping the app open longer).
        st.reset(60_000);
        assert!(st.step(AutoLockEvent::Tick, 59_999, true, false));
        st.reset(60_000);
        assert!(st.step(AutoLockEvent::UserInput, 50_000, true, false));
        // Backward clock jump also expires an open exception immediately.
        st.reset(60_000);
        assert!(!st.step(AutoLockEvent::FilePicker(true), 60_010, true, false));
        assert!(st.step(AutoLockEvent::Tick, 60_009, true, false));
    }

    #[test]
    fn entries_errors_route_to_recovery_and_wrong_passphrase_does_not() {
        assert!(is_entries_recovery_error(&StoreError::EntriesUnreadable));
        assert!(is_entries_recovery_error(&StoreError::EntriesMissing));
        assert!(is_entries_recovery_error(&StoreError::Security(
            SecurityError::InvalidParams
        )));
        assert!(is_entries_recovery_error(&StoreError::Security(
            SecurityError::Storage
        )));
        assert!(!is_entries_recovery_error(&StoreError::Security(
            SecurityError::WrongPin
        )));
        assert_eq!(
            lock_error_text("en", &StoreError::Security(SecurityError::InvalidParams)),
            "Your entries could not be opened"
        );
        assert_eq!(
            lock_error_text("en", &StoreError::EntriesMissing),
            "Your entries file is missing"
        );
        assert_eq!(
            lock_error_text("de", &StoreError::EntriesMissing),
            "Deine Einträge-Datei fehlt"
        );
        assert_eq!(
            lock_error_text("en", &StoreError::EntriesUnreadable),
            "Your entries could not be opened"
        );
        let missing =
            OpenFailure::from_store_error(std::path::PathBuf::from("x"), &StoreError::EntriesMissing);
        assert!(missing.missing_entries);
        let unreadable = OpenFailure::from_store_error(
            std::path::PathBuf::from("x"),
            &StoreError::EntriesUnreadable,
        );
        assert!(!unreadable.missing_entries);
    }

    #[test]
    fn passphrase_and_pairing_code_buffers_are_zeroized() {
        // Verify String::zeroize (used by zeroize_string_signal) overwrites
        // the underlying heap buffer bytes and clears the string.
        let mut s = String::from("correct horse battery staple");
        let ptr = s.as_ptr();
        let cap = s.capacity();
        let len = s.len();
        s.zeroize();
        assert!(s.is_empty());
        assert_eq!(s.capacity(), cap);
        // SAFETY: `s` still owns its heap allocation of `cap >= len` bytes.
        let wiped = unsafe { std::slice::from_raw_parts(ptr, len) };
        assert!(
            wiped.iter().all(|&b| b == 0),
            "zeroize must overwrite every byte of the passphrase buffer"
        );

        // Compile-time check that PairingUiState::ShowCode stores a Zeroizing<String>.
        let code: Zeroizing<String> = Zeroizing::new("ABCD-EFGH-JKMN".to_string());
        let state = crate::sync::PairingUiState::ShowCode {
            code,
            expires_at_unix: 0,
            remaining_secs: 0,
        };
        if let crate::sync::PairingUiState::ShowCode { code, .. } = state {
            let _: Zeroizing<String> = code;
        }
    }

    #[test]
    fn a_due_lock_is_not_forgotten_when_the_store_was_busy() {
        let mut st = AutoLockState::new(LockPlatform::Mobile, 1_000);
        // Left the app, but the store was busy, so nothing was locked: coming
        // back or typing must still lock.
        assert!(st.step(AutoLockEvent::Backgrounded, 1_001, true, false));
        assert!(st.step(AutoLockEvent::Foregrounded, 1_001, true, false));
        assert!(st.step(AutoLockEvent::UserInput, 1_002, true, false));
        // Locked at last, then unlocked: back to normal.
        assert!(!st.step(AutoLockEvent::Tick, 1_003, true, true));
        st.reset(1_004);
        assert!(!st.step(AutoLockEvent::Tick, 1_005, true, false));
        // It turns out there is no passphrase: nothing to lock.
        assert!(st.step(AutoLockEvent::Backgrounded, 1_006, true, false));
        assert!(!st.step(AutoLockEvent::Foregrounded, 1_007, false, false));
        assert!(!st.step(AutoLockEvent::Tick, 1_008, true, false));
    }

    #[test]
    fn biometric_prompt_exempts_auto_lock_and_locks_if_ended_while_backgrounded() {
        let mut st = AutoLockState::new(LockPlatform::Mobile, 1_000);
        // System biometric prompt opening does NOT trigger auto-lock even if
        // the OS reports a brief background/pause while showing the sheet.
        assert!(!st.step(AutoLockEvent::BiometricPrompt(true), 1_001, true, false));
        assert!(st.biometric_prompt_active());
        assert!(!st.step(AutoLockEvent::Backgrounded, 1_002, true, false));
        // Returning to foreground ends the exemption without locking.
        assert!(!st.step(AutoLockEvent::Foregrounded, 1_004, true, false));
        assert!(!st.biometric_prompt_active());
        // Next real backgrounding locks immediately.
        assert!(st.step(AutoLockEvent::Backgrounded, 1_005, true, false));

        // If the prompt closes while the app is STILL backgrounded, lock immediately!
        st.reset(2_000);
        assert!(!st.step(AutoLockEvent::BiometricPrompt(true), 2_001, true, false));
        assert!(!st.step(AutoLockEvent::Backgrounded, 2_002, true, false));
        assert!(st.step(AutoLockEvent::BiometricPrompt(false), 2_010, true, false));

        // 5-minute safety cap still applies if close is never observed.
        st.reset(3_000);
        assert!(!st.step(AutoLockEvent::BiometricPrompt(true), 3_001, true, false));
        assert!(!st.step(AutoLockEvent::Backgrounded, 3_002, true, false));
        assert!(st.step(
            AutoLockEvent::Tick,
            3_001 + MAX_EXEMPTION_SECS,
            true,
            false
        ));
    }

    #[test]
    fn biometric_names_and_error_texts_cover_all_kinds_in_en_and_de() {
        assert_eq!(biometric_kind_name("en", BiometricKind::FaceId), "Face ID");
        assert_eq!(biometric_kind_name("en", BiometricKind::TouchId), "Touch ID");
        assert_eq!(biometric_kind_name("en", BiometricKind::Fingerprint), "Fingerprint");
        assert_eq!(biometric_kind_name("de", BiometricKind::Fingerprint), "Fingerabdruck");
        assert_eq!(biometric_kind_name("de", BiometricKind::Face), "Gesichtserkennung");
        assert_eq!(biometric_kind_name("de", BiometricKind::Generic), "Biometrie");

        assert!(biometric_error_text("en", BiometricKind::FaceId, BiometricError::Cancelled).is_none());
        let inv = biometric_error_text("de", BiometricKind::FaceId, BiometricError::Invalidated).unwrap();
        assert!(inv.contains("Smartphone"));
        assert!(inv.contains("Face ID"));
        let miss = biometric_error_text("en", BiometricKind::Fingerprint, BiometricError::KeyMissing).unwrap();
        assert!(miss.contains("Fingerprint"));
    }

    #[test]
    fn pass_field_class_alternates_shake_animations_on_repeated_errors() {
        assert_eq!(pass_field_class(0, false), "inp lock-pass");
        assert_eq!(pass_field_class(0, true), "inp lock-pass");
        assert_eq!(pass_field_class(1, false), "inp lock-pass");
        assert_eq!(pass_field_class(1, true), "inp lock-pass shake-a");
        assert_eq!(pass_field_class(2, true), "inp lock-pass shake-b");
        assert_eq!(pass_field_class(3, true), "inp lock-pass shake-a");
    }
}
