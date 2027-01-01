# The client on a Mac

Notes from getting the app and the command-line client to run on macOS,
written on 2026-12-31 on a MacBook Air (M3, macOS 27.2) with GStreamer
1.28.10 from Homebrew. Everything here was tried on that one machine, with
both ends of every call on it. The app that is handed out carries
GStreamer's own build of the same version instead: see "The app" below.

## Building

```sh
brew install rustup gstreamer libnice-gstreamer pkgconf
rustup default stable
cargo run -p flowerchat-app
```

`libnice-gstreamer` is not part of Homebrew's `gstreamer`, and without it
no connection to another peer can be made (`nicesrc` is missing).

The first use of the microphone and the first share of a screen make macOS
ask for permission. It gives it to the program that started Nomad,
which from a terminal is the terminal, and wants that program started
again after a screen has been allowed. The leave to record the screen
covers the windows and the sound of a share as well.

## What works, and how each was checked

- The workspace builds, and `cargo test --workspace` passes: the calls
  between two clients, sharing and watching in every codec, the app's
  end-to-end tests, and all the snapshots, which match the Linux images to
  the pixel.
- Voice between two copies of the CLI: 87 ms with `--test-tone --measure`,
  as on Linux. The microphone (`osxaudiosrc`) and the speakers
  (`osxaudiosink`) opened in a call and the level meter followed the room.
  Nobody has listened to it.
- Echo cancellation, noise suppression and automatic volume, in the app
  that is handed out, which has `webrtcdsp`: with all three on, the other
  end heard the room through the real microphone and the level meter
  followed it. Whether an echo is in fact cancelled has not been tried:
  that takes speakers that play, and someone to listen.
- The device list, by the ids macOS keeps across restarts (`unique-id`).
- Sharing a screen, through the system's ScreenCaptureKit
  (`screencapturekit.rs` in the client): the 2940x1912 display reached a
  viewer at 60 fps, as it is and scaled to 1080p, in H.264 and in HEVC.
  `tests/stress.rs` with `STRESS_NODE=0` took it through 14 changes of
  codec and bitrate without a break. The CLI takes `--share-monitor
  NUMBER`.
- Sharing a window: one on another desktop was shared and looked at as a
  picture, and one that changed its size twice while shared arrived at
  each new size within the second. The CLI takes `--share-window ID`.
- Choosing what to share: the app lists the screens and the windows in the
  panel Windows has, the windows on the screen first. The end-to-end test
  that opens the panel, cancels, and shares "Screen 1" through it runs on a
  Mac too. Nobody has clicked through it by hand, or shared a window
  through it.
- Stream sound: a tone played by another program reached the viewer at
  -33 dB, and with nothing else playing the viewer got silence (-96 dB)
  while the sharer played the viewer's clicks. Nobody has listened to it.
- Encoding on the Mac's own encoder (`EncoderKind::Apple`): "VideoToolbox
  (hardware)" for H.264 and HEVC. AV1 is encoded by libaom on the
  processor.
- The window, through Metal, with nothing changed for it.

What sharing costs, between two copies of the CLI, with a window on the
screen that changes with every frame the screen shows:

| | Time per frame, capture to encoded | Viewer, ready to show |
| --- | --- | --- |
| Test picture, 1080p | 13 ms | |
| The screen, as it is (2940x1912), H.264 | 15 ms | 6.6 ms |
| The screen, as it is, HEVC | 10 ms | 8.2 ms |
| The screen, scaled to 1080p, either codec | 10 ms | 5.6 ms |
| A window of 1600x1264 | 7 ms | 5.3 ms |
| First version: the screen, as it is | 33 to 58 ms | |
| First version: the screen, scaled to 1080p | 32 ms | |

The first version captured with GStreamer's `avfvideosrc`, which hands
out every frame at the screen's own size for the processor to convert and
scale. ScreenCaptureKit does both on the graphics card and delivers the
frame at the size it is sent at, in the format the encoder takes. What is
left is one copy of the finished frame (1 ms at full size, more for a
scaled one: see `copied`) and the encoder.

## The app

`installer/macos/build.sh` makes `target/macos/Nomad.app` and, around
it, `target/macos/Nomad-VERSION-arm64.dmg`, 42 MB, which is all a
friend needs: opening it shows the app beside the Applications folder, to
be dragged there. It needs Rust and Xcode's command line tools, and
nothing from Homebrew. In four steps:

- `gstreamer.sh` fetches GStreamer 1.28.10 as its project hands it out for
  macOS, checks it against the checksums written in the script, and
  unpacks it under `~/Library/Caches/flowerchat`, once: 970 MB to fetch
  and 0.8 GB kept. Nothing is installed and no administrator is asked.
  Homebrew's GStreamer is not used for the app. Its libraries name each
  other by where Homebrew put them and run on nothing older than the
  macOS they were built on, and it has no `webrtcdsp`.
- `cargo build --release` against that GStreamer, into `target/macos`, so
  that it and an ordinary build against Homebrew's do not undo each
  other's work.
- `bundle.sh` gathers the programs, the 29 GStreamer plugins the pipelines
  use, and the libraries those ask for, as `otool` lists them: 91 MB, of
  which this Mac's half of each file is taken. They keep the places they
  have in GStreamer (`Contents/lib`, `Contents/lib/gstreamer-1.0`,
  `Contents/libexec`), where they find each other without being changed.
  A pipeline that gains an element from another plugin needs that plugin
  added to the list at the top of the script, or it works here and fails
  for everyone else. The script stops if anything asks for a library that
  is neither GStreamer's nor a part of macOS.
- `hdiutil` wraps the app and a link to Applications into the disk image.

The app differs from a build against Homebrew's GStreamer in what it can
do. It has echo cancellation, noise suppression and automatic volume. It
cannot share in AV1: GStreamer for macOS has no encoder for it that a call
can use, where Homebrew's has libaom. OpenH264 is left out though
GStreamer has it, because it would be picked to decode H.264 ahead of
FFmpeg and hands out each frame one frame late.

The icon is drawn for the Mac by `installer/macos/icon.swift`: the app's
picture at 824 of 1024 with rounded corners and a clear margin, which is
the room every Mac icon leaves, in the ten sizes an icon set has. It was
the window's picture as it is before, filling its square, and stood in the
Dock larger than everything beside it. That came from two places. The set
had no margin, and eframe puts the window's picture in the Dock when the
program starts, over whatever the bundle has. So `dock_icon` in
`crates/app/src/main.rs` gives eframe no picture when the program runs
from inside an app, and one with the margin when it is started bare, as
`cargo run` does. Checked on macOS 27 with the app started from the
bundle: in the Dock it is as large as Finder's, Safari's and Discord's.

Checked: two copies of the command-line client from inside the app, started
with nothing in their environment and a home folder of their own, shared
the screen at 60 fps (9 ms to encode, 6 ms to decode, 87 ms for voice), and
`DYLD_PRINT_LIBRARIES` showed every library loaded from inside the app or
from macOS, none from Homebrew. The app was opened as Finder opens it
(`open Nomad.app`): macOS knew it as `se.flowerboi.flowerchat`, the
window listed the rooms of a local server, and the microphone meter moved.
The disk image was opened and the app in it had a signature that holds.
Not checked: dragging it to Applications and starting it from there, a
call or a share in the app from the bundle, an update over an older
version, and any Mac but this one, which has Homebrew's GStreamer beside
it.

The app is signed by nobody, which is enough where it was built. A copy
that was downloaded is held back by macOS ("Apple could not verify..."):
its owner has to allow it once, under Privacy & Security in System
Settings ("Open Anyway"), or with `xattr -dr com.apple.quarantine
/Applications/Nomad.app`. macOS also ties what it has allowed (the
microphone, recording the screen) to the exact build, so every new
version asks again. Both go away with a signature from a developer Apple
knows and Apple's check of the app (a Developer ID and notarization, at a
yearly fee).

`.github/workflows/macos-app.yml` does the same on GitHub for a tag like
`v0.1.0` and puts the disk image on the release, where the server finds
it: the web page offers a `.dmg` as the download for macOS already. It
first ran on 2027-01-01, from a branch, and took five minutes.

## Found on the way

- Homebrew's GStreamer has no `webrtcdsp`, so there is no echo
  cancellation, noise suppression or automatic volume: the microphone is
  sent as it is captured, and a warning says so once
  (`audio::processing_exists`). The three boxes in the audio panel are
  still there and do nothing. GStreamer's own build for macOS has the
  plugin, and that is the one the app brings along.
- `osxaudiosrc` gives every buffer from the microphone the time zero
  wherever it is not the pipeline's clock, which here it never is: it
  counts from its own start, and that is taken for earlier than the
  pipeline began. Sent as it is captured, the microphone works all the
  same. `webrtcdsp` does not. The level meter showed nothing, though the
  other end heard the microphone: every buffer came out marked as the
  start of something new, at which `level` starts counting again. And by
  its source it looks up what the speakers played at the microphone's
  time, which for a microphone at zero is long gone, so that echo would
  have been cancelled against silence. Nomad now gives the buffers
  their times itself (`audio::stamp`), and the meter moves.
- The Mac's decoder is left out. Through GStreamer (`vtdec`) it holds
  frames back until it has as many as the codec could put out of order: up
  to 16, which showed each a third of a second late. FFmpeg decodes H.264
  and HEVC on the processor instead, and dav1d AV1.
- The Mac's HEVC encoder keeps the bitrate it started with. A new bitrate
  swaps the encoder for a new one between two frames, as a change of codec
  does (`EncoderKind::keeps_its_first_rate`). Its H.264 encoder follows.
- Homebrew has neither OpenH264 nor libde265, so with `--software-video`
  nothing encodes H.264.
- `svtav1enc` puts out one frame and stops with the settings a test gave
  it, as it does on the other systems in the mode a call needs; that test
  uses libaom on a Mac.
- Once, the first call with a real microphone ended at once with
  "not-negotiated" from `osxaudiosrc`. It did not happen again in four
  more tries, and may have been macOS asking for the microphone.
- ScreenCaptureKit is not part of GStreamer, so it is called from Rust
  through the `objc2` bindings and its frames go into an `appsrc`, each
  as a copy: Homebrew's GStreamer installs no header that would let a
  program hand its VideoToolbox elements a frame of the system's as it is.
- Asked for a frame every 60th of a second, ScreenCaptureKit delivered
  57.7 a second of a window that changed 60 times a second. Asked for a
  tenth less time between frames, it delivers every one (`at_most`).
- It only delivers a frame when the picture has changed, so the last one
  is sent again every 100 ms, as PipeWire does on Linux: someone who
  starts watching needs a frame to start from.
- It fits what it captures into the frame asked for without stretching
  it, and says in each frame where the picture is and at what scale. That
  is how the size of a window is known and followed (`Framing`): what the
  system says beforehand can be off, as it was by 180 pixels for a Safari
  window that filled its desktop.
- A window is listed whether or not it is on the screen: on this Mac most
  were on other desktops. Some of those are windows their programs keep
  without showing them, such as a second "Steam".
- While the panel of choices is open the list is made anew every second,
  which takes 20 ms of the window's thread each time.
- Sound is recorded along with a screen and not without one, so the
  capture of a share's sound has a capture of the main screen at 2x2
  pixels, once a second, that nothing looks at.

## Still to do

- Two copies of Nomad on one machine record each other's side of the
  call as stream sound, as on Windows: the system leaves out one program.
- ScreenCaptureKit can leave our own window out of a shared screen, and
  can capture one program's windows together. Neither is used.
- Push-to-talk outside the window follows the key chosen with "Set key"
  by asking macOS every 10 ms whether it is down (`talk.rs`). It is
  written and not tried: nobody has held a key. macOS may want "Input
  Monitoring" allowed for it.
- Decoding on the Mac's own decoder, which would take calling
  VideoToolbox ourselves.
- Signing the app as a developer Apple knows, and having Apple check it:
  see "The app".
- Intel Macs: nothing was tried on one, and the app is built for Apple's
  processor only.
