#!/bin/sh
# Writes THIRD-PARTY-LICENSES.txt: the license notices of every Rust library
# compiled into Scroder, followed by the Inter font and Phosphor icon
# licenses. The packaging
# scripts ship it next to the app. Run it from any folder:
#
#   sh scripts/third-party-licenses.sh
#
# Needs cargo-about:
#   cargo install --locked --features cli cargo-about@0.9.3
set -eu

cd "$(dirname "$0")/.."
out=THIRD-PARTY-LICENSES.txt

cargo about generate --locked --fail --config about.toml --output-file "$out.part" about.hbs
cat resources/fonts/Inter-LICENSE.txt >> "$out.part"
printf '\n%s\nPHOSPHOR ICONS\n\n' "================================================================================" >> "$out.part"
cat resources/fonts/Phosphor-LICENSE.txt >> "$out.part"
mv "$out.part" "$out"
echo "Wrote $out"
