#!/usr/bin/env bash
set -euo pipefail

LANG_CODE="${1:-ja}"
MODEL="${2:-7b}"
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if ! command -v mpv >/dev/null 2>&1 || ! command -v ffmpeg >/dev/null 2>&1; then
  echo "Installing mpv and ffmpeg via Homebrew..."
  brew install mpv ffmpeg
fi

RUNTIME_DIR="$PROJECT_ROOT/runtime/llama"
mkdir -p "$RUNTIME_DIR"
if [ ! -x "$RUNTIME_DIR/llama-server" ]; then
  echo "Fetching latest llama.cpp macOS arm64 (Metal) release..."
  URL="$(curl -sL https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10 \
    | python3 -c 'import json,sys
rels=json.load(sys.stdin)
for r in rels:
    for a in r.get("assets",[]):
        if "bin-macos-arm64.tar.gz" in a.get("name",""):
            print(a["browser_download_url"]); sys.exit(0)
')"
  if [ -z "$URL" ]; then
    echo "Could not find llama.cpp macos-arm64 asset." >&2
    exit 1
  fi
  TMP="$(mktemp /tmp/llama-macos.XXXXXX.tar.gz)"
  curl -L "$URL" -o "$TMP"
  tar -xzf "$TMP" -C "$RUNTIME_DIR" --strip-components=1
  rm -f "$TMP"
fi

cargo build --release --manifest-path "$PROJECT_ROOT/Cargo.toml"
"$PROJECT_ROOT/target/release/snapsub" setup --lang "$LANG_CODE" --model "$MODEL"
