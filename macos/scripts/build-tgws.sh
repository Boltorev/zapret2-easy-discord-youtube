#!/bin/sh
# Builds our own headless TG WS proxy helper (tgws/tgws_main.py + proxy core)
# into macos/runtime/<subdir>/ZapretTgWsProxy with PyInstaller.
#
# Usage: sh ./scripts/build-tgws.sh [arm64|x86_64]
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH="${1:-$(uname -m)}"
case "$ARCH" in
  arm64|aarch64) SUBDIR="macos-arm64" ;;
  x86_64|amd64)  SUBDIR="macos-x64" ;;
  *) echo "Unsupported architecture: $ARCH (expected arm64 or x86_64)" >&2; exit 1 ;;
esac

PYTHON_BIN="${PYTHON_BIN:-python3}"
VENV="$ROOT/tgws/.build-venv-$ARCH"
WORK="$ROOT/tgws/.pyinstaller-$ARCH"
DIST="$ROOT/tgws/dist-$ARCH"
SPEC="$ROOT/tgws/.spec-$ARCH"
OUT="$ROOT/runtime/$SUBDIR"

mkdir -p "$ROOT/runtime/$SUBDIR"
if [ ! -x "$VENV/bin/python" ]; then
  "$PYTHON_BIN" -m venv "$VENV"
fi
VPY="$VENV/bin/python"
"$VPY" -m pip install --disable-pip-version-check -q --upgrade pip
"$VPY" -m pip install --disable-pip-version-check -q -r "$ROOT/tgws/requirements.txt"

rm -rf "$WORK" "$DIST" "$SPEC"
mkdir -p "$DIST" "$SPEC"
(
  cd "$ROOT/tgws"
  "$VPY" -m PyInstaller \
    --noconfirm --clean --onefile \
    --name ZapretTgWsProxy \
    --distpath "$DIST" \
    --workpath "$WORK" \
    --specpath "$SPEC" \
    --paths "$ROOT/tgws" \
    --collect-all certifi \
    --collect-submodules proxy \
    --collect-submodules httpx \
    --collect-submodules h2 \
    --hidden-import proxy.tg_ws_proxy \
    tgws_main.py
)
cp "$DIST/ZapretTgWsProxy" "$OUT/ZapretTgWsProxy"
chmod +x "$OUT/ZapretTgWsProxy"
echo "Ready: $OUT/ZapretTgWsProxy ($(file "$OUT/ZapretTgWsProxy" 2>/dev/null || true))"
