"""Runs yt-dlp for the browser: lists the qualities of a video, finds a link to play, or downloads it.

Jobs come in through start() as JSON and answers go out through _holo.event().
Only files an iPhone can play are offered: H.264 or H.265 pictures with AAC sound.
"""
import http.cookiejar
import json
import os
import re
import shutil
import sys
import threading
import time
import urllib.parse

import _holo

WORK = os.environ['HOLO_YTDLP_WORK']
KEEP_SECONDS = 300
MAX_TRIES = 3

_yt = None
_yt_lock = threading.Lock()
_found = {}  # page address -> (time, attempt, info)
_cancelled = set()


def start(text):
    job = json.loads(text)
    if job['kind'] == 'cancel':
        _cancelled.add(job['id'])
        return
    # The YouTube puzzle needs far more room than a normal thread has
    threading.stack_size(16 << 20)
    threading.Thread(target=_run, args=(job,), daemon=True).start()


def _send(type_, **fields):
    _holo.event(json.dumps({'type': type_, **fields}))


def _note(e):
    print('yt-dlp:', repr(e)[:300], file=sys.stderr)


def _run(job):
    try:
        JOBS[job['kind']](job)
    except Exception as e:
        _note(e)
        FAILED[job['kind']](job, plain_error(e))


# ---- yt-dlp ----

def yt():
    """yt-dlp takes about a second to load, so only when first needed."""
    global _yt
    with _yt_lock:
        if _yt is None:
            _yt = _load()
    return _yt


def _load():
    import yt_dlp
    import yt_dlp.aes
    import yt_dlp.cookies
    import yt_dlp.downloader.fragment
    import yt_dlp.extractor.youtube  # noqa: F401
    from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP
    from yt_dlp.extractor.youtube.jsc.provider import (
        JsChallengeProviderError,
        register_preference,
        register_provider,
    )
    from yt_dlp.extractor.youtube.pot._provider import BuiltinIEContentProvider
    from yt_dlp.globals import supported_js_runtimes
    from yt_dlp.utils._jsruntime import JsRuntime, JsRuntimeInfo

    for mod in (yt_dlp.aes, yt_dlp.cookies, yt_dlp.downloader.fragment):
        mod.aes_cbc_decrypt_bytes = lambda data, key, iv: _holo.aes_cbc(bytes(data), bytes(key), bytes(iv))

    class AppleRuntime(JsRuntime):
        def _info(self):
            return JsRuntimeInfo('javascriptcore', 'built in', '1', (1,), True)

    supported_js_runtimes.value['javascriptcore'] = AppleRuntime

    @register_provider
    class JavaScriptCoreJCP(EJSBaseJCP, BuiltinIEContentProvider):
        PROVIDER_NAME = 'javascriptcore'
        JS_RUNTIME_NAME = 'javascriptcore'

        def _run_js_runtime(self, stdin, /):
            out, err = _holo.eval_js(stdin)
            if err:
                raise JsChallengeProviderError(err)
            return out

    @register_preference(JavaScriptCoreJCP)
    def _first(provider, requests):
        return 2000

    return yt_dlp


class _Quiet:
    def debug(self, msg):
        pass

    info = warning = error = debug


def _ydl(ctx, attempt, folder=None, hook=None):
    opts = {
        'js_runtimes': {'javascriptcore': {}},
        'logger': _Quiet(),
        'noprogress': True,
        'noplaylist': True,
        'playlist_items': '1',
        'format': 'bv*/ba/b',
        'cachedir': os.path.join(WORK, 'cache'),
        'socket_timeout': 20,
        'retries': 10,
        'fragment_retries': 10,
        'concurrent_fragment_downloads': 8,
        'fixup': 'never',
        'outtmpl': os.path.join(folder or WORK, '%(format_id)s.%(ext)s'),
        'progress_hooks': [hook] if hook else [],
    }
    how, _ = attempt
    if how != 'plain' and ctx.get('ua'):
        opts['http_headers'] = {'User-Agent': ctx['ua']}
    if how == 'direct':
        opts['force_generic_extractor'] = True
        opts['http_headers'] = {**opts.get('http_headers', {}), 'Referer': ctx['page']}
    y = yt().YoutubeDL(opts)
    if how != 'plain':
        for domain, path, secure, expires, name, value in ctx.get('cookies') or ():
            y.cookiejar.set_cookie(http.cookiejar.Cookie(
                0, name, value, None, False, domain, True, domain.startswith('.'), path, True,
                bool(secure), int(expires) or None, not expires, None, None, {}))
    return y


def _attempts(ctx):
    """Without your logins first; then as you; then the video link the page itself is using."""
    page = ctx['page']
    host = (urllib.parse.urlsplit(page).hostname or '').lower()
    yield 'plain', page
    if vimeo := re.match(r'https?://(?:www\.)?vimeo\.com/(\d+)', page):
        # Its normal pages want a login, but the player other sites embed often doesn't
        yield 'plain', 'https://player.vimeo.com/video/' + vimeo[1]
    if any(f'.{host}'.endswith('.' + c[0].lstrip('.').lower()) for c in ctx.get('cookies') or ()):
        yield 'cookies', page
    for link in ctx.get('direct') or ():
        yield 'direct', link


def _worth(info):
    """How good the best playable version is"""
    return max((_side(f) + 1 for f in usable(info) if _verdict(f.get('vcodec'), GOOD_VIDEO)), default=0), len(usable(info))


def find(ctx, skip=()):
    """The video on the page, as (which attempt found it, yt-dlp's description of it)."""
    page = ctx['page']
    known = _found.get(page)
    if known and known[1] not in skip and time.time() - known[0] < KEEP_SECONDS:
        # A feed keeps its address while you scroll from one video to the next
        if known[1][0] != 'direct' or known[1][1] in (ctx.get('direct') or ()):
            return known[1], known[2]
    first_error = None
    attempts = list(_attempts(ctx))
    # Those didn't work: try the others, then ask them for new links
    attempts = [a for a in attempts if a not in skip] + [a for a in attempts if a in skip]
    links = []
    for attempt in attempts:
        if links and attempt[0] != 'direct':
            break
        try:
            with _ydl(ctx, attempt) as y:
                info = y.extract_info(attempt[1], download=False)
            while info and info.get('_type') in ('playlist', 'multi_video'):
                info = next((e for e in info.get('entries') or () if e), None)
            if info and usable(info):
                if attempt[0] == 'direct':
                    # Reddit adds " : r/videos" to its page titles, YouTube " - YouTube"
                    title = re.sub(r'\s+(: r/\w+|[-|] (YouTube|Videos & Movies on Vimeo))$', '', ctx.get('title') or '')
                    info['title'] = title or info.get('title')
                    # Some of these are only parts of the video, so compare them all
                    links.append((attempt, info))
                    continue
                return _keep(page, attempt, info)
            first_error = first_error or ValueError('no video')
        except Exception as e:
            first_error = first_error or e
    if links:
        return _keep(page, *max(links, key=lambda x: (x[0] not in skip, _worth(x[1]))))
    raise first_error


def _keep(page, attempt, info):
    _found.clear()
    _found[page] = time.time(), attempt, info
    return attempt, info


# ---- Choosing what to download ----

GOOD_VIDEO = re.compile(r'avc|h264|hvc|hev|h265|mp4v')
GOOD_AUDIO = re.compile(r'mp4a|aac|mp3|alac|[ae]c-?3')


def _verdict(codec, good):
    """2 = plays, 1 = the site doesn't say, 0 = an iPhone can't play it"""
    if codec in (None, ''):
        return 1
    return 2 if good.match(codec.lower()) else 0


def usable(info):
    out = []
    for f in info.get('formats') or ([info] if info.get('url') else []):
        if f.get('has_drm') or not re.match(r'https?|m3u8|http_dash', f.get('protocol') or 'https'):
            continue
        if f.get('vcodec') == 'none' and f.get('acodec') == 'none':
            continue
        out.append(f)
    return out


def _side(f):
    """The number people call the quality by: 1080 for 1920x1080, also when held upright"""
    sides = [n for n in (f.get('width'), f.get('height')) if n]
    return min(sides) if sides else 0


def options(info):
    """Everything that could be downloaded, best first: [(quality, plays, [parts])]"""
    formats = usable(info)
    sounds = [f for f in formats if f.get('vcodec') == 'none']
    sounds = [f for f in sounds if f.get('ext') != 'webm' and _verdict(f.get('acodec'), GOOD_AUDIO)]
    original = [f for f in sounds if (f.get('language_preference') or -1) >= 0 and 'DRC' not in (f.get('format_note') or '')]
    # yt-dlp lists the best last; one known to play beats one the site doesn't describe
    sounds = original or sounds or [None]
    sound = next((f for f in reversed(sounds) if f and _verdict(f.get('acodec'), GOOD_AUDIO) == 2), sounds[-1])
    out = []
    for order, f in enumerate(formats):
        if f.get('vcodec') == 'none':
            continue
        plays = 0 if f.get('ext') in ('webm', 'gif', 'flv') else _verdict(f.get('vcodec'), GOOD_VIDEO)
        parts = [f]
        if f.get('acodec') == 'none' and sound:
            parts.append(sound)
        elif f.get('acodec') != 'none':
            plays = min(plays, _verdict(f.get('acodec'), GOOD_AUDIO))
        direct = not (f.get('protocol') or '').startswith('m3u8')
        out.append(((plays > 0, _side(f), direct and len(parts) == 1, direct, order), plays, parts))
    out.sort(key=lambda o: o[0], reverse=True)
    return [(key[1], plays, parts) for key, plays, parts in out], sound


def _size(parts, info):
    total = 0
    for f in parts:
        n = f.get('filesize') or f.get('filesize_approx')
        if not n and f.get('tbr') and info.get('duration'):
            n = f['tbr'] * 125 * info['duration']
        if not n:
            return 0
        total += n
    return total


def _size_text(n):
    if not n:
        return ''
    return f', about {n / 1e9:.1f} GB' if n >= 1e9 else f', about {max(1, round(n / 1e6))} MB'


def list_formats(job):
    _, info = find(job)
    videos, sound = options(info)
    rows, seen = [], set()
    for side, plays, parts in videos:
        # Sizes the site doesn't tell are only worth showing when it tells none
        if side in seen or (rows and not (plays and side)):
            continue
        seen.add(side)
        label = f'{side}p' if side else 'Best quality'
        detail = 'MP4 video' + ('' if len(parts) == 2 or parts[0].get('acodec') != 'none' else ' without sound')
        if not plays:
            detail = 'May not play on this iPhone'
        rows.append({'label': label, 'selector': str(side), 'detail': detail + _size_text(_size(parts, info))})
    if len(rows) > 5:
        # Room for five: keep the best four and the smallest
        rows = [*rows[:4], rows[-1]]
    if sound:
        rows.append({'label': 'Audio only', 'selector': 'bestaudio',
                     'detail': 'Sound only' + _size_text(_size([sound], info))})
    if not rows:
        raise ValueError('no video')
    _send('formats', page=job['page'], title=info.get('title') or job.get('title') or 'Video', formats=rows, error='')


def find_stream(job):
    """A link the player can open by itself, so picture and sound must come together."""
    _, info = find(job)
    formats = usable(info)
    live = [f for f in formats if f.get('manifest_url') and (f.get('protocol') or '').startswith('m3u8')
            and f.get('vcodec') != 'none' and _verdict(f.get('vcodec'), GOOD_VIDEO)]
    videos, sound = options(info)
    single = next((o for o in videos if o[1] and len(o[2]) == 1), None)
    url = ''
    if live and (not single or max(map(_side, live)) > single[0]):
        url = live[-1]['manifest_url']
    elif single:
        url = single[2][0]['url']
    elif not videos and sound:
        url = sound['url']
    if not url:
        raise ValueError('This video can only be downloaded, not played from the site')
    _send('stream', page=job['page'], title=info.get('title') or '', url=url, error='')


# ---- Downloading ----

class Cancelled(BaseException):
    """Not an Exception, so yt-dlp doesn't treat it as something to retry"""


def _check_cancel(job):
    if job['id'] in _cancelled:
        raise Cancelled


def download(job):
    # 'try' is emptied before each attempt; the rest of the folder lasts for the whole job
    folder = os.path.join(WORK, 'jobs', str(job['id']))
    try:
        _download(job, os.path.join(folder, 'try'))
    except Cancelled:
        pass
    finally:
        _cancelled.discard(job['id'])
        shutil.rmtree(folder, ignore_errors=True)
        _send('ended', id=job['id'])


def _candidates(info, choice):
    videos, sound = options(info)
    if choice == 'bestaudio':
        return [[sound]] if sound else []
    want = int(choice)
    # The chosen quality, then the next ones down, and last those an iPhone probably can't play
    fits = [o for o in videos if o[0] <= want] or videos
    fits.sort(key=lambda o: o[1] == 0)
    return [parts for _, _, parts in fits]


def _download(job, folder):
    last_error = None
    kept = None
    tried = []
    for _ in range(3):
        try:
            attempt, info = find(job, skip=tried)
        except Exception as e:
            raise last_error or e
        tried.append(attempt)
        for parts in _candidates(info, job['choice'])[:MAX_TRIES]:
            _check_cancel(job)
            shutil.rmtree(folder, ignore_errors=True)
            os.makedirs(folder)
            try:
                path = _assemble(job, info, parts, _fetch(job, attempt, info, parts, folder), folder)
            except Exception as e:
                _note(e)
                last_error = last_error or e
                continue
            _check_cancel(job)
            plays = _holo.playable(path, job['choice'] != 'bestaudio')
            if plays > 0:
                return _deliver(job, info, path)
            if plays < 0:
                last_error = last_error or ValueError('no video')
                continue
            if not kept:
                # Better than nothing if no other version plays either
                kept = os.path.join(os.path.dirname(folder), 'kept' + os.path.splitext(path)[1])
                os.replace(path, kept)
        if kept:
            _deliver(job, info, kept)
            _send('toast', text="Saved, but this iPhone may not be able to play it")
            return
    raise last_error or ValueError('no video')


def _fetch(job, attempt, info, parts, folder):
    sizes = [_size([p], info) for p in parts]
    done = {}
    last = [0.0]

    def hook(d):
        _check_cancel(job)
        if d['status'] not in ('downloading', 'finished'):
            return
        key = d.get('filename')
        total = d.get('total_bytes') or d.get('total_bytes_estimate') or 0
        done[key] = d.get('downloaded_bytes') or total, total
        if d['status'] == 'finished' or time.time() - last[0] > .25:
            last[0] = time.time()
            got = sum(n for n, _ in done.values())
            goal = sum(t for _, t in done.values()) + sum(sizes[len(done):])
            _send('progress', id=job['id'], done=int(got), total=int(max(got, goal)))

    with _ydl(job, attempt, folder, hook) as y:
        y.format_selector = y.build_format_selector(','.join(p['format_id'] for p in parts))
        res = y.process_ie_result(dict(info), download=True)
    paths = [r['filepath'] for r in res.get('requested_downloads') or ()]
    if len(paths) != len(parts) or not all(map(os.path.exists, paths)):
        raise OSError('the download did not finish')
    return paths


def _is_stream(path):
    """MPEG-TS pieces or bare AAC sound, which iPhones don't open from disk"""
    with open(path, 'rb') as f:
        head = f.read(188 * 12)
    return (any(head[i::188][:4] == b'GGGG' for i in range(188 * 8))
            or head[:3] == b'ID3' and b'com.apple.streaming' in head
            or head[:1] == b'\xff' and head[1:2] and head[1] & 0xf6 == 0xf0)


def _must(err):
    if err:
        raise OSError(err)


def _assemble(job, info, parts, paths, folder):
    sound_only = parts[0].get('vcodec') == 'none'
    out = os.path.join(folder, 'whole' + ('.m4a' if sound_only else '.mp4'))
    streams = [_is_stream(p) for p in paths]
    if all(streams):
        _must(_holo.repack(paths, out))
        return out
    for i, p in enumerate(paths):
        if streams[i]:
            _must(_holo.repack([p], p + '.mp4'))
            paths[i] = p + '.mp4'
    if len(paths) > 1 or (parts[0].get('container') or '').endswith('_dash'):
        _must(_holo.join(paths, out, float(info.get('duration') or 0)))
        return out
    return paths[0]


def _deliver(job, info, path):
    ext = os.path.splitext(path)[1]
    title = re.sub(r'[/\\:*?"<>|\x00-\x1f]', '_', job.get('title') or info.get('title') or '').strip(' .')
    # File names may take 255 bytes, and emoji or Chinese need several each
    title = title[:70].encode()[:180].decode(errors='ignore').strip() or 'video'
    name, n = title + ext, 2
    while os.path.exists(os.path.join(job['folder'], name)):
        name, n = f'{title} ({n}){ext}', n + 1
    shutil.move(path, os.path.join(job['folder'], name))
    _send('done', id=job['id'], name=name, size=os.path.getsize(os.path.join(job['folder'], name)))


# ---- Errors people can act on ----

REASONS = [
    (r'drm', "This video is copy-protected, so it can't be downloaded"),
    (r'not a bot|log.?in|sign.?in|cookies|authenticat|private|members|subscri|age.?restrict|confirm your age',
     'This site wants you to log in. Log in on the page, then try again'),
    (r'geo|not (made )?available in your (country|region)|your country', "This video isn't available in your country"),
    (r'impersonat|cloudflare|http error 403|forbidden|captcha', 'This site blocks video downloads'),
    (r'http error 429|too many requests|rate.?limit', 'The site is asking to slow down. Try again in a few minutes'),
    (r'timed? ?out|unreachable|resolve|nodename|connection|network|offline|ssl', "Couldn't reach the site. Check your connection"),
    (r'no space', 'The iPhone is full. Free up some space, then try again'),
    (r'unsupported url|no video|no media|requested format', 'No video found on this page'),
    (r'unavailable|removed|deleted|http error 404|not found', 'This video is no longer available'),
]


def plain_error(e):
    text = str(e) or type(e).__name__
    for pattern, reason in REASONS:
        if re.search(pattern, text, re.I):
            return reason
    text = re.sub(r'^(ERROR:\s*)?(\[[^\]]+\]\s*)?([\w-]+:\s)?', '', text)
    return re.split(r'\s*[;.]\s*(?:please report|see\s+http|use --)', text, flags=re.I)[0][:160]


JOBS = {'formats': list_formats, 'stream': find_stream, 'download': download}
FAILED = {
    'formats': lambda job, why: _send('formats', page=job['page'], title=job.get('title') or 'Video', formats=[], error=why),
    'stream': lambda job, why: _send('stream', page=job['page'], title='', url='', error=why),
    'download': lambda job, why: _send('failed', id=job['id'], error=why),
}
