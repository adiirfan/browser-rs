// Non-invasive HTML5 video monitor for Holo Browser:
// Reports playback state for MediaSession & timestamp handoff without ever
// hiding or overriding the website's own video player controls.
(() => {
  if (window.__jhVideo) return;

  const EVERY_MS = 600;
  let active = null;
  let lastPost = 0;
  let pending = null;

  function directSrc(src) {
    if (!src || src.startsWith('data:') || src.startsWith('blob:')) return '';
    if (/^https?:/i.test(src)) return src;
    return '';
  }

  function snapshot(v) {
    const src = v.currentSrc || v.src || '';
    return {
      type: 'state',
      playing: !v.paused && !v.ended,
      time: v.currentTime || 0,
      duration: isFinite(v.duration) ? v.duration : -1,
      rate: v.playbackRate || 1,
      src: directSrc(src),
      page: location.href,
      fullscreen: !!(document.fullscreenElement || document.webkitFullscreenElement),
      title: document.title || '',
    };
  }

  function post(force) {
    const ch = window.jhVideo;
    if (!active || !ch) return;
    const now = Date.now();
    if (!force && now - lastPost < EVERY_MS) {
      if (!pending) pending = setTimeout(() => { pending = null; post(true); }, EVERY_MS - (now - lastPost));
      return;
    }
    if (pending) { clearTimeout(pending); pending = null; }
    lastPost = now;
    try { ch.postMessage(JSON.stringify(snapshot(active))); } catch (e) {}
  }

  const isVideo = e => e.target && e.target.tagName === 'VIDEO';
  const hasRealMedia = v => {
    if (!v) return false;
    const src = v.currentSrc || v.src || (v.querySelector && v.querySelector('source[src]') ? '1' : '');
    if (!src) return false;
    return (isFinite(v.duration) && v.duration > 3) || (v.videoWidth || 0) >= 240 || !!v.controls;
  };
  document.addEventListener('play', e => {
    if (!isVideo(e)) return;
    active = e.target;
    post(true);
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
  document.addEventListener('timeupdate', e => {
    if (e.target === active && !active.paused) post(false);
  }, true);

  // Detect already-loaded <video> elements present before video.js was injected
  try {
    const vids = document.querySelectorAll('video');
    for (let i = 0; i < vids.length; i++) {
      if (hasRealMedia(vids[i])) {
        active = vids[i];
        post(true);
        break;
      }
    }
  } catch (e) {}

  function seek(v, t) {
    const end = isFinite(v.duration) ? v.duration : t;
    v.currentTime = Math.max(0, Math.min(t, end));
  }

  function handle(m) {
    const v = active;
    if (!v || !m) return;
    switch (m.cmd) {
      case 'pause': v.pause(); break;
      case 'toggle': if (v.paused || v.ended) v.play().catch(() => {}); else v.pause(); break;
      case 'seekBy': seek(v, (v.currentTime || 0) + (m.s || 0)); break;
      case 'seekTo': seek(v, m.t || 0); break;
      case 'rate': v.playbackRate = m.v || 1; break;
      case 'exit':
        if (document.fullscreenElement && document.exitFullscreen) document.exitFullscreen().catch(() => {});
        else if (document.webkitFullscreenElement && document.webkitExitFullscreen) document.webkitExitFullscreen();
        break;
    }
  }

  window.__jhVideo = { handle, get active() { return active; } };
})();
