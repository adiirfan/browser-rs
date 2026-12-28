#!/usr/bin/env bash
# Fetch what "Download with yt-dlp" needs in the iPhone app, into ios/prebuilt/ytdlp:
#  - Python for iOS (BeeWare's build), trimmed
#  - yt-dlp itself, the same version the Android app ships
#  - the list of trusted certificates (iOS doesn't share its own with Python)
# Every download is pinned and checked. Results are git-ignored. Runs on Linux and on a Mac.
set -euo pipefail
cd "$(dirname "$0")/.."

PY_TAG=3.14-b16
PY_FILE=Python-3.14-iOS-support.b16.tar.gz
PY_SHA=6325ff19b7ec06d0d90b882903d24000ff6935f1e8936674a100c6115cca26f2
YTDLP_VERSION=2026.11.23
YTDLP_SHA=e8665ed64d6b9172773e812f891fb707a0cb1ee8d9ef4fc1acb00cabee4c5256
CA_FILE=cacert-2026-12-03.pem
CA_SHA=e356a5219f234da64b8589947e3a6f1ed9fc0906358c8d354d804bf3c0ff2f12

CACHE=ytdlp/cache
OUT=ios/prebuilt/ytdlp
mkdir -p "$CACHE"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
fetch() { # url file sha
    if [ ! -s "$2" ] || [ "$(sha "$2")" != "$3" ]; then
        curl -fsSL --max-time 600 -o "$2.part" "$1"
        [ "$(sha "$2.part")" = "$3" ] || { echo "$1 is not the file we expect" >&2; exit 1; }
        mv "$2.part" "$2"
    fi
}

stamp="$PY_SHA $YTDLP_SHA $CA_SHA 1"
if [ "$(cat "$OUT/stamp" 2>/dev/null)" = "$stamp" ]; then
    exit 0
fi

fetch "https://github.com/beeware/Python-Apple-support/releases/download/$PY_TAG/$PY_FILE" "$CACHE/$PY_FILE" "$PY_SHA"
fetch "https://github.com/yt-dlp/yt-dlp/releases/download/$YTDLP_VERSION/yt-dlp" "$CACHE/yt-dlp-$YTDLP_VERSION" "$YTDLP_SHA"
fetch "https://curl.se/ca/$CA_FILE" "$CACHE/$CA_FILE" "$CA_SHA"

rm -rf "$OUT"
mkdir -p "$OUT/app"
tar -xzf "$CACHE/$PY_FILE" -C "$OUT" Python.xcframework
# A program with a header in front of a zip; unzip warns about the header and returns 1
unzip -q "$CACHE/yt-dlp-$YTDLP_VERSION" 'yt_dlp/*' 'yt_dlp_ejs/*' -d "$OUT/app" 2>/dev/null || [ $? -eq 1 ]
[ -f "$OUT/app/yt_dlp/YoutubeDL.py" ]
cp "$CACHE/$CA_FILE" "$OUT/app/cacert.pem"

# Trim what yt-dlp never uses
cd "$OUT/Python.xcframework"
rm -rf ios-arm64_x86_64-simulator/lib-x86_64
for lib in lib/python3.14 ios-*/lib-arm64/python3.14; do
    for d in test idlelib tkinter turtledemo turtle.py ensurepip pydoc_data lib2to3 venv; do
        rm -rf "${lib:?}/$d"
    done
    for m in '_test*' 'xx*' '_xx*' '_ctypes_test*' _dbm _lsprof _remote_debugging '_interp*'; do
        find "$lib" -path '*/lib-dynload/*' -name "$m.*" -exec rm -f {} +
    done
done
cd - >/dev/null
find "$OUT" -name __pycache__ -type d -prune -exec rm -rf {} +
echo "$stamp" > "$OUT/stamp"
