//! Export on iOS through Apple's share window (`UIActivityViewController`):
//! save to Files, AirDrop, mail and whatever else the user has. Also Apple's
//! mail window and links that open other apps, for the doctor's report.
//!
//! The export is not encrypted, so it lies in the app's own temporary folder
//! only while the window is open. `Store::open` removes what a crash left.

use std::sync::Mutex;

use block2::RcBlock;
use menstrual_core::traits::SharerError;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSString, NSURL};
use objc2_message_ui::{
    MFMailComposeResult, MFMailComposeViewController, MFMailComposeViewControllerDelegate,
};
use objc2_ui_kit::{
    UIActivityType, UIActivityViewController, UIApplication, UIPopoverArrowDirection,
    UIViewController,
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

define_class!(
    // SAFETY: `NSObject` may be subclassed, and `MailEnd` has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct MailEnd;

    unsafe impl NSObjectProtocol for MailEnd {}

    unsafe impl MFMailComposeViewControllerDelegate for MailEnd {
        // Apple's mail window does not close by itself.
        #[unsafe(method(mailComposeController:didFinishWithResult:error:))]
        fn finished(
            &self,
            window: &MFMailComposeViewController,
            _result: MFMailComposeResult,
            _error: Option<&NSError>,
        ) {
            window.dismissViewControllerAnimated_completion(true, None);
        }
    }
);

thread_local! {
    /// The window only holds its delegate weakly.
    static MAIL_END: std::cell::RefCell<Option<Retained<MailEnd>>> =
        const { std::cell::RefCell::new(None) };
}

/// Open Apple's mail window with the PDF attached. `false` if its mail app has
/// no account.
pub fn mail(filename: &str, pdf: &[u8], to: &str, subject: &str, body: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    // SAFETY: plain calls on the main thread with valid objects.
    unsafe {
        if !MFMailComposeViewController::canSendMail(mtm) {
            return false;
        }
        let Some(top) = crate::qr_scan_ios::top_view_controller(mtm) else { return false };
        let end: Retained<MailEnd> = msg_send![MailEnd::alloc(mtm), init];
        let window = MFMailComposeViewController::new(mtm);
        window.setMailComposeDelegate(Some(ProtocolObject::from_ref(&*end)));
        let to = NSArray::from_retained_slice(&[NSString::from_str(to)]);
        window.setToRecipients(Some(&to));
        window.setSubject(&NSString::from_str(subject));
        window.setMessageBody_isHTML(&NSString::from_str(body), false);
        window.addAttachmentData_mimeType_fileName(
            &NSData::with_bytes(pdf),
            &NSString::from_str("application/pdf"),
            &NSString::from_str(filename),
        );
        MAIL_END.with(|kept| *kept.borrow_mut() = Some(end));
        top.presentViewController_animated_completion(&window, true, None);
    }
    true
}

/// Open a link in the app it belongs to, for example `tel:`.
pub fn open_url(url: &str) -> Option<()> {
    let mtm = MainThreadMarker::new()?;
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    // SAFETY: no options and no completion block.
    unsafe {
        UIApplication::sharedApplication(mtm).openURL_options_completionHandler(
            &url,
            &NSDictionary::new(),
            None,
        );
    }
    Some(())
}
