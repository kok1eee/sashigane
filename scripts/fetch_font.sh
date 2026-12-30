#!/usr/bin/env bash
# Download Noto Sans JP (SIL Open Font License) for the example and tests.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/examples/fonts"
mkdir -p "$DEST"

curl -fsSL -o "$DEST/NotoSansJP[wght].ttf" \
  "https://raw.githubusercontent.com/google/fonts/main/ofl/notosansjp/NotoSansJP%5Bwght%5D.ttf"

echo "downloaded Noto Sans JP to $DEST"
