// Samsung-Internet-style HTML5 video bridge for Holo Browser:
// The webpage keeps playing the <video> natively (full Cloudflare/cookie/MSE/blob support,
// zero yt-dlp errors), while Holo's native Dark Holo fullscreen overlay drives playback.
(() => {
  if (window.__jhVideo) return;

  const EVERY_MS = 400;
  const COVER = 'data-jh-player';
  let active = null;
  let lastPost = 0;
  let pending = null;
  let coverStyle = null;
  let fillMode = false;

  const fsElement = () =>
    document.fullscreenElement || document.webkitFullscreenElement || null;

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
        const hasSrc = !!(v.currentSrc || v.src || (v.querySelector && v.querySelector('source[src]')));
        const audible = !v.muted && (v.volume === undefined || v.volume > 0);
        let score = area + (hasSrc ? 10000 : 0) + (audible ? 200000 : 0) + (!v.paused && !v.ended ? 1000000 : 0) + ((v.videoWidth || 0) > 0 ? 50000 : 0);
        if (score > bestScore) {
          bestScore = score;
          best = v;
        }
      }
      if (best) return best;
      // Also check same-origin iframes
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
    const src = v.currentSrc || v.src || (v.srcObject ? '1' : '') || (v.querySelector && v.querySelector('source[src]') ? '1' : '');
    if (!src) return false;
    return (isFinite(v.duration) && v.duration > 3) || (v.videoWidth || 0) >= 200 || !!v.controls;
  }

  function snapshot(v) {
    const src = v.currentSrc || v.src || '';
    const fs = fsElement();
    return {
      type: 'state',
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
      title: document.title || '',
    };
  }

  function post(force) {
    const ch = window.jhVideo;
    if (!active) active = findBestVideo();
    if (!active || !ch) return;
    const now = Date.now();
    if (!force && now - lastPost < EVERY_MS) {
      if (!pending) pending = setTimeout(() => { pending = null; post(true); }, EVERY_MS - (now - lastPost));
      return;
    }
    if (pending) { clearTimeout(pending); pending = null; }
    lastPost = now;
    try { ch.postMessage(JSON.stringify(snapshot(active))); } catch (_) {}
  }

  function ensureCoverStyle() {
    if (coverStyle && coverStyle.isConnected) return;
    coverStyle = document.createElement('style');
    coverStyle.id = '__jh_vp_style';
    coverStyle.textContent =
      '[' + COVER + ']::-webkit-media-controls,' +
      '[' + COVER + ']::-webkit-media-controls-enclosure,' +
      '[' + COVER + ']::-webkit-media-controls-panel,' +
      '[' + COVER + ']::-webkit-media-controls-overlay-play-button,' +
      '[' + COVER + ']::-webkit-media-controls-start-playback-button{display:none!important}' +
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

  function applyFullscreenCover() {
    const fs = fsElement();
    if (!fs) {
      fillMode = false;
      if (active) restore(active);
      post(true);
      return;
    }
    const candidate = findBestVideo(fs) || active || findBestVideo();
    if (candidate) {
      active = candidate;
      cover(active, fs !== active);
    }
    post(true);
  }

  document.addEventListener('fullscreenchange', applyFullscreenCover, true);
  document.addEventListener('webkitfullscreenchange', applyFullscreenCover, true);

  const isVideo = e => e.target && e.target.tagName === 'VIDEO';
  document.addEventListener('play', e => {
    if (!isVideo(e)) return;
    active = e.target;
    if (fsElement()) applyFullscreenCover();
    else post(true);
  }, true);
  document.addEventListener('loadedmetadata', e => {
    if (!isVideo(e)) return;
    if (!active && hasRealMedia(e.target)) {
      active = e.target;
      post(true);
    } else if (e.target === active) {
      post(true);
    }
  }, true);
  for (const ev of ['pause', 'ended', 'ratechange', 'seeked', 'durationchange']) {
    document.addEventListener(ev, e => { if (e.target === active) post(true); }, true);
  }
  document.addEventListener('volumechange', e => {
    if (!isVideo(e)) return;
    if (e.target === active || (!e.target.muted && e.target.volume > 0 && !e.target.paused)) {
      active = e.target;
      post(true);
    }
  }, true);
  document.addEventListener('timeupdate', e => {
    if (e.target === active && !active.paused) post(false);
  }, true);

  // Detect already-loaded <video> elements
  const initial = findBestVideo();
  if (initial && hasRealMedia(initial)) {
    active = initial;
    if (fsElement()) applyFullscreenCover();
    else post(true);
  }

  function seek(v, t) {
    const end = isFinite(v.duration) ? v.duration : t;
    v.currentTime = Math.max(0, Math.min(t, end));
  }

  function enterFullscreen() {
    const v = active || findBestVideo();
    if (!v) return;
    active = v;
    cover(v, false);
    if (v.paused && v.play) { try { v.play().catch(() => {}); } catch (_) {} }
    try {
      const req = v.requestFullscreen
        ? v.requestFullscreen({ navigationUI: 'hide' })
        : (v.webkitRequestFullscreen ? v.webkitRequestFullscreen() : null);
      if (req && req.catch) req.catch(() => post(true));
    } catch (_) {}
    post(true);
  }

  function handle(m) {
    if (!m) return;
    if (!active) active = findBestVideo();
    const v = active;
    switch (m.cmd) {
      case 'enter': enterFullscreen(); break;
      case 'coverFs': applyFullscreenCover(); break;
      case 'state': post(true); break;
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
        else if (document.webkitFullscreenElement && document.webkitExitFullscreen) document.webkitExitFullscreen();
        break;
    }
  }

  window.__jhVideo = { handle, get active() { return active; } };
})();
