#!/bin/sh
# Builds a self-contained "Zapret2 Easy.app" macOS bundle.
#
# Usage (on macOS, after `cargo build --release`):
#   sh ./scripts/build-macos-app.sh [arm64|x86_64|universal] [path/to/Zapret2Easy]
#
# Runtimes (hev-socks5-tunnel from fetch-runtime.sh, ZapretTgWsProxy from
# build-tgws.sh) are looked up in macos/runtime/macos-arm64 and macos-x64.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REPO="$(cd "$ROOT/.." && pwd)"
ARCH="${1:-$(uname -m)}"
case "$ARCH" in
  arm64|aarch64) ARCH="arm64" ;;
  x86_64|amd64)  ARCH="x86_64" ;;
  universal)     ARCH="universal" ;;
  *) echo "Unsupported architecture: $ARCH (expected arm64, x86_64 or universal)" >&2; exit 1 ;;
esac

if [ "$ARCH" = "universal" ]; then
  RUNTIME_SUBDIRS="macos-arm64 macos-x64"
else
  if [ "$ARCH" = "arm64" ]; then
    RUNTIME_SUBDIRS="macos-arm64"
  else
    RUNTIME_SUBDIRS="macos-x64"
  fi
fi

BIN="${2:-${CARGO_TARGET_DIR:-$ROOT/target}/release/Zapret2Easy}"
if [ ! -x "$BIN" ]; then
  echo "Binary not found or not executable: $BIN" >&2
  echo "Build it first: cargo build --release --manifest-path \"$ROOT/Cargo.toml\"" >&2
  exit 1
fi

OUT="$ROOT/dist/Zapret2-Easy-$ARCH"
APP="$OUT/Zapret2 Easy.app"
rm -rf "$OUT"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/data"

cp "$BIN" "$APP/Contents/MacOS/Zapret2Easy"
chmod +x "$APP/Contents/MacOS/Zapret2Easy"

# TUN dataplane and Telegram helper for each architecture.
for sub in $RUNTIME_SUBDIRS; do
  DEST="$APP/Contents/MacOS/runtime/$sub"
  mkdir -p "$DEST"
  HEV="$ROOT/runtime/$sub/hev-socks5-tunnel"
  if [ -f "$HEV" ]; then
    cp "$HEV" "$DEST/hev-socks5-tunnel"
    chmod +x "$DEST/hev-socks5-tunnel"
  else
    echo "Warning: $HEV not found; TUN mode for $sub will be unavailable." >&2
  fi
  TGWS="$ROOT/runtime/$sub/ZapretTgWsProxy"
  if [ -f "$TGWS" ]; then
    cp "$TGWS" "$DEST/ZapretTgWsProxy"
    chmod +x "$DEST/ZapretTgWsProxy"
  else
    echo "Warning: $TGWS not found; Telegram tab will be unavailable for $sub." >&2
  fi
done

# Third-party notices for the bundled own TG WS helper core.
mkdir -p "$APP/Contents/Resources/data/licenses"
if [ -f "$ROOT/tgws/LICENSE-flowseal-tg-ws-proxy.txt" ]; then
  cp "$ROOT/tgws/LICENSE-flowseal-tg-ws-proxy.txt" "$APP/Contents/Resources/data/licenses/"
fi

# zapret2-easy data: presets are loaded from Contents/Resources/data/presets.
for item in presets lists fake VERSION README.md CHANGELOG.md LICENSE PRESETS.md THIRD_PARTY_NOTICES.md; do
  if [ -e "$REPO/$item" ]; then
    cp -R "$REPO/$item" "$APP/Contents/Resources/data/$item"
  fi
done

# Icon (icns from PNG via Apple's tools when available).
ICON_ENTRY=""
if [ -f "$ROOT/assets/AppIcon.png" ] && command -v iconutil >/dev/null 2>&1; then
  ICONSET="$OUT/AppIcon.iconset"
  mkdir -p "$ICONSET"
  PNG="$ROOT/assets/AppIcon.png"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$PNG" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null 2>&1 || true
    dbl=$((size * 2))
    sips -z "$dbl" "$dbl" "$PNG" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null 2>&1 || true
  done
  if iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns" >/dev/null 2>&1; then
    ICON_ENTRY="	<key>CFBundleIconFile</key>
	<string>AppIcon</string>"
  fi
fi

VERSION="1.5.5"
if [ -f "$REPO/VERSION" ]; then
  V="$(sed -n 's/^[[:space:]]*easy[[:space:]]*=[[:space:]]*//p' "$REPO/VERSION" | head -n 1)"
  [ -n "$V" ] && VERSION="$V"
fi

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>Zapret2 Easy</string>
	<key>CFBundleDisplayName</key>
	<string>Zapret2 Easy</string>
	<key>CFBundleIdentifier</key>
	<string>com.boltorev.zapret2easy</string>
	<key>CFBundleExecutable</key>
	<string>Zapret2Easy</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>${VERSION}</string>
	<key>CFBundleVersion</key>
	<string>${VERSION}</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
${ICON_ENTRY}
</dict>
</plist>
EOF

# Ad-hoc sign the bundle (helpers are spawned from inside the bundle).
if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
fi

ZIP="$ROOT/dist/Zapret2-Easy-macOS-$ARCH.zip"
rm -f "$ZIP"
( cd "$OUT" && zip -qr "$ZIP" "Zapret2 Easy.app" )
echo "Built: $APP"
echo "Archive: $ZIP"
