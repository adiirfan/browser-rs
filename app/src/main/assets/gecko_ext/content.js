// Content script for Holo Browser (GeckoView):
// - Injects custom element-hiding CSS rules from Rust jellyblock
// - Samsung-Internet-style HTML5 <video> fullscreen bridge (drives live <video> from Rust GL HUD)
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

  // --- Samsung-Internet-style HTML5 <video> monitor & fullscreen cover ---
  const EVERY_MS = 400;
  const COVER = 'data-jh-player';
  let activeVid = null;
  let lastPost = 0;
  let pendingTimer = null;
  let coverStyle = null;
  let fillMode = false;

  const fsElement = () =>
    document.fullscreenElement || document.mozFullScreenElement || document.webkitFullscreenElement || null;

  function findBestVideo(root) {
    try {
      const scope = root || document;
      if (scope.tagName === 'VIDEO') return scope;
      const vids = scope.querySelectorAll ? scope.querySelectorAll('video') : [];
      let best = null;
      let bestScore = -1;
      for (let i = 0; i < vids.length; i++) {
        const v = vids[i];
        const r = v.getBoundingClientRect();
        const area = r.width * r.height;
        const hasSrc = !!(v.currentSrc || v.src || v.srcObject || (v.querySelector && v.querySelector('source[src]')));
        const audible = !v.muted && (v.volume === undefined || v.volume > 0);
        const score = area + (hasSrc ? 10000 : 0) + (audible ? 200000 : 0) + (!v.paused && !v.ended ? 1000000 : 0) + ((v.videoWidth || 0) > 0 ? 50000 : 0);
        if (score > bestScore) { bestScore = score; best = v; }
      }
      if (best) return best;
      const frames = document.querySelectorAll('iframe');
      for (let i = 0; i < frames.length; i++) {
        try {
          const doc = frames[i].contentDocument;
          if (doc) {
            const inner = doc.querySelector('video');
            if (inner) return inner;
          }
        } catch (_) {}
      }
    } catch (_) {}
    return null;
  }

  function directSrc(src) {
    if (!src || src.startsWith('data:') || src.startsWith('blob:')) return '';
    return /^https?:/i.test(src) ? src : '';
  }

  function hasRealMedia(v) {
    if (!v) return false;
    const src = v.currentSrc || v.src || v.srcObject || (v.querySelector && v.querySelector('source[src]') ? '1' : '');
    if (!src) return false;
    return (isFinite(v.duration) && v.duration > 3) || (v.videoWidth || 0) >= 200 || !!v.controls;
  }

  function ensureCoverStyle() {
    if (coverStyle && coverStyle.isConnected) return;
    coverStyle = document.createElement('style');
    coverStyle.id = '__jh_vp_style';
    coverStyle.textContent =
      '[' + COVER + '=stretch]{position:fixed!important;left:0!important;top:0!important;' +
      'right:auto!important;bottom:auto!important;width:100vw!important;height:100vh!important;' +
      'max-width:none!important;max-height:none!important;min-width:0!important;min-height:0!important;' +
      'margin:0!important;padding:0!important;transform:none!important;z-index:2147483647!important;' +
      'background:#000!important;object-fit:contain!important;visibility:visible!important;opacity:1!important}' +
      '[' + COVER + '=stretch-fill]{position:fixed!important;left:0!important;top:0!important;' +
      'right:auto!important;bottom:auto!important;width:100vw!important;height:100vh!important;' +
      'max-width:none!important;max-height:none!important;min-width:0!important;min-height:0!important;' +
      'margin:0!important;padding:0!important;transform:none!important;z-index:2147483647!important;' +
      'background:#000!important;object-fit:cover!important;visibility:visible!important;opacity:1!important}' +
      '[' + COVER + '=bare-fill]{object-fit:cover!important}';
    (document.head || document.documentElement).appendChild(coverStyle);
  }

  function cover(v, stretch) {
    if (!v) return;
    ensureCoverStyle();
    if (v.__jhControls === undefined) v.__jhControls = v.controls;
    v.controls = false;
    if (stretch) {
      v.setAttribute(COVER, fillMode ? 'stretch-fill' : 'stretch');
    } else {
      v.setAttribute(COVER, fillMode ? 'bare-fill' : '');
    }
  }

  function restore(v) {
    if (!v) return;
    v.removeAttribute(COVER);
    if (v.__jhControls !== undefined) {
      v.controls = v.__jhControls;
      delete v.__jhControls;
    }
  }

  function postVideo(force) {
    if (!activeVid) activeVid = findBestVideo();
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
    const fs = fsElement();
    send({
      type: 'videoState',
      playing: !v.paused && !v.ended,
      ended: !!v.ended,
      muted: !!(v.muted || v.volume === 0),
      loop: !!v.loop,
      time: v.currentTime || 0,
      duration: isFinite(v.duration) ? v.duration : -1,
      rate: v.playbackRate || 1,
      src: directSrc(src),
      page: location.href,
      fullscreen: !!(fs && (fs === v || (fs.contains && fs.contains(v)))),
      title: document.title || ''
    });
  }

  function applyFullscreenCover() {
    const fs = fsElement();
    if (!fs) {
      fillMode = false;
      if (activeVid) restore(activeVid);
      postVideo(true);
      return;
    }
    const cand = findBestVideo(fs) || activeVid || findBestVideo();
    if (cand) {
      activeVid = cand;
      cover(activeVid, fs !== activeVid);
    }
    postVideo(true);
  }

  document.addEventListener('fullscreenchange', applyFullscreenCover, true);
  document.addEventListener('mozfullscreenchange', applyFullscreenCover, true);

  const isVid = (e) => e.target && e.target.tagName === 'VIDEO';
  document.addEventListener('play', (e) => {
    if (!isVid(e)) return;
    activeVid = e.target;
    if (fsElement()) applyFullscreenCover();
    else postVideo(true);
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
  document.addEventListener('volumechange', (e) => {
    if (!isVid(e)) return;
    if (e.target === activeVid || (!e.target.muted && e.target.volume > 0 && !e.target.paused)) {
      activeVid = e.target;
      postVideo(true);
    }
  }, true);
  document.addEventListener('timeupdate', (e) => {
    if (e.target === activeVid && !activeVid.paused) postVideo(false);
  }, true);

  const initial = findBestVideo();
  if (initial && hasRealMedia(initial)) {
    activeVid = initial;
    if (fsElement()) applyFullscreenCover();
    else postVideo(true);
  }

  function seek(v, t) {
    const end = isFinite(v.duration) ? v.duration : t;
    v.currentTime = Math.max(0, Math.min(t, end));
  }

  function enterFullscreen() {
    const v = activeVid || findBestVideo();
    if (!v) return;
    activeVid = v;
    cover(v, false);
    if (v.paused && v.play) { try { v.play().catch(() => {}); } catch (_) {} }
    try {
      const req = v.requestFullscreen
        ? v.requestFullscreen({ navigationUI: 'hide' })
        : (v.mozRequestFullScreen ? v.mozRequestFullScreen() : null);
      if (req && req.catch) req.catch(() => postVideo(true));
    } catch (_) {}
    postVideo(true);
  }

  function handleVideoCmd(m) {
    if (!m) return;
    if (!activeVid) activeVid = findBestVideo();
    const v = activeVid;
    switch (m.cmd) {
      case 'enter': enterFullscreen(); break;
      case 'coverFs': applyFullscreenCover(); break;
      case 'state': postVideo(true); break;
      case 'fit':
        fillMode = (typeof m.fill === 'boolean') ? m.fill : !fillMode;
        if (fsElement() && v) cover(v, fsElement() !== v);
        break;
      case 'pause': if (v) v.pause(); break;
      case 'toggle': if (v) { if (v.paused || v.ended) v.play().catch(() => {}); else v.pause(); } break;
      case 'replay': if (v) { v.currentTime = 0; v.play().catch(() => {}); } break;
      case 'seekBy': if (v) seek(v, (v.currentTime || 0) + (m.s || 0)); break;
      case 'seekTo': if (v) seek(v, m.t || 0); break;
      case 'rate': if (v) v.playbackRate = m.v || 1; break;
      case 'exit':
        if (document.fullscreenElement && document.exitFullscreen) document.exitFullscreen().catch(() => {});
        else if (document.mozFullScreenElement && document.mozCancelFullScreen) document.mozCancelFullScreen();
        break;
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
