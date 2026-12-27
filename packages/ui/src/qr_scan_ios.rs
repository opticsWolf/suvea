//! Camera QR scanning on iOS with Apple's own code recognition (AVFoundation).
//!
//! A view with the camera picture covers the app until a QR code is found or
//! the user stops. iOS recognises the code on the device and hands over only
//! its text: no picture is ever stored, sent or seen by our code.

// The newer ways to turn the picture need iOS 17.
#![allow(deprecated)]

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureMetadataOutput, AVCaptureMetadataOutputObjectsDelegate, AVCaptureOutput,
    AVCaptureSession, AVCaptureVideoOrientation, AVCaptureVideoPreviewLayer,
    AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo, AVMetadataMachineReadableCodeObject,
    AVMetadataObject, AVMetadataObjectTypeQRCode,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    UIApplication, UIButton, UIButtonType, UIColor, UIControlEvents, UIControlState, UIDevice,
    UIInterfaceOrientationMask, UIModalPresentationStyle, UIUserInterfaceIdiom, UIView,
    UIViewController,
};
use tokio::sync::oneshot;

/// How a scan ended.
pub enum ScanEnd {
    Found(String),
    Stopped,
    Denied,
    Unavailable,
}

const BUTTON_HEIGHT: f64 = 52.0;
const MARGIN: f64 = 24.0;

struct ScannerIvars {
    session: Retained<AVCaptureSession>,
    preview: Retained<AVCaptureVideoPreviewLayer>,
    frame: Retained<UIView>,
    button: Retained<UIButton>,
    end: RefCell<Option<oneshot::Sender<ScanEnd>>>,
}

define_class!(
    // SAFETY: `UIViewController` may be subclassed, and `Scanner` has no `Drop`.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ScannerIvars]
    struct Scanner;

    unsafe impl NSObjectProtocol for Scanner {}

    unsafe impl AVCaptureMetadataOutputObjectsDelegate for Scanner {
        #[unsafe(method(captureOutput:didOutputMetadataObjects:fromConnection:))]
        fn found(
            &self,
            _output: &AVCaptureOutput,
            objects: &NSArray<AVMetadataObject>,
            _connection: &AVCaptureConnection,
        ) {
            let text = objects.iter().find_map(|object| {
                let code = object.downcast::<AVMetadataMachineReadableCodeObject>().ok()?;
                // SAFETY: a plain getter.
                unsafe { code.stringValue() }
            });
            if let Some(text) = text {
                self.finish(ScanEnd::Found(text.to_string()), true);
            }
        }
    }

    impl Scanner {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: the overridden method has to call its original.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.lay_out();
        }

        #[unsafe(method(supportedInterfaceOrientations))]
        fn supported_interface_orientations(&self) -> UIInterfaceOrientationMask {
            if is_phone(self.mtm()) {
                UIInterfaceOrientationMask::Portrait
            } else {
                UIInterfaceOrientationMask::All
            }
        }

        #[unsafe(method(stopTapped))]
        fn stop_tapped(&self) {
            self.finish(ScanEnd::Stopped, true);
        }
    }
);

impl Scanner {
    fn new(mtm: MainThreadMarker, ivars: ScannerIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: the designated initializer without a nib.
        unsafe { msg_send![super(this), init] }
    }

    fn lay_out(&self) {
        let Some(view) = self.view() else { return };
        let ivars = self.ivars();
        let (bounds, safe) = (view.bounds(), view.safeAreaInsets());
        let CGSize { width, height } = bounds.size;
        ivars.preview.setFrame(bounds);
        let side = width.min(height) * 0.68;
        ivars.frame.setFrame(CGRect::new(
            CGPoint::new((width - side) / 2.0, (height - side) / 2.0),
            CGSize::new(side, side),
        ));
        let button_width = (width - 2.0 * MARGIN).min(360.0);
        ivars.button.setFrame(CGRect::new(
            CGPoint::new((width - button_width) / 2.0, height - safe.bottom - MARGIN - BUTTON_HEIGHT),
            CGSize::new(button_width, BUTTON_HEIGHT),
        ));
        // Tablets may turn: the picture has to turn along. Both enums use the
        // same numbers.
        let turned = view.window().and_then(|w| w.windowScene()).map(|s| s.interfaceOrientation().0);
        // SAFETY: only a supported orientation is set.
        unsafe {
            if let (Some(turned @ 1..=4), Some(connection)) = (turned, ivars.preview.connection()) {
                if connection.isVideoOrientationSupported() {
                    connection.setVideoOrientation(AVCaptureVideoOrientation(turned));
                }
            }
        }
    }

    /// Ends the scan once; what comes later is ignored.
    fn finish(&self, end: ScanEnd, animated: bool) {
        let Some(sender) = self.ivars().end.borrow_mut().take() else { return };
        CURRENT.with(|current| current.borrow_mut().take());
        // SAFETY: stopping a session is always allowed.
        unsafe { self.ivars().session.stopRunning() };
        self.dismissViewControllerAnimated_completion(animated, None);
        let _ = sender.send(end);
    }
}

thread_local! {
    /// The open camera view. Only the main thread ever sees one.
    static CURRENT: RefCell<Option<Retained<Scanner>>> = const { RefCell::new(None) };
}

/// Phones stay upright, tablets may turn.
pub(crate) fn is_phone(mtm: MainThreadMarker) -> bool {
    UIDevice::currentDevice(mtm).userInterfaceIdiom() == UIUserInterfaceIdiom::Phone
}

/// The view controller on top, which has to show the next one.
pub(crate) fn top_view_controller(mtm: MainThreadMarker) -> Option<Retained<UIViewController>> {
    let window = UIApplication::sharedApplication(mtm).keyWindow()?;
    let mut top = window.rootViewController()?;
    while let Some(next) = top.presentedViewController() {
        top = next;
    }
    Some(top)
}

/// Close the camera view, if one is open.
pub fn stop() {
    let scanner = CURRENT.with(|current| current.borrow().clone());
    if let Some(scanner) = scanner {
        scanner.finish(ScanEnd::Stopped, false);
    }
}

/// Tell the automatic lock about the system's question, which takes the app out
/// of the foreground (see `watch_page_activity`).
async fn announce_question(open: bool) {
    let script = format!(
        r#"window.__suveaPermissionPromptActive = {open};
window.dispatchEvent(new CustomEvent("suvea-permission-prompt", {{
  detail: {{ active: {open}, hidden: !!document.hidden }}
}}));
return true;"#
    );
    let _ = dioxus::document::eval(&script).await;
}

async fn camera_allowed() -> bool {
    // SAFETY: a constant of AVFoundation, set before the app starts.
    let Some(video) = (unsafe { AVMediaTypeVideo }) else { return false };
    // SAFETY: `video` is one of the two allowed media types.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => return true,
        AVAuthorizationStatus::NotDetermined => {}
        _ => return false,
    }
    announce_question(true).await;
    // The announcement has to arrive before the app leaves the foreground.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (sender, answer) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    let block = RcBlock::new(move |allowed: Bool| {
        if let Some(sender) = sender.lock().ok().and_then(|mut s| s.take()) {
            let _ = sender.send(allowed.as_bool());
        }
    });
    // SAFETY: the block may be called on any thread.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block) };
    let allowed = answer.await.unwrap_or(false);
    // iOS answers slightly before the app is back in the foreground.
    tokio::time::sleep(Duration::from_millis(500)).await;
    announce_question(false).await;
    allowed
}

/// Send-able only to start the camera, which Apple wants off the main thread.
struct StartOnly(Retained<AVCaptureSession>);
// SAFETY: Apple documents `startRunning` for a background queue, and nothing
// else is called through this handle.
unsafe impl Send for StartOnly {}

impl StartOnly {
    fn start(self) {
        // SAFETY: the session is fully set up.
        unsafe { self.0.startRunning() };
    }
}

fn open(stop_label: &str, end: oneshot::Sender<ScanEnd>) -> Option<()> {
    let mtm = MainThreadMarker::new()?;
    let top = top_view_controller(mtm)?;
    // SAFETY: plain AVFoundation setup on the main thread; every input and
    // output is added only when the session accepts it.
    let (session, output, preview) = unsafe {
        let device = AVCaptureDevice::defaultDeviceWithMediaType(AVMediaTypeVideo?)?;
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device).ok()?;
        let session = AVCaptureSession::new();
        if !session.canAddInput(&input) {
            return None;
        }
        session.addInput(&input);
        let output = AVCaptureMetadataOutput::new();
        if !session.canAddOutput(&output) {
            return None;
        }
        session.addOutput(&output);
        let preview = AVCaptureVideoPreviewLayer::layerWithSession(&session);
        if let Some(fill) = AVLayerVideoGravityResizeAspectFill {
            preview.setVideoGravity(fill);
        }
        (session, output, preview)
    };

    let frame = UIView::new(mtm);
    frame.layer().setBorderWidth(3.0);
    frame.layer().setCornerRadius(20.0);
    // SAFETY: a plain getter; the layer keeps the colour itself.
    let white = unsafe { UIColor::whiteColor().CGColor() };
    frame.layer().setBorderColor(Some(&white));
    frame.setUserInteractionEnabled(false);
    let button = UIButton::buttonWithType(UIButtonType::System, mtm);
    button.setTitle_forState(Some(&NSString::from_str(stop_label)), UIControlState::Normal);
    button.setTitleColor_forState(Some(&UIColor::blackColor()), UIControlState::Normal);
    button.setBackgroundColor(Some(&UIColor::whiteColor()));
    button.layer().setCornerRadius(BUTTON_HEIGHT / 2.0);

    let scanner = Scanner::new(mtm, ScannerIvars {
        session: session.clone(),
        preview: preview.clone(),
        frame: frame.clone(),
        button: button.clone(),
        end: RefCell::new(None),
    });
    let view = scanner.view()?;
    view.setBackgroundColor(Some(&UIColor::blackColor()));
    view.layer().addSublayer(&preview);
    view.addSubview(&frame);
    view.addSubview(&button);
    // SAFETY: `stopTapped` exists on the scanner and takes no argument; the
    // delegate is called on the main queue, where the scanner lives.
    unsafe {
        button.addTarget_action_forControlEvents(
            Some(&scanner),
            sel!(stopTapped),
            UIControlEvents::TouchUpInside,
        );
        output.setMetadataObjectsDelegate_queue(
            Some(ProtocolObject::from_ref(&*scanner)),
            Some(DispatchQueue::main()),
        );
        let qr = AVMetadataObjectTypeQRCode;
        if !output.availableMetadataObjectTypes().containsObject(qr) {
            return None;
        }
        output.setMetadataObjectTypes(Some(&NSArray::from_slice(&[qr])));
    }
    // The page below stays in place: covered fully, it would count as hidden,
    // which ends the pairing.
    scanner.setModalPresentationStyle(UIModalPresentationStyle::OverFullScreen);
    *scanner.ivars().end.borrow_mut() = Some(end);
    CURRENT.with(|current| *current.borrow_mut() = Some(scanner.clone()));
    top.presentViewController_animated_completion(&scanner, true, None);
    let start = StartOnly(session);
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
        DispatchQoS::UserInitiated,
    ))
    .exec_async(move || start.start());
    Some(())
}

/// Ask for the camera if needed and scan until a QR code is found or the user
/// stops. `stop_label` is the only text in the camera view.
pub async fn scan(stop_label: &str) -> ScanEnd {
    if !camera_allowed().await {
        return ScanEnd::Denied;
    }
    stop();
    let (sender, end) = oneshot::channel();
    if open(stop_label, sender).is_none() {
        return ScanEnd::Unavailable;
    }
    end.await.unwrap_or(ScanEnd::Stopped)
}
