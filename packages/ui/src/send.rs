//! Passing on the doctor's report and calling a medical contact. Süvea never
//! sends or calls by itself: it opens the mail program, the share window or the
//! phone, and the user decides there.
//!
//! | | save | share | email | call |
//! |---|---|---|---|---|
//! | computer | Downloads | no | mail program, the user attaches the file | `tel:` |
//! | Android | Downloads | share window | mail app with the file | phone app |
//! | iPhone | in the share window | share window | mail window with the file | phone app |

use menstrual_core::traits::SharerError;

/// Phones and tablets have a share window, computers do not.
pub const CAN_SHARE: bool = cfg!(any(target_os = "android", target_os = "ios"));
/// Apple's share window also saves the file, a second button would open the same.
pub const CAN_SAVE: bool = cfg!(not(target_os = "ios"));

/// What happened to the report.
#[derive(Debug, Clone, PartialEq, Eq)]
// No system has all three.
#[allow(dead_code)]
pub enum Sent {
    /// In the Downloads folder, under this name.
    Saved(String),
    /// The mail program is open, but the user has to attach the file.
    AttachYourself,
    /// Another app has it now, or the user closed the window.
    HandedOver,
}

fn filename() -> String {
    format!("{}{}.pdf", crate::share::REPORT_FILE_PREFIX, chrono::Local::now().format("%Y-%m-%d"))
}

#[cfg(target_os = "android")]
mod system {
    use super::*;
    use crate::biometric_android::with_app_class;
    use jni::objects::JValue;
    use jni::signature::{MethodSignature, RuntimeMethodSignature};
    use jni::strings::JNIString;

    /// `dev.dioxus.main.Passing` in `android/MainActivity.kt`.
    const CLASS: &str = "dev.dioxus.main.Passing";

    pub async fn save(pdf: &[u8]) -> Result<Sent, SharerError> {
        let path = crate::export_android::save_to_downloads(&filename(), pdf, "application/pdf")?;
        Ok(Sent::Saved(name_of(&path)))
    }

    pub async fn share(pdf: &[u8]) -> Result<Sent, SharerError> {
        pass_on(pdf, "", "", "")
    }

    pub async fn email(pdf: &[u8], to: &str, subject: &str, body: &str) -> Result<Sent, SharerError> {
        pass_on(pdf, to, subject, body)
    }

    /// Without an address the user picks the app.
    fn pass_on(pdf: &[u8], to: &str, subject: &str, body: &str) -> Result<Sent, SharerError> {
        let done = with_app_class(CLASS, "send", |env, activity, class| {
            let pdf = env.byte_array_from_slice(pdf)?;
            let name = env.new_string(filename())?;
            let to = env.new_string(to)?;
            let subject = env.new_string(subject)?;
            let body = env.new_string(body)?;
            let sig = RuntimeMethodSignature::from_str(
                "(Landroid/app/Activity;[BLjava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
            )?;
            env.call_static_method(
                class,
                &JNIString::new("send"),
                MethodSignature::from(&sig),
                &[
                    JValue::from(activity),
                    JValue::from(&pdf),
                    JValue::from(&name),
                    JValue::from(&to),
                    JValue::from(&subject),
                    JValue::from(&body),
                ],
            )?
            .z()
        });
        if done.unwrap_or(false) { Ok(Sent::HandedOver) } else { Err(SharerError::Failed) }
    }

    pub fn call(number: &str) -> Result<(), SharerError> {
        let done = with_app_class(CLASS, "dial", |env, activity, class| {
            let number = env.new_string(number)?;
            let sig =
                RuntimeMethodSignature::from_str("(Landroid/app/Activity;Ljava/lang/String;)Z")?;
            env.call_static_method(
                class,
                &JNIString::new("dial"),
                MethodSignature::from(&sig),
                &[JValue::from(activity), JValue::from(&number)],
            )?
            .z()
        });
        if done.unwrap_or(false) { Ok(()) } else { Err(SharerError::Failed) }
    }
}

#[cfg(target_os = "ios")]
mod system {
    use super::*;

    pub async fn save(pdf: &[u8]) -> Result<Sent, SharerError> {
        share(pdf).await
    }

    pub async fn share(pdf: &[u8]) -> Result<Sent, SharerError> {
        crate::share_ios::share(&filename(), pdf).await.map(|_| Sent::HandedOver)
    }

    /// Without an account in Apple's mail app, the share window offers the others.
    pub async fn email(pdf: &[u8], to: &str, subject: &str, body: &str) -> Result<Sent, SharerError> {
        if crate::share_ios::mail(&filename(), pdf, to, subject, body) {
            return Ok(Sent::HandedOver);
        }
        share(pdf).await
    }

    pub fn call(number: &str) -> Result<(), SharerError> {
        crate::share_ios::open_url(&format!("tel:{number}")).ok_or(SharerError::Failed)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod system {
    use super::*;
    use crate::share::{downloads_dir, open_default, write_new};

    pub async fn save(pdf: &[u8]) -> Result<Sent, SharerError> {
        let path = write_new(&downloads_dir(), &filename(), pdf)?;
        if let Err(e) = open_default(path.as_os_str()) {
            tracing::warn!(error = %e, "report written but could not open it");
        }
        Ok(Sent::Saved(name_of(&path)))
    }

    pub async fn share(pdf: &[u8]) -> Result<Sent, SharerError> {
        save(pdf).await
    }

    /// No system lets a program attach a file to a mail through an address.
    pub async fn email(pdf: &[u8], to: &str, subject: &str, body: &str) -> Result<Sent, SharerError> {
        let path = write_new(&downloads_dir(), &filename(), pdf)?;
        match open_default(mailto(to, subject, body).as_ref()) {
            Ok(()) => Ok(Sent::AttachYourself),
            Err(e) => {
                tracing::warn!(error = %e, "no mail program");
                Ok(Sent::Saved(name_of(&path)))
            }
        }
    }

    pub fn call(number: &str) -> Result<(), SharerError> {
        open_default(format!("tel:{number}").as_ref()).map_err(|_| SharerError::Failed)
    }
}

pub use system::{call, email, save, share};

#[cfg(not(target_os = "ios"))]
fn name_of(path: &std::path::Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A link that opens a new mail. Everything but plain letters is written as
/// `%…`, so that no address can add fields of its own.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn mailto(to: &str, subject: &str, body: &str) -> String {
    let encoded = |text: &str| -> String {
        text.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'@' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!("mailto:{}?subject={}&body={}", encoded(to), encoded(subject), encoded(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_cannot_add_fields() {
        assert_eq!(
            mailto("a+b@praxis.de?bcc=x@y.z", "Für Dich", "1 & 2"),
            "mailto:a%2Bb@praxis.de%3Fbcc%3Dx@y.z?subject=F%C3%BCr%20Dich&body=1%20%26%202"
        );
    }

    #[test]
    fn the_file_is_cleaned_up_like_an_export() {
        let name = filename();
        assert!(name.starts_with(crate::share::REPORT_FILE_PREFIX) && name.ends_with(".pdf"));
    }
}
