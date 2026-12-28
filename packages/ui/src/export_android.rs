//! Android public Downloads export via `MediaStore.Downloads` over JNI
//! (`jni` 0.22 API, Android 10 / API 29+).
//!
//! No storage runtime permission is required on Android 10+ when inserting
//! into `MediaStore.Downloads.EXTERNAL_CONTENT_URI` with `IS_PENDING = 1`
//! while writing and clearing `IS_PENDING = 0` after flush/close. Nothing is
//! written into the app-private data directory.
//!
//! On Android < 10 (SDK_INT < 29) or when the Android runtime context is not
//! available, returns [`SharerError::NotSupported`] so the UI shows an honest
//! message instead of falsely reporting success.

use std::path::PathBuf;

use jni::objects::{JObject, JString, JValue};
use jni::signature::{
    FieldSignature, MethodSignature, RuntimeFieldSignature, RuntimeMethodSignature,
};
use jni::strings::JNIString;
use jni::sys::jint;
use jni::JavaVM;
use menstrual_core::traits::SharerError;

/// Minimum Android API level supporting `MediaStore.Downloads` without
/// legacy external-storage permissions (Android 10).
const ANDROID_10_SDK: jint = 29;

fn jname(name: &str) -> JNIString {
    JNIString::new(name)
}

enum ExportJniError {
    Unavailable,
    Failed(String),
}

impl From<jni::errors::Error> for ExportJniError {
    fn from(e: jni::errors::Error) -> Self {
        ExportJniError::Failed(e.to_string())
    }
}

fn save_to_downloads_inner(
    filename: &str,
    bytes: &[u8],
    mime: &str,
) -> Result<PathBuf, ExportJniError> {
    let ctx = ndk_context::android_context();
    // SAFETY: VM pointer comes from ndk-context, initialized by the host.
    let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: activity object comes from ndk-context, live in Dioxus apps.
        let context = unsafe { JObject::from_raw(&*env, ctx.context() as jni::sys::jobject) };

        // Check SDK_INT >= 29 (Android 10+).
        let version = env.find_class(&jname("android/os/Build$VERSION"))?;
        let f_sdk = RuntimeFieldSignature::from_str("I")?;
        let sdk: jint = env
            .get_static_field(&version, &jname("SDK_INT"), FieldSignature::from(&f_sdk))?
            .i()?;
        if sdk < ANDROID_10_SDK {
            return Err(ExportJniError::Unavailable);
        }

        // ContentResolver resolver = context.getContentResolver();
        let s_resolver = RuntimeMethodSignature::from_str("()Landroid/content/ContentResolver;")?;
        let resolver = env
            .call_method(
                &context,
                &jname("getContentResolver"),
                MethodSignature::from(&s_resolver),
                &[],
            )?
            .l()?;
        if resolver.is_null() {
            return Err(ExportJniError::Failed("null ContentResolver".into()));
        }

        // ContentValues values = new ContentValues();
        let cv_class = env.find_class(&jname("android/content/ContentValues"))?;
        let s_cv_init = RuntimeMethodSignature::from_str("()V")?;
        let values = env.new_object(&cv_class, MethodSignature::from(&s_cv_init), &[])?;

        let s_put_str =
            RuntimeMethodSignature::from_str("(Ljava/lang/String;Ljava/lang/String;)V")?;
        let s_put_int =
            RuntimeMethodSignature::from_str("(Ljava/lang/String;Ljava/lang/Integer;)V")?;
        let int_class = env.find_class(&jname("java/lang/Integer"))?;
        let s_value_of = RuntimeMethodSignature::from_str("(I)Ljava/lang/Integer;")?;

        let k_name = env.new_string("_display_name")?;
        let v_name = env.new_string(filename)?;
        env.call_method(
            &values,
            &jname("put"),
            MethodSignature::from(&s_put_str),
            &[JValue::from(&k_name), JValue::from(&v_name)],
        )?;

        let k_mime = env.new_string("mime_type")?;
        let v_mime = env.new_string(mime)?;
        env.call_method(
            &values,
            &jname("put"),
            MethodSignature::from(&s_put_str),
            &[JValue::from(&k_mime), JValue::from(&v_mime)],
        )?;

        let k_rel = env.new_string("relative_path")?;
        let v_rel = env.new_string("Download/")?;
        env.call_method(
            &values,
            &jname("put"),
            MethodSignature::from(&s_put_str),
            &[JValue::from(&k_rel), JValue::from(&v_rel)],
        )?;

        let k_pending = env.new_string("is_pending")?;
        let one = env
            .call_static_method(
                &int_class,
                &jname("valueOf"),
                MethodSignature::from(&s_value_of),
                &[JValue::from(1 as jint)],
            )?
            .l()?;
        env.call_method(
            &values,
            &jname("put"),
            MethodSignature::from(&s_put_int),
            &[JValue::from(&k_pending), JValue::from(&one)],
        )?;

        // Uri collection = MediaStore.Downloads.EXTERNAL_CONTENT_URI;
        let dl_class = env.find_class(&jname("android/provider/MediaStore$Downloads"))?;
        let f_uri = RuntimeFieldSignature::from_str("Landroid/net/Uri;")?;
        let collection = env
            .get_static_field(
                &dl_class,
                &jname("EXTERNAL_CONTENT_URI"),
                FieldSignature::from(&f_uri),
            )?
            .l()?;

        // Uri uri = resolver.insert(collection, values);
        let s_insert = RuntimeMethodSignature::from_str(
            "(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;",
        )?;
        let uri = env
            .call_method(
                &resolver,
                &jname("insert"),
                MethodSignature::from(&s_insert),
                &[JValue::from(&collection), JValue::from(&values)],
            )?
            .l()?;
        if uri.is_null() {
            return Err(ExportJniError::Failed("MediaStore.insert returned null".into()));
        }

        let delete_pending = |env: &mut jni::Env| {
            if let Ok(s_del) = RuntimeMethodSignature::from_str(
                "(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I",
            ) {
                let null = JObject::null();
                let _ = env.call_method(
                    &resolver,
                    &jname("delete"),
                    MethodSignature::from(&s_del),
                    &[JValue::from(&uri), JValue::from(&null), JValue::from(&null)],
                );
                env.exception_clear();
            }
        };

        // OutputStream out = resolver.openOutputStream(uri);
        let s_open =
            RuntimeMethodSignature::from_str("(Landroid/net/Uri;)Ljava/io/OutputStream;")?;
        let stream = match env.call_method(
            &resolver,
            &jname("openOutputStream"),
            MethodSignature::from(&s_open),
            &[JValue::from(&uri)],
        ) {
            Ok(v) => v.l()?,
            Err(e) => {
                env.exception_clear();
                delete_pending(env);
                return Err(e.into());
            }
        };
        if stream.is_null() {
            delete_pending(env);
            return Err(ExportJniError::Failed("openOutputStream returned null".into()));
        }

        // Write bytes, flush, close; delete pending row on any write error.
        let write_result = (|| -> Result<(), jni::errors::Error> {
            let jbytes = env.byte_array_from_slice(bytes)?;
            let s_write = RuntimeMethodSignature::from_str("([B)V")?;
            env.call_method(
                &stream,
                &jname("write"),
                MethodSignature::from(&s_write),
                &[JValue::from(&jbytes)],
            )?;
            let s_void = RuntimeMethodSignature::from_str("()V")?;
            env.call_method(&stream, &jname("flush"), MethodSignature::from(&s_void), &[])?;
            Ok(())
        })();

        let s_close = RuntimeMethodSignature::from_str("()V")?;
        let close_res = env.call_method(
            &stream,
            &jname("close"),
            MethodSignature::from(&s_close),
            &[],
        );
        if write_result.is_err() || close_res.is_err() {
            env.exception_clear();
            delete_pending(env);
            return Err(ExportJniError::Failed("failed to write export stream".into()));
        }

        // Clear IS_PENDING so the file becomes visible in the public Downloads folder.
        let done = env.new_object(&cv_class, MethodSignature::from(&s_cv_init), &[])?;
        let zero = env
            .call_static_method(
                &int_class,
                &jname("valueOf"),
                MethodSignature::from(&s_value_of),
                &[JValue::from(0 as jint)],
            )?
            .l()?;
        env.call_method(
            &done,
            &jname("put"),
            MethodSignature::from(&s_put_int),
            &[JValue::from(&k_pending), JValue::from(&zero)],
        )?;
        let s_update = RuntimeMethodSignature::from_str(
            "(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I",
        )?;
        let null = JObject::null();
        env.call_method(
            &resolver,
            &jname("update"),
            MethodSignature::from(&s_update),
            &[
                JValue::from(&uri),
                JValue::from(&done),
                JValue::from(&null),
                JValue::from(&null),
            ],
        )?;

        // A second export of the same day gets a number from Android.
        let name = saved_name(env, &resolver, &uri).unwrap_or_else(|e| {
            env.exception_clear();
            tracing::warn!(error = %e, "name of the saved export unknown");
            filename.to_string()
        });
        Ok(PathBuf::from("Download").join(name))
    })
}

/// The name under which Android saved the file.
fn saved_name(
    env: &mut jni::Env,
    resolver: &JObject,
    uri: &JObject,
) -> Result<String, jni::errors::Error> {
    let null = JObject::null();
    let s_query = RuntimeMethodSignature::from_str(
        "(Landroid/net/Uri;[Ljava/lang/String;Landroid/os/Bundle;Landroid/os/CancellationSignal;)Landroid/database/Cursor;",
    )?;
    let cursor = env
        .call_method(
            resolver,
            &jname("query"),
            MethodSignature::from(&s_query),
            &[
                JValue::from(uri),
                JValue::from(&null),
                JValue::from(&null),
                JValue::from(&null),
            ],
        )?
        .l()?;
    let s_first = RuntimeMethodSignature::from_str("()Z")?;
    env.call_method(&cursor, &jname("moveToFirst"), MethodSignature::from(&s_first), &[])?;
    let column = env.new_string("_display_name")?;
    let s_column = RuntimeMethodSignature::from_str("(Ljava/lang/String;)I")?;
    let index = env
        .call_method(
            &cursor,
            &jname("getColumnIndexOrThrow"),
            MethodSignature::from(&s_column),
            &[JValue::from(&column)],
        )?
        .i()?;
    let s_string = RuntimeMethodSignature::from_str("(I)Ljava/lang/String;")?;
    let name = env
        .call_method(
            &cursor,
            &jname("getString"),
            MethodSignature::from(&s_string),
            &[JValue::from(index)],
        )?
        .l()?;
    let name = env.as_cast::<JString>(&name)?.try_to_string(env)?;
    let s_close = RuntimeMethodSignature::from_str("()V")?;
    env.call_method(&cursor, &jname("close"), MethodSignature::from(&s_close), &[])?;
    Ok(name)
}

/// Save `bytes` directly to the Android public `Downloads` folder via
/// `MediaStore.Downloads` (Android 10+ / API 29+). Never writes to the
/// app-private folder.
pub fn save_to_downloads(filename: &str, bytes: &[u8], mime: &str) -> Result<PathBuf, SharerError> {
    match std::panic::catch_unwind(|| save_to_downloads_inner(filename, bytes, mime)) {
        Ok(Ok(display_path)) => Ok(display_path),
        Ok(Err(ExportJniError::Unavailable)) => Err(SharerError::NotSupported),
        Ok(Err(ExportJniError::Failed(msg))) => {
            tracing::warn!(error = %msg, "android MediaStore export failed");
            Err(SharerError::Failed)
        }
        Err(_) => {
            tracing::warn!("android MediaStore export: runtime not initialized");
            Err(SharerError::NotSupported)
        }
    }
}
