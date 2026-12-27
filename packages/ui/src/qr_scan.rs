//! Camera QR scanning for the pairing code on phones. This is the Android way;
//! on iOS [`crate::qr_scan_ios`] does the same with Apple's own scanner.
//!
//! The WebView on Android runs the page in a secure HTTPS-scheme context and
//! wry requests the `CAMERA` runtime permission, so `getUserMedia` works
//! there. Desktop Windows maps custom protocols to `http://dioxus.…` (not a
//! secure context) and has no contained camera pipeline; [`scan_available`] is
//! therefore `false` there and the Scan button stays hidden — typing the code
//! always works.
//!
//! No network assets are used. The camera starts only when the user taps Scan;
//! a live preview renders inside `#suvea-scan-preview` with its natural aspect
//! ratio and an aiming guide, and frames scaled to [`TARGET_LONG_SIDE`] px on
//! the longer side are converted to grayscale and decoded in memory by `rqrr`;
//! nothing is stored or logged. The stream, tracks, interval timers and
//! `document`/`window` listeners are all removed when Rust calls [`stop_scan`],
//! when the page becomes hidden (not during the OS permission prompt), or when
//! the view unmounts.

#![cfg_attr(target_os = "ios", allow(dead_code))]

use base64::Engine as _;
use serde::Deserialize;

/// Target pixel size for the longer side of captured camera frames (480–640 px
/// gives crisp QR modules while keeping portrait/landscape aspect ratios intact).
#[cfg(test)]
pub const TARGET_LONG_SIDE: usize = 560;

/// DOM id of the live camera preview container rendered in the Devices panel.
pub const PREVIEW_CONTAINER_ID: &str = "suvea-scan-preview";

/// Whether the scan button can be offered in this build/platform.
pub fn scan_available() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Compute aspect-ratio-preserving grayscale capture dimensions targeting
/// [`TARGET_LONG_SIDE`] pixels on the longer side (without upscaling smaller
/// frames). Mirrors the scaling formula in [`SCAN_JS`].
#[cfg(test)]
pub fn capture_dimensions(video_w: usize, video_h: usize) -> Option<(usize, usize)> {
    if video_w == 0 || video_h == 0 {
        return None;
    }
    let long = video_w.max(video_h);
    if long <= TARGET_LONG_SIDE {
        return Some((video_w, video_h));
    }
    let w = ((video_w as u64 * TARGET_LONG_SIDE as u64 + (long as u64 / 2)) / long as u64).max(1)
        as usize;
    let h = ((video_h as u64 * TARGET_LONG_SIDE as u64 + (long as u64 / 2)) / long as u64).max(1)
        as usize;
    Some((w, h))
}

/// Messages the scanner script sends to Rust.
#[derive(Debug, Deserialize)]
#[serde(tag = "t")]
pub enum ScanMsg {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "frame")]
    Frame { w: usize, h: usize, data: String },
    #[serde(rename = "error")]
    Error { key: String },
    #[serde(rename = "stopped")]
    Stopped,
}

/// Stop any running scanner script and release the camera stream, tracks and
/// event listeners.
pub fn stop_scan() {
    #[cfg(target_os = "ios")]
    crate::qr_scan_ios::stop();
    #[cfg(not(target_os = "ios"))]
    let _ = dioxus::document::eval(
        "(function(){try{if(window.__suveaScanStop)window.__suveaScanStop();}catch(e){}})()",
    );
}

/// Decode one grayscale frame (base64 raw bytes, row-major `w*h`) and return
/// the first QR payload found.
pub fn decode_frame(w: usize, h: usize, data_b64: &str) -> Result<Option<String>, ()> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return Err(());
    }
    let expected = w.checked_mul(h).ok_or(())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_b64.as_bytes())
        .map_err(|_| ())?;
    if bytes.len() != expected {
        return Err(());
    }
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| bytes[y * w + x]);
    for grid in prepared.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            return Ok(Some(content));
        }
    }
    Ok(None)
}

/// JavaScript camera loop. Requests the camera only when this script runs
/// (on a Scan tap), mounts a visible aspect-preserving preview into
/// `#suvea-scan-preview`, captures grayscale frames scaled to 560 px on the
/// longer side, protects the OS permission dialog from cancelling the scan,
/// and removes all listeners/tracks/timers on cleanup.
pub const SCAN_JS: &str = r#"(async function(){
  try { if (window.__suveaScanStop) window.__suveaScanStop(); } catch (e) {}
  var stopped = false;
  var awaitingPermission = false;
  var stream = null;
  var video = null;
  var timer = null;
  var TARGET_LONG = 560;
  function onVisibility() {
    if (document.hidden && !awaitingPermission && window.__suveaScanStop) {
      window.__suveaScanStop();
    }
  }
  function onPageHide() {
    if (!awaitingPermission && window.__suveaScanStop) {
      window.__suveaScanStop();
    }
  }
  function cleanup() {
    stopped = true;
    awaitingPermission = false;
    try {
      window.__suveaPermissionPromptActive = false;
      window.dispatchEvent(new CustomEvent("suvea-permission-prompt", {
        detail: { active: false, hidden: !!document.hidden }
      }));
    } catch (e) {}
    try { document.removeEventListener("visibilitychange", onVisibility); } catch (e) {}
    try { window.removeEventListener("pagehide", onPageHide); } catch (e) {}
    if (timer) { clearInterval(timer); timer = null; }
    if (stream) {
      try { stream.getTracks().forEach(function (t) { try { t.stop(); } catch (e) {} }); } catch (e) {}
      stream = null;
    }
    if (video) {
      try { video.pause(); video.srcObject = null; video.remove(); } catch (e) {}
      video = null;
    }
    try { delete window.__suveaScanStop; } catch (e) {}
  }
  window.__suveaScanStop = function () {
    if (stopped) return;
    cleanup();
    try { dioxus.send({ t: "stopped" }); } catch (e) {}
  };
  document.addEventListener("visibilitychange", onVisibility);
  window.addEventListener("pagehide", onPageHide);
  try {
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      cleanup();
      dioxus.send({ t: "error", key: "unavailable" });
      return;
    }
    awaitingPermission = true;
    window.__suveaPermissionPromptActive = true;
    try {
      window.dispatchEvent(new CustomEvent("suvea-permission-prompt", {
        detail: { active: true, hidden: !!document.hidden }
      }));
    } catch (e) {}
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: false,
        video: { facingMode: { ideal: "environment" } }
      });
    } finally {
      awaitingPermission = false;
      window.__suveaPermissionPromptActive = false;
      try {
        window.dispatchEvent(new CustomEvent("suvea-permission-prompt", {
          detail: { active: false, hidden: !!document.hidden }
        }));
      } catch (e) {}
    }
    if (stopped) { cleanup(); return; }
    if (document.hidden) { window.__suveaScanStop(); return; }
    video = document.createElement("video");
    video.setAttribute("playsinline", "");
    video.setAttribute("autoplay", "");
    video.muted = true;
    video.srcObject = stream;
    video.style.width = "100%";
    video.style.height = "100%";
    video.style.objectFit = "contain";
    video.style.display = "block";
    var host = document.getElementById("suvea-scan-preview");
    if (host) {
      host.insertBefore(video, host.firstChild);
    } else {
      document.body.appendChild(video);
    }
    await video.play();
    var canvas = document.createElement("canvas");
    var ctx = canvas.getContext("2d", { willReadFrequently: true });
    dioxus.send({ t: "ready" });
    var busy = false;
    timer = setInterval(function () {
      if (stopped || busy || !video || video.readyState < 2) return;
      var vw = video.videoWidth | 0;
      var vh = video.videoHeight | 0;
      if (vw <= 0 || vh <= 0) return;
      busy = true;
      try {
        var longSide = Math.max(vw, vh);
        var scale = longSide > TARGET_LONG ? (TARGET_LONG / longSide) : 1;
        var W = Math.max(1, Math.round(vw * scale));
        var H = Math.max(1, Math.round(vh * scale));
        if (canvas.width !== W || canvas.height !== H) {
          canvas.width = W;
          canvas.height = H;
        }
        ctx.drawImage(video, 0, 0, W, H);
        var img = ctx.getImageData(0, 0, W, H);
        var gray = new Uint8Array(W * H);
        for (var i = 0, j = 0; i < gray.length; i++, j += 4) {
          gray[i] = (img.data[j] * 77 + img.data[j + 1] * 150 + img.data[j + 2] * 29) >> 8;
        }
        var bin = "";
        var chunk = 0x8000;
        for (var k = 0; k < gray.length; k += chunk) {
          bin += String.fromCharCode.apply(null, gray.subarray(k, k + chunk));
        }
        dioxus.send({ t: "frame", w: W, h: H, data: btoa(bin) });
      } catch (e) {}
      busy = false;
    }, 250);
    await new Promise(function () {});
  } catch (e) {
    cleanup();
    var denied = e && (e.name === "NotAllowedError" || e.name === "SecurityError");
    try { dioxus.send({ t: "error", key: denied ? "denied" : "unavailable" }); } catch (_) {}
  }
})()"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn qr_gray(payload: &str, scale: usize) -> (usize, usize, Vec<u8>) {
        let code = qrcode::QrCode::new(payload.as_bytes()).unwrap();
        let width = code.width();
        let colors = code.to_colors();
        let quiet = 4usize;
        let size = width + quiet * 2;
        let out_w = size * scale;
        let out_h = size * scale;
        let mut gray = vec![255u8; out_w * out_h];
        for y in 0..width {
            for x in 0..width {
                if colors[y * width + x] == qrcode::Color::Dark {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = (x + quiet) * scale + sx;
                            let py = (y + quiet) * scale + sy;
                            gray[py * out_w + px] = 0;
                        }
                    }
                }
            }
        }
        (out_w, out_h, gray)
    }

    fn encode_gray(gray: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(gray)
    }

    #[test]
    fn decodes_a_pairing_qr_payload_from_a_gray_frame() {
        let payload = "suvea-pair:1:0123-4567-89AB";
        let (w, h, gray) = qr_gray(payload, 4);
        let decoded = decode_frame(w, h, &encode_gray(&gray)).unwrap();
        assert_eq!(decoded.as_deref(), Some(payload));
    }

    #[test]
    fn decodes_a_qr_filling_about_half_of_a_portrait_frame() {
        // Simulate a 3:4 phone portrait camera frame scaled to TARGET_LONG_SIDE
        // (420x560), with the QR code occupying roughly half of the width
        // (~210x210 px) centered on a darker textured background.
        let payload = "suvea-pair:1:ABCD-EFGH-JKMN";
        let (frame_w, frame_h) = capture_dimensions(1080, 1440).unwrap();
        assert_eq!((frame_w, frame_h), (420, 560));

        let code = qrcode::QrCode::new(payload.as_bytes()).unwrap();
        let modules = code.width();
        let colors = code.to_colors();
        let quiet = 4usize;
        let total_mods = modules + quiet * 2;
        // Scale so the whole QR + quiet zone is ~210px (about half of 420px).
        let scale = (frame_w / 2) / total_mods;
        assert!(scale >= 4, "QR modules remain legible at 420x560");
        let qr_px = total_mods * scale;
        assert!(
            qr_px <= frame_w * 55 / 100 && qr_px >= frame_w * 35 / 100,
            "QR should fill ~half of frame width: {qr_px}/{frame_w}"
        );

        let mut frame = vec![96u8; frame_w * frame_h];
        let ox = (frame_w - qr_px) / 2;
        let oy = (frame_h - qr_px) / 2;
        // White card background for the QR + quiet zone.
        for y in 0..qr_px {
            for x in 0..qr_px {
                frame[(oy + y) * frame_w + (ox + x)] = 245;
            }
        }
        for y in 0..modules {
            for x in 0..modules {
                if colors[y * modules + x] == qrcode::Color::Dark {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = ox + (x + quiet) * scale + sx;
                            let py = oy + (y + quiet) * scale + sy;
                            frame[py * frame_w + px] = 20;
                        }
                    }
                }
            }
        }
        let decoded = decode_frame(frame_w, frame_h, &encode_gray(&frame)).unwrap();
        assert_eq!(decoded.as_deref(), Some(payload));
    }

    #[test]
    fn capture_dimensions_keeps_aspect_ratio_and_targets_long_side() {
        assert_eq!(capture_dimensions(0, 1080), None);
        assert_eq!(capture_dimensions(1920, 0), None);
        // Landscape 16:9 -> long side 560, keeps aspect ratio.
        assert_eq!(capture_dimensions(1920, 1080), Some((560, 315)));
        // Portrait 9:16 -> long side 560, keeps aspect ratio.
        assert_eq!(capture_dimensions(1080, 1920), Some((315, 560)));
        // Smaller than target -> no upscaling.
        assert_eq!(capture_dimensions(480, 360), Some((480, 360)));
        assert!((480..=640).contains(&TARGET_LONG_SIDE));
    }

    #[test]
    fn scan_script_shows_preview_keeps_aspect_and_removes_listeners() {
        assert!(!SCAN_JS.contains("display = \"none\""), "preview video must be visible");
        assert!(SCAN_JS.contains(PREVIEW_CONTAINER_ID));
        assert!(SCAN_JS.contains("video.videoWidth"));
        assert!(SCAN_JS.contains("video.videoHeight"));
        assert!(SCAN_JS.contains("removeEventListener(\"visibilitychange\""));
        assert!(SCAN_JS.contains("removeEventListener(\"pagehide\""));
        assert!(SCAN_JS.contains("__suveaPermissionPromptActive"));
    }

    #[test]
    fn blank_or_invalid_frames_return_none_or_error() {
        let blank = vec![255u8; 240 * 180];
        assert_eq!(decode_frame(240, 180, &encode_gray(&blank)).unwrap(), None);
        assert!(decode_frame(240, 180, "not-base64!!!").is_err());
        assert!(decode_frame(0, 180, "").is_err());
        let short = base64::engine::general_purpose::STANDARD.encode([255u8; 10]);
        assert!(decode_frame(10, 10, &short).is_err());
    }

    #[test]
    fn only_phones_scan() {
        assert_eq!(scan_available(), cfg!(any(target_os = "android", target_os = "ios")));
    }
}
