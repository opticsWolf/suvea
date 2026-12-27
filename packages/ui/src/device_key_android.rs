//! Device key in the Android Keystore over JNI (`jni` 0.22 API).
//!
//! Each key is a non-exportable AES-256-GCM key: Android encrypts and decrypts
//! for us, and nobody can read the key itself, not even this app. It needs no
//! screen lock and no user action, so the app opens as before.
//!
//! The key is deliberately not requested in StrongBox: some phones have a slow
//! or unreliable one, and losing this key means losing the entries. Android
//! uses the regular hardware-backed storage (TEE) where the phone has one.
//!
//! Sealed form: `IV (12 bytes) ‖ ciphertext + tag`. The Keystore picks the IV.

use jni::objects::{JByteArray, JObject, JString, JValue};
use jni::signature::{MethodSignature, RuntimeMethodSignature};
use jni::strings::JNIString;
use jni::sys::jint;
use jni::{Env, JavaVM};
use menstrual_core::device_key::DeviceKeyStore;
use menstrual_core::security::SecurityError;
use zeroize::Zeroizing;

const PROVIDER: &str = "AndroidKeyStore";
const TRANSFORMATION: &str = "AES/GCM/NoPadding";
const IV_LEN: usize = 12;
const TAG_BITS: jint = 128;
/// `KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT`.
const PURPOSE_ENCRYPT_DECRYPT: jint = 1 | 2;
/// `Cipher.ENCRYPT_MODE` / `Cipher.DECRYPT_MODE`.
const ENCRYPT_MODE: jint = 1;
const DECRYPT_MODE: jint = 2;

type JniResult<T> = Result<T, jni::errors::Error>;

fn alias(id: &str) -> String {
    format!("suvea-device-key-{id}")
}

/// Run `f` attached to the Java VM. Java exceptions are caught by `jni` and
/// come back as errors; a missing runtime panics and is caught here.
fn with_env<T>(what: &str, f: impl FnOnce(&mut Env) -> JniResult<T>) -> Result<T, SecurityError> {
    let run = std::panic::AssertUnwindSafe(|| {
        let ctx = ndk_context::android_context();
        // SAFETY: VM pointer comes from ndk-context, initialized by the host.
        let vm: JavaVM = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        vm.attach_current_thread(f)
    });
    match std::panic::catch_unwind(run) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "android keystore: {what} failed");
            Err(SecurityError::Storage)
        }
        Err(_) => {
            tracing::error!("android keystore: runtime not initialized");
            Err(SecurityError::Storage)
        }
    }
}

fn call<'l>(
    env: &mut Env<'l>,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> JniResult<JObject<'l>> {
    let sig = RuntimeMethodSignature::from_str(sig)?;
    env.call_method(obj, &JNIString::new(name), MethodSignature::from(&sig), args)?
        .l()
}

fn call_void(env: &mut Env, obj: &JObject, name: &str, sig: &str, args: &[JValue]) -> JniResult<()> {
    let sig = RuntimeMethodSignature::from_str(sig)?;
    env.call_method(obj, &JNIString::new(name), MethodSignature::from(&sig), args)?
        .v()
}

fn call_static<'l>(
    env: &mut Env<'l>,
    class: &str,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> JniResult<JObject<'l>> {
    let class = env.find_class(&JNIString::new(class))?;
    let sig = RuntimeMethodSignature::from_str(sig)?;
    env.call_static_method(&class, &JNIString::new(name), MethodSignature::from(&sig), args)?
        .l()
}

fn new_object<'l>(
    env: &mut Env<'l>,
    class: &str,
    sig: &str,
    args: &[JValue],
) -> JniResult<JObject<'l>> {
    let class = env.find_class(&JNIString::new(class))?;
    let sig = RuntimeMethodSignature::from_str(sig)?;
    env.new_object(&class, MethodSignature::from(&sig), args)
}

/// `new String[]{ value }`
fn string_array<'l>(env: &mut Env<'l>, value: &str) -> JniResult<JObject<'l>> {
    let value = env.new_string(value)?;
    Ok(env.new_object_type_array::<JString>(1, &value)?.into())
}

/// `KeyStore.getInstance("AndroidKeyStore")`, loaded.
fn keystore<'l>(env: &mut Env<'l>) -> JniResult<JObject<'l>> {
    let provider = env.new_string(PROVIDER)?;
    let store = call_static(
        env,
        "java/security/KeyStore",
        "getInstance",
        "(Ljava/lang/String;)Ljava/security/KeyStore;",
        &[JValue::from(&provider)],
    )?;
    let null = JObject::null();
    call_void(
        env,
        &store,
        "load",
        "(Ljava/security/KeyStore$LoadStoreParameter;)V",
        &[JValue::from(&null)],
    )?;
    Ok(store)
}

fn generate_key<'l>(env: &mut Env<'l>, alias: &str) -> JniResult<JObject<'l>> {
    const BUILDER: &str = "android/security/keystore/KeyGenParameterSpec$Builder";
    let alias = env.new_string(alias)?;
    let builder = new_object(
        env,
        BUILDER,
        "(Ljava/lang/String;I)V",
        &[
            JValue::from(&alias),
            JValue::from(PURPOSE_ENCRYPT_DECRYPT),
        ],
    )?;
    let modes = string_array(env, "GCM")?;
    call(
        env,
        &builder,
        "setBlockModes",
        "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::from(&modes)],
    )?;
    let paddings = string_array(env, "NoPadding")?;
    call(
        env,
        &builder,
        "setEncryptionPaddings",
        "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::from(&paddings)],
    )?;
    call(
        env,
        &builder,
        "setKeySize",
        "(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::from(256 as jint)],
    )?;
    let spec = call(
        env,
        &builder,
        "build",
        "()Landroid/security/keystore/KeyGenParameterSpec;",
        &[],
    )?;

    let algorithm = env.new_string("AES")?;
    let provider = env.new_string(PROVIDER)?;
    let generator = call_static(
        env,
        "javax/crypto/KeyGenerator",
        "getInstance",
        "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
        &[JValue::from(&algorithm), JValue::from(&provider)],
    )?;
    call_void(
        env,
        &generator,
        "init",
        "(Ljava/security/spec/AlgorithmParameterSpec;)V",
        &[JValue::from(&spec)],
    )?;
    call(
        env,
        &generator,
        "generateKey",
        "()Ljavax/crypto/SecretKey;",
        &[],
    )
}

fn cipher<'l>(env: &mut Env<'l>) -> JniResult<JObject<'l>> {
    let transformation = env.new_string(TRANSFORMATION)?;
    call_static(
        env,
        "javax/crypto/Cipher",
        "getInstance",
        "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
        &[JValue::from(&transformation)],
    )
}

/// Overwrite a Java array that held a secret. The garbage collector would
/// otherwise leave it in memory for an unknown time.
fn wipe(env: &mut Env, array: &JByteArray, len: usize) {
    let _ = array.set_region(env, 0, &vec![0i8; len]);
}

/// The Android Keystore as a [`DeviceKeyStore`].
pub struct AndroidKeystore;

impl DeviceKeyStore for AndroidKeystore {
    fn protect(&self, id: &str, secret: &[u8]) -> Result<Vec<u8>, SecurityError> {
        let sealed = with_env("protect", |env| {
            let key = generate_key(env, &alias(id))?;
            let cipher = cipher(env)?;
            call_void(
                env,
                &cipher,
                "init",
                "(ILjava/security/Key;)V",
                &[JValue::from(ENCRYPT_MODE), JValue::from(&key)],
            )?;
            let iv = call(env, &cipher, "getIV", "()[B", &[])?;
            let iv = env.cast_local::<JByteArray>(iv)?;
            let mut sealed = env.convert_byte_array(&iv)?;

            let input = env.byte_array_from_slice(secret)?;
            let output = call(env, &cipher, "doFinal", "([B)[B", &[JValue::from(&input)]);
            wipe(env, &input, secret.len());
            let output = env.cast_local::<JByteArray>(output?)?;
            let iv_len = sealed.len();
            sealed.extend(env.convert_byte_array(&output)?);
            Ok((iv_len, sealed))
        });
        match sealed {
            Ok((IV_LEN, sealed)) => Ok(sealed),
            other => {
                self.delete(id);
                Err(other.err().unwrap_or(SecurityError::Storage))
            }
        }
    }

    fn recover(&self, id: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError> {
        if sealed.len() <= IV_LEN {
            return Err(SecurityError::Storage);
        }
        let (iv, ciphertext) = sealed.split_at(IV_LEN);
        let secret = with_env("recover", |env| {
            let store = keystore(env)?;
            let name = env.new_string(alias(id))?;
            let null = JObject::null();
            let key = call(
                env,
                &store,
                "getKey",
                "(Ljava/lang/String;[C)Ljava/security/Key;",
                &[JValue::from(&name), JValue::from(&null)],
            )?;
            if key.is_null() {
                return Ok(None);
            }
            let iv = env.byte_array_from_slice(iv)?;
            let spec = new_object(
                env,
                "javax/crypto/spec/GCMParameterSpec",
                "(I[B)V",
                &[JValue::from(TAG_BITS), JValue::from(&iv)],
            )?;
            let cipher = cipher(env)?;
            call_void(
                env,
                &cipher,
                "init",
                "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
                &[
                    JValue::from(DECRYPT_MODE),
                    JValue::from(&key),
                    JValue::from(&spec),
                ],
            )?;
            let input = env.byte_array_from_slice(ciphertext)?;
            let output = call(env, &cipher, "doFinal", "([B)[B", &[JValue::from(&input)])?;
            let output = env.cast_local::<JByteArray>(output)?;
            let secret = Zeroizing::new(env.convert_byte_array(&output)?);
            wipe(env, &output, secret.len());
            Ok(Some(secret))
        })?;
        secret.ok_or_else(|| {
            tracing::error!("android keystore: the key for the entries is missing");
            SecurityError::Storage
        })
    }

    fn delete(&self, id: &str) {
        let _ = with_env("delete", |env| {
            let store = keystore(env)?;
            let name = env.new_string(alias(id))?;
            call_void(
                env,
                &store,
                "deleteEntry",
                "(Ljava/lang/String;)V",
                &[JValue::from(&name)],
            )
        });
    }
}
