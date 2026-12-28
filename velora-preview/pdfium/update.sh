#!/usr/bin/env bash
# Brings the PDF engine that comes with Velora Preview, and checks that it is the one it says.
#
#   ./update.sh
#
# To use a newer one, write its number and the SHA-256 that its page on GitHub shows, and run the tests of
# velora-preview: they open it for real. The licence beside it says the version too.
set -euo pipefail

version=8230
sha256=87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -fL -o "$work/pdfium.tgz" "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/$version/pdfium-win-x64.tgz"
echo "$sha256  $work/pdfium.tgz" | sha256sum -c -
tar -xzf "$work/pdfium.tgz" -C "$work" bin/pdfium.dll
cp "$work/bin/pdfium.dll" "$here/velora-pdfium.dll"
ls -l "$here/velora-pdfium.dll"
