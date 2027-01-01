# Nomad

Peer-to-peer voice chat and screen sharing for a small group of friends.
Media flows directly between peers over WebRTC; the server only helps them
find each other.

Up to version 0.4.2 this was called flowerchat. The repository, the crates,
the server's program, image and settings, and the name desktops know the app
by (`se.flowerboi.flowerchat`) still are, so that servers keep running and
apps keep their settings. The programs are `nomad-chat` and
`nomad-chat-cli`, and not `nomad`, which is a command of HashiCorp's.

## Layout

- `crates/protocol`: the signaling messages shared by server and clients.
- `crates/server`: the signaling server. It also serves the web page: a
  smaller Nomad for the browser, and the downloads of the app.
- `crates/client`: the client engine (signaling, calls, audio, screen
  sharing) and a command-line client built on it.
- `crates/app`: the desktop app, a window on top of the same engine.

## Running the server

```sh
cargo run -p flowerchat-server
```

Then open <http://127.0.0.1:8080> in two browser tabs, join the same room in
both, and talk. Use headphones, or the two tabs will feed back into each other.

Configuration is through environment variables:

| Variable | Default | Meaning |
| --- | --- | --- |
| `FLOWERCHAT_LISTEN` | `127.0.0.1:8080` | Address to listen on. |
| `FLOWERCHAT_ICE_SERVERS` | a public STUN server | JSON array of ICE servers in `RTCIceServer` form, sent to every client. |
| `FLOWERCHAT_RELEASES` | `Toribash67/flowerchat` | GitHub repository, as `owner/name`, whose latest release the page offers. Empty offers none. |
| `FLOWERCHAT_GITHUB_TOKEN` | none | A token that may read that repository. Only needed if it is private. |
| `FLOWERCHAT_INVITES` | none | The file of invites. With it, only invited people may join a room. |
| `FLOWERCHAT_ROOMS` | `lounge` | The rooms that are always there, separated by commas, in the order they are listed. |

Browsers only allow microphone access on `localhost` or over HTTPS, so anything
beyond local testing needs to sit behind a TLS reverse proxy.

### Rooms

The app and the page list the server's rooms down their left side, with the
people in each, and a click on a room joins it, or leaves the one you are in
for it. The rooms in `FLOWERCHAT_ROOMS` are always in the list. Any other
room can still be joined by typing its name, and is in the list for as long
as someone is in it. So a room's name is no secret: whoever can reach the
server, or on a server with invites whoever has one, sees every room and who
is in it, except that an invite for certain rooms shows only those.

### Invites

Without `FLOWERCHAT_INVITES`, anyone who reaches the server may join any
room. With it, a join needs an invite: a token that the server's owner
makes for one person and hands to them.

```sh
export FLOWERCHAT_INVITES=/data/invites.json
flowerchat-server invite anna            # to every room
flowerchat-server invite bo games        # to the room "games" only
flowerchat-server invites                # who is invited
flowerchat-server revoke anna
```

`invite` prints the token, once. In the app it goes in the Invite field,
with the command-line client after `--invite`, and the page takes it from
its address: `https://chat.example.org/?invite=<token>` is a link to send
someone, after which their browser remembers it. A pasted link works
wherever a token does.

The file holds each name with a hash of its token, not the token, and is
read at every join, so the commands take effect on a running server.
Inviting a name that is already invited gives it a new token and ends the
old one. Someone whose invite is taken back while they are in a room stays
until they leave it. The name on an invite is for the owner, in the list
and in the server's log; in a room, people go by the name they typed.

An invite is a secret like a password, and as safe as the way it was sent.

### The web page

The page is Nomad for those who have not installed it, or are not at
their own computer: voice and chat with whoever is in a room, app or
browser, with messages drawn as Markdown and files passed straight between
people as in the app, a volume per person with the same figures for each
connection as the app, mute and deafen, and the choice of microphone and
speakers with the browser's echo cancellation, noise suppression and
automatic volume. Screens are not shared or watched there; it says who
shares one, and links to the app. A file is shared with the paperclip, by
dropping it on the page, or by pasting a picture where messages are written.
One that is fetched is held by the browser until it is saved, and is gone
when the room is left; the page reads Markdown by rules of its own, which
agree with the app's on what a chat uses. KaTeX, which draws its formulas,
and highlight.js, which colours its code, are served by the server itself
(`crates/server/static/vendor`) and fetched when the first message that
needs one turns up. highlight.js knows fewer languages than the app does.
Neither knows PowerShell: the app leaves out the few languages that only
Oniguruma, a library in C, can read. The chat is the middle of the page, as
in the app, with the people and the audio panel in a column to its right.
Below 900 px wide it goes to one column with tabs, like the app, and it
follows the system in choosing a light or a dark palette.

Before joining, it also offers the installers of the latest release on
GitHub, with the one for the visitor's system first. `/download/windows`
always leads to the latest Windows installer, whatever its version, which
makes a link to hand out. Which release is latest is asked of GitHub at
most every five minutes, and a download goes straight to GitHub; the
installer does not pass through the server. A release is made by pushing a
tag like `v0.1.0`, which builds the Windows installer and the disk image
for macOS and attaches them.
Until there is one, the page says that nothing has been published yet.

Were the repository private again, its files could only be had with a
token: a fine-grained one for this repository alone, with read access to
its contents and nothing else, given to the server as
`FLOWERCHAT_GITHUB_TOKEN`. The server then gets an address valid for a few
minutes from GitHub for every download. Without the token, a private
repository looks to the server as if it had no release.

`?room=…` fills in the room, which is what the Copy room link button copies.
`?name=…` fills in the name, and `&autojoin` joins without clicking, for
scripted tests.

Two things about the app shape what the page sends. Whoever was in the room
first makes the offer, the browser included. And GStreamer, under the app,
turns down an answer in which a media section the browser refused lacks ICE
credentials or a DTLS role, as browsers write them; Firefox refuses the
app's HEVC video, for one. The page copies those into such sections of what
it sends.

## Running the app

The app and the command-line client run on Linux and on Windows, and on a
Mac in part: `docs/mac-port.md` has what works there and what does not yet.
They need GStreamer 1.28 with the base, good and bad plugin sets, and on
Linux the PipeWire plugin.

A shared screen is encoded and decoded on an NVIDIA graphics card where
there is one that knows the codec (NVENC and NVDEC), and on the processor
where there is not: with OpenH264 for H.264, x265 and libde265 or FFmpeg for
HEVC, and libaom and dav1d for AV1, all of which GStreamer has plugins for.
Graphics cards of other makes are not used. A Mac encodes H.264 and HEVC
with its own encoder (VideoToolbox), and decodes on the processor. The app
names what does the
work, and says whether that is the card or the processor, as in "NVENC
(hardware)" or "x265 (software)": beside each codec in the list to pick
from, as the encoder while sharing, and as the decoder of a screen being
watched. The processor is slower, more so the larger the
picture and the newer the codec. Where this was written, on a Ryzen 5 5600X,
it shares 1080p at 60 frames per second in any of the three, 1440p nearly
so, and 4K at about half that. A sharer whose processor cannot keep up
sends fewer frames, and a viewer whose cannot skips ahead every few
seconds. `--software-video` leaves the graphics card out even where it
would do, for trying this out.

What follows describes Linux. Where Windows or a Mac differs, a paragraph
says so; `docs/windows-port.md` and `docs/mac-port.md` have how to build
there and what is still missing.

On Windows nobody but a developer needs any of that: `installer\build.ps1`
makes one installer that brings along the parts of GStreamer Nomad
uses.

The same goes for a Mac: `installer/macos/build.sh` makes a disk image
with `Nomad.app` in it, to be dragged to the Applications folder,
which brings its GStreamer along. macOS holds back a copy that was
downloaded until its owner allows it; `docs/mac-port.md` says how.

On Arch Linux, `packaging/arch` has a package of the app and the
command-line client, with the launcher entry and the GStreamer parts they
need as dependencies. `makepkg -si` in that directory builds the checkout
and installs it. Each release on GitHub also carries the package built
there, which `sudo pacman -U` installs; the web page offers it.

```sh
cargo run -p flowerchat-app
```

Enter a name and the server's address, with an invite if the server asks
for one, and click a room in the list on the left; a click on another room
goes there from the one you are in. Under the room you are in, the list
shows who is there: a ring around whoever speaks, a struck-out microphone
on whoever is muted, and a Watch button on whoever shares a screen. A
right-click on someone shows the connection's status, route, delay, loss,
jitter and bitrate, and a volume slider for them. The middle of the window
is the chat, whose timeline also records what happens in the room.
Messages that follow each other from one person share a heading for up to
five minutes, and what happens in the room in that time shares a line, such
as "You joined lounge, with alex and sam". Muting is left to the list. While
something older is being read, a button over the bottom of the chat counts
the messages that came in and goes to them. The
columns at the sides get wider or narrower by dragging their edges, and
the widths are remembered. Below 900 px wide the columns collapse into
one, where the list of people shows those figures without a click.

A message is written as Markdown: `**bold**`, `*italic*`, `~~struck~~`, ``
`code` ``, lists, quotes, headings, and code on lines of its own between
lines of three backticks, which gets a button that copies it. With the
name of its language after the backticks that open it, as in ` ```python `,
the code is coloured by what its words are, in colours made of the
palette's own, and the name stands beside the button. Enter sends, and
Shift with Enter starts a new line. The question mark beside the field
opens a card with an example of each, and of formulas.

A formula is written between dollar signs, as LaTeX or as Typst:
`$e^{i\pi} + 1 = 0$` or `$e^(i pi) + 1 = 0$` stands in its line of text,
and `$$x = \frac{-b}{2a}$$` or `$$x = (-b)/(2a)$$` gets a line of its own.
Each has its own way of writing that as well: LaTeX's brackets, `\(` and
`\)` in a line and `\[` and `\]` for a line of its own, which is how math
comes when it is pasted from elsewhere, and Typst's space inside each
dollar sign, `$ x = (-b)/(2a) $`, where that is all there is on its line or
lines. A formula in a line of text has to stand apart, with no letter or
digit right before it or after, so that `$5-$6` and `$HOME:$PATH` stay what
they are; a backslash before a dollar sign makes it a dollar sign anywhere.
What cannot be typeset is shown as it was written, with the reason under it.

Which of the two a formula between dollar signs is written in is told by
what only LaTeX has: a backslash with something right after it, or a brace
right after `^` or `_`. With either it is LaTeX, and without it is Typst,
where `a/b` is a fraction and `pi` is the letter; between LaTeX's brackets
it is always LaTeX. A formula as plain as `$x^2 + 1$` is the same in both.
Typst is turned into LaTeX first, by rules that cover what a chat needs of
it and not all of it: the names of symbols (`crates/server/static/typst-symbols.txt`),
fractions, what is attached with `_` and `^`, text between quotes, lines
that line up with `&` and `\`, and functions such as `sqrt`, `frac`,
`vec`, `mat`, `cases`, `abs` and `bold`. A name that is not known is passed
on as its letters, so `mc` in `$E = mc^2$` is still m times c. The app
typesets with RaTeX and the page with KaTeX, which RaTeX follows and whose
fonts it uses, so a formula looks the same in both, and the two read Typst
by the same rules, held to the same answers
(`crates/app/tests/typst-cases.txt`).

A web address becomes a link without
anything around it, and a click on it opens the browser; a link that leads
to anything but a web page or a mail address opens nothing. A link to a
picture (an address ending in png, jpg, jpeg, gif, webp or bmp) has the
picture shown under the message, in the app and on the web page. It is
fetched from wherever the link leads, which tells that place that someone
read the message; the app takes at most 25 MB from it and waits at most 20
seconds.

Files are shared with the paperclip beside the message field, or by
dropping them on the window. They go from one computer to the other and
never by way of the server: the chat tells the room the name and size,
and the bytes are sent to whoever asks for them. A picture up to 25 MB is
asked for at once and shown in the chat, where a click opens it and Save
puts it in the Downloads folder; any other file waits for its Download
button and goes there too. Since nothing is stored anywhere else, a file
can be fetched only while the one who shared it is in the room and the
file is still where it was, and someone who joins later does not see what
was shared before.

The audio panel is on the right, on the join screen, where a meter shows
that the microphone works, and in a room (behind the Audio button beside a
shared screen or in a narrow window). Everything on it takes effect at
once, also in the middle of a call:

- the microphone and the speakers, with a button that plays a test sound;
- echo cancellation, noise suppression and automatic volume, each on its own;
- the receive buffer: lower means less delay, higher tolerates more jitter;
- whether voice is sent always or only while a key is held.

A device that was chosen and is then unplugged gives way to the system
default, and is used again when it comes back. The name, room, server and
audio settings are remembered between runs.

The palette button beside the app's name, or in the bar at the top of a
narrow window, changes the colours of the interface: Nomad's own, the
Gruvbox, One Half, Monokai and Catppuccin families, and a dozen more. A
click on one applies it at once and leaves the list open, so that they can
be tried one after the other. The choice is remembered too. A new palette
is one more entry in `crates/app/src/palettes.rs`, where a test holds every
palette to text that can be read on what it is written on.

`--name`, `--room` and `--server` prefill the form and `--autojoin` skips it.
`--input`, `--output`, `--jitter-ms` and `--raw-mic` set the corresponding
audio settings, as in the command-line client below.

### Sharing a screen

"Share screen" asks the desktop which screen or window to share, through the
ScreenCast portal, and the desktop shows its own picker. Sharing sends
nothing by itself: a share shows up for the others as a Watch button in the
Screen column, and the picture goes only to those who press it. It is
encoded once, however many watch.

On Windows, where any program may look at the screen, Nomad asks
itself: a panel over the window lists the screens with their sizes and the
open windows with their programs, and a click on one starts the share.
Under them are the settings of the share. Escape or "Cancel" closes it.
Minimized windows are not listed, because they have no picture to send.

On a Mac the same panel lists the screens and the windows, those on the
screen first and then those that are minimized or on another desktop,
which can be shared all the same. The first time, macOS asks whether
Nomad may record the screen, and wants Nomad started again once
that is allowed; until then no windows are listed.

Watching opens the screen in the middle of the window, with the people on
the left and the chat or the audio panel on the right. Under the picture
are its resolution, frame rate and bitrate as they arrive, what decodes
it here, the delay from the sharer's screen to ours (encoding, half a round
trip, the receive buffer and decoding; what the capture and the display add
is not known), and the share of frames dropped here and of packets lost on
the way. "Maximize"
gives the picture the whole window and "Pop out" a window of its own. In a
narrow window all of this is on the Screens tab.

Packets that go missing are sent again, which keeps a stream whole through
a few percent of loss. When that is not enough, the viewer asks for a frame
to start over from, and the picture freezes for a moment.

How a screen is shared is set in the panel that asks what to share, and
while sharing in a card that the gear beside "Stop sharing" opens, with the
figures of the share in sight beside it. On Linux, where the desktop does
the asking, the gear is beside "Share screen" as well.

"Resolution" is the tallest picture to send, and "Frame rate" the frames
per second. Both can be changed in the middle of a share, where the picture
changes over without a break. "Native" sends the size the screen has. A
screen taller than the limit is scaled down; a smaller one is sent as it
is, up to 4096 pixels a side in H.264 and 8192 in HEVC and AV1.

The bitrate and the codec can be changed in the middle of a share as well:
viewers carry on watching without doing anything. Left on "Automatic", the
bitrate follows from size and frame rate: about
8.7 Mbit/s for 1080p at 60 frames per second and about 35 Mbit/s for 4K in
H.264, three quarters of that in HEVC and two thirds in AV1, which need
fewer bits for the same picture and take longer to encode. Otherwise it is
held to
the figure picked, from 1 to 50 Mbit/s. Every viewer gets the whole stream,
so what leaves the machine is the bitrate times the number of viewers. The
list of codecs has those this machine can encode, each with what would
encode it: "H.264 · NVENC (hardware)", "AV1 · libaom (software)".

While sharing, the block about yourself shows what is being sent, the codec
and the bitrate aimed for, what encodes it and how long that takes for a
frame, and who watches.
`--share-height` (0 for the size the screen has) and `--share-fps` set the
resolution and the frame rate when starting the app.

With "With sound" ticked, viewers also hear what the machine plays: games,
videos, music, whatever starts while sharing. What Nomad itself plays
is left out, so nobody gets the call back, and the microphone is not part
of it either. The sound travels as a stream of its own, in stereo, and each
viewer sets its volume apart from the voices, under the picture. For this,
Nomad opens a recording stream in PipeWire and connects every other
program's playback to it, with PipeWire's own `pw-dump` and `pw-link`. Of a
surround mix, only the front channels are taken. On Windows, the system
records what plays and leaves Nomad out, which takes Windows 11 or a
late build of Windows 10. A Mac does the same, under the leave it gives to
record the screen.

For trying things out without a second machine, `--share-test 1920x1080`
makes "Share screen" share a moving test picture of that size, with a tone
for its sound, without asking the desktop, and `--lose 2` loses 2% of the packets that arrive.

### Push-to-talk

On Windows, the key chosen with "Set key" works in every window, if it is
a letter, a digit, a function key or one of the keys for moving about.
Other keys work while the window has focus. The same goes for a Mac,
which goes by where a key is on an American keyboard: a letter that
another layout has elsewhere is followed in the wrong place. The rest of
this section is about Linux.

The key chosen with "Set key" works while the window has focus. For a key
that works everywhere, the app registers a shortcut named `push-to-talk` with
the desktop, through the GlobalShortcuts portal, the first time push-to-talk
is turned on. Which key triggers it is then set in the desktop, not in the
app.

Desktops only give such shortcuts to apps they can identify, so the launcher
entry has to be installed, under exactly this name. The Arch package does
that; otherwise:

```sh
install -Dm644 crates/app/assets/se.flowerboi.flowerchat.desktop \
    ~/.local/share/applications/se.flowerboi.flowerchat.desktop
```

Its `Exec` line assumes `nomad-chat` is on the `PATH`; change it if not.
Without the entry, the audio panel says that the desktop does not know the
app, and only the key chosen in the window works.

On Hyprland the shortcut is bound with the `global` dispatcher, as
`se.flowerboi.flowerchat:push-to-talk`; `hyprctl globalshortcuts` lists it
while the app runs.

The interface is drawn from a plain data model, so `crates/app/tests`
renders every screen from fixed data and compares the result with the images
in `crates/app/tests/snapshots`. After an intended visual change, accept the
new images with `UPDATE_SNAPSHOTS=1 cargo test -p flowerchat-app`.

## Running the command-line client

```sh
cargo run -p flowerchat-client -- --name martin
```

This joins the room `lounge` on the local server and talks to whoever is
there, including browser tabs and the app. `--help` lists the options; the
ones that matter most:

| Option | Meaning |
| --- | --- |
| `--room`, `--server` | Where to join. |
| `--input`, `--output` | PipeWire/PulseAudio device names, instead of the defaults. On Windows, the ids `gst-device-monitor-1.0` shows as `device.id`; on a Mac, those it shows as `unique-id`. |
| `--jitter-ms` | Receive buffer, 40 ms by default. Lower means less delay but less tolerance for network jitter. |
| `--raw-mic` | Skip echo cancellation, noise suppression and automatic gain. |
| `--stats` | Print each connection's statistics and levels once a second. |
| `--say` | Send a chat message to each peer once connected. |
| `--share-test` | Share a moving test picture of this size, such as `1920x1080`. |
| `--share-node` | Linux: share a PipeWire video stream that is open to everyone, by its node id. |
| `--share-monitor` | Windows and macOS: share a monitor, by its number from zero. |
| `--share-window` | macOS: share a window, by the number the system knows it by. |
| `--share-height`, `--share-fps` | The tallest picture to send (0 for the size it has), and how many frames per second. |
| `--share-silent` | Share the picture without the sound that goes with it. |
| `--share-codec` | Codec to share in: `h264` (the default), `hevc` or `av1`. |
| `--share-kbps` | Bitrate to share at, in kbit/s. Without it, the bitrate follows size and frame rate. |
| `--watch` | Watch every screen that is shared, without showing it, and print how it goes. |
| `--software-video` | Encode and decode video on the processor even where the graphics card could. |
| `--lose` | Lose this many percent of the packets that arrive, to see what a poor network does. |

Set `RUST_LOG=flowerchat_client=debug` to see the SDP being exchanged.

### Measuring latency

Two clients on the same machine can time the audio path between them without
any audio device:

```sh
cargo run -p flowerchat-client -- --name a --test-tone --measure
cargo run -p flowerchat-client -- --name b --test-tone --measure
```

`--test-tone` replaces the microphone with one click per second, aligned to
whole seconds of the system's monotonic clock. `--measure` replaces the
speakers with a detector that reports how old each click is when it would be
played. The figure covers encoding, the network, the receive buffer, decoding
and mixing. It does not include the buffers of the microphone and speaker
devices, or anything the hardware adds.

## Signaling protocol

Clients connect to `/ws` and exchange JSON messages, each with a `type` field.

| Direction | Message | Purpose |
| --- | --- | --- |
| client to server | `{"type":"join","room":"…","name":"…"}` | Must be sent first. With `"invite":"…"` on a server that asks for one. |
| client to server | `{"type":"watch"}` | Sent first in place of a `join`, also with `invite`: asks for the rooms. Such a connection is in no room. |
| server to client | `{"type":"rooms","rooms":[{"name":"…","peers":[{"id":1,"name":"…"}]}]}` | To a connection that sent `watch`: at once, and whenever someone joins or leaves a room. |
| client to server | `{"type":"signal","to":2,"data":{…}}` | Relay `data` to a peer in the same room. |
| server to client | `{"type":"welcome","id":3,"peers":[…],"iceServers":[…]}` | Join accepted; lists the peers already present. |
| server to client | `{"type":"peer-joined","id":4,"name":"…"}` | Someone joined the room. |
| server to client | `{"type":"peer-left","id":4}` | Someone left the room. |
| server to client | `{"type":"signal","from":2,"data":{…}}` | Relayed from another peer. |
| server to client | `{"type":"error","message":"…"}` | Sent before the server closes the connection. |

`data` carries either `{"description": …}` (an SDP offer or answer) or
`{"candidate": …}` (an ICE candidate). The server does not inspect it.
A room holds at most 8 peers.

Of two peers, the one with the lower id makes the offer. Each connection also
carries a data channel named `control`, created by both sides with
`negotiated: true` and id 0, for small JSON messages:

| Message | Meaning |
| --- | --- |
| `{"muted": true}` | The sender muted or unmuted. |
| `{"chat": "…"}` | A chat message. |
| `{"sharing": {…}}` | What the sender shares of its screen: `width`, `height`, `fps`, `codec` (`h264`, `hevc` or `av1`) and `kbps` as set, `encoder` for what encodes it (`NVENC`, `x265` and so on) and `software` for whether that runs on its processor, `sentFps` and `encodeMs` as measured, `sound` for whether sound comes with it, and `watchers`, the ids of those it sends to. Repeated about once a second. |
| `{"sharing": null}` | The sender stopped sharing. |
| `{"watch": true}` | The sender wants the receiver's share, or with `false` no longer does. |

Native clients offer and accept video on every connection from the start,
one stream each for H.264, HEVC and AV1, each with retransmission, and a
second Opus stream for the sound of a shared screen, so that sharing,
watching and changing codec need no new negotiation. Nothing is sent on any
of them until a peer asks to watch, and then only on the stream of the codec
the sharer has picked. A browser
that offers only audio gets only audio.

## Deployment

The signaling server runs as a container; `deploy/dockge` has the stack and
what the reverse proxy needs. Pushes to `main` publish the image, and
Watchtower on the host picks it up.

The app and the command-line client reach a server behind TLS with a
`wss://` address, such as `wss://chat.example.org/ws`.

## Licence

Nomad is free software under the GNU General Public License, version 3
or later: see `LICENSE`. Version 3 and not 2, because some of what it is
built on is under the Apache License 2.0, which only goes together with
the later one. The font the app carries, Inter, is under the SIL Open Font
License (`crates/app/assets/Inter-LICENSE.txt`), and so are the fonts its
formulas are set in, which are KaTeX's (`KaTeX-fonts-LICENSE.txt` beside
it). KaTeX and highlight.js, which the
server carries for the page, are under the MIT and the BSD 3-Clause
license, each beside its files in `crates/server/static/vendor`.

## Tests

```sh
cargo test --workspace
```

The client's end-to-end tests start a server and two clients, check that
they measure a plausible latency, and change settings in the middle of the
call. They need a network interface other than loopback, but no audio device.
The sharing tests, in the client and in the app, also need an NVIDIA
graphics card: one client shares a test picture, others watch it, one of
them through 2% packet loss, and the voice must stay as quick as it was. In
the app's test, the app itself shares and watches through its buttons,
without showing a window. `software.rs` in the client does without the
card: the processor encodes the picture in each codec and decodes it for
one of two viewers. Two more tests in `video.rs` run every encoder and
decoder the machine has, card or processor, and hold each to its bitrate,
its frame rate and to keyframes only when asked.

One test is left out of that, and is run on request:

```sh
cargo test -p flowerchat-app -- --ignored
```

It runs the whole app without showing a window, joins a room, and works the
audio panel like a user would, checking what another participant and the
sound devices get to hear. For that it adds three virtual sound devices to
the system with `pactl` and removes them when it ends. It takes a minute, and
neither plays on nor listens to a real device.
