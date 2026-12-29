#!/usr/bin/env bash
set -euo pipefail

VERSION=""
OUTPUT_DIR="dist"
SKIP_BUILD=0
PORTABLE=0
ARCH=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      if [[ $# -lt 2 ]]; then
        echo "Missing value for --version" >&2
        exit 1
      fi
      VERSION="$2"
      shift 2
      ;;
    --output-dir)
      if [[ $# -lt 2 ]]; then
        echo "Missing value for --output-dir" >&2
        exit 1
      fi
      OUTPUT_DIR="$2"
      shift 2
      ;;
    --arch)
      if [[ $# -lt 2 ]]; then
        echo "Missing value for --arch" >&2
        exit 1
      fi
      ARCH="$2"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --portable)
      PORTABLE=1
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--version <ver>] [--output-dir <dir>] [--arch <arm64|x64>] [--skip-build] [--portable]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$PROJECT_ROOT"

if [[ -z "$ARCH" ]]; then
  RAW_ARCH="$(uname -m)"
  case "$RAW_ARCH" in
    arm64|aarch64) ARCH="arm64" ;;
    x86_64|amd64)  ARCH="x64" ;;
    *)
      echo "Unsupported macOS architecture: $RAW_ARCH" >&2
      exit 1
      ;;
  esac
fi

if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "$PROJECT_ROOT/Cargo.toml" | head -n 1)"
fi
VERSION="${VERSION#v}"
if [[ -z "$VERSION" ]]; then
  echo "Could not determine version from Cargo.toml." >&2
  exit 1
fi
if [[ "$VERSION" == -* ]]; then
  echo "Invalid version '$VERSION'." >&2
  exit 1
fi
if [[ "$OUTPUT_DIR" == -* ]]; then
  echo "Invalid output directory '$OUTPUT_DIR'." >&2
  exit 1
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "Building release binaries (cargo build --release --locked)..."
  cargo build --release --locked
fi

RELEASE_DIR="$PROJECT_ROOT/target/release"
GUI_BIN="$RELEASE_DIR/SnapSubPlayer"
CLI_BIN="$RELEASE_DIR/snapsub"

if [[ ! -f "$GUI_BIN" ]]; then
  echo "Missing release binary: $GUI_BIN" >&2
  exit 1
fi
if [[ ! -f "$CLI_BIN" ]]; then
  echo "Missing release binary: $CLI_BIN" >&2
  exit 1
fi

if [[ "$OUTPUT_DIR" = /* ]]; then
  OUT_ROOT="$OUTPUT_DIR"
else
  OUT_ROOT="$PROJECT_ROOT/$OUTPUT_DIR"
fi
mkdir -p "$OUT_ROOT"

BUNDLE_NAME="SnapSubPlayer-v${VERSION}-macos-${ARCH}"
STAGE_DIR="$OUT_ROOT/$BUNDLE_NAME"
APP_DIR="$STAGE_DIR/SnapSubPlayer.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
ZIP_PATH="$OUT_ROOT/${BUNDLE_NAME}.zip"
SHA_PATH="${ZIP_PATH}.sha256"

rm -rf "$STAGE_DIR" "$ZIP_PATH" "$SHA_PATH"
mkdir -p "$MACOS_DIR"

cp "$GUI_BIN" "$MACOS_DIR/SnapSubPlayer"
cp "$CLI_BIN" "$MACOS_DIR/snapsub"
chmod +x "$MACOS_DIR/SnapSubPlayer" "$MACOS_DIR/snapsub"

cat > "$CONTENTS_DIR/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>SnapSubPlayer</string>
  <key>CFBundleDisplayName</key>
  <string>SnapSubPlayer</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.sevengivings.SnapSubPlayer</string>
  <key>CFBundleExecutable</key>
  <string>SnapSubPlayer</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

cp "$PROJECT_ROOT/README.md" "$STAGE_DIR/README.md"
cp "$PROJECT_ROOT/LICENSE" "$STAGE_DIR/LICENSE"
cp "$PROJECT_ROOT/THIRD_PARTY_NOTICES.md" "$STAGE_DIR/THIRD_PARTY_NOTICES.md"

if [[ "$PORTABLE" -eq 1 ]]; then
  : > "$STAGE_DIR/.portable"
fi

if command -v codesign >/dev/null 2>&1; then
  echo "Applying ad-hoc code signature..."
  codesign --force --deep -s - "$APP_DIR"
fi

echo "Creating archive $ZIP_PATH..."
if command -v ditto >/dev/null 2>&1; then
  ditto -c -k --sequesterRsrc --keepParent "$STAGE_DIR" "$ZIP_PATH"
else
  (cd "$OUT_ROOT" && zip -r -y "$ZIP_PATH" "$BUNDLE_NAME" >/dev/null)
fi

if command -v shasum >/dev/null 2>&1; then
  HASH="$(shasum -a 256 "$ZIP_PATH" | awk '{print $1}')"
elif command -v sha256sum >/dev/null 2>&1; then
  HASH="$(sha256sum "$ZIP_PATH" | awk '{print $1}')"
else
  echo "Neither shasum nor sha256sum found." >&2
  exit 1
fi
printf "%s  %s.zip\n" "$HASH" "$BUNDLE_NAME" > "$SHA_PATH"

DMG_PATH=""
DMG_SHA_PATH=""
DMG_HASH=""
if command -v hdiutil >/dev/null 2>&1; then
  DMG_PATH="$OUT_ROOT/${BUNDLE_NAME}.dmg"
  DMG_SHA_PATH="${DMG_PATH}.sha256"
  DMG_STAGE_DIR="$OUT_ROOT/${BUNDLE_NAME}-dmg"
  rm -rf "$DMG_PATH" "$DMG_SHA_PATH" "$DMG_STAGE_DIR"
  cp -R "$STAGE_DIR" "$DMG_STAGE_DIR"
  ln -s /Applications "$DMG_STAGE_DIR/Applications"

  echo "Creating disk image $DMG_PATH..."
  hdiutil_ok=0
  for attempt in 1 2 3; do
    rm -f "$DMG_PATH"
    if hdiutil create \
      -volname "SnapSubPlayer v${VERSION}" \
      -srcfolder "$DMG_STAGE_DIR" \
      -ov \
      -format UDZO \
      -imagekey zlib-level=9 \
      "$DMG_PATH"; then
      hdiutil_ok=1
      break
    fi
    echo "hdiutil create failed (attempt ${attempt}/3); retrying in 3s..." >&2
    sleep 3
  done
  rm -rf "$DMG_STAGE_DIR"
  if [[ "$hdiutil_ok" -ne 1 ]]; then
    echo "hdiutil create failed after 3 attempts." >&2
    exit 1
  fi

  DMG_HASH="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
  printf "%s  %s.dmg\n" "$DMG_HASH" "$BUNDLE_NAME" > "$DMG_SHA_PATH"
fi

rm -rf "$STAGE_DIR"

SIZE_HUMAN="$(du -h "$ZIP_PATH" | awk '{print $1}')"
echo ""
echo "Package created successfully:"
echo "  Archive : $ZIP_PATH ($SIZE_HUMAN)"
echo "  SHA-256 : $HASH"
echo "  Checksum: $SHA_PATH"
if [[ -n "$DMG_PATH" ]]; then
  DMG_SIZE_HUMAN="$(du -h "$DMG_PATH" | awk '{print $1}')"
  echo "  DMG     : $DMG_PATH ($DMG_SIZE_HUMAN)"
  echo "  DMG SHA : $DMG_HASH"
  echo "  DMG Sum : $DMG_SHA_PATH"
fi
echo "  Portable: $([[ "$PORTABLE" -eq 1 ]] && echo "True" || echo "False")"
