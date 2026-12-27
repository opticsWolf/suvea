//! iOS clipboard backend: `UIPasteboard` via objc2-ui-kit bindings.
//!
//! One call — `generalPasteboard` + `setString:` — no entitlement or
//! Info.plist entry needed for plain-text copy. Panic-free by construction;
//! a `catch_unwind` still guards the caller against ObjC runtime faults.

use objc2_foundation::NSString;
use objc2_ui_kit::UIPasteboard;

/// Copy text to the system clipboard.
pub fn copy(text: &str) -> Result<(), String> {
    if std::panic::catch_unwind(|| {
        // SAFETY: generalPasteboard never returns nil on iOS; the string is
        // a valid NSString alive for the call.
        unsafe {
            UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text)));
        }
    })
    .is_err()
    {
        return Err("runtime fault".to_string());
    }
    Ok(())
}
