//! Modular prototype v3 user interface.

pub mod actions;
pub mod art;
pub mod biometric_switch;
pub mod busy;
pub mod calendar;
pub mod contacts;
pub mod date_picker;
pub mod first_start;
pub mod fonts;
pub mod icons;
pub mod insights;
pub mod learn;
pub mod log_sheet;
pub mod pregnancy;
pub mod prevent;
pub mod purpose;
pub mod report;
pub mod settings;
pub mod shell;
pub mod strength;
pub mod symptoms;
pub mod text_field;
pub mod time_picker;
pub mod today;
pub mod typical;

/// Full unified stylesheet (`packages/ui/assets/style.css`).
pub const APP_CSS: &str = include_str!("../../assets/style.css");
