//! Notifications for reminders.
//!
//! **Phones** show them on their own, also while Süvea is locked or closed:
//! [`reschedule`] hands the coming reminder days to Android's `AlarmManager`
//! (`crate::notify_android`) or iOS's notification centre
//! (`crate::notify_ios`) whenever entries, settings or the language change.
//! The list lies outside the encrypted entries, so it holds only days and a
//! neutral text, never what a reminder is about.
//!
//! **Computers** (Windows/macOS/Linux, through `notify-rust`) only remind while
//! Süvea runs. A background thread ticks every [`CHECK_EVERY`] (plus one immediate pass
//! at startup): it re-reads prefs + log, computes [`reminders_due`], and
//! toasts each due reminder once per date (tracked in `svea_notified.json`).
//!
//! Locked stores are skipped — without the passphrase the checker cannot
//! read the log. The in-app banner covers unlocked sessions, and toasting is
//! best-effort anyway (failures only log), so no reminder path is a dead end.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use menstrual_core::{local_today, DayLog};
use menstrual_core::reminders::{reminder_days, reminders_due, Reminder, ReminderSettings};

use crate::app::reminder_body;
use crate::i18n::t;
use crate::prefs::Prefs;
use crate::store::Store;
use crate::views::forecast_for;

/// Whether the phone itself delivers reminders (see the module docs).
pub(crate) const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// Hour of the day (local time) at which phones remind of the cycle. Also in
/// the text `rem.phone_honest`. Contraception has its own time.
///
pub(crate) const REMIND_HOUR: u32 = 9;

/// How many reminders a phone gets at once. iOS keeps 64 at most. A daily one
/// therefore ends after two months without opening Süvea.
const MOST: usize = 60;

/// Everything a phone gets to know about the coming reminders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Schedule {
    pub(crate) times: Vec<NaiveDateTime>,
    pub(crate) text: String,
    /// Name of the notification channel in Android's settings.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) channel: String,
}

/// The coming reminders at `now`, or `None` while the entries cannot be read
/// or are only an example. The phone then keeps what it already has.
///
/// A time that has passed is left out: it was either shown already, or the app
/// shows it now.
fn schedule_at(store: &Store, now: NaiveDateTime) -> Option<Schedule> {
    if store.is_locked() || store.is_demo() {
        return None;
    }
    let days = match store.all_days() {
        Ok(days) => days,
        Err(e) => {
            tracing::warn!(error = %e, "reminder schedule: store unavailable");
            return None;
        }
    };
    let prefs = Prefs::load(store.data_dir());
    let today = now.date();
    let aim = store.aim();
    let forecast = forecast_for(&days, &store.typical(), today, &aim);
    let hour = NaiveTime::from_hms_opt(REMIND_HOUR, 0, 0).unwrap_or_default();
    let mut times: Vec<NaiveDateTime> =
        reminder_days(forecast.as_ref(), today, &reminder_settings(&prefs))
            .into_iter()
            .map(|day| day.and_time(hour))
            .filter(|at| *at > now)
            .collect();
    if let Some(prevention) = aim.preventing() {
        times.extend(prevention.reminder_times(now, pill_taken(&days, today), MOST));
    }
    times.sort_unstable();
    times.dedup();
    times.truncate(MOST);
    Some(Schedule {
        times,
        text: t(&prefs.locale, "rem.neutral"),
        channel: t(&prefs.locale, "rem.title"),
    })
}

fn pill_taken(days: &[DayLog], today: NaiveDate) -> bool {
    days.iter().any(|log| log.date == today && log.pill_taken())
}

fn reminder_settings(prefs: &Prefs) -> ReminderSettings {
    ReminderSettings {
        period: prefs.rem_period,
        fertile: prefs.rem_fertile,
        lead_days: prefs.rem_lead_days,
    }
}

/// What the phone got last, so that nothing is sent twice. Empty at the start,
/// so the first call always replaces what an earlier run left.
static LAST_SCHEDULE: Mutex<Option<Schedule>> = Mutex::new(None);

/// Give the phone the coming reminders, replacing the ones it has. Does nothing
/// on computers. Returns whether any reminder is coming up.
pub(crate) fn reschedule(store: &Store) -> bool {
    if !PHONE {
        return false;
    }
    let Some(schedule) = schedule_at(store, chrono::Local::now().naive_local()) else {
        return false;
    };
    let mut last = LAST_SCHEDULE.lock().unwrap_or_else(|p| p.into_inner());
    if last.as_ref() != Some(&schedule) && phone_schedule(&schedule) {
        *last = Some(schedule.clone());
    }
    !schedule.times.is_empty()
}

#[cfg(target_os = "android")]
fn phone_schedule(schedule: &Schedule) -> bool {
    crate::notify_android::schedule(schedule)
}

#[cfg(target_os = "ios")]
fn phone_schedule(schedule: &Schedule) -> bool {
    crate::notify_ios::schedule(schedule)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn phone_schedule(_: &Schedule) -> bool {
    true
}

/// Show the system's question whether Süvea may send notifications.
pub(crate) fn ask_permission() {
    #[cfg(target_os = "android")]
    crate::notify_android::ask_permission();
    #[cfg(target_os = "ios")]
    crate::notify_ios::ask_permission();
}

/// Whether the system lets Süvea show notifications. Always `true` on
/// computers, which do not tell.
pub(crate) fn allowed() -> bool {
    #[cfg(target_os = "android")]
    return crate::notify_android::allowed();
    #[cfg(target_os = "ios")]
    return crate::notify_ios::allowed();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    true
}

/// How often the checker re-evaluates (plus one immediate pass at startup).
const CHECK_EVERY: Duration = Duration::from_secs(15 * 60);

/// `svea_notified.json` file name inside the data directory: reminder key →
/// ISO date, so each due date toasts exactly once.
pub const NOTIFIED_FILE: &str = "svea_notified.json";

/// Stable per-date key for a reminder (`PeriodDue|2026-09-10`).
pub(crate) fn reminder_key(r: &Reminder) -> String {
    format!("{:?}|{}", r.kind, r.date)
}

/// Drop sent entries older than `today` (unparseable entries go too), so
/// the file never grows without bound.
pub(crate) fn prune_sent(sent: &mut HashMap<String, String>, today: NaiveDate) {
    sent.retain(|_, date| {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map(|d| d >= today)
            .unwrap_or(false)
    });
}

fn load_sent(dir: &Path, store: &Store) -> HashMap<String, String> {
    std::fs::read(dir.join(NOTIFIED_FILE))
        .ok()
        .and_then(|bytes| store.open_side_file(&bytes))
        .and_then(|plain| serde_json::from_slice(&plain).ok())
        .unwrap_or_default()
}

/// Predicted dates are as private as entries, so the file is encrypted
/// whenever the entries are.
fn save_sent(dir: &Path, store: &Store, sent: &HashMap<String, String>) {
    // Never write reminder kinds/predicted dates while a passphrase lock
    // exists. The gate makes the check+write atomic against lock setup/open
    // deleting the file, so the background reminder thread cannot race the
    // lock path and leave plaintext dates behind.
    let _gate = crate::store::REMINDER_FILE_GATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if crate::store::lock_exists(dir) {
        tracing::debug!("skipping reminder state write while locked");
        return;
    }
    let Ok(json) = serde_json::to_vec_pretty(sent) else {
        return;
    };
    let written = store.seal_side_file(&json).and_then(|bytes| {
        std::fs::write(dir.join(NOTIFIED_FILE), bytes)?;
        Ok(())
    });
    if let Err(e) = written {
        tracing::warn!(error = %e, "could not save notified state");
    }
}

fn toast(summary: &str, body: &str) {
    system_notify(summary, body);
}

#[cfg(target_os = "windows")]
const WINDOWS_APP_ID: &str = "dev.suvea.app";

/// Returns `true` when the installer registered
/// `HKCU\Software\Classes\AppUserModelId\<app_id>` so Windows displays toasts
/// under our name instead of falling back to "Windows PowerShell".
#[cfg(target_os = "windows")]
fn windows_app_id_registered(app_id: &str) -> bool {
    const HKEY_CURRENT_USER: isize = -2147483647; // 0x8000_0001
    const KEY_READ: u32 = 0x20019;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            h_key: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegCloseKey(h_key: isize) -> i32;
    }

    let subkey: Vec<u16> = format!("Software\\Classes\\AppUserModelId\\{app_id}\0")
        .encode_utf16()
        .collect();
    let mut hkey: isize = 0;
    // SAFETY: Standard read-only Win32 registry key existence check.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

#[cfg(target_os = "windows")]
fn system_notify(summary: &str, body: &str) {
    let mut notification = notify_rust::Notification::new();
    notification.summary(summary).body(body).appname("Süvea");
    if windows_app_id_registered(WINDOWS_APP_ID) {
        notification.app_id(WINDOWS_APP_ID);
    }
    if let Err(e) = notification.show() {
        tracing::warn!(error = %e, "toast failed");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn system_notify(summary: &str, body: &str) {
    if let Err(e) = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .appname("Süvea")
        .show()
    {
        tracing::warn!(error = %e, "toast failed");
    }
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux"
)))]
fn system_notify(summary: &str, _body: &str) {
    tracing::debug!(summary, "toast skipped: no native backend on this target");
}

fn check_once(dir: &Path) {
    // Locked stores stay unreadable without the passphrase — skip silently.
    if crate::store::lock_exists(dir) {
        return;
    }
    let opened = Store::open(dir).and_then(|s| s.all_days().map(|days| (s, days)));
    let (store, days) = match opened {
        Ok(opened) => opened,
        Err(e) => {
            tracing::warn!(error = %e, "reminder check: store unavailable");
            return;
        }
    };
    let prefs = Prefs::load(dir);
    let today = local_today();
    let aim = store.aim();
    let forecast = forecast_for(&days, &store.typical(), today, &aim);
    let due = reminders_due(forecast.as_ref(), today, &reminder_settings(&prefs));
    let now = chrono::Local::now().naive_local();
    let prevention = aim.preventing().is_some_and(|p| p.reminds_now(now, pill_taken(&days, today)));
    if due.is_empty() && !prevention {
        return;
    }
    let mut sent = load_sent(dir, &store);
    prune_sent(&mut sent, today);
    let mut changed = false;
    for r in &due {
        let key = reminder_key(r);
        if sent.contains_key(&key) {
            continue;
        }
        let body = reminder_body(&prefs.locale, r, prefs.rem_details);
        toast("Süvea", &body);
        sent.insert(key, r.date.to_string());
        changed = true;
    }
    // Always neutral: contraception never appears on a lock screen.
    let key = format!("Prevention|{today}");
    if prevention && !sent.contains_key(&key) {
        toast("Süvea", &t(&prefs.locale, "rem.neutral"));
        sent.insert(key, today.to_string());
        changed = true;
    }
    if changed {
        save_sent(dir, &store, &sent);
    }
}

/// Whether the process-wide reminder thread has already been started.
/// `MainApp` can remount after unlock recovery, so spawning must happen once.
static CHECKER_SPAWNED: AtomicBool = AtomicBool::new(false);

/// Start the background toast thread (fire-and-forget; it exits with the
/// process). Safe to call whenever the main app mounts: only the first call
/// starts a thread. Phones need none, they remind on their own.
pub fn spawn_checker(data_dir: PathBuf) {
    if PHONE || CHECKER_SPAWNED.swap(true, Ordering::SeqCst) {
        return;
    }
    if std::thread::Builder::new()
        .name("svea-remind".into())
        .spawn(move || {
            check_once(&data_dir);
            loop {
                std::thread::sleep(CHECK_EVERY);
                check_once(&data_dir);
            }
        })
        .is_err()
    {
        CHECKER_SPAWNED.store(false, Ordering::SeqCst);
        tracing::warn!("could not start reminder checker thread");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use menstrual_core::Flow;
    use menstrual_core::predictions::predict_forecast;
    use menstrual_core::purpose::{Aim, Method, Purpose};
    use menstrual_core::reminders::ReminderKind;

    #[test]
    fn keys_are_stable_per_kind_and_date() {
        let r = Reminder {
            kind: ReminderKind::PeriodDue,
            date: NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
            days_until: 2,
        };
        assert_eq!(reminder_key(&r), "PeriodDue|2026-09-10");
    }

    #[test]
    fn prune_keeps_today_and_future_only() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 4).unwrap();
        let mut sent = HashMap::from([
            ("a".to_string(), "2026-09-03".to_string()),
            ("b".to_string(), "2026-09-04".to_string()),
            ("c".to_string(), "2026-09-10".to_string()),
            ("d".to_string(), "garbage".to_string()),
        ]);
        prune_sent(&mut sent, today);
        assert_eq!(sent.len(), 2);
        assert!(sent.contains_key("b"));
        assert!(sent.contains_key("c"));
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "svea-notify-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn schedule_follows_the_entries_and_stays_neutral() {
        let dir = test_dir("schedule");
        let mut store = Store::open(&dir).unwrap();
        let first = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let today = first + chrono::Duration::days(5);
        let at = |day: NaiveDate, hour| day.and_hms_opt(hour, 0, 0).unwrap();

        // Nothing logged: an empty list, which clears the phone's old one.
        assert!(schedule_at(&store, at(first, 12)).unwrap().times.is_empty());

        for n in 0..4 {
            store
                .upsert(DayLog {
                    bleeding: true,
                    flow: Flow::Moderate,
                    ..DayLog::new(first + chrono::Duration::days(n), at(first, 12))
                })
                .unwrap();
        }
        let got = schedule_at(&store, at(today, 12)).unwrap();
        let expected = predict_forecast(&store.all_days().unwrap(), &store.typical(), today)
            .unwrap()
            .next_period
            - chrono::Duration::days(2);
        assert_eq!(got.times, [at(expected, 9)]);
        assert_eq!(got.text, "You have a reminder.");

        // On the day itself: still coming before nine, over from nine on.
        assert_eq!(schedule_at(&store, at(expected, 8)).unwrap().times, [at(expected, 9)]);
        assert!(schedule_at(&store, at(expected, 9)).unwrap().times.is_empty());

        let off = Prefs { rem_period: false, locale: "de".into(), ..Prefs::default() };
        off.save(&dir).unwrap();
        let got = schedule_at(&store, at(today, 12)).unwrap();
        assert!(got.times.is_empty());
        assert_eq!(got.text, "Du hast eine Erinnerung.");

        // The pill: every evening, with the same text and no more than fit.
        Prefs { rem_fertile: true, ..Prefs::default() }.save(&dir).unwrap();
        let mut aim = Aim::default().switched(Purpose::Prevent, today, None);
        aim.prevention = aim.prevention.with_method(Method::Pill, today);
        store.set_aim(aim).unwrap();
        let got = schedule_at(&store, at(today, 12)).unwrap();
        assert_eq!(got.times.len(), MOST);
        assert_eq!(got.times[0], at(today, 20));
        assert!(got.times.contains(&at(expected, 9)), "the period is still announced");
        let nine = got.times.iter().filter(|time| time.time() == at(today, 9).time()).count();
        assert_eq!(nine, 1, "but no fertile days with hormones");
        assert_eq!(got.text, "You have a reminder.");
        let mut log = DayLog::new(today, at(today, 12));
        log.toggle_pill();
        store.upsert(log).unwrap();
        let got = schedule_at(&store, at(today, 12)).unwrap();
        assert_eq!(got.times[0], at(today + chrono::Duration::days(1), 20));

        // Nothing about the cycle in a pregnancy, nor until the period is back.
        let aim = Aim::default().switched(Purpose::Pregnant, today, None);
        store.set_aim(aim).unwrap();
        assert!(schedule_at(&store, at(today, 12)).unwrap().times.is_empty());
        store.set_aim(aim.ended(today)).unwrap();
        assert!(schedule_at(&store, at(today, 12)).unwrap().times.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_locked_store_leaves_the_phones_schedule_alone() {
        let dir = test_dir("schedule-locked");
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(b"correct horse").unwrap();
        let now = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap().and_hms_opt(12, 0, 0).unwrap();
        assert!(schedule_at(&store, now).is_some(), "unlocked: may be read");
        drop(store);
        let locked = Store::open(&dir).unwrap();
        assert!(locked.is_locked());
        assert_eq!(schedule_at(&locked, now), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_text_names_the_hour_phones_remind_at() {
        for (code, _) in crate::i18n::SUPPORTED_LOCALES.iter().map(|l| (l.code, ())) {
            assert!(t(code, "rem.phone_honest").contains(&REMIND_HOUR.to_string()), "{code}");
        }
    }

    #[test]
    fn without_a_lock_notified_state_round_trips() {
        let dir = test_dir("roundtrip");
        let sent = HashMap::from([
            ("PeriodDue|2026-09-10".to_string(), "2026-09-10".to_string()),
            ("FertileStarts|2026-09-12".to_string(), "2026-09-12".to_string()),
        ]);
        let store = Store::open(&dir).unwrap();
        save_sent(&dir, &store, &sent);
        assert!(dir.join(NOTIFIED_FILE).exists());
        assert_eq!(load_sent(&dir, &store), sent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_store_never_writes_notified_state() {
        let dir = test_dir("locked-write");
        let mut store = Store::open(&dir).unwrap();
        store.setup_lock(b"correct horse").unwrap();
        assert!(store.has_lock());

        let sent = HashMap::from([(
            "PeriodDue|2026-09-10".to_string(),
            "2026-09-10".to_string(),
        )]);
        save_sent(&dir, &store, &sent);
        assert!(
            !dir.join(NOTIFIED_FILE).exists(),
            "reminder dates were written while a lock exists"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
