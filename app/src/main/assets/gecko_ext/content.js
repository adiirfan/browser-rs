// Content script for Holo Browser (GeckoView):
// - Injects custom element-hiding CSS rules from Rust jellyblock
// - Monitors HTML5 <video> elements (non-invasively) for Holo Video Player handoff
// - Handles interactive Element Picker commands over the native GeckoView port
(() => {
  if (window.__jhGeckoInit) return;
  window.__jhGeckoInit = true;

  let port = null;
  try {
    port = browser.runtime.connectNative('holobrowser');
  } catch (_) {
    return;
  }

  function send(msg) {
    try { if (port) port.postMessage(msg); } catch (_) {}
  }

  function injectCss(css) {
    if (!css) return;
    let st = document.getElementById('__jh_hide_css');
    if (!st) {
      st = document.createElement('style');
      st.id = '__jh_hide_css';
      (document.head || document.documentElement).appendChild(st);
    }
    st.textContent = (st.textContent ? st.textContent + '\n' : '') + css;
  }

  // Request saved element-hiding CSS for this page
  send({ type: 'pageReady', page: location.href });

  // --- Non-invasive HTML5 <video> monitor ---
  const EVERY_MS = 600;
  let activeVid = null;
  let lastPost = 0;
  let pendingTimer = null;

  function directSrc(src) {
    if (!src || src.startsWith('data:') || src.startsWith('blob:')) return '';
    return /^https?:/i.test(src) ? src : '';
  }

  function hasRealMedia(v) {
    if (!v) return false;
    const src = v.currentSrc || v.src || (v.querySelector && v.querySelector('source[src]') ? '1' : '');
    if (!src) return false;
    return (isFinite(v.duration) && v.duration > 3) || (v.videoWidth || 0) >= 240 || !!v.controls;
  }

  function postVideo(force) {
    if (!activeVid) return;
    const now = Date.now();
    if (!force && now - lastPost < EVERY_MS) {
      if (!pendingTimer) {
        pendingTimer = setTimeout(() => { pendingTimer = null; postVideo(true); }, EVERY_MS - (now - lastPost));
      }
      return;
    }
    if (pendingTimer) { clearTimeout(pendingTimer); pendingTimer = null; }
    lastPost = now;
    const v = activeVid;
    const src = v.currentSrc || v.src || '';
    send({
      type: 'videoState',
      playing: !v.paused && !v.ended,
      time: v.currentTime || 0,
      duration: isFinite(v.duration) ? v.duration : -1,
      rate: v.playbackRate || 1,
      src: directSrc(src),
      page: location.href,
      fullscreen: !!(document.fullscreenElement || document.webkitFullscreenElement),
      title: document.title || ''
    });
  }

  const isVid = (e) => e.target && e.target.tagName === 'VIDEO';
  document.addEventListener('play', (e) => {
    if (!isVid(e)) return;
    activeVid = e.target;
    postVideo(true);
  }, true);
  document.addEventListener('loadedmetadata', (e) => {
    if (!isVid(e)) return;
    if (!activeVid && hasRealMedia(e.target)) {
      activeVid = e.target;
      postVideo(true);
    } else if (e.target === activeVid) {
      postVideo(true);
    }
  }, true);
  for (const ev of ['pause', 'ended', 'ratechange', 'seeked', 'durationchange']) {
    document.addEventListener(ev, (e) => { if (e.target === activeVid) postVideo(true); }, true);
  }
  document.addEventListener('timeupdate', (e) => {
    if (e.target === activeVid && !activeVid.paused) postVideo(false);
  }, true);

  try {
    const vids = document.querySelectorAll('video');
    for (let i = 0; i < vids.length; i++) {
      if (hasRealMedia(vids[i])) { activeVid = vids[i]; postVideo(true); break; }
    }
  } catch (_) {}

  function handleVideoCmd(m) {
    const v = activeVid;
    if (!v || !m) return;
    switch (m.cmd) {
      case 'pause': v.pause(); break;
      case 'toggle': if (v.paused || v.ended) v.play().catch(() => {}); else v.pause(); break;
      case 'seekBy': v.currentTime = Math.max(0, (v.currentTime || 0) + (m.s || 0)); break;
      case 'seekTo': v.currentTime = Math.max(0, m.t || 0); break;
      case 'rate': v.playbackRate = m.v || 1; break;
    }
  }

  // --- Interactive Element Picker ---
  let pickerActive = false;
  let picked = null;
  let pickTrail = [];
  let box = null;

  function ensureBox() {
    if (box) return box;
    box = document.createElement('div');
    box.id = '__jh_pick_box';
    box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483646;border:2px solid #33B5E5;background:rgba(51,181,229,0.22);display:none;';
    document.documentElement.appendChild(box);
    return box;
  }

  function selectorFor(el) {
    if (!el || el === document.body || el === document.documentElement) return '';
    if (el.id && /^[A-Za-z_][A-Za-z0-9_-]*$/.test(el.id)) return '#' + el.id;
    const tag = el.tagName.toLowerCase();
    const cls = Array.from(el.classList || []).filter((c) => c.length > 1 && c.length < 36 && !/[:"'\[\]]/.test(c)).slice(0, 2);
    if (cls.length) return tag + '.' + cls.join('.');
    return tag;
  }

  function highlight(el) {
    picked = el;
    const b = ensureBox();
    if (!el) {
      b.style.display = 'none';
      send({ type: 'pickerSelection', label: '' });
      return;
    }
    const r = el.getBoundingClientRect();
    b.style.left = r.left + 'px';
    b.style.top = r.top + 'px';
    b.style.width = r.width + 'px';
    b.style.height = r.height + 'px';
    b.style.display = 'block';
    const sel = selectorFor(el);
    send({ type: 'pickerSelection', label: sel + ' · ' + Math.round(r.width) + 'x' + Math.round(r.height) });
  }

  function onPickClick(e) {
    if (!pickerActive) return;
    e.preventDefault();
    e.stopPropagation();
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (el && el !== box) {
      pickTrail = [el];
      highlight(el);
    }
  }

  function startPicker() {
    if (pickerActive) return;
    pickerActive = true;
    pickTrail = [];
    highlight(null);
    document.addEventListener('click', onPickClick, true);
  }

  function stopPicker() {
    pickerActive = false;
    picked = null;
    pickTrail = [];
    document.removeEventListener('click', onPickClick, true);
    if (box) box.style.display = 'none';
  }

  port.onMessage.addListener((msg) => {
    if (!msg || !msg.cmd) return;
    switch (msg.cmd) {
      case 'injectCss': injectCss(msg.css || ''); break;
      case 'videoCmd': handleVideoCmd(msg.payload); break;
      case 'startPicker': startPicker(); break;
      case 'stopPicker': stopPicker(); break;
      case 'pickerBigger':
        if (picked && picked.parentElement && picked.parentElement !== document.body && picked.parentElement !== document.documentElement) {
          pickTrail.push(picked.parentElement);
          highlight(picked.parentElement);
        }
        break;
      case 'pickerSmaller':
        if (pickTrail.length > 1) {
          pickTrail.pop();
          highlight(pickTrail[pickTrail.length - 1]);
        }
        break;
      case 'pickerCommit':
        if (picked) {
          const sel = selectorFor(picked);
          picked.style.setProperty('display', 'none', 'important');
          stopPicker();
          send({ type: 'pickerCommit', selector: sel });
        } else {
          stopPicker();
          send({ type: 'pickerCommit', selector: '' });
        }
        break;
    }
  });
})();
