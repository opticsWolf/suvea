//! Reminders on Android: hands the coming times to `dev.dioxus.main.Reminders`
//! in `android/MainActivity.kt`, which sets an alarm and shows the notification
//! also while Süvea is closed or locked.

use jni::objects::{JClass, JObject, JValue};
use jni::signature::{MethodSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::Env;

use crate::biometric_android::with_app_class;
use crate::notify::Schedule;

const CLASS: &str = "dev.dioxus.main.Reminders";

/// Replace all reminders Android has. Returns `false` if that failed.
pub(crate) fn schedule(schedule: &Schedule) -> bool {
    let times: Vec<String> =
        schedule.times.iter().map(|at| at.format("%Y-%m-%dT%H:%M").to_string()).collect();
    let call = |env: &mut Env, activity: &JObject, class: &JClass| {
        let times = env.new_string(times.join(","))?;
        let text = env.new_string(&schedule.text)?;
        let channel = env.new_string(&schedule.channel)?;
        let sig = RuntimeMethodSignature::from_str(
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
        )?;
        env.call_static_method(
            class,
            &JNIString::new("schedule"),
            MethodSignature::from(&sig),
            &[
                JValue::from(activity),
                JValue::from(&times),
                JValue::from(&text),
                JValue::from(&channel),
            ],
        )?
        .z()
    };
    with_app_class(CLASS, "schedule", call).unwrap_or(false)
}

/// Whether Android shows Süvea's notifications. `true` if it does not say.
pub(crate) fn allowed() -> bool {
    with_app_class(CLASS, "allowed", |env, activity, class| {
        let sig = RuntimeMethodSignature::from_str("(Landroid/content/Context;)Z")?;
        env.call_static_method(
            class,
            &JNIString::new("allowed"),
            MethodSignature::from(&sig),
            &[JValue::from(activity)],
        )?
        .z()
    })
    .unwrap_or(true)
}

/// Ask whether Süvea may send notifications (Android 13 and later).
pub(crate) fn ask_permission() {
    let _ = with_app_class(CLASS, "askPermission", |env, activity, class| {
        let sig = RuntimeMethodSignature::from_str("(Landroid/app/Activity;)V")?;
        env.call_static_method(
            class,
            &JNIString::new("askPermission"),
            MethodSignature::from(&sig),
            &[JValue::from(activity)],
        )?
        .v()
    });
}
