#!/bin/bash
# Fetches the pinned release of Sparkle and prints the folder it is in:
# Sparkle.framework goes into the app, bin/sign_update signs a release.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=2.9.4
SHA256=ce89daf967db1e1893ed3ebd67575ed82d3902563e3191ca92aaec9164fbdef9
FOLDER="$PWD/vendor/sparkle-$VERSION"

if [ ! -d "$FOLDER" ]; then
    mkdir -p vendor
    PARTIAL=$(mktemp -d "$FOLDER.XXXXXX")
    trap 'rm -rf "$PARTIAL"' EXIT
    curl -fsSL -o "$PARTIAL/archive" \
        "https://github.com/sparkle-project/Sparkle/releases/download/$VERSION/Sparkle-$VERSION.tar.xz"
    echo "$SHA256  $PARTIAL/archive" | shasum -a 256 -c - >&2
    mkdir "$PARTIAL/content"
    tar -xJf "$PARTIAL/archive" -C "$PARTIAL/content"
    mv "$PARTIAL/content" "$FOLDER"
fi
echo "$FOLDER"
