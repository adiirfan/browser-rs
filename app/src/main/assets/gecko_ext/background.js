// Background script: bridges GeckoView subresource requests to Rust jellyblock & stream sniffer.
(() => {
  function isMediaCandidate(url) {
    if (!url || !(url.startsWith('http://') || url.startsWith('https://'))) return false;
    const path = url.split(/[?#]/)[0].toLowerCase();
    if (!(path.endsWith('.m3u8') || path.endsWith('.mp4') || path.endsWith('.webm'))) return false;
    if (path.includes('preview') || path.includes('thumb') || path.includes('sprite') || path.includes('teaser')) return false;
    return true;
  }

  function acceptForType(t) {
    switch (t) {
      case 'script': return 'application/javascript';
      case 'stylesheet': return 'text/css';
      case 'image': case 'imageset': return 'image/*';
      case 'xmlhttprequest': case 'fetch': return 'application/json';
      case 'sub_frame': return 'text/html';
      case 'media': return 'video/*';
      default: return '*/*';
    }
  }

  const decisionCache = new Map();
  const MAX_CACHE = 800;

  function cacheKey(url, page, type) {
    const u = url.split(/[?#]/)[0];
    let pHost = '';
    try { pHost = page ? new URL(page).hostname : ''; } catch (_) {}
    return pHost + '|' + type + '|' + u;
  }

  browser.webRequest.onBeforeRequest.addListener(
    (details) => {
      if (details.type === 'main_frame') return {};
      const url = details.url || '';
      if (!url.startsWith('http://') && !url.startsWith('https://')) return {};
      const ancestors = details.frameAncestors;
      const topDoc = ancestors && ancestors.length ? ancestors[ancestors.length - 1].url : '';
      const page = topDoc || details.documentUrl || details.originUrl || '';
      if (isMediaCandidate(url)) {
        try {
          browser.runtime.sendNativeMessage('holobrowser', { type: 'sniff', url, page }).catch(() => {});
        } catch (_) {}
      }
      const key = cacheKey(url, page, details.type);
      if (decisionCache.has(key)) {
        return decisionCache.get(key) ? { cancel: true } : {};
      }
      return browser.runtime
        .sendNativeMessage('holobrowser', {
          type: 'checkBlock',
          url,
          page,
          accept: acceptForType(details.type)
        })
        .then((blocked) => {
          const b = blocked === true;
          if (!b) {
            if (decisionCache.size >= MAX_CACHE) decisionCache.clear();
            decisionCache.set(key, false);
          }
          return b ? { cancel: true } : {};
        })
        .catch(() => ({}));
    },
    {
      urls: ['<all_urls>'],
      types: ['script', 'stylesheet', 'font', 'image', 'imageset', 'xmlhttprequest', 'sub_frame', 'media', 'ping', 'beacon', 'object', 'websocket', 'other']
    },
    ['blocking']
  );
})();
