//! Android biometric key storage over JNI (`jni` 0.22 API), backed by
//! `dev.dioxus.main.BiometricHelper` in `android/MainActivity.kt`.
//!
//! Each biometric key is a non-exportable AES-256-GCM key in the Android
//! Keystore requiring strong biometric authentication (`AUTH_BIOMETRIC_STRONG`,
//! or `setUserAuthenticationValidityDurationSeconds(-1)` on API 28–29) on every
//! use via `BiometricPrompt.CryptoObject`, and invalidated when biometrics are
//! enrolled anew. Never falls back to weak biometrics or the phone PIN.
//!
//! Secret byte arrays are overwritten in Java and zeroized in Rust immediately
//! after use. Keys are never logged.

use jni::objects::{JByteArray, JClass, JObject, JValue};
use jni::signature::{FieldSignature, MethodSignature, RuntimeFieldSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::sys::jint;
use jni::{Env, JavaVM};
use menstrual_core::security::{
    mek_from_slice, with_mek_bytes, BiometricAvailability, BiometricError, BiometricKeyStore,
    BiometricKind, BiometricPromptText, Mek, MEK_LEN,
};
use zeroize::Zeroizing;

const HELPER_CLASS: &str = "dev.dioxus.main.BiometricHelper";

// Availability codes matching BiometricHelper.
const AVAIL_FINGERPRINT: jint = 1;
const AVAIL_FACE: jint = 2;
const AVAIL_GENERIC: jint = 3;
const NOT_ENROLLED_FINGERPRINT: jint = 11;
const NOT_ENROLLED_FACE: jint = 12;
const NOT_ENROLLED_GENERIC: jint = 13;

// Operation status codes matching BiometricHelper.
const STATUS_OK: jint = 0;
const STATUS_CANCELLED: jint = 1;
const STATUS_INVALIDATED: jint = 2;
const STATUS_KEY_MISSING: jint = 3;
const STATUS_LOCKOUT: jint = 4;
const STATUS_NOT_ENROLLED: jint = 5;
const STATUS_UNAVAILABLE: jint = 6;

type JniResult<T> = Result<T, jni::errors::Error>;

fn alias(id: &str) -> String {
    format!("suvea-bio-key-{id}")
}

/// [`with_app_class`] for `BiometricHelper`.
fn with_helper<T>(
    what: &str,
    f: impl FnOnce(&mut Env, &JObject, &JClass) -> JniResult<T>,
) -> Result<T, BiometricError> {
    with_app_class(HELPER_CLASS, what, f)
}

/// Run `f` attached to the JVM with the host `Activity` and one of our own
/// Kotlin classes, loaded through the app's own `ClassLoader` (needed on
/// background threads, where `FindClass` only sees framework classes).
pub(crate) fn with_app_class<T>(
    class: &str,
    what: &str,
    f: impl FnOnce(&mut Env, &JObject, &JClass) -> JniResult<T>,
) -> Result<T, BiometricError> {
    let run = std::panic::AssertUnwindSafe(|| {
        let ctx = ndk_context::android_context();
        // SAFETY: VM pointer comes from ndk-context, initialized by the host.
        let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        vm.attach_current_thread(|env| {
            // SAFETY: activity object comes from ndk-context, live in Dioxus apps.
            let activity = unsafe { JObject::from_raw(&*env, ctx.context() as jni::sys::jobject) };
            let s_loader = RuntimeMethodSignature::from_str("()Ljava/lang/ClassLoader;")?;
            let loader = env
                .call_method(
                    &activity,
                    &JNIString::new("getClassLoader"),
                    MethodSignature::from(&s_loader),
                    &[],
                )?
                .l()?;
            let name = env.new_string(class)?;
            let s_load =
                RuntimeMethodSignature::from_str("(Ljava/lang/String;)Ljava/lang/Class;")?;
            let helper_obj = env
                .call_method(
                    &loader,
                    &JNIString::new("loadClass"),
                    MethodSignature::from(&s_load),
                    &[JValue::from(&name)],
                )?
                .l()?;
            let helper = env.cast_local::<JClass>(helper_obj)?;
            f(env, &activity, &helper)
        })
    });
    match std::panic::catch_unwind(run) {
        Ok(Ok(val)) => Ok(val),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "{class}: {what} failed");
            Err(BiometricError::Failed)
        }
        Err(_) => {
            tracing::error!("{class}: runtime not initialized");
            Err(BiometricError::Unavailable)
        }
    }
}

/// Overwrite a Java byte array that held secret key material.
fn wipe_java_bytes(env: &mut Env, array: &JByteArray, len: usize) {
    let _ = array.set_region(env, 0, &vec![0i8; len]);
}

fn map_status(status: jint) -> BiometricError {
    match status {
        STATUS_CANCELLED => BiometricError::Cancelled,
        STATUS_INVALIDATED => BiometricError::Invalidated,
        STATUS_KEY_MISSING => BiometricError::KeyMissing,
        STATUS_LOCKOUT => BiometricError::Lockout,
        STATUS_NOT_ENROLLED => BiometricError::NotEnrolled,
        STATUS_UNAVAILABLE => BiometricError::Unavailable,
        _ => BiometricError::Failed,
    }
}

fn read_result_status(env: &mut Env, result: &JObject) -> JniResult<jint> {
    let f_int = RuntimeFieldSignature::from_str("I")?;
    env.get_field(result, &JNIString::new("status"), FieldSignature::from(&f_int))?
        .i()
}

fn read_result_data<'l>(env: &mut Env<'l>, result: &JObject) -> JniResult<JObject<'l>> {
    let f_bytes = RuntimeFieldSignature::from_str("[B")?;
    env.get_field(result, &JNIString::new("data"), FieldSignature::from(&f_bytes))?
        .l()
}

/// Android Keystore + `BiometricPrompt` implementation of [`BiometricKeyStore`].
pub struct AndroidBiometrics;

impl BiometricKeyStore for AndroidBiometrics {
    fn availability(&self) -> BiometricAvailability {
        let code = with_helper("availability", |env, activity, helper| {
            let sig = RuntimeMethodSignature::from_str("(Landroid/app/Activity;)I")?;
            env.call_static_method(
                helper,
                &JNIString::new("availability"),
                MethodSignature::from(&sig),
                &[JValue::from(activity)],
            )?
            .i()
        });
        match code {
            Ok(AVAIL_FINGERPRINT) => BiometricAvailability::Available(BiometricKind::Fingerprint),
            Ok(AVAIL_FACE) => BiometricAvailability::Available(BiometricKind::Face),
            Ok(AVAIL_GENERIC) => BiometricAvailability::Available(BiometricKind::Generic),
            Ok(NOT_ENROLLED_FINGERPRINT) => {
                BiometricAvailability::NotEnrolled(BiometricKind::Fingerprint)
            }
            Ok(NOT_ENROLLED_FACE) => BiometricAvailability::NotEnrolled(BiometricKind::Face),
            Ok(NOT_ENROLLED_GENERIC) => BiometricAvailability::NotEnrolled(BiometricKind::Generic),
            _ => BiometricAvailability::Unavailable,
        }
    }

    fn wrap(
        &self,
        id: &str,
        mek: &Mek,
        prompt: &BiometricPromptText,
    ) -> Result<Vec<u8>, BiometricError> {
        let key_alias = alias(id);
        let outcome = with_helper("wrap", |env, activity, helper| {
            let j_alias = env.new_string(&key_alias)?;
            let j_secret = with_mek_bytes(mek, |bytes| env.byte_array_from_slice(bytes))?;
            let j_title = env.new_string(&prompt.title)?;
            let j_sub = env.new_string(&prompt.subtitle)?;
            let j_cancel = env.new_string(&prompt.cancel)?;
            let sig = RuntimeMethodSignature::from_str(
                "(Landroid/app/Activity;Ljava/lang/String;[BLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ldev/dioxus/main/BiometricResult;",
            )?;
            let call = env.call_static_method(
                helper,
                &JNIString::new("wrap"),
                MethodSignature::from(&sig),
                &[
                    JValue::from(activity),
                    JValue::from(&j_alias),
                    JValue::from(&j_secret),
                    JValue::from(&j_title),
                    JValue::from(&j_sub),
                    JValue::from(&j_cancel),
                ],
            );
            // Defensive wipe in case Kotlin returned before its finally block.
            wipe_java_bytes(env, &j_secret, MEK_LEN);
            let result = call?.l()?;
            let status = read_result_status(env, &result)?;
            if status != STATUS_OK {
                return Ok(Err(map_status(status)));
            }
            let data = read_result_data(env, &result)?;
            if data.is_null() {
                return Ok(Err(BiometricError::Failed));
            }
            let arr = env.cast_local::<JByteArray>(data)?;
            let sealed = env.convert_byte_array(&arr)?;
            Ok(Ok(sealed))
        })?;
        outcome
    }

    fn unwrap(
        &self,
        id: &str,
        sealed: &[u8],
        prompt: &BiometricPromptText,
    ) -> Result<Mek, BiometricError> {
        let key_alias = alias(id);
        let outcome = with_helper("unwrap", |env, activity, helper| {
            let j_alias = env.new_string(&key_alias)?;
            let j_sealed = env.byte_array_from_slice(sealed)?;
            let j_title = env.new_string(&prompt.title)?;
            let j_sub = env.new_string(&prompt.subtitle)?;
            let j_cancel = env.new_string(&prompt.cancel)?;
            let sig = RuntimeMethodSignature::from_str(
                "(Landroid/app/Activity;Ljava/lang/String;[BLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ldev/dioxus/main/BiometricResult;",
            )?;
            let result = env
                .call_static_method(
                    helper,
                    &JNIString::new("unwrap"),
                    MethodSignature::from(&sig),
                    &[
                        JValue::from(activity),
                        JValue::from(&j_alias),
                        JValue::from(&j_sealed),
                        JValue::from(&j_title),
                        JValue::from(&j_sub),
                        JValue::from(&j_cancel),
                    ],
                )?
                .l()?;
            let status = read_result_status(env, &result)?;
            if status != STATUS_OK {
                return Ok(Err(map_status(status)));
            }
            let data = read_result_data(env, &result)?;
            if data.is_null() {
                return Ok(Err(BiometricError::Failed));
            }
            let arr = env.cast_local::<JByteArray>(data)?;
            let plain = Zeroizing::new(env.convert_byte_array(&arr)?);
            wipe_java_bytes(env, &arr, plain.len());
            let Ok(mek) = mek_from_slice(&plain) else {
                return Ok(Err(BiometricError::Failed));
            };
            Ok(Ok(mek))
        })?;
        outcome
    }

    fn delete(&self, id: &str) {
        let key_alias = alias(id);
        let _ = with_helper("delete", |env, _activity, helper| {
            let j_alias = env.new_string(&key_alias)?;
            let sig = RuntimeMethodSignature::from_str("(Ljava/lang/String;)V")?;
            env.call_static_method(
                helper,
                &JNIString::new("deleteKey"),
                MethodSignature::from(&sig),
                &[JValue::from(&j_alias)],
            )?
            .v()
        });
    }
}
