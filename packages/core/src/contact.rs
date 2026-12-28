//! Medical contacts: the practice, midwife or clinic the user wants at hand.
//!
//! They are as private as the entries, so they are stored and synced with them
//! (see [`crate::sync`]). The app never contacts anyone by itself.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContactKind {
    #[default]
    Practice,
    Midwife,
    Clinic,
}

impl ContactKind {
    pub const ALL: [ContactKind; 3] = [ContactKind::Practice, ContactKind::Midwife, ContactKind::Clinic];
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Tells contacts apart, also between devices. Never shown.
    pub id: String,
    #[serde(default)]
    pub kind: ContactKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phone: String,
}

/// What has to be corrected before a contact can be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactError {
    Name,
    Email,
    Phone,
}

impl Contact {
    /// An empty contact with an id of its own.
    pub fn new() -> Self {
        Self { id: format!("{:016x}", rand::random::<u64>()), ..Self::default() }
    }

    /// The contact without stray spaces, if it can be used as it is.
    pub fn checked(self) -> Result<Self, ContactError> {
        let contact = Self {
            name: self.name.trim().into(),
            email: self.email.trim().into(),
            phone: self.phone.trim().into(),
            ..self
        };
        if contact.name.is_empty() {
            Err(ContactError::Name)
        } else if !contact.email.is_empty() && !is_email(&contact.email) {
            Err(ContactError::Email)
        } else if !contact.phone.is_empty() && contact.dial().is_none() {
            Err(ContactError::Phone)
        } else {
            Ok(contact)
        }
    }

    /// The number as a phone dials it. `None` if there is none, or something in
    /// it that is no phone number.
    pub fn dial(&self) -> Option<String> {
        let mut number = String::new();
        for c in self.phone.trim().replace("(0)", "").chars() {
            match c {
                '0'..='9' => number.push(c),
                '+' if number.is_empty() => number.push(c),
                ' ' | '\u{a0}' | '-' | '\u{2013}' | '/' | '.' | '(' | ')' => {}
                _ => return None,
            }
        }
        let digits = number.trim_start_matches('+').len();
        (3..=15).contains(&digits).then_some(number)
    }
}

/// Only what is certainly no address is turned away.
fn is_email(text: &str) -> bool {
    let Some((name, host)) = text.rsplit_once('@') else { return false };
    let plain = |c: char| !c.is_whitespace() && !c.is_control() && !",;<>\"()?&".contains(c);
    !name.is_empty()
        && !name.contains('@')
        && host.contains('.')
        && host.split('.').all(|part| !part.is_empty())
        && text.chars().all(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(name: &str, email: &str, phone: &str) -> Contact {
        Contact { name: name.into(), email: email.into(), phone: phone.into(), ..Contact::new() }
    }

    #[test]
    fn a_name_is_enough() {
        let saved = contact("  Praxis Beispiel ", "", " ").checked().unwrap();
        assert_eq!((saved.name.as_str(), saved.phone.as_str()), ("Praxis Beispiel", ""));
        assert_eq!(contact(" ", "a@b.de", "030 1234").checked(), Err(ContactError::Name));
    }

    #[test]
    fn numbers_are_dialled_without_their_punctuation() {
        let dial = |phone| contact("x", "", phone).dial();
        assert_eq!(dial("+49 (0)30 / 123-45.6").as_deref(), Some("+4930123456"));
        assert_eq!(dial("030 123456").as_deref(), Some("030123456"));
        assert_eq!(dial("112").as_deref(), Some("112"));
        for bad in ["", "12", "call me", "030;123", "*31#030123", "12+34567", "1234567890123456"] {
            assert_eq!(dial(bad), None, "{bad}");
        }
        assert_eq!(contact("x", "", "abc").checked(), Err(ContactError::Phone));
    }

    #[test]
    fn addresses_cannot_carry_anything_else() {
        for good in ["praxis@beispiel.de", "a.b+c@mail.example.org", "praxis@müller.de"] {
            assert!(is_email(good), "{good}");
        }
        for bad in ["praxis", "@x.de", "a@b", "a@b.", "a@@b.de", "a b@c.de", "a@b.de?bcc=c@d.de", "a@b.de,c@d.de"] {
            assert!(!is_email(bad), "{bad}");
        }
    }

    #[test]
    fn ids_differ() {
        assert_ne!(Contact::new().id, Contact::new().id);
    }
}
