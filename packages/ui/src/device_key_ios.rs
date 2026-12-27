//! Device key in the iOS keychain.
//!
//! The keychain keeps the secret itself, so the sealed form in the file is
//! empty and only names the item. `AfterFirstUnlockThisDeviceOnly`: readable
//! once the phone has been unlocked after a restart, never synced to iCloud
//! and never moved to another phone by a backup.

use menstrual_core::device_key::DeviceKeyStore;
use menstrual_core::security::SecurityError;
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password_options, PasswordOptions,
};
use zeroize::Zeroizing;

const SERVICE: &str = "dev.suvea.app.device-key";

/// The iOS keychain as a [`DeviceKeyStore`].
pub struct IosKeychain;

fn failed(what: &str, e: security_framework::base::Error) -> SecurityError {
    tracing::error!(code = e.code(), "ios keychain: {what} failed");
    SecurityError::Storage
}

impl DeviceKeyStore for IosKeychain {
    fn protect(&self, id: &str, secret: &[u8]) -> Result<Vec<u8>, SecurityError> {
        let access = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly),
            0,
        )
        .map_err(|e| failed("access control", e))?;
        let mut options = PasswordOptions::new_generic_password(SERVICE, id);
        options.set_access_control(access);
        set_generic_password_options(secret, options).map_err(|e| failed("protect", e))?;
        Ok(Vec::new())
    }

    fn recover(&self, id: &str, _sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityError> {
        get_generic_password(SERVICE, id)
            .map(Zeroizing::new)
            .map_err(|e| failed("recover", e))
    }

    fn delete(&self, id: &str) {
        let _ = delete_generic_password(SERVICE, id);
    }
}
