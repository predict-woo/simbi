#!/bin/bash
# Builds the app and prints where it is.
#
#   scripts/bundle.sh                      "Simbi Dev", next to an installed Simbi
#   scripts/bundle.sh --release 1.4.0      what users get, with updates (needs cargo-about)
#
# Set CODESIGN_IDENTITY to sign with a certificate. macOS then remembers the permissions given
# to a development copy from one build to the next.
set -euo pipefail
cd "$(dirname "$0")/.."

IDENTITY="${CODESIGN_IDENTITY:--}"
TARGET="${CARGO_TARGET_DIR:-$PWD/target}"

if [ "${1:-}" = --release ]; then
    VERSION="${2:?usage: scripts/bundle.sh [--release <version>]}"
    NAME=Simbi
    IDENTIFIER=app.getsimbi.mac
    PROFILE=release
    command -v cargo-about >/dev/null || { echo "a release needs: cargo install --locked cargo-about" >&2; exit 1; }
else
    VERSION=0.0.0-dev
    # Its own identifier keeps its settings and its permissions apart from the installed app's.
    NAME="Simbi Dev"
    IDENTIFIER=app.getsimbi.mac.debug
    PROFILE=dev
fi

cargo build --locked --profile "$PROFILE" --package simbi --package simbi-anydoc >&2
BINARIES="$TARGET/${PROFILE/#dev/debug}"

APP="$TARGET/bundle/$NAME.app"
CONTENTS="$APP/Contents"
rm -rf "$APP"
mkdir -p "$CONTENTS"/{MacOS,Helpers,Resources}
cp "$BINARIES/simbi" "$CONTENTS/MacOS/Simbi"
cp "$BINARIES/anydoc" "$CONTENTS/Helpers/anydoc"
cp THIRD-PARTY-LICENSES.md "$CONTENTS/Resources/"
printf 'APPL????' > "$CONTENTS/PkgInfo"

PLIST="$CONTENTS/Info.plist"
cp packaging/Info.plist "$PLIST"
plutil -replace CFBundleIdentifier -string "$IDENTIFIER" "$PLIST"
plutil -replace CFBundleName -string "$NAME" "$PLIST"
plutil -replace CFBundleShortVersionString -string "$VERSION" "$PLIST"
# Sparkle compares this number, so it may only ever grow.
plutil -replace CFBundleVersion -string "$(git rev-list --count HEAD)" "$PLIST"

xcrun actool packaging/AppIcon.icon --compile "$CONTENTS/Resources" --app-icon AppIcon \
    --platform macosx --minimum-deployment-target "$(plutil -extract LSMinimumSystemVersion raw "$PLIST")" \
    --output-partial-info-plist /dev/null --errors --warnings --output-format human-readable-text >&2

SIGN=(codesign --force --sign "$IDENTITY")
# Both are what the notary service asks for. Neither works without a certificate.
[ "$IDENTITY" = - ] || SIGN+=(--options runtime --timestamp)

if [ "$PROFILE" = release ]; then
    cargo about generate --locked --fail --workspace --config packaging/licenses.toml \
        packaging/licenses.hbs --output-file "$CONTENTS/Resources/Rust-Packages.html" >&2
    mkdir "$CONTENTS/Frameworks"
    FRAMEWORK="$CONTENTS/Frameworks/Sparkle.framework"
    ditto "$(scripts/fetch-sparkle.sh)/Sparkle.framework" "$FRAMEWORK"
    # Everything in it is signed by nobody in particular. Sign it from the inside out, as
    # Sparkle's documentation says: only the downloader keeps its entitlements.
    "${SIGN[@]}" "$FRAMEWORK/Versions/B/XPCServices/Installer.xpc"
    "${SIGN[@]}" --preserve-metadata=entitlements "$FRAMEWORK/Versions/B/XPCServices/Downloader.xpc"
    "${SIGN[@]}" "$FRAMEWORK/Versions/B/Autoupdate"
    "${SIGN[@]}" "$FRAMEWORK/Versions/B/Updater.app"
    "${SIGN[@]}" "$FRAMEWORK"
fi
"${SIGN[@]}" "$CONTENTS/Helpers/anydoc"
"${SIGN[@]}" --entitlements packaging/Simbi.entitlements "$APP"
codesign --verify --deep --strict "$APP"
echo "$APP"
