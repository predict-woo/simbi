#!/bin/bash
# Checks an update's signature as Sparkle does: against the public key that is in an app.
#
#   scripts/verify-update.sh <app> <update file> <signature>
#
# Needs Homebrew's openssl@3. The one in macOS doesn't know this kind of key.
set -euo pipefail

APP="$1" UPDATE="$2" SIGNATURE="$3"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# What comes before the 32 bytes of an Ed25519 key in a key file.
printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00' > "$WORK/key.der"
plutil -extract SUPublicEDKey raw "$APP/Contents/Info.plist" | base64 --decode >> "$WORK/key.der"
base64 --decode <<<"$SIGNATURE" > "$WORK/signature"
"$(brew --prefix openssl@3)/bin/openssl" pkeyutl -verify -rawin -in "$UPDATE" \
    -pubin -inkey "$WORK/key.der" -keyform DER -sigfile "$WORK/signature"
