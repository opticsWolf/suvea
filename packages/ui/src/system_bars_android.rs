//! Android system bars: the page runs on behind the clear status + navigation
//! bars.
//!
//! dx's generated theme leaves the AppCompat default (grey) status bar. We
//! clear both bars, put the active theme's `bg` behind the page and pick the
//! icon contrast from its color scheme, on startup and on every theme switch.
//! The page learns the height of the bars at the same time.
//!
//! Dioxus runs on its own thread, and Android only lets the UI thread change a
//! window, so `MainActivity.paintSystemBars` does the work. (The same class
//! sets `FLAG_SECURE` before the first frame.) Failures only log.

use jni::objects::{JObject, JValue};
use jni::signature::{MethodSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::JavaVM;

fn apply_inner(theme: crate::theme::Theme) -> Result<(), jni::errors::Error> {
    let (argb, dark_icons) = theme.system_bars();
    let ctx = ndk_context::android_context();
    // SAFETY: VM pointer comes from ndk-context, initialized by the host.
    let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: activity object comes from ndk-context, live in Dioxus apps.
        let activity = unsafe { JObject::from_raw(&*env, ctx.context() as jni::sys::jobject) };
        let sig = RuntimeMethodSignature::from_str("(IZ)V")?;
        env.call_method(
            &activity,
            &JNIString::new("paintSystemBars"),
            MethodSignature::from(&sig),
            &[JValue::from(argb), JValue::Bool(dark_icons)],
        )?
        .v()
    })
}

/// Paint the status + navigation bars for `theme`. Called on startup and on
/// every theme switch; failures only log.
pub fn apply(theme: crate::theme::Theme) {
    let result = std::panic::catch_unwind(|| apply_inner(theme));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "android system bars failed"),
        Err(_) => tracing::warn!("android system bars: runtime not initialized"),
    }
}
