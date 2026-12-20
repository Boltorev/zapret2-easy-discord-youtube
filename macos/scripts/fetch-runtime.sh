#!/bin/sh
# Downloads the macOS TUN runtime:
#   - hev-socks5-tunnel (socks5 dataplane)
#
# The Telegram WS proxy helper is our own headless build (see tgws/ and
# scripts/build-tgws.sh) and is NOT downloaded from Flowseal releases.
set -eu

HEV_VERSION="${HEV_VERSION:-2.20.0}"
ARCH="${1:-$(uname -m)}"
case "$ARCH" in
    arm64|aarch64)
        ASSET="hev-socks5-tunnel-darwin-arm64"
        SUBDIR="macos-arm64"
        ;;
    x86_64|amd64)
        ASSET="hev-socks5-tunnel-darwin-x86_64"
        SUBDIR="macos-x64"
        ;;
    *)
        echo "Unsupported architecture: $ARCH (expected arm64 or x86_64)" >&2
        exit 1
        ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUNTIME="$ROOT/runtime/$SUBDIR"
mkdir -p "$RUNTIME"

HEV="$RUNTIME/hev-socks5-tunnel"
if [ ! -s "$HEV" ]; then
    URL="https://github.com/heiher/hev-socks5-tunnel/releases/download/$HEV_VERSION/$ASSET"
    echo "Downloading $URL"
    curl -fL --retry 3 "$URL" -o "$HEV"
fi
chmod +x "$HEV"
echo "Ready: $HEV"
