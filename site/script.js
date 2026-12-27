/* Progressive enhancement for the three-style appearance switcher
   (Aurora, Bloom, Midnight). Without JavaScript, the page uses Aurora
   in light mode and Midnight in dark mode via prefers-color-scheme. */
(function () {
  var STORAGE_KEY = 'suvea-site-theme';
  var VALID = { aurora: true, bloom: true, midnight: true };
  var root = document.documentElement;
  var buttons = document.querySelectorAll('[data-set-theme]');
  if (!buttons.length) return;

  var mqDark = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;

  function readSaved() {
    try {
      var val = window.localStorage.getItem(STORAGE_KEY);
      return VALID[val] ? val : null;
    } catch (e) {
      return null;
    }
  }

  function saveTheme(val) {
    try {
      window.localStorage.setItem(STORAGE_KEY, val);
    } catch (e) {
      /* Storage may be unavailable in private browsing. */
    }
  }

  function effectiveTheme() {
    var attr = root.getAttribute('data-theme');
    if (VALID[attr]) return attr;
    return mqDark && mqDark.matches ? 'midnight' : 'aurora';
  }

  function syncButtons() {
    var active = effectiveTheme();
    for (var i = 0; i < buttons.length; i++) {
      var btn = buttons[i];
      var match = btn.getAttribute('data-set-theme') === active;
      btn.setAttribute('aria-pressed', match ? 'true' : 'false');
    }
  }

  function applyTheme(choice, persist) {
    if (!VALID[choice]) return;
    root.setAttribute('data-theme', choice);
    if (persist) saveTheme(choice);
    syncButtons();
  }

  for (var i = 0; i < buttons.length; i++) {
    buttons[i].addEventListener('click', function () {
      applyTheme(this.getAttribute('data-set-theme'), true);
    });
  }

  if (mqDark && mqDark.addEventListener) {
    mqDark.addEventListener('change', function () {
      if (!readSaved()) {
        root.removeAttribute('data-theme');
        syncButtons();
      }
    });
  }

  syncButtons();
})();

/* Screenshot gallery: buttons, arrow keys, highlight of the middle picture and
   the marked topic. The row itself scrolls without any of this, and nothing
   here moves unless the visitor asks for it.
   The row has no ends: a copy of all pictures stands before and after it, and
   once it rests on a copy, it changes unseen to the same picture in the middle
   set. Screen readers only get the middle set. */
(function () {
  var gallery = document.getElementById('gallery');
  if (!gallery) return;
  var rail = gallery.querySelector('.shots');
  var shots = [].slice.call(rail.querySelectorAll('.shot'));
  var count = shots.length;
  function copies() {
    return shots.slice(0, count).map(function (shot) {
      var copy = shot.cloneNode(true);
      copy.removeAttribute('id');
      copy.setAttribute('aria-hidden', 'true');
      return copy;
    });
  }
  var before = copies();
  var after = copies();
  before.forEach(function (copy) { rail.insertBefore(copy, shots[0]); });
  after.forEach(function (copy) { rail.appendChild(copy); });
  shots = before.concat(shots, after);
  var links = [].slice.call(gallery.querySelectorAll('[data-shot-group]'));
  var buttons = [].slice.call(gallery.querySelectorAll('[data-shot-step]'));
  var now = gallery.querySelector('[data-shot-now]');
  var live = gallery.querySelector('[data-shot-live]');
  var calm = window.matchMedia('(prefers-reduced-motion: reduce)');
  var middle = -1;
  var goal = -1;
  var waiting = false;
  var settle = 0;

  function leftOf(shot) {
    return shot.offsetLeft - (rail.clientWidth - shot.offsetWidth) / 2;
  }

  function nearest() {
    var best = 0;
    for (var i = 1; i < shots.length; i++) {
      if (Math.abs(leftOf(shots[i]) - rail.scrollLeft) < Math.abs(leftOf(shots[best]) - rail.scrollLeft)) best = i;
    }
    return best;
  }

  function show(index) {
    if (index === middle) return;
    middle = index;
    shots.forEach(function (shot, i) {
      shot.classList.toggle('is-middle', i % count === index % count);
    });
    links.forEach(function (link) {
      if (link.getAttribute('data-shot-group') === shots[index].getAttribute('data-group')) {
        link.setAttribute('aria-current', 'true');
      } else {
        link.removeAttribute('aria-current');
      }
    });
    now.textContent = String(index % count + 1);
  }

  function place(index) {
    rail.scrollTo({ left: leftOf(shots[index]), behavior: 'auto' });
    show(index);
  }

  /* At rest on a copy: on to the same picture in the middle set. */
  function rest() {
    goal = -1;
    var index = nearest();
    if (index < count || index >= 2 * count) place(count + index % count);
  }

  /* The copy of a picture with the shortest way from here. */
  function closest(shot) {
    var index = shots.indexOf(shot) % count;
    var from = goal < 0 ? middle : goal;
    return [index, index + count, index + 2 * count].reduce(function (best, i) {
      return Math.abs(i - from) < Math.abs(best - from) ? i : best;
    });
  }

  function go(index) {
    index = Math.max(0, Math.min(shots.length - 1, index));
    goal = index;
    rail.scrollTo({ left: leftOf(shots[index]), behavior: calm.matches ? 'auto' : 'smooth' });
    live.textContent = (index % count + 1) + ' / ' + count + ': ' + shots[index].querySelector('h3').textContent;
  }

  /* Several quick presses count from where the row is heading. */
  function step(by) {
    go((goal < 0 ? middle : goal) + by);
  }

  rail.addEventListener('scroll', function () {
    window.clearTimeout(settle);
    settle = window.setTimeout(rest, 160);
    if (waiting) return;
    waiting = true;
    window.requestAnimationFrame(function () {
      waiting = false;
      show(nearest());
    });
  }, { passive: true });

  rail.addEventListener('keydown', function (event) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === 'ArrowRight') step(1);
    else if (event.key === 'ArrowLeft') step(-1);
    else if (event.key === 'Home') go(closest(shots[count]));
    else if (event.key === 'End') go(closest(shots[2 * count - 1]));
    else return;
    event.preventDefault();
  });

  rail.addEventListener('click', function (event) {
    var shot = event.target.closest('.shot');
    if (shot && shots.indexOf(shot) !== middle) go(shots.indexOf(shot));
  });

  buttons.forEach(function (button) {
    button.addEventListener('click', function () {
      step(Number(button.getAttribute('data-shot-step')));
    });
  });

  links.forEach(function (link) {
    link.addEventListener('click', function (event) {
      if (event.ctrlKey || event.metaKey || event.shiftKey) return;
      event.preventDefault();
      go(closest(document.getElementById(link.getAttribute('href').slice(1))));
    });
  });

  gallery.classList.add('is-ready');
  place(count);

  /* A link to one picture (#shot-…) puts it in the middle; the browser alone
     only scrolls until it is visible. */
  function follow() {
    var index = shots.indexOf(document.getElementById(window.location.hash.slice(1)));
    place(index >= 0 ? index : middle);
  }
  follow();
  window.addEventListener('load', follow);
  window.addEventListener('hashchange', follow);
})();
