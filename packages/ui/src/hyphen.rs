//! Break points for long words in languages where the WebView has no dictionary.
//!
//! CSS `hyphens: auto` needs a dictionary that the WebView usually does not
//! have (it is downloaded separately, if at all). The app therefore brings its
//! own word lists (see `build.rs`) and puts invisible soft hyphens into the
//! text on screen. Only the displayed text nodes change: translations, labels
//! for screen readers, exports and stored entries never contain soft hyphens.

/// Hand-checked `i18n/de.hyphens.txt` wins over generated break points for German.
const LISTS: &[(&str, &str)] = &[
    ("de", include_str!(concat!(env!("OUT_DIR"), "/de_hyphens.txt"))),
    ("it", include_str!(concat!(env!("OUT_DIR"), "/it_hyphens.txt"))),
    ("es", include_str!(concat!(env!("OUT_DIR"), "/es_hyphens.txt"))),
    ("fr", include_str!(concat!(env!("OUT_DIR"), "/fr_hyphens.txt"))),
    ("tr", include_str!(concat!(env!("OUT_DIR"), "/tr_hyphens.txt"))),
    ("ru", include_str!(concat!(env!("OUT_DIR"), "/ru_hyphens.txt"))),
];

#[cfg(test)]
fn entries_for(code: &str) -> impl Iterator<Item = &'static str> {
    LISTS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, text)| text.lines())
        .into_iter()
        .flatten()
}

/// Watch the page and keep soft hyphens in displayed text for languages with
/// bundled word lists. Dioxus rewrites a text node when its text changes, so
/// the observer treats changed nodes again.
pub(crate) fn install() {
    let entries_js: Vec<String> = LISTS
        .iter()
        .map(|(code, text)| {
            let words = text.lines().collect::<Vec<_>>().join(" ");
            format!("'{code}': '{words}'")
        })
        .collect();
    let script = SCRIPT.replace("__DICTS__", &entries_js.join(","));
    let _ = dioxus::document::eval(&script);
}

const SCRIPT: &str = r#"(function(){
  if (window.__suveaHyphens) window.__suveaHyphens.disconnect();
  var SHY = String.fromCharCode(173);
  var raw = {__DICTS__};
  var dicts = {};
  Object.keys(raw).forEach(function(code) {
    dicts[code] = new Map(raw[code].split(' ').filter(Boolean).map(function(w) { return [w.split('-').join(''), w.split('-')]; }));
  });
  function breakUp(code, word) {
    var map = dicts[code];
    if (!map) return word;
    var key = code === 'tr' ? word.toLocaleLowerCase('tr') : word.toLowerCase();
    var parts = map.get(key);
    if (!parts) return word;
    var at = 0;
    return parts.map(function(p) { var s = word.slice(at, at + p.length); at += p.length; return s; }).join(SHY);
  }
  // Letters that fit on one line of a card title. All cards share a width, so
  // this is measured once per round of changes.
  var letters = 0;
  function cardLetters(card) {
    if (!letters) {
      var style = getComputedStyle(card);
      var width = card.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      letters = Math.max(10, Math.ceil(width / (parseFloat(style.fontSize) * 0.66)));
    }
    return letters;
  }
  function text(node) {
    var parent = node.parentElement;
    if (!parent || parent.closest('textarea, script, style, svg')) return;
    var langEl = parent.closest('[lang]');
    var code = langEl ? langEl.getAttribute('lang') : '';
    var map = dicts[code];
    if (!map) {
      var stripped = node.data.split(SHY).join('');
      if (stripped !== node.data) node.data = stripped;
      return;
    }
    // Titles on cards look calmer unbroken: break only words too long for a line.
    var card = parent.closest('.car-title');
    var min = card ? cardLetters(card) : 10;
    var next = node.data.split(SHY).join('').replace(/\p{L}{10,}/gu, function(w) { return w.length < min ? w : breakUp(code, w); });
    if (next !== node.data) node.data = next;
  }
  function visit(node) {
    if (node.nodeType === 3) { text(node); return; }
    if (node.nodeType !== 1) return;
    var walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) text(walker.currentNode);
  }
  var observer = window.__suveaHyphens = new MutationObserver(function(changes) {
    letters = 0;
    changes.forEach(function(c) {
      if (c.type === 'childList') c.addedNodes.forEach(visit);
      else if (c.type === 'attributes') visit(c.target);
      else visit(c.target);
    });
  });
  observer.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['lang'] });
  visit(document.body);
})()"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn tr_lower(word: &str) -> String {
        let mut out = String::with_capacity(word.len());
        for c in word.chars() {
            match c {
                'I' => out.push('ı'),
                'İ' => out.push('i'),
                _ => out.extend(c.to_lowercase()),
            }
        }
        out
    }

    #[test]
    fn list_covers_interface_and_articles_and_prefers_checked_words() {
        let known: HashSet<&str> = entries_for("de").collect();
        assert!(known.len() > 1000, "only {} German words", known.len());
        let checked: Vec<&str> = include_str!("../i18n/de.hyphens.txt")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        assert!(checked.len() > 150);
        for entry in checked {
            assert!(known.contains(entry), "{entry}");
        }
        for code in ["it", "es", "fr", "tr", "ru"] {
            let count = entries_for(code).count();
            assert!(count > 500, "only {count} words for {code}");
        }
    }

    #[test]
    fn lists_are_clean_and_leave_no_tiny_pieces() {
        for &(code, _) in LISTS {
            let mut seen = HashSet::new();
            for entry in entries_for(code) {
                let word = entry.replace('-', "");
                // The list is placed in a quoted script string.
                assert!(word.chars().all(|c| c.is_alphabetic()), "{code}: {entry}");
                let lowered = if code == "tr" {
                    tr_lower(&word)
                } else {
                    word.to_lowercase()
                };
                assert_eq!(word, lowered, "{code}: {entry}");
                assert!(word.chars().count() >= 10, "{code}: {entry} is never looked up");
                assert!(seen.insert(word), "{code}: {entry} is listed twice");
                let parts: Vec<&str> = entry.split('-').collect();
                assert!(parts.len() > 1, "{code}: {entry} has no break point");
                assert!(parts.iter().all(|p| p.chars().count() >= 2), "{code}: {entry}");
                for end in [parts[0], parts[parts.len() - 1]] {
                    assert!(end.chars().count() >= 3, "{code}: {entry}");
                }
            }
        }
    }

    #[test]
    fn translations_stay_free_of_soft_hyphens() {
        for (name, content) in [
            ("en", include_str!("../i18n/en.json")),
            ("de", include_str!("../i18n/de.json")),
            ("it", include_str!("../i18n/it.json")),
            ("es", include_str!("../i18n/es.json")),
            ("fr", include_str!("../i18n/fr.json")),
            ("tr", include_str!("../i18n/tr.json")),
            ("ru", include_str!("../i18n/ru.json")),
        ] {
            assert!(!content.contains('\u{ad}'), "{name}.json contains a soft hyphen");
        }
    }
}
