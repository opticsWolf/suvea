//! Biometric key storage in the iOS keychain (`biometryCurrentSet` +
//! `WhenUnlockedThisDeviceOnly`) with `LocalAuthentication` (`LAContext`)
//! capability checks.
//!
//! The keychain stores the `MEK` itself under a unique per-enrollment account
//! id, so `keymeta.json` stores no key material (`sealed` is empty). Access is
//! strictly bound to `BIOMETRY_CURRENT_SET` (never `USER_PRESENCE` or
//! `DEVICE_PASSCODE`), so iOS never falls back to the device passcode and
//! automatically invalidates the item if Face ID or Touch ID enrollment
//! changes. `AccessibleWhenUnlockedThisDeviceOnly` keeps the item off iCloud
//! and prevents restoring it to another phone.
//!
//! Enabling biometrics writes the item and immediately reads it back, which
//! triggers one real Face ID / Touch ID prompt and verifies the stored key.

use menstrual_core::security::{
    mek_eq, mek_from_slice, with_mek_bytes, BiometricAvailability, BiometricError,
    BiometricKeyStore, BiometricKind, BiometricPromptText, Mek,
};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::NSError;
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::passwords::{
    delete_generic_password, generic_password, set_generic_password_options, AccessControlOptions,
    PasswordOptions,
};
use zeroize::Zeroizing;

#[link(name = "LocalAuthentication", kind = "framework")]
unsafe extern "C" {}

const SERVICE: &str = "dev.suvea.app.biometric-key";

// Apple Security.framework OSStatus codes.
const ERR_SEC_USER_CANCELED: i32 = -128;
const ERR_SEC_AUTH_FAILED: i32 = -25293;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

// Apple LocalAuthentication constants.
const LA_POLICY_BIOMETRICS: isize = 1; // LAPolicyDeviceOwnerAuthenticationWithBiometrics
const LA_BIOMETRY_TOUCH_ID: isize = 1;
const LA_BIOMETRY_FACE_ID: isize = 2;
const LA_ERROR_PASSCODE_NOT_SET: isize = -5;
const LA_ERROR_BIOMETRY_NOT_ENROLLED: isize = -7;
const LA_ERROR_BIOMETRY_LOCKOUT: isize = -8;

/// The iOS keychain + `LAContext` as a [`BiometricKeyStore`].
pub struct IosBiometrics;

fn map_kind(biometry_type: isize) -> BiometricKind {
    match biometry_type {
        LA_BIOMETRY_FACE_ID => BiometricKind::FaceId,
        LA_BIOMETRY_TOUCH_ID => BiometricKind::TouchId,
        _ => BiometricKind::Generic,
    }
}

fn map_keychain_error(what: &str, err: security_framework::base::Error) -> BiometricError {
    let code = err.code();
    match code {
        ERR_SEC_USER_CANCELED => BiometricError::Cancelled,
        // With `biometryCurrentSet`, iOS invalidates the item when Face ID or
        // Touch ID enrollment changes and reports `errSecItemNotFound`.
        ERR_SEC_ITEM_NOT_FOUND => BiometricError::Invalidated,
        ERR_SEC_AUTH_FAILED | ERR_SEC_INTERACTION_NOT_ALLOWED => BiometricError::Failed,
        _ => {
            tracing::error!(code, "ios biometrics: {what} failed");
            BiometricError::Failed
        }
    }
}

fn query_availability() -> BiometricAvailability {
    let Some(cls) = AnyClass::get(c"LAContext") else {
        return BiometricAvailability::Unavailable;
    };
    // SAFETY: `LAContext` is a standard LocalAuthentication class with a
    // zero-arg `+new`, `-canEvaluatePolicy:error:`, and `-biometryType`.
    unsafe {
        let ctx: Option<Retained<AnyObject>> = msg_send![cls, new];
        let Some(ctx) = ctx else {
            return BiometricAvailability::Unavailable;
        };
        let mut err_ptr: *mut NSError = std::ptr::null_mut();
        let can_eval: Bool = msg_send![
            &*ctx,
            canEvaluatePolicy: LA_POLICY_BIOMETRICS,
            error: &mut err_ptr
        ];
        let bio_type: isize = msg_send![&*ctx, biometryType];
        let kind = map_kind(bio_type);
        if can_eval.as_bool() {
            return BiometricAvailability::Available(kind);
        }
        if !err_ptr.is_null() {
            let code = (*err_ptr).code();
            if code == LA_ERROR_BIOMETRY_NOT_ENROLLED || code == LA_ERROR_PASSCODE_NOT_SET {
                return BiometricAvailability::NotEnrolled(kind);
            }
            if code == LA_ERROR_BIOMETRY_LOCKOUT {
                return BiometricAvailability::Available(kind);
            }
        }
        BiometricAvailability::Unavailable
    }
}

impl BiometricKeyStore for IosBiometrics {
    fn availability(&self) -> BiometricAvailability {
        std::panic::catch_unwind(query_availability).unwrap_or(BiometricAvailability::Unavailable)
    }

    fn wrap(
        &self,
        id: &str,
        mek: &Mek,
        prompt: &BiometricPromptText,
    ) -> Result<Vec<u8>, BiometricError> {
        let access = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
            AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
        )
        .map_err(|e| map_keychain_error("access control", e))?;
        let mut options = PasswordOptions::new_generic_password(SERVICE, id);
        options.set_access_control(access);
        with_mek_bytes(mek, |bytes| set_generic_password_options(bytes, options))
            .map_err(|e| map_keychain_error("wrap", e))?;

        // Reading the item back triggers one real Face ID / Touch ID prompt
        // and proves the stored key opens and matches `mek`. On cancel,
        // failure, or mismatch, delete the item immediately.
        match self.unwrap(id, &[], prompt) {
            Ok(read_back) if mek_eq(&read_back, mek) => Ok(Vec::new()),
            Ok(_) => {
                self.delete(id);
                Err(BiometricError::Failed)
            }
            Err(e) => {
                self.delete(id);
                Err(e)
            }
        }
    }

    fn unwrap(
        &self,
        id: &str,
        _sealed: &[u8],
        _prompt: &BiometricPromptText,
    ) -> Result<Mek, BiometricError> {
        let options = PasswordOptions::new_generic_password(SERVICE, id);
        let bytes = generic_password(options)
            .map(Zeroizing::new)
            .map_err(|e| map_keychain_error("unwrap", e))?;
        mek_from_slice(&bytes).map_err(|_| BiometricError::Failed)
    }

    fn delete(&self, id: &str) {
        let _ = delete_generic_password(SERVICE, id);
    }
}
