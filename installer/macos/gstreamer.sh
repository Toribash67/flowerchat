#!/bin/sh
# Fetches GStreamer for macOS as its project hands it out, and unpacks it
# into a folder of its own for build.sh to build against. Nothing is
# installed, so no administrator is asked for, and a GStreamer from
# Homebrew is left as it is.
#
# This is the build that goes into flowerchat.app, and not Homebrew's,
# because its libraries find each other from wherever they are put, they
# run on Macs older than the one they were built on, and it has the plugin
# that takes the echo out of a call (webrtcdsp), which Homebrew's lacks.
#
# The two packages are 970 MB to fetch, and what is kept of them is
# 0.8 GB: the libraries for linking a program to GStreamer for good are
# left out, which are another 4 GB and of no use here.
#
#   gstreamer.sh [FOLDER]
#
#   GSTREAMER_PACKAGES  where the packages are fetched from, if not from
#                       the GStreamer project: `file:///a/folder` for a
#                       folder that has them already
set -eu

# The version the client is built and tested against. The app brings its
# libraries along, so this is also what friends run.
version=1.28.10
runtime=aefcfc170d13fdefc88823bfd0705da5e6cf7d9e99fd4c6f97145777aa3a67b9
devel=1ba986f922cf2c939b4cf43492f683cb787c4aa8ef52b43b6239c6f6dc5c6a40

to=${1:-$HOME/Library/Caches/flowerchat/gstreamer-$version}
from=${GSTREAMER_PACKAGES:-https://gstreamer.freedesktop.org/data/pkg/osx/$version}
if [ -e "$to" ]; then
    echo "$to is there already"
    exit 0
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Fetches the package $1, which has the checksum $2, and adds what is in it
# to the folder. A package is made of two dozen smaller ones, each with a
# part of the same tree; the installer would put them all under
# /Library/Frameworks/GStreamer.framework/Versions/1.0. The one left out
# only holds links from the top of that framework into the tree.
unpack() {
    echo "Fetching $1"
    curl --fail --location --silent --show-error --output "$work/$1" "$from/$1"
    if ! echo "$2  $work/$1" | shasum -a 256 --check --status; then
        echo "$1 is not the file this was written for" >&2
        exit 1
    fi
    pkgutil --expand-full "$work/$1" "$work/unpacked"
    for part in "$work"/unpacked/*.pkg; do
        case $part in */osx-framework-*) continue ;; esac
        rsync -a --exclude '*.a' "$part/Payload/" "$work/gstreamer/"
    done
    rm -rf "$work/$1" "$work/unpacked"
}

unpack "gstreamer-1.0-$version-universal.pkg" "$runtime"
unpack "gstreamer-1.0-devel-$version-universal.pkg" "$devel"

mkdir -p "$(dirname "$to")"
mv "$work/gstreamer" "$to"
echo "GStreamer $version is in $to"
