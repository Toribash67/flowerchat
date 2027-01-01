#!/bin/sh
# Builds what a friend with a Mac needs, from scratch: the programs, the
# app around them and the disk image the app is handed out in. The result
# is target/macos/flowerchat-VERSION-ARCH.dmg, with flowerchat.app beside
# it. Whoever opens the image drags the app onto the Applications folder
# shown next to it.
#
# Needs Rust and the tools that come with Xcode's command line tools.
# GStreamer is fetched on the first run (gstreamer.sh), unless GSTREAMER
# names a folder that has it. The app is for the kind of Mac it is built
# on.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
gstreamer=${GSTREAMER:-$HOME/Library/Caches/flowerchat/gstreamer-1.28.10}
[ -n "${GSTREAMER:-}" ] || "$here/gstreamer.sh" "$gstreamer"

# Only this GStreamer is looked in for libraries, its own GLib among them.
# With Homebrew's on the same Mac, a library of that one could otherwise be
# linked in, and the app would not start anywhere else.
#
# The programs are built in a folder of their own, so that this and an
# ordinary `cargo build` against Homebrew's GStreamer do not undo each
# other's work.
export PKG_CONFIG_LIBDIR="$gstreamer/lib/pkgconfig"
cargo build --release --locked --manifest-path "$root/Cargo.toml" \
    --target-dir "$root/target/macos" -p flowerchat-app -p flowerchat-client

GSTREAMER=$gstreamer "$here/bundle.sh"

# The image carries the version the app has in its Cargo.toml, and the
# kind of Mac it is for: the page that offers it tells two images apart by
# their names.
version=$(cd "$root" && cargo pkgid -p flowerchat-app | sed 's/.*[#@]//')
image=$root/target/macos/flowerchat-$version-$(uname -m).dmg
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
ditto "$root/target/macos/flowerchat.app" "$staging/flowerchat.app"
ln -s /Applications "$staging/Applications"
hdiutil create -quiet -ov -volname flowerchat -srcfolder "$staging" -format UDZO "$image"

echo "$image ($(du -m "$image" | cut -f1) MB)"
