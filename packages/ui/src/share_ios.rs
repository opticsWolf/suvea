//! Export on iOS through Apple's share window (`UIActivityViewController`):
//! save to Files, AirDrop, mail and whatever else the user has.
//!
//! The export is not encrypted, so it lies in the app's own temporary folder
//! only while the window is open. `Store::open` removes what a crash left.

use std::sync::Mutex;

use block2::RcBlock;
use menstrual_core::traits::SharerError;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSError, NSString, NSURL};
use objc2_ui_kit::{
    UIActivityType, UIActivityViewController, UIPopoverArrowDirection, UIViewController,
};
use tokio::sync::oneshot;

fn open(path: &std::path::Path, done: oneshot::Sender<bool>) -> Option<()> {
    let mtm = MainThreadMarker::new()?;
    let top: Retained<UIViewController> = crate::qr_scan_ios::top_view_controller(mtm)?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
    let items: Retained<NSArray<AnyObject>> = NSArray::from_retained_slice(&[url.into()]);
    // SAFETY: a file URL is an allowed item.
    let window = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(
            UIActivityViewController::alloc(mtm),
            &items,
            None,
        )
    };
    let done = Mutex::new(Some(done));
    let block = RcBlock::new(
        move |_: *mut UIActivityType, completed: Bool, _: *mut NSArray, _: *mut NSError| {
            if let Some(done) = done.lock().ok().and_then(|mut d| d.take()) {
                let _ = done.send(completed.as_bool());
            }
        },
    );
    // SAFETY: the block has the documented signature and is copied by iOS.
    unsafe { window.setCompletionWithItemsHandler(RcBlock::as_ptr(&block)) };
    // Tablets show the window as a bubble and need to know where: in the middle.
    if let (Some(bubble), Some(view)) = (window.popoverPresentationController(), top.view()) {
        let size = view.bounds().size;
        bubble.setSourceView(Some(&view));
        bubble.setSourceRect(CGRect::new(
            CGPoint::new(size.width / 2.0, size.height / 2.0),
            CGSize::new(1.0, 1.0),
        ));
        bubble.setPermittedArrowDirections(UIPopoverArrowDirection::empty());
    }
    top.presentViewController_animated_completion(&window, true, None);
    Some(())
}

/// Offer the file for sharing. `false` when the user closed the window.
pub async fn share(filename: &str, bytes: &[u8]) -> Result<bool, SharerError> {
    let path = std::env::temp_dir().join(filename);
    std::fs::write(&path, bytes).map_err(|_| SharerError::Failed)?;
    let (sender, done) = oneshot::channel();
    let shared = match open(&path, sender) {
        Some(()) => Ok(done.await.unwrap_or(false)),
        None => Err(SharerError::Failed),
    };
    if let Err(e) = std::fs::remove_file(&path) {
        tracing::warn!(error = %e, "could not remove the shared export");
    }
    shared
}
