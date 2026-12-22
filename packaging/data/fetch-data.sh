#!/usr/bin/env bash
# The text detection model and Tesseract's language data (9.5 MB, all Apache-2.0), checked by
# sha256. A file that is there and right is not downloaded again.
# Usage: packaging/data/fetch-data.sh [DIR]   (default: ~/.local/share/click-to-do)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
DIR=${1:-${XDG_DATA_HOME:-$HOME/.local/share}/click-to-do}
right() { [ -f "$2" ] && echo "$1  $2" | sha256sum -c --status; }
while read -r sum file url; do
  right "$sum" "$DIR/$file" && continue
  mkdir -p "$(dirname "$DIR/$file")"
  curl -fsSL -o "$DIR/$file.part" "$url"
  right "$sum" "$DIR/$file.part" || { rm -f "$DIR/$file.part"; echo "$file: wrong sha256, not used" >&2; exit 1; }
  mv "$DIR/$file.part" "$DIR/$file"
done < "$HERE/data.txt"
echo "Click to Do data in $DIR"
