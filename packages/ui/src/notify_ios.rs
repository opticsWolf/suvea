//! Reminders on iOS: files the coming times with `UNUserNotificationCenter`
//! (objc2 bindings), which shows them also while Süvea is closed or locked, and
//! keeps them over a restart.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use chrono::{Datelike, Timelike};
use objc2::runtime::Bool;
use objc2_foundation::{NSDateComponents, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNCalendarNotificationTrigger,
    UNMutableNotificationContent, UNNotificationRequest, UNNotificationSettings,
    UNUserNotificationCenter,
};

use crate::notify::Schedule;

/// Replace all reminders iOS has. Returns `false` if that failed.
pub(crate) fn schedule(schedule: &Schedule) -> bool {
    let run = std::panic::catch_unwind(|| {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.removeAllPendingNotificationRequests();
        for time in &schedule.times {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str("Süvea"));
            content.setBody(&NSString::from_str(&schedule.text));
            // No time zone: the same time of day wherever the phone is.
            let at = NSDateComponents::new();
            at.setYear(time.year() as isize);
            at.setMonth(time.month() as isize);
            at.setDay(time.day() as isize);
            at.setHour(time.hour() as isize);
            at.setMinute(time.minute() as isize);
            let trigger =
                UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(&at, false);
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&format!("suvea-{time}")),
                &content,
                Some(&trigger),
            );
            center.addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
    if run.is_err() {
        tracing::warn!("ios reminders: runtime fault");
    }
    run.is_ok()
}

/// iOS answers later, so this is what it said last.
static ALLOWED: AtomicBool = AtomicBool::new(true);

/// Whether iOS shows Süvea's notifications, as of the previous call.
pub(crate) fn allowed() -> bool {
    let run = std::panic::catch_unwind(|| {
        let answer = RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
            // SAFETY: valid for the duration of the call.
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            ALLOWED.store(status != UNAuthorizationStatus::Denied, Ordering::Relaxed);
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&answer);
    });
    if run.is_err() {
        tracing::warn!("ios reminders: runtime fault");
    }
    ALLOWED.load(Ordering::Relaxed)
}

/// Ask whether Süvea may send notifications.
pub(crate) fn ask_permission() {
    let run = std::panic::catch_unwind(|| {
        let logged = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
            tracing::debug!(granted = granted.as_bool(), "ios reminders: answered");
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &logged,
            );
    });
    if run.is_err() {
        tracing::warn!("ios reminders: runtime fault");
    }
}
