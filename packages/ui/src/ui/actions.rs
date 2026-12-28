//! Shared data-transition actions: single source of truth for entering/exiting
//! demo mode, importing JSON bundles, deleting all data, and locking.
//!
//! Every transition consistently clears the floating toast (so no old Undo
//! note lingers in memory), closes any open log sheet, updates `Store` under
//! its lock, and reseeds the view signals.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use dioxus::prelude::*;

use menstrual_core::contact::Contact;
use menstrual_core::local_today;
use menstrual_core::purpose::{Aim, Purpose};
use menstrual_core::export::ExportBundle;
use menstrual_core::predictions::Typical;
use menstrual_core::pregnancy::Pause;
use menstrual_core::model::DayLog;

use crate::app::lock_and_clear;
use crate::calendar::reseed;
use crate::demo::{demo, Demo};
use crate::share::FileSharer;
use crate::store::{Store, StoreError};
use crate::sync::SyncHandle;
use crate::ui::shell::ToastState;

/// Pointer-equality Dioxus prop wrapper around `Arc<SyncHandle>`.
#[derive(Clone)]
pub struct SyncHandleWrapper(pub Arc<SyncHandle>);
impl PartialEq for SyncHandleWrapper {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Deref for SyncHandleWrapper {
    type Target = SyncHandle;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Pointer-equality Dioxus prop wrapper around `Arc<FileSharer>`.
#[derive(Clone)]
pub struct FileSharerWrapper(pub Arc<FileSharer>);
impl PartialEq for FileSharerWrapper {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Deref for FileSharerWrapper {
    type Target = FileSharer;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// What importing a file would do to the current log.
#[derive(Debug, Clone)]
pub struct ImportPreview {
    pub total: usize,
    pub fresh: usize,
    pub merged: Vec<DayLog>,
    pub typical: Typical,
    pub aim: Aim,
    pub pauses: Vec<Pause>,
    pub contacts: Vec<Contact>,
}

/// Compute the field-wise merge preview without touching the store.
pub(crate) fn preview_import(bundle: ExportBundle, existing_logs: &[DayLog]) -> ImportPreview {
    let total = bundle.days.len();
    let typical = bundle.typical.checked();
    let mut known: BTreeMap<NaiveDate, DayLog> = existing_logs
        .iter()
        .cloned()
        .map(|d| (d.date, d))
        .collect();
    let mut fresh = 0usize;
    let mut merged = Vec::with_capacity(total);
    for day in bundle.days {
        let combined = match known.remove(&day.date) {
            Some(existing) => existing.merge(&day),
            None => {
                fresh += 1;
                day
            }
        };
        known.insert(combined.date, combined.clone());
        merged.push(combined);
    }
    ImportPreview {
        total,
        fresh,
        merged,
        typical,
        aim: bundle.aim,
        pauses: bundle.pauses,
        contacts: bundle.contacts,
    }
}

/// Enter the in-memory demo dataset for `purpose`, also from another one:
/// clears toast, closes open log sheet, pauses sync, and reseeds the view.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enter_demo_action(
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    demo_mode: &mut Signal<bool>,
    toast: &mut Signal<Option<ToastState>>,
    sync: &SyncHandle,
    purpose: Purpose,
) -> Result<usize, StoreError> {
    let Demo { logs: data, aim } = demo(purpose, local_today());
    let count = data.len();
    let arc = (*store)();
    {
        let mut guard = arc.lock().unwrap();
        guard.enter_demo(&data, aim)?;
    }
    reseed(store, logs);
    selected.set(None);
    draft.set(None);
    toast.set(None);
    sync.set_paused(true);
    demo_mode.set(true);
    Ok(count)
}

/// Leave demo mode and return to the untouched real entries: clears toast,
/// closes open log sheet, resumes sync, and reseeds the view.
#[allow(clippy::too_many_arguments)]
pub(crate) fn exit_demo_action(
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    demo_mode: &mut Signal<bool>,
    toast: &mut Signal<Option<ToastState>>,
    sync: &SyncHandle,
) -> Result<(), StoreError> {
    let arc = (*store)();
    {
        let mut guard = arc.lock().unwrap();
        guard.exit_demo()?;
    }
    reseed(store, logs);
    selected.set(None);
    draft.set(None);
    toast.set(None);
    sync.set_paused(false);
    demo_mode.set(false);
    Ok(())
}

/// Transactional Delete All Data: wipes entries, device key, pairings, cache
/// reminder state and any passphrase lock, resets sync, clears toast and open
/// sheets, and resets `first_start_dismissed` so first-start can run again on
/// the freshly empty store.
#[allow(clippy::too_many_arguments)]
pub(crate) fn delete_all_action(
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    toast: &mut Signal<Option<ToastState>>,
    peers_version: &mut Signal<u64, SyncStorage>,
    first_start_dismissed: &mut Signal<bool>,
    sync: &SyncHandle,
) -> Result<(), DeleteAllError> {
    let arc = (*store)();
    let res = {
        let mut guard = arc.lock().map_err(|_| DeleteAllError::Failed)?;
        if guard.is_demo() {
            return Err(DeleteAllError::DemoBlocked);
        }
        guard.delete_all_data()
    };
    match res {
        Ok(()) => {
            selected.set(None);
            draft.set(None);
            toast.set(None);
            sync.reset_after_delete_all();
            {
                let mut pv = peers_version.write();
                *pv = pv.wrapping_add(1);
            }
            reseed(store, logs);
            first_start_dismissed.set(false);
            Ok(())
        }
        Err(e) => {
            tracing::error!(error = %e, "delete all data failed");
            Err(DeleteAllError::Failed)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteAllError {
    DemoBlocked,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportError {
    DemoBlocked,
    SaveFailed,
}

/// Merge an exported file into the store via `Store::import_days`
/// (advancing `data_generation` so pre-import Undo cannot write across it),
/// clear toast and open sheets, and reseed the view.
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_action(
    bundle: ExportBundle,
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    toast: &mut Signal<Option<ToastState>>,
) -> Result<(usize, usize), ImportError> {
    let preview = preview_import(bundle, &logs.read());
    let arc = (*store)();
    let res = {
        let mut guard = arc.lock().map_err(|_| ImportError::SaveFailed)?;
        if guard.is_demo() {
            return Err(ImportError::DemoBlocked);
        }
        // Lengths named on this device win over imported ones.
        let own = guard.typical();
        let typical = Typical {
            cycle_days: own.cycle_days.or(preview.typical.cycle_days),
            period_days: own.period_days.or(preview.typical.period_days),
        };
        // So does a purpose chosen here.
        let new_aim = guard.aim() == Aim::default() && preview.aim != Aim::default();
        guard
            .import_days(&preview.merged)
            .and_then(|()| if typical == own { Ok(()) } else { guard.set_typical(typical) })
            .and_then(|()| if new_aim { guard.set_aim(preview.aim) } else { Ok(()) })
            .and_then(|()| if preview.pauses.is_empty() { Ok(()) } else { guard.add_pauses(&preview.pauses) })
            .and_then(|()| {
                // And so do contacts that were changed here since the export.
                let own = guard.contacts();
                let new: Vec<_> = preview
                    .contacts
                    .into_iter()
                    .filter(|contact| own.iter().all(|c| c.id != contact.id))
                    .filter_map(|contact| contact.checked().ok())
                    .collect();
                if new.is_empty() { Ok(()) } else { guard.set_contacts(&new) }
            })
    };
    match res {
        Ok(()) => {
            selected.set(None);
            draft.set(None);
            toast.set(None);
            reseed(store, logs);
            Ok((preview.total, preview.fresh))
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to import day log");
            Err(ImportError::SaveFailed)
        }
    }
}

/// Lock the app immediately (when a passphrase lock exists) via the shared
/// `lock_and_clear` path, dropping logs, draft, selection, and toast.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lock_now_action(
    store: Signal<Arc<Mutex<Store>>>,
    logs: Signal<Vec<DayLog>, SyncStorage>,
    selected: Signal<Option<NaiveDate>>,
    draft: Signal<Option<DayLog>>,
    pending_draft: Signal<Option<DayLog>>,
    locked: Signal<bool>,
    demo_mode: Signal<bool>,
    toast: Signal<Option<ToastState>>,
    sync: &SyncHandle,
) -> bool {
    lock_and_clear(
        store,
        logs,
        selected,
        draft,
        pending_draft,
        locked,
        demo_mode,
        toast,
        sync,
    )
}

/// Open passphrase setup (exiting demo mode first if active) while clearing
/// any open sheet and toast.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_lock_setup_action(
    store: &Signal<Arc<Mutex<Store>>>,
    logs: &mut Signal<Vec<DayLog>, SyncStorage>,
    selected: &mut Signal<Option<NaiveDate>>,
    draft: &mut Signal<Option<DayLog>>,
    demo_mode: &mut Signal<bool>,
    toast: &mut Signal<Option<ToastState>>,
    locked: &mut Signal<bool>,
    sync: &SyncHandle,
) -> Result<(), StoreError> {
    if (*demo_mode)() {
        exit_demo_action(store, logs, selected, draft, demo_mode, toast, sync)?;
    } else {
        selected.set(None);
        draft.set(None);
        toast.set(None);
    }
    locked.set(true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use menstrual_core::model::Flow;

    #[test]
    fn preview_import_counts_total_and_fresh_days_and_merges_existing() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut existing = DayLog::new(d1, Utc::now().naive_utc());
        existing.notes = "local".into();

        let mut imp1 = DayLog::new(d1, Utc::now().naive_utc());
        imp1.bleeding = true;
        imp1.flow = Flow::Heavy;
        let mut imp2 = DayLog::new(d2, Utc::now().naive_utc());
        imp2.mood = "mood.good".into();

        let bundle = ExportBundle::new(vec![imp1, imp2], Typical { cycle_days: Some(31), period_days: Some(99) }, Aim::default(), Vec::new(), Vec::new());
        let preview = preview_import(bundle, &[existing]);
        assert_eq!(preview.total, 2);
        assert_eq!(preview.fresh, 1);
        assert_eq!(preview.merged.len(), 2);
        assert_eq!(preview.typical, Typical { cycle_days: Some(31), period_days: None });
        let m1 = preview.merged.iter().find(|d| d.date == d1).unwrap();
        assert!(m1.bleeding);
        assert_eq!(m1.notes, "local");
    }
}
