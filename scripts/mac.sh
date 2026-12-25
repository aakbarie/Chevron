#!/usr/bin/env bash
# Tests Chevron on a Mac and builds target/mac/Chevron.app.
#
#   scripts/mac.sh            run the smoke and regression tests, then build the app
#   scripts/mac.sh uat        also photograph every screen into uat/
#   scripts/mac.sh install    also install for the current user, in ~/Applications
#
# Needs Rust (https://rustup.rs) and Apple's command line tools (xcode-select --install).
# The app runs on the kind of Mac that built it: Apple silicon or Intel.
set -euo pipefail
cd "$(dirname "$0")/.."

# The oldest macOS that Rust supports on both kinds of Mac. packaging/Info.plist says the same.
export MACOSX_DEPLOYMENT_TARGET=11.0

cargo test --workspace
cargo build --release

app=target/mac/Chevron.app
rm -rf target/mac
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" target/mac/chevron.iconset
cp target/release/chevron "$app/Contents/MacOS/Chevron"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
sed "s/VERSION/$version/" packaging/Info.plist > "$app/Contents/Info.plist"

# Icons on a Mac have an empty edge around them, so the picture gets a larger page.
sed 's/viewBox="0 0 64 64"/viewBox="-7.75 -7.75 79.5 79.5" width="1024" height="1024"/' packaging/chevron.svg > target/mac/icon.svg
for size in 16 32 128 256 512; do
    sips -s format png -z $size $size target/mac/icon.svg --out "target/mac/chevron.iconset/icon_${size}x$size.png" > /dev/null
    sips -s format png -z $((size * 2)) $((size * 2)) target/mac/icon.svg --out "target/mac/chevron.iconset/icon_${size}x$size@2x.png" > /dev/null
done
iconutil --convert icns --output "$app/Contents/Resources/chevron.icns" target/mac/chevron.iconset
rm -r target/mac/icon.svg target/mac/chevron.iconset

# Without an Apple developer account the signature names nobody. That is enough for the Mac that built it.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "Built $app"

for step in "$@"; do
    case $step in
    uat)
        cargo build --features shot
        mkdir -p uat
        CHEVRON_SHOTS="$PWD/uat" target/debug/chevron
        ;;
    install)
        mkdir -p ~/Applications
        # Nothing of the user is inside the app, so the old one can go.
        rm -rf ~/Applications/Chevron.app
        cp -R "$app" ~/Applications/
        echo "Installed. Start it from ~/Applications or with Spotlight."
        ;;
    *)
        echo "Unknown step: $step" >&2
        exit 2
        ;;
    esac
done
