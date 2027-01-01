#!/bin/sh
# Gathers flowerchat and the parts of GStreamer it uses into flowerchat.app,
# which runs on a Mac with nothing else installed:
#
#   Contents/MacOS/                  the programs
#   Contents/lib/                    the libraries they load
#   Contents/lib/gstreamer-1.0/      the GStreamer plugins
#   Contents/libexec/gstreamer-1.0/  GStreamer's helper for reading plugins
#   Contents/Resources/              the icon and the licenses
#
# GStreamer looks for its plugins beside the folder its own library is in,
# and its libraries look for each other in ../lib from whatever loads them.
# That is why they keep the places they have in GStreamer, and are not in
# Contents/Frameworks where a Mac app usually has its libraries: nothing in
# them has to be rewritten to be found.
#
# Run after the programs have been built against the same GStreamer;
# build.sh does both.
#
#   GSTREAMER  where GStreamer is
#   PROGRAMS   where cargo put the programs
#   OUT        the app to make; it is removed first
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
gstreamer=${GSTREAMER:-/Library/Frameworks/GStreamer.framework/Versions/1.0}
programs=${PROGRAMS:-$root/target/macos/release}
out=${OUT:-$root/target/macos/flowerchat.app}

# The plugins behind every element the pipelines name, and behind the ones
# webrtcbin builds by itself (dtls, srtp, sctp). When a pipeline gains an
# element from another plugin, it goes here; `gst-inspect-1.0 ELEMENT` says
# which plugin that is.
#
# applemedia is the Mac's encoder. libav and dav1d decode on the processor,
# and x265 encodes HEVC there for whoever asks for that. GStreamer for
# macOS has nothing that encodes AV1 in a way a call can use.
#
# openh264 is left out on purpose. Where it is found it decodes H.264 ahead
# of FFmpeg, and it hands out each frame when the next has arrived. A Mac
# has no use for its encoder: every one this runs on encodes H.264 itself.
plugins="app applemedia audioconvert audiomixer audioresample audiotestsrc
    coreelements dav1d debug dtls level libav nice opengl opus osxaudio
    rsrtp rtp rtpmanager sctp srtp videoconvertscale videoparsersbad
    videorate videotestsrc volume webrtc webrtcdsp x265"

# GStreamer's files are for both kinds of Mac at once. The programs are
# for the kind they were built on, and only that half comes along.
arch=$(uname -m)

contents=$out/Contents
rm -rf "$out"
mkdir -p "$contents/MacOS" "$contents/lib/gstreamer-1.0" \
    "$contents/libexec/gstreamer-1.0" "$contents/Resources"

# Puts the file $1 of GStreamer's at $2, and after it the libraries it asks
# for, and those they ask for. GStreamer's are asked for by `@rpath`; the
# rest have to be parts of macOS, or the app would only start on a Mac
# that happens to have them.
place() {
    [ -e "$2" ] && return
    ditto --arch "$arch" "$(realpath "$1")" "$2"
    needs "$2"
}

needs() {
    otool -L "$1" | awk 'NR > 1 { print $1 }' | while read -r wanted; do
        name=${wanted##*/}
        case $wanted in
            @rpath/*)
                # A library names itself first.
                [ "$name" = "${1##*/}" ] || place "$gstreamer/lib/$name" "$contents/lib/$name"
                ;;
            /usr/lib/* | /System/Library/*) ;;
            *)
                echo "$1 asks for $wanted, which is neither GStreamer's nor a part of macOS" >&2
                exit 1
                ;;
        esac
    done
}

for plugin in $plugins; do
    place "$gstreamer/lib/gstreamer-1.0/libgst$plugin.dylib" \
        "$contents/lib/gstreamer-1.0/libgst$plugin.dylib"
done
place "$gstreamer/libexec/gstreamer-1.0/gst-plugin-scanner" \
    "$contents/libexec/gstreamer-1.0/gst-plugin-scanner"

# The programs ask for GStreamer by `@rpath` too, and are told here where
# that is from where they are.
for program in flowerchat flowerchat-cli; do
    cp "$programs/$program" "$contents/MacOS/$program"
    install_name_tool -add_rpath @executable_path/../lib "$contents/MacOS/$program"
    needs "$contents/MacOS/$program"
done

# The app carries the version it has in its Cargo.toml.
version=$(cd "$root" && cargo pkgid -p flowerchat-app | sed 's/.*[#@]//')
sed "s/VERSION/$version/" "$here/Info.plist" > "$contents/Info.plist"
plutil -lint -s "$contents/Info.plist"

# The icon the window has, with the margin an icon has on a Mac: see
# icon.swift. The picture is 512 pixels wide, so the largest size is made
# by enlarging it.
iconset=$(mktemp -d)/flowerchat.iconset
mkdir "$iconset"
swiftc -O "$here/icon.swift" -o "$(dirname "$iconset")/icon"
"$(dirname "$iconset")/icon" "$root/crates/app/assets/icon.png" "$iconset"
iconutil --convert icns --output "$contents/Resources/flowerchat.icns" "$iconset"
rm -rf "$(dirname "$iconset")"

cp "$here/THIRD-PARTY.txt" "$contents/Resources/"
cp "$root/LICENSE" "$contents/Resources/LICENSE.txt"
cp "$root"/crates/app/assets/*-LICENSE.txt "$contents/Resources/"

# A Mac with Apple's processor runs nothing that is not signed, and adding
# to the programs above undid the signatures they were built with. Signed
# by nobody ("-"), the app starts where it was built. One that was
# downloaded is still held back until its owner lets it through: see
# docs/mac-port.md.
#
# codesign says of every file that it had a signature before, which is
# only shown if something goes wrong.
said=$(mktemp)
sign() {
    codesign --force --sign - "$@" 2> "$said" || {
        cat "$said" >&2
        exit 1
    }
}
find "$contents/lib" "$contents/libexec" -type f | while read -r file; do
    sign "$file"
done
sign "$contents/MacOS/flowerchat-cli"
sign "$out"
rm -f "$said"
codesign --verify --deep --strict "$out"

echo "$(find "$out" -type f | wc -l | tr -d ' ') files, $(du -sm "$out" | cut -f1) MB in $out"
