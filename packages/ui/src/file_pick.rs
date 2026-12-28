//! Choosing an exported file for the import.
//!
//! The page opens the system's file selection itself, because the one built
//! into Dioxus does nothing on phones. The app only ever sees the chosen file;
//! no storage permission is needed.

use base64::Engine as _;
use serde::Deserialize;

/// Far more than many years of entries.
const MAX_BYTES: usize = 20 * 1024 * 1024;

/// Offered in the file selection. Android gets no filter: there the kind of a
/// file depends on the app that saved it, and exports could not be chosen.
const ACCEPT: &str = if cfg!(target_os = "android") {
    ""
} else {
    ".json,.xlsx"
};

pub struct PickedFile {
    pub name: String,
    /// `None` when the file is too large or could not be read.
    pub bytes: Option<Vec<u8>>,
}

#[derive(Deserialize)]
struct PickMsg {
    /// `None` when nothing was chosen.
    name: Option<String>,
    data: Option<String>,
}

/// The input sits in the page so that the automatic lock notices the selection
/// (see `watch_page_activity`), and keeps its click from Dioxus.
const PICK_JS: &str = r#"(async function(){
  var ID = "suvea-file-input";
  var old = document.getElementById(ID);
  if (old) { old.remove(); }
  var input = document.createElement("input");
  input.type = "file";
  input.id = ID;
  input.accept = "__ACCEPT__";
  input.style.display = "none";
  input.addEventListener("click", function (ev) { ev.stopPropagation(); });
  document.body.appendChild(input);
  var file = await new Promise(function (resolve) {
    input.addEventListener("change", function () { resolve(input.files[0] || null); });
    input.addEventListener("cancel", function () { resolve(null); });
    input.click();
  });
  input.remove();
  if (!file) { dioxus.send({ name: null, data: null }); return; }
  var data = null;
  if (file.size <= __MAX__) {
    data = await new Promise(function (resolve) {
      var reader = new FileReader();
      reader.onload = function () { resolve(String(reader.result).replace(/^[^,]*,?/, "")); };
      reader.onerror = function () { resolve(null); };
      reader.readAsDataURL(file);
    });
  }
  dioxus.send({ name: file.name, data: data });
})()"#;

/// Ask for a file. `None` when nothing was chosen.
pub async fn pick_export() -> Option<PickedFile> {
    let script = PICK_JS
        .replace("__ACCEPT__", ACCEPT)
        .replace("__MAX__", &MAX_BYTES.to_string());
    let picked = dioxus::document::eval(&script).recv::<PickMsg>().await;
    // iOS gave the page a copy, which is not needed any more.
    #[cfg(target_os = "ios")]
    crate::share::cleanup_picked_files(&std::env::temp_dir());
    let picked = picked.ok()?;
    let bytes = picked
        .data
        .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok());
    Some(PickedFile { name: picked.name?, bytes })
}
