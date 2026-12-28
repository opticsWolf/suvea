//! Writes the pages of [`crate::report`] as a PDF, if wanted with a password.

use std::collections::BTreeMap;
use std::sync::Arc;

use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::Fill;
use krilla::text::{Font, Tag, TextDirection};
use krilla::Document;
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{EncryptionState, EncryptionVersion, Permissions};
use zeroize::Zeroizing;

use crate::report::{Mark, Page, BOLD, FONT, PAGE, REGULAR};

/// Fewest characters of a password for the PDF. The file leaves the device, so
/// anyone who has it can try passwords for as long as they like.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Something in making the file went wrong. Says nothing about its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfError(&'static str);

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "report PDF: {}", self.0)
    }
}

/// The PDF as bytes. With `password` it is encrypted with AES-256, and cannot be
/// opened without it.
pub fn write(pages: &[Page], title: &str, locale: &str, password: Option<&str>) -> Result<Vec<u8>, PdfError> {
    let pdf = draw(pages, title, locale)?;
    match password {
        Some(password) => encrypt(&pdf, password),
        None => Ok(pdf),
    }
}

fn draw(pages: &[Page], title: &str, locale: &str) -> Result<Vec<u8>, PdfError> {
    let font = |weight| {
        Font::new_variable(FONT.into(), 0, &[(Tag::new(b"wght"), weight)]).ok_or(PdfError("font"))
    };
    let (regular, bold) = (font(REGULAR)?, font(BOLD)?);
    let mut document = Document::new();
    // No name and no exact time: only what is on the paper anyway.
    document.set_metadata(Metadata::new().title(title.into()).creator("Süvea".into()).language(locale.into()));
    for marks in pages {
        let settings = PageSettings::from_wh(PAGE.0, PAGE.1).ok_or(PdfError("page"))?;
        let mut page = document.start_page_with(settings);
        let mut surface = page.surface();
        for mark in marks {
            let (Mark::Text { color: [r, g, b], .. } | Mark::Box { color: [r, g, b], .. }) = mark;
            surface.set_fill(Some(Fill {
                paint: rgb::Color::new(*r, *g, *b).into(),
                opacity: NormalizedF32::ONE,
                rule: Default::default(),
            }));
            match mark {
                Mark::Text { x, y, size, bold: is_bold, text, .. } => {
                    let font = if *is_bold { &bold } else { &regular };
                    let start = Point::from_xy(*x, *y);
                    surface.draw_text(start, font.clone(), *size, text, false, TextDirection::Auto);
                }
                Mark::Box { x, y, w, h, .. } => {
                    let mut path = PathBuilder::new();
                    path.push_rect(Rect::from_xywh(*x, *y, *w, *h).ok_or(PdfError("box"))?);
                    surface.draw_path(&path.finish().ok_or(PdfError("path"))?);
                }
            }
        }
        surface.finish();
        page.finish();
    }
    document.finish().map_err(|_| PdfError("draw"))
}

fn encrypt(pdf: &[u8], password: &str) -> Result<Vec<u8>, PdfError> {
    let mut document = lopdf::Document::load_mem(pdf).map_err(|_| PdfError("read back"))?;
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(menstrual_core::security::random_bytes());
    // Whoever may open it may do everything with it. The password for changing
    // these rights is random, as nobody needs it.
    let owner: Zeroizing<String> =
        Zeroizing::new(menstrual_core::security::random_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect());
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let version = EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key[..],
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner,
        user_password: password,
        permissions: Permissions::all(),
    };
    let state = EncryptionState::try_from(version).map_err(|_| PdfError("password"))?;
    document.encrypt(&state).map_err(|_| PdfError("encrypt"))?;
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).map_err(|_| PdfError("save"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{pages, tests::sample};
    use menstrual_core::purpose::Purpose;
    use menstrual_core::report::Span;

    fn pdf(password: Option<&str>) -> Vec<u8> {
        let report = sample(Purpose::Cycle, Span::Months(6));
        write(&pages(&report, "de", "Maxi Mustermensch"), "Probetitel", "de", password).unwrap()
    }

    #[test]
    fn every_language_gives_a_readable_file() {
        let report = sample(Purpose::Prevent, Span::Months(6));
        for locale in crate::i18n::LOCALES {
            let pages = pages(&report, locale, "");
            let pdf = write(&pages, "x", locale, None).unwrap();
            assert!(pdf.starts_with(b"%PDF-"));
            assert_eq!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len(), pages.len());
            assert!(pdf.len() < 200_000, "{locale}: {}", pdf.len());
            // For looking at them: SUVEA_REPORT_DIR=<folder> cargo test
            if let Ok(dir) = std::env::var("SUVEA_REPORT_DIR") {
                std::fs::write(std::path::Path::new(&dir).join(format!("report-{locale}.pdf")), &pdf).unwrap();
            }
        }
    }

    #[test]
    fn with_a_password_nothing_can_be_read_without_it() {
        let password = "blaue Tür 7 ß";
        let bytes = pdf(Some(password));
        let holds = |bytes: &[u8], text: &str| bytes.windows(text.len()).any(|part| part == text.as_bytes());
        assert!(holds(&pdf(None), "Probetitel"));
        assert!(!holds(&bytes, "Probetitel"));

        assert!(lopdf::Document::load_mem(&bytes).is_ok_and(|document| document.is_encrypted()));
        for wrong in ["blaue Tür 8 ß", "", "blaue"] {
            assert!(lopdf::Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password(wrong)).is_err(), "{wrong}");
        }
        let document = lopdf::Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password(password)).unwrap();
        assert!(!document.get_pages().is_empty());
        if let Ok(dir) = std::env::var("SUVEA_REPORT_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("report-password.pdf"), &bytes).unwrap();
        }
    }

    #[test]
    fn two_files_with_one_password_have_nothing_in_common() {
        let (a, b) = (pdf(Some("same password")), pdf(Some("same password")));
        assert_ne!(a, b);
    }
}
