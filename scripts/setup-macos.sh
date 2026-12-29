#!/usr/bin/env bash
set -euo pipefail

LANG_CODE="${1:-ja}"
MODEL="${2:-7b}"
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if ! command -v mpv >/dev/null 2>&1 || ! command -v ffmpeg >/dev/null 2>&1; then
  if command -v brew >/dev/null 2>&1; then
    echo "Installing mpv and ffmpeg via Homebrew..."
    brew install mpv ffmpeg
  else
    echo "Homebrew not found. Please install Homebrew first, then run 'brew install mpv ffmpeg'." >&2
    exit 1
  fi
fi

cargo build --release --manifest-path "$PROJECT_ROOT/Cargo.toml"
"$PROJECT_ROOT/target/release/snapsub" setup --lang "$LANG_CODE" --model "$MODEL"
