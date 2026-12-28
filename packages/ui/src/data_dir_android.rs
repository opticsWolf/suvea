//! Android app-private data dir: `Context.getFilesDir()` over raw JNI.
//!
//! Nothing else is writable inside an Android app sandbox (cwd is `/`, the APK
//! dir is read-only, `/tmp` does not exist).
//! The files dir is private to the app, needs no permission, and is removed
//! on uninstall (same JNI/handle pattern as the other Android backends).

use std::path::PathBuf;

use jni::objects::{JObject, JString};
use jni::signature::{MethodSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::JavaVM;

/// JNI name wrapper (`&str` no longer converts implicitly in jni 0.22).
fn jname(name: &str) -> JNIString {
    JNIString::new(name)
}

fn files_dir_inner() -> Result<PathBuf, jni::errors::Error> {
    let ctx = ndk_context::android_context();
    // SAFETY: VM pointer comes from ndk-context, initialized by the host.
    let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: activity object comes from ndk-context, live in Dioxus apps.
        let context = unsafe { JObject::from_raw(&*env, ctx.context() as jni::sys::jobject) };

        let s_files = RuntimeMethodSignature::from_str("()Ljava/io/File;")?;
        let file = env
            .call_method(
                &context,
                &jname("getFilesDir"),
                MethodSignature::from(&s_files),
                &[],
            )?
            .l()?;
        let s_path = RuntimeMethodSignature::from_str("()Ljava/lang/String;")?;
        let jpath = env
            .call_method(
                &file,
                &jname("getAbsolutePath"),
                MethodSignature::from(&s_path),
                &[],
            )?
            .l()?;
        let jstring = env.as_cast::<JString>(&jpath)?;
        Ok(PathBuf::from(jstring.try_to_string(env)?))
    })
}

/// App-private files dir, or `None` when the runtime is not up (non-Dioxus
/// host). [`crate::store::Store::default_open`] then shows the recovery screen.
pub fn app_files_dir() -> Option<PathBuf> {
    match std::panic::catch_unwind(files_dir_inner) {
        Ok(Ok(dir)) => Some(dir),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "android files dir failed");
            None
        }
        Err(_) => {
            tracing::warn!("android files dir: runtime not initialized");
            None
        }
    }
}
