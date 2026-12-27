//! Small WebView focus helpers for modal surfaces (detail editor, menu,
//! lock screen). All calls are best-effort: on a target without a DOM the
//! eval is a no-op and the Rust state still behaves identically.

/// Escape a JS single-quoted string literal.
fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

/// Save the currently focused element, move focus inside the dialog matched
/// by `selector`, and keep Tab / Shift+Tab cycling inside that dialog until
/// [`close_dialog`] restores focus to the opener.
pub(crate) fn open_dialog(selector: &str) {
    let sel = js_string(selector);
    let script = format!(
        r#"(function(){{
  var current = window.__sveaDialogEl;
  if (!current || !document.contains(current) || !window.__sveaDialogReturn) {{
    window.__sveaDialogReturn = document.activeElement;
  }}
  if (!window.__sveaDialogTrap) {{
    window.__sveaDialogTrap = true;
    document.addEventListener('keydown', function(e) {{
      var d = window.__sveaDialogEl;
      if (!d || e.key !== 'Tab' || !document.contains(d)) return;
      var f = d.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])');
      if (!f.length) {{ e.preventDefault(); d.focus(); return; }}
      var first = f[0], last = f[f.length - 1];
      var active = document.activeElement;
      if (!d.contains(active)) {{
        e.preventDefault(); (e.shiftKey ? last : first).focus();
      }} else if (e.shiftKey && (active === first || active === d)) {{
        e.preventDefault(); last.focus();
      }} else if (!e.shiftKey && active === last) {{
        e.preventDefault(); first.focus();
      }}
    }});
  }}
  function focusDialog() {{
    var d = document.querySelector({sel});
    if (d) {{
      window.__sveaDialogEl = d;
      if (!d.contains(document.activeElement)) d.focus();
    }}
  }}
  focusDialog();
  setTimeout(focusDialog, 0);
}})()"#
    );
    let _ = dioxus::document::eval(&script);
}

/// Move focus into `selector` without installing return-focus state (used by
/// the lock screen, which blocks the whole app rather than opening over it).
pub(crate) fn focus_selector(selector: &str) {
    let sel = js_string(selector);
    let script = format!(
        r#"(function(){{
  function focusEl() {{ var d = document.querySelector({sel}); if (d) d.focus(); }}
  focusEl();
  setTimeout(focusEl, 0);
}})()"#
    );
    let _ = dioxus::document::eval(&script);
}

/// Release the modal Tab trap without moving focus (used when a modal log
/// dialog morphs into a docked non-modal side panel on resize).
pub(crate) fn release_trap() {
    let script = r#"(function(){
  window.__sveaDialogEl = null;
})()"#;
    let _ = dioxus::document::eval(script);
}

/// Leave dialog mode and return focus to the element that opened it, if it
/// is still in the document.
pub(crate) fn close_dialog() {
    let script = r#"(function(){
  var r = window.__sveaDialogReturn;
  window.__sveaDialogReturn = null;
  window.__sveaDialogEl = null;
  if (!r || !document.contains(r) || !r.focus) return;
  r.focus({ preventScroll: true });
  // The page behind an article is inert until the next render; try again then,
  // unless something else took the focus.
  if (document.activeElement !== r) setTimeout(function() {
    if (document.activeElement === document.body && document.contains(r)) r.focus({ preventScroll: true });
  }, 60);
})()"#;
    let _ = dioxus::document::eval(script);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_are_escaped_for_js_literals() {
        assert_eq!(js_string(".menu-dropdown"), "'.menu-dropdown'");
        assert_eq!(js_string("a'b\\c"), "'a\\'b\\\\c'");
        assert_eq!(js_string("a\nb"), "'a\\nb'");
    }
}
