//! Android clipboard backend: `ClipboardManager` over raw JNI (`jni` 0.22).
//!
//! Handles come from [`ndk_context`] (same source as
//! [`crate::notify_android`]): the activity object supplies
//! `getSystemService("clipboard")`, then a static
//! `ClipData.newPlainText` is posted with `setPrimaryClip`. No app
//! resources or manifest entries needed (clipboard needs no permission).

use jni::objects::{JObject, JValue};
use jni::signature::{MethodSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::JavaVM;

/// JNI name wrapper (`&str` no longer converts implicitly in jni 0.22).
fn jname(name: &str) -> JNIString {
    JNIString::new(name)
}

fn err(e: jni::errors::Error) -> String {
    e.to_string()
}

fn copy_inner(text: &str) -> Result<(), String> {
    let ctx = ndk_context::android_context();
    // SAFETY: VM pointer comes from ndk-context, initialized by the host.
    let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: activity object comes from ndk-context, live in Dioxus apps.
        let context = unsafe { JObject::from_raw(&*env, ctx.context() as jni::sys::jobject) };

        let svc = env.new_string("clipboard")?;
        let s_svc =
            RuntimeMethodSignature::from_str("(Ljava/lang/String;)Ljava/lang/Object;")?;
        let mgr = env
            .call_method(
                &context,
                &jname("getSystemService"),
                MethodSignature::from(&s_svc),
                &[JValue::from(&svc)],
            )?
            .l()?;

        let label = env.new_string("Suvea")?;
        let jtext = env.new_string(text)?;
        let s_clip = RuntimeMethodSignature::from_str(
            "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
        )?;
        let clipdata = env.find_class(&jname("android/content/ClipData"))?;
        let clip = env
            .call_static_method(
                &clipdata,
                &jname("newPlainText"),
                MethodSignature::from(&s_clip),
                &[JValue::from(&label), JValue::from(&jtext)],
            )?
            .l()?;

        let s_set = RuntimeMethodSignature::from_str("(Landroid/content/ClipData;)V")?;
        env.call_method(
            &mgr,
            &jname("setPrimaryClip"),
            MethodSignature::from(&s_set),
            &[JValue::from(&clip)],
        )?
        .v()?;
        Ok(())
    })
    .map_err(err)
}

/// Copy text to the system clipboard. Best-effort like every backend: the
/// UI falls back to its `sync.copied_failed` hint, and an uninitialized
/// runtime (non-Dioxus host) is caught instead of killing the caller.
pub fn copy(text: &str) -> Result<(), String> {
    std::panic::catch_unwind(|| copy_inner(text))
        .map_err(|_| "runtime not initialized".to_string())?
}
