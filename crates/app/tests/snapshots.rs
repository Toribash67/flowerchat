//! Renders each screen from a fixed model and compares it with the image in
//! `tests/snapshots`. Run with `UPDATE_SNAPSHOTS=1` to accept new output.

use std::sync::LazyLock;
use std::time::Duration;

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use flowerchat_app::model::{
    Directory, Entry, EntryKind, FileState, OwnShare, PeerRow, RoomModel, SharedFile, Watching,
};
use flowerchat_app::pictures::Thumbs;
use flowerchat_app::screen::{Choice, Choices};
use flowerchat_app::settings::{DeviceChoice, SendMode};
use flowerchat_app::talk::GlobalKey;
use flowerchat_app::timeline::Happening;
use flowerchat_app::views::{self, Env, Picture, Screen, Tab, UiState};
use flowerchat_client::audio::{AudioDevice, AudioDevices};
use flowerchat_client::session::{
    Codec, ConnectionState, PeerStats, Route, ShareCodec, Sharing, WatchStats,
};
use flowerchat_protocol::{PeerInfo, RoomInfo};

const WIDE: Vec2 = Vec2::new(1280.0, 720.0);
const NARROW: Vec2 = Vec2::new(360.0, 640.0);

fn peer(id: u64, name: &str, route: Route, rtt: f64, loss: f64, jitter: f64, kbps: f64) -> PeerRow {
    let mut peer = PeerRow::new(id, name);
    peer.state = ConnectionState::Connected;
    peer.stats = PeerStats {
        route: Some(route),
        round_trip_ms: Some(rtt),
        loss_percent: Some(loss),
        jitter_ms: Some(jitter),
        receiving_kbps: Some(kbps),
        sending_kbps: Some(64.0),
        ..PeerStats::default()
    };
    peer
}

/// A room showing every state a row can be in.
fn room() -> RoomModel {
    let mut room = RoomModel::new("lounge", "chat.example.org", "robin");
    room.in_room = Duration::from_secs(42 * 60 + 17);
    room.me.mic_level = 0.42;
    room.me.sending_kbps = Some(64.0);

    let mut alex = peer(2, "alex", Route::Direct, 18.0, 0.0, 2.0, 61.0);
    alex.speaking = true;
    let mut sam = peer(3, "sam", Route::Direct, 24.0, 0.0, 3.0, 58.0);
    sam.volume = 1.4;
    let mut kim = peer(4, "kim", Route::Direct, 31.0, 0.2, 4.0, 6.0);
    kim.muted = true;
    kim.volume = 0.6;
    let jo = peer(5, "jo", Route::Relayed, 71.0, 1.4, 11.0, 60.0);
    let charlie = PeerRow::new(6, "charlie");
    room.peers = vec![alex, sam, kim, jo, charlie];

    let event = |time: &str, happening| Entry {
        time: time.into(),
        kind: EntryKind::Event(happening),
    };
    let message = |time: &str, from: &str, text: &str| Entry {
        time: time.into(),
        kind: EntryKind::Message {
            from: from.into(),
            by: None,
            text: text.into(),
        },
    };
    room.timeline = vec![
        event(
            "20:58",
            Happening::WeJoined {
                room: "lounge".into(),
                with: vec!["alex".into(), "sam".into()],
            },
        ),
        event("20:58", Happening::Connected("alex".into())),
        event("20:58", Happening::Connected("sam".into())),
        message(
            "21:00",
            "sam",
            "evening! is the sound better than last time?",
        ),
        message("21:01", "robin", "much better on my end, no echo at all"),
        event("21:02", Happening::Arrived("kim".into())),
        event("21:02", Happening::Arrived("jo".into())),
        event("21:03", Happening::Connected("jo".into())),
        event("21:03", Happening::Connected("kim".into())),
        message("21:04", "alex", "can everyone hear me alright?"),
        event("21:04", Happening::Arrived("charlie".into())),
    ];
    room
}

fn form() -> UiState {
    UiState {
        name: "robin".into(),
        room: "lounge".into(),
        server: "wss://chat.example.org/ws".into(),
        ..UiState::default()
    }
}

fn devices() -> AudioDevices {
    let device = |id: &str, label: &str, is_default: bool| AudioDevice {
        id: id.into(),
        label: label.into(),
        is_default,
    };
    AudioDevices {
        inputs: vec![
            device("headset-mic", "USB headset", true),
            device("onboard-mic", "Built-in audio", false),
        ],
        outputs: vec![
            device("headset", "USB headset", true),
            device("hdmi", "Monitor (HDMI)", false),
        ],
    }
}

/// What a graphics card a few years old leaves to choose from: it encodes
/// the first two, and the processor has to encode the third.
const CODECS: [ShareCodec; 3] = [
    ShareCodec {
        codec: Codec::H264,
        encoder: "NVENC",
        software: false,
    },
    ShareCodec {
        codec: Codec::Hevc,
        encoder: "NVENC",
        software: false,
    },
    ShareCodec {
        codec: Codec::Av1,
        encoder: "libaom",
        software: true,
    },
];

/// A server's rooms, with these people in them.
fn directory(rooms: &[(&str, &[&str])]) -> Directory {
    let mut id = 0;
    Directory::Listed(
        rooms
            .iter()
            .map(|(name, people)| RoomInfo {
                name: (*name).into(),
                peers: people
                    .iter()
                    .map(|name| {
                        id += 1;
                        PeerInfo {
                            id,
                            name: (*name).into(),
                        }
                    })
                    .collect(),
            })
            .collect(),
    )
}

/// The rooms as someone in the lounge of [`room`] is told of them.
static ROOMS: LazyLock<Directory> = LazyLock::new(|| {
    directory(&[
        ("lounge", &["alex", "sam", "kim", "jo", "robin", "charlie"]),
        ("games", &["mika", "noor"]),
        ("quiet corner", &[]),
    ])
});

/// The same server, to someone who is yet to join a room.
static ROOMS_FROM_OUTSIDE: LazyLock<Directory> = LazyLock::new(|| {
    directory(&[
        ("lounge", &["alex", "sam", "kim", "jo"]),
        ("games", &["mika", "noor"]),
        ("quiet corner", &[]),
    ])
});

/// A chat without pictures in it.
static NO_PICTURES: LazyLock<Thumbs> = LazyLock::new(Thumbs::default);

/// An ordinary machine, not in a room.
fn lobby_env(devices: &AudioDevices) -> Env<'_> {
    Env {
        rooms: &ROOMS_FROM_OUTSIDE,
        ..env(devices)
    }
}

/// An ordinary machine with an open mic.
fn env(devices: &AudioDevices) -> Env<'_> {
    Env {
        rooms: &ROOMS,
        devices,
        global_key: GlobalKey::Off,
        transmitting: true,
        picture: None,
        codecs: &CODECS,
        desktop_asks: false,
        thumbs: &NO_PICTURES,
    }
}

fn sharing(watchers: &[u64]) -> Sharing {
    Sharing {
        width: 1920,
        height: 1080,
        source_width: 2560,
        source_height: 1440,
        fps: 60,
        codec: Codec::H264,
        encoder: "NVENC".into(),
        software: false,
        kbps: 8700,
        sent_fps: 60.0,
        encode_ms: 4.0,
        sound: true,
        watchers: watchers.to_vec(),
    }
}

/// The room with alex sharing a screen that sam and jo watch.
fn room_with_share() -> RoomModel {
    let mut room = room();
    room.peers[0].sharing = Some(sharing(&[3, 5]));
    room.peers[0].stats.video_receiving_kbps = Some(8437.0);
    room.peers[0].stats.video_loss_percent = Some(0.0);
    room.peers[0].stats.sound_receiving_kbps = Some(161.0);
    room.peers[0].stream_volume = 0.8;
    room.timeline.push(Entry {
        time: "21:04".into(),
        kind: EntryKind::Event(Happening::Other("alex started sharing a screen".into())),
    });
    room
}

/// The same with us watching too.
fn room_watching() -> RoomModel {
    let mut room = room_with_share();
    room.watch(2, "21:05");
    room.watching = Some(Watching {
        id: 2,
        stats: WatchStats {
            width: 1920,
            height: 1080,
            fps: 59.8,
            dropped_percent: 0.1,
            decode_ms: 3.2,
            decoder: "NVDEC",
            software: false,
        },
    });
    room.timeline.push(Entry {
        time: "21:06".into(),
        kind: EntryKind::Message {
            from: "jo".into(),
            by: Some(5),
            text: "looks sharp, text is readable".into(),
        },
    });
    room
}

/// Something that reads as a desktop from a distance: a wallpaper, two
/// windows and a bar along the bottom.
fn fake_screen() -> egui::ColorImage {
    let (width, height) = (960, 540);
    let mut image = egui::ColorImage::filled([width, height], egui::Color32::from_rgb(38, 52, 74));
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, color: [u8; 3]| {
        for y in y0..y1 {
            for x in x0..x1 {
                image.pixels[y * width + x] = egui::Color32::from_rgb(color[0], color[1], color[2]);
            }
        }
    };
    fill(60, 50, 560, 400, [236, 236, 232]);
    fill(60, 50, 560, 78, [70, 78, 92]);
    fill(90, 110, 430, 122, [150, 152, 156]);
    fill(90, 140, 500, 152, [150, 152, 156]);
    fill(90, 170, 380, 182, [150, 152, 156]);
    fill(600, 120, 900, 460, [24, 26, 30]);
    fill(600, 120, 900, 148, [70, 78, 92]);
    fill(620, 170, 800, 180, [76, 195, 138]);
    fill(620, 196, 860, 206, [110, 116, 126]);
    fill(0, 510, 960, 540, [58, 66, 80]);
    image
}

/// Draws a view that shows a shared screen, with [`fake_screen`] as the
/// picture.
fn snapshot_with_picture(name: &str, size: Vec2, mut draw: impl FnMut(&mut egui::Ui, Picture)) {
    let mut texture = None;
    snapshot(name, size, |ui| {
        let texture = texture.get_or_insert_with(|| {
            ui.ctx()
                .load_texture("screen", fake_screen(), egui::TextureOptions::LINEAR)
        });
        let picture = Picture {
            texture: texture.id(),
            size: texture.size_vec2(),
        };
        draw(ui, picture);
    });
}

/// Held while a test draws. Each test draws with a graphics device of its
/// own, and on Windows, through Direct3D 12, several of them at work at
/// once ended about two runs in five with an access violation.
static DRAWING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Waits for the turn to draw. A test that failed while it had the turn
/// does not take it from the others.
fn turn() -> std::sync::MutexGuard<'static, ()> {
    DRAWING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn snapshot(name: &str, size: Vec2, mut draw: impl FnMut(&mut egui::Ui)) {
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| draw(ui));
    harness.run();
    harness.snapshot_options(name, &options());
}

/// How closely a drawing has to match its image.
fn options() -> egui_kittest::SnapshotOptions {
    // The images were made on Linux. Windows draws through another graphics
    // backend, which rounds the edges of a few letters differently.
    egui_kittest::SnapshotOptions::new()
        .max_failed_pixels(egui_kittest::OsThreshold::new(0).windows(16))
}

#[test]
fn lobby_wide() {
    let mut state = form();
    let devices = devices();
    let screen = || Screen::Lobby {
        connecting: false,
        error: None,
        mic_level: 0.42,
    };
    snapshot("lobby_wide", WIDE, |ui| {
        views::draw(ui, screen(), &lobby_env(&devices), &mut state);
    });
}

#[test]
fn lobby_with_error() {
    let mut state = form();
    let devices = devices();
    snapshot("lobby_with_error", NARROW, |ui| {
        let screen = Screen::Lobby {
            connecting: false,
            error: Some("cannot reach the signaling server at wss://chat.example.org/ws"),
            mic_level: 0.0,
        };
        views::draw(ui, screen, &lobby_env(&devices), &mut state);
    });
}

#[test]
fn room_wide() {
    let room = room();
    let mut state = form();
    let devices = devices();
    snapshot("room_wide", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

#[test]
fn room_wide_muted_and_deafened() {
    let mut room = room();
    room.me.muted = true;
    room.me.deafened = true;
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_muted_and_deafened", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

#[test]
fn room_narrow_people() {
    let room = room();
    let mut state = form();
    let devices = devices();
    snapshot("room_narrow_people", NARROW, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

#[test]
fn room_narrow_chat() {
    let room = room();
    let mut state = form();
    state.tab = Tab::Chat;
    let devices = devices();
    snapshot("room_narrow_chat", NARROW, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// A right-click on someone in the list of rooms shows how the connection
/// to them is doing, and how loud they are played.
#[test]
fn room_wide_asking_about_someone() {
    let room = room();
    let mut state = form();
    let devices = devices();
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(WIDE)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| {
            views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
        });
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "jo")
        .click_secondary();
    harness.run();
    harness.snapshot_options("room_wide_asking_about_someone", &options());
}

/// A picture someone took: sky, hills and a sun.
fn fake_photo() -> egui::ColorImage {
    let (width, height) = (480, 320);
    let mut image =
        egui::ColorImage::filled([width, height], egui::Color32::from_rgb(96, 156, 214));
    for y in 0..height {
        for x in 0..width {
            let hill = 230.0 + 30.0 * (x as f32 / 70.0).sin();
            let sun = (x as f32 - 380.0).hypot(y as f32 - 70.0) < 32.0;
            if y as f32 > hill {
                image.pixels[y * width + x] = egui::Color32::from_rgb(58, 122, 72);
            } else if sun {
                image.pixels[y * width + x] = egui::Color32::from_rgb(250, 214, 96);
            }
        }
    }
    image
}

/// The chat with what can be written in it.
#[test]
fn room_wide_with_formatting() {
    let mut room = room();
    room.timeline.truncate(3);
    room.say(
        "21:00",
        "sam".into(),
        concat!(
            "**Bold**, *italic*, ~~struck~~ and `inline code`, with a link to ",
            "https://example.org/guide_(draft) and [one with a name](https://example.org).\n",
            "A second line, then a list and a quote:\n\n",
            "1. one\n2. two\n   - and under it\n\n",
            "> someone said this\n",
        )
        .into(),
    );
    room.say(
        "21:01",
        "robin".into(),
        concat!(
            "## This is what fails\n",
            "```rust\n",
            "fn main() {\n",
            "    println!(\"hello, room\");\n",
            "}\n",
            "```\n",
            "and `cargo run` says so",
        )
        .into(),
    );
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_with_formatting", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// The chat with formulas in it: in a line of text, on lines of their
/// own, one taller than its line, one that cannot be typeset, and what
/// only looks like one.
#[test]
fn room_wide_with_math() {
    let mut room = room();
    room.timeline.truncate(3);
    room.say(
        "21:00",
        "sam".into(),
        concat!(
            "Euler has it that $e^{i\\pi} + 1 = 0$, and for $a \\ne 0$ the roots of ",
            "$ax^2 + bx + c$ are\n",
            "$$x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}$$\n",
            "which is all there is to it.",
        )
        .into(),
    );
    room.say(
        "21:01",
        "robin".into(),
        concat!(
            "In a line a sum is set small, $\\sum_{i=1}^{n} \\frac{1}{i^2}$, and the ",
            "line makes room for it. It cost $5 and then $6, `$x$` is code, ",
            "`echo $HOME:$PATH` and $HOME:$PATH are not math, and neither is ",
            "$\\frac{1}{$. LaTeX's own brackets work too: \\(\\alpha + \\beta\\).\n\n",
            "> quoted: $\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}$\n\n",
            "$$\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix} ",
            "\\begin{pmatrix} x \\\\ y \\end{pmatrix} = ",
            "\\begin{pmatrix} ax + by \\\\ cx + dy \\end{pmatrix}$$",
        )
        .into(),
    );
    room.say(
        "21:02",
        "sam".into(),
        concat!(
            "What is no command, as in $\\nosuch{x}$, is said to be none:\n",
            "$$\\frac{1}{2} + \\nosuch{x}$$",
        )
        .into(),
    );
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_with_math", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// The chat with the same math written the way Typst has it and the way
/// LaTeX has it, which is to look the same: in a line, on lines of its
/// own in both of the ways there are to write that, and with lines that
/// line up.
#[test]
fn room_wide_with_typst() {
    let mut room = room();
    room.timeline.truncate(3);
    room.say(
        "21:00",
        "sam".into(),
        concat!(
            "As Typst: $sum_(i=1)^n 1/i^2 <= pi^2/6$ and $x in RR$, $f: A -> B$, ",
            "$lim_(x -> 0) (sin x)/x = 1$.\n",
            "As LaTeX: $\\sum_{i=1}^{n} \\frac{1}{i^2} \\leq \\frac{\\pi^2}{6}$ and ",
            "$x \\in \\mathbb{R}$, $f: A \\rightarrow B$, ",
            "$\\lim_{x \\rightarrow 0} \\frac{\\sin x}{x} = 1$.",
        )
        .into(),
    );
    room.say(
        "21:01",
        "robin".into(),
        concat!(
            "A line of its own, with a space inside each dollar sign:\n",
            "$ x = (-b plus.minus sqrt(b^2 - 4 a c))/(2 a) $\n",
            "or between two of them:\n",
            "$$mat(a, b; c, d) vec(x, y) = vec(a x + b y, c x + d y)$$\n",
            "and lines that line up:\n",
            "$ (a + b)^2 &= (a + b)(a + b) \\\n",
            "  &= a^2 + 2 a b + b^2 $\n",
            "It cost 5 $ and then 6 $, which is money.\n\n",
            "> and quoted:\n> $ integral_0^oo e^(-x^2) dif x = sqrt(pi)/2 $",
        )
        .into(),
    );
    room.say(
        "21:02",
        "sam".into(),
        concat!(
            "$ f(x) = cases(x^2 & \"if\" x >= 0, -x & \"otherwise\") $\n",
            "and $abs(x) <= norm(bold(v))$, $binom(n, k)$, $hat(x) dot arrow(y)$, ",
            "$A subset.eq B$, $forall epsilon > 0 exists delta$.",
        )
        .into(),
    );
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_with_typst", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// The chat with code in the languages it was said to be in.
#[test]
fn room_wide_with_code() {
    let mut room = room();
    room.timeline.truncate(3);
    room.say(
        "21:00",
        "sam".into(),
        concat!(
            "```python\n",
            "# the rooms with someone in them\n",
            "def busy(rooms: dict[str, list[str]]) -> list[str]:\n",
            "    return [name for name, people in rooms.items() if len(people) > 0]\n",
            "```\n",
            "or in the shell:\n",
            "```sh\n",
            "curl -s https://chat.example.org/rooms | jq '.[] | select(.people > 0)'\n",
            "```",
        )
        .into(),
    );
    room.say(
        "21:01",
        "robin".into(),
        concat!(
            "```json\n",
            "{ \"room\": \"lounge\", \"people\": 6, \"open\": true }\n",
            "```\n",
            "```diff\n",
            "-let buffer = 80;\n",
            "+let buffer = 40;\n",
            "```\n",
            "and with no language named:\n",
            "```\n",
            "let buffer = 40; // as it was written\n",
            "```",
        )
        .into(),
    );
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_with_code", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// The chat with a file in every state a file can be in.
#[test]
fn room_wide_with_files() {
    let mut room = room();
    room.timeline.truncate(1);
    let file = |from: &str, owner, id, name: &str, size, state| Entry {
        time: "21:02".into(),
        kind: EntryKind::File {
            from: from.into(),
            file: SharedFile {
                owner,
                id,
                name: name.into(),
                size,
                state,
            },
        },
    };
    let here = |path: &str, kept| FileState::Here {
        path: path.into(),
        kept,
    };
    room.timeline.extend([
        file(
            "alex",
            Some(2),
            1,
            "hills.jpg",
            2_437_000,
            here("shown/hills.jpg", false),
        ),
        file(
            "sam",
            Some(3),
            1,
            "meeting notes.pdf",
            381_000,
            FileState::Offered,
        ),
        file(
            "jo",
            Some(5),
            1,
            "recording of the whole evening with a long name.flac",
            1_250_000_000,
            FileState::Fetching {
                received: 410_000_000,
            },
        ),
        file(
            "robin",
            None,
            1,
            "plan.zip",
            48_200,
            here("mine/plan.zip", true),
        ),
        file(
            "kim",
            Some(4),
            1,
            "save.dat",
            900,
            FileState::Failed("it is no longer where it was shared from".into()),
        ),
    ]);
    let mut state = form();
    let devices = devices();
    let mut thumbs = None;
    snapshot("room_wide_with_files", WIDE, |ui| {
        let thumbs = thumbs.get_or_insert_with(|| {
            let photo = ui
                .ctx()
                .load_texture("photo", fake_photo(), egui::TextureOptions::LINEAR);
            let mut thumbs = Thumbs::default();
            thumbs.insert("shown/hills.jpg", photo);
            thumbs
        });
        let env = Env {
            thumbs,
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

/// Links to pictures have their pictures under the messages they are in:
/// one that is here, one on its way, and one that turned out to be none.
#[test]
fn room_wide_with_linked_pictures() {
    let mut room = room();
    room.timeline.truncate(1);
    room.say(
        "21:02",
        "kim".into(),
        "the view from up here: https://example.org/photos/hills.jpg".into(),
    );
    room.say(
        "21:03",
        "sam".into(),
        "and ![the map](https://example.org/map.png) we used".into(),
    );
    room.say(
        "21:04",
        "jo".into(),
        "this one is gone https://example.org/gone.gif but this is no picture: \
         https://example.org/page"
            .into(),
    );
    let mut state = form();
    let devices = devices();
    let mut thumbs = None;
    snapshot("room_wide_with_linked_pictures", WIDE, |ui| {
        let thumbs = thumbs.get_or_insert_with(|| {
            let photo = ui
                .ctx()
                .load_texture("photo", fake_photo(), egui::TextureOptions::LINEAR);
            let mut thumbs = Thumbs::default();
            thumbs.insert_linked("https://example.org/photos/hills.jpg", Some(photo));
            thumbs.insert_linked("https://example.org/map.png", None);
            thumbs
        });
        let env = Env {
            thumbs,
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

/// The edge of the column with the rooms is dragged to the right, and the
/// edge of the audio settings to the left. Both get wider, and the chat
/// between them makes do with what is left.
#[test]
fn room_wide_with_its_columns_dragged_wider() {
    let room = room();
    let mut state = form();
    let devices = devices();
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(WIDE)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| {
            views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
        });
    harness.run();
    for (from, to) in [(240.0, 320.0), (992.0, 900.0)] {
        harness.hover_at(egui::pos2(from, 300.0));
        harness.run();
        harness.drag_at(egui::pos2(from, 300.0));
        harness.run();
        harness.hover_at(egui::pos2(to, 300.0));
        harness.run();
        harness.drop_at(egui::pos2(to, 300.0));
        harness.run();
    }
    harness.snapshot_options("room_wide_with_its_columns_dragged_wider", &options());
}

/// What a machine with two screens and a few programs open has to share.
fn share_choices() -> Choices {
    let choice = |id, title: &str, detail: &str| Choice {
        id,
        title: title.into(),
        detail: detail.into(),
    };
    Choices {
        screens: vec![
            choice(1, "Screen 1", "2560 × 1440 · main"),
            choice(2, "Screen 2", "1920 × 1080"),
        ],
        windows: vec![
            choice(10, "Rocket League (64-bit, DX11, Cooked)", "RocketLeague"),
            choice(
                11,
                "video.rs - flowerchat - Visual Studio Code and a title that goes on for a while",
                "Code",
            ),
            choice(12, "Inbox - Mozilla Firefox", "firefox"),
            choice(13, "Windows PowerShell", "WindowsTerminal"),
        ],
    }
}

#[test]
fn room_wide_choosing_what_to_share() {
    let mut room = room();
    room.me.share = OwnShare::Starting;
    let mut state = form();
    state.share_choices = Some(share_choices());
    let devices = devices();
    let env = env(&devices);
    snapshot("room_wide_choosing_what_to_share", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_narrow_choosing_what_to_share() {
    let mut room = room();
    room.me.share = OwnShare::Starting;
    let mut state = form();
    state.share_choices = Some(share_choices());
    let devices = devices();
    let env = env(&devices);
    snapshot("room_narrow_choosing_what_to_share", NARROW, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_wide_push_to_talk() {
    let room = room();
    let mut state = form();
    state.settings.send = SendMode::WhileKeyHeld;
    state.settings.talk_key = Some("F8".into());
    state.settings.noise_suppression = false;
    state.settings.receive_buffer_ms = 80;
    // Chosen once, but not plugged in now.
    state.settings.microphone = Some(DeviceChoice {
        id: "webcam-mic".into(),
        label: "Webcam".into(),
    });
    let devices = devices();
    let env = Env {
        rooms: &ROOMS,
        devices: &devices,
        global_key: GlobalKey::Ready {
            trigger: String::new(),
        },
        transmitting: false,
        picture: None,
        codecs: &CODECS,
        desktop_asks: false,
        thumbs: &NO_PICTURES,
    };
    snapshot("room_wide_push_to_talk", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_narrow_audio() {
    let room = room();
    let mut state = form();
    state.tab = Tab::Audio;
    state.settings.send = SendMode::WhileKeyHeld;
    let devices = devices();
    let env = Env {
        rooms: &ROOMS,
        devices: &devices,
        global_key: GlobalKey::Unavailable(
            "the desktop does not know this app (is se.flowerboi.flowerchat.desktop installed?)"
                .into(),
        ),
        transmitting: false,
        picture: None,
        codecs: &CODECS,
        desktop_asks: false,
        thumbs: &NO_PICTURES,
    };
    snapshot("room_narrow_audio", NARROW, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_wide_someone_sharing() {
    let room = room_with_share();
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_someone_sharing", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

#[test]
fn room_wide_sharing_our_screen() {
    let mut room = room();
    room.me.share = OwnShare::Sharing(sharing(&[3, 5]));
    let mut state = form();
    let devices = devices();
    snapshot("room_wide_sharing_our_screen", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// Our processor encodes what we share, for want of a graphics card that
/// encodes the codec picked.
#[test]
fn room_wide_sharing_in_software() {
    let mut room = room();
    room.me.share = OwnShare::Sharing(Sharing {
        codec: Codec::Av1,
        encoder: "libaom".into(),
        software: true,
        kbps: 5700,
        encode_ms: 9.0,
        ..sharing(&[3, 5])
    });
    let mut state = form();
    state.settings.share_codec = Codec::Av1.id().into();
    let devices = devices();
    snapshot("room_wide_sharing_in_software", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

/// Our processor decodes what we watch, for want of a graphics card that
/// decodes its codec.
#[test]
fn room_stream_decoded_in_software() {
    let mut room = room_watching();
    room.peers[0].sharing.as_mut().unwrap().codec = Codec::Av1;
    let stats = &mut room.watching.as_mut().unwrap().stats;
    (stats.decoder, stats.software) = ("dav1d", true);
    let mut state = form();
    let devices = devices();
    snapshot_with_picture("room_stream_decoded_in_software", WIDE, |ui, picture| {
        let env = Env {
            picture: Some(picture),
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_stream() {
    let room = room_watching();
    let mut state = form();
    let devices = devices();
    snapshot_with_picture("room_stream", WIDE, |ui, picture| {
        let env = Env {
            picture: Some(picture),
            codecs: &CODECS,
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_stream_before_the_first_frame() {
    let mut room = room_watching();
    room.watching.as_mut().unwrap().stats = WatchStats::default();
    room.peers[0].stats.video_receiving_kbps = None;
    room.peers[0].stats.video_loss_percent = None;
    room.peers[0].stats.sound_receiving_kbps = None;
    room.peers[0].sharing.as_mut().unwrap().sound = false;
    let mut state = form();
    state.beside_screen = views::Beside::Audio;
    let devices = devices();
    snapshot("room_stream_before_the_first_frame", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
    });
}

#[test]
fn room_maximized() {
    let room = room_watching();
    let mut state = form();
    state.maximized = true;
    // One message came in after the chat was last looked at.
    state.messages_seen = 3;
    let devices = devices();
    snapshot_with_picture("room_maximized", WIDE, |ui, picture| {
        let env = Env {
            picture: Some(picture),
            codecs: &CODECS,
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_narrow_screens() {
    let room = room_watching();
    let mut state = form();
    state.tab = Tab::Screens;
    state.messages_seen = 3;
    let devices = devices();
    snapshot_with_picture("room_narrow_screens", NARROW, |ui, picture| {
        let env = Env {
            picture: Some(picture),
            codecs: &CODECS,
            ..env(&devices)
        };
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

/// The list of palettes is opened and one is picked from it. The list
/// stays open, already in the colours picked.
#[test]
fn lobby_choosing_colours() {
    let mut state = form();
    let devices = devices();
    {
        let _turn = turn();
        let mut harness = Harness::builder()
            .with_size(WIDE)
            .with_pixels_per_point(1.0)
            .wgpu()
            .build_ui(|ui| {
                let screen = Screen::Lobby {
                    connecting: false,
                    error: None,
                    mic_level: 0.42,
                };
                views::draw(ui, screen, &lobby_env(&devices), &mut state);
            });
        harness.run();
        harness.get_by_label("Colours").click();
        harness.run();
        harness.get_by_label("Gruvbox Darker").click();
        harness.run();
        harness.snapshot_options("lobby_choosing_colours", &options());
    }
    assert_eq!(state.settings.palette, "gruvbox-darker");
}

#[test]
fn room_wide_in_a_dark_palette() {
    let room = room();
    let mut state = form();
    state.settings.palette = "gruvbox-darker".into();
    let devices = devices();
    let env = env(&devices);
    snapshot("room_wide_in_a_dark_palette", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

#[test]
fn room_wide_in_a_light_palette() {
    let room = room();
    let mut state = form();
    state.settings.palette = "catppuccin-latte".into();
    let devices = devices();
    let env = env(&devices);
    snapshot("room_wide_in_a_light_palette", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

/// Enter sends what was written, and Shift with Enter starts a new line in
/// it. The buttons of the chat ask for what they say.
#[test]
fn the_chat_sends_attaches_and_fetches() {
    use egui::accesskit::Role;
    use std::cell::RefCell;
    use views::Action;

    let mut room = room();
    room.timeline.truncate(1);
    room.timeline.push(Entry {
        time: "21:02".into(),
        kind: EntryKind::File {
            from: "sam".into(),
            file: SharedFile {
                owner: Some(3),
                id: 7,
                name: "meeting notes.pdf".into(),
                size: 381_000,
                state: FileState::Offered,
            },
        },
    });
    let state = RefCell::new(form());
    let asked: RefCell<Vec<Action>> = RefCell::default();
    let devices = devices();
    {
        let _turn = turn();
        let mut harness = Harness::builder()
            .with_size(WIDE)
            .with_pixels_per_point(1.0)
            .build_ui(|ui| {
                let mut state = state.borrow_mut();
                let actions = views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
                asked.borrow_mut().extend(actions);
            });
        harness.run();
        let field = || Role::MultilineTextInput;
        harness.get_by_role(field()).focus();
        harness.run();
        harness.get_by_role(field()).type_text("one");
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
        harness.run();
        harness.get_by_role(field()).type_text("**two**");
        harness.run();
        assert!(asked.borrow().is_empty(), "nothing is sent yet");
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(*asked.borrow(), [Action::SendChat("one\n**two**".into())]);
        assert_eq!(state.borrow().chat_draft, "");

        // An empty message is not one.
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(asked.borrow().len(), 1);

        harness.get_by_label("Attach files").click();
        harness.run();
        harness.get_by_label("Download meeting notes.pdf").click();
        harness.run();
        assert_eq!(
            asked.borrow()[1..],
            [Action::AttachFiles, Action::FetchFile { from: 3, id: 7 }]
        );
    }
}

/// Writing and sending, as it is done: the field grows with the lines
/// written in it and gives the height back when they are sent, and what
/// was sent is in the chat above it, drawn as it was meant.
#[test]
fn room_wide_while_writing_and_after_sending() {
    use egui::accesskit::Role;
    use std::cell::RefCell;
    use views::Action;

    let before = room().timeline.len();
    let room = RefCell::new(room());
    let state = RefCell::new(form());
    let devices = devices();
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(WIDE)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| {
            let mut state = state.borrow_mut();
            let asked = views::draw(ui, Screen::Room(&room.borrow()), &env(&devices), &mut state);
            for action in asked {
                if let Action::SendChat(text) = action {
                    room.borrow_mut().say("21:05", "robin".into(), text);
                }
            }
        });
    harness.run();
    let field = || Role::MultilineTextInput;
    harness.get_by_role(field()).focus();
    harness.run();
    let write = |harness: &mut Harness<'_>, text: &str| {
        for (place, line) in text.split('\n').enumerate() {
            if place > 0 {
                harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
                harness.run();
            }
            harness.get_by_role(field()).type_text(line);
            harness.run();
        }
    };
    write(&mut harness, "**bold** and *italic*");
    harness.key_press(egui::Key::Enter);
    harness.run();
    write(&mut harness, "```python\nprint('Hello, World!')\n```");
    harness.snapshot_options("room_wide_writing_several_lines", &options());
    harness.key_press(egui::Key::Enter);
    harness.run();
    write(&mut harness, "and a third");
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(state.borrow().chat_draft, "");
    assert_eq!(room.borrow().timeline.len(), before + 3);
    harness.snapshot_options("room_wide_after_sending", &options());
}

/// Files, code and formulas ask for some knowing how. The button beside
/// the field shows it, in a card that goes away with a click elsewhere.
#[test]
fn showing_how_to_write() {
    let room = room();
    let state = std::cell::RefCell::new(form());
    let devices = devices();
    let _turn = turn();
    let mut results = egui_kittest::SnapshotResults::new();
    for (size, name) in [
        (WIDE, "room_wide_showing_how_to_write"),
        (NARROW, "room_narrow_showing_how_to_write"),
    ] {
        state.borrow_mut().tab = Tab::Chat;
        let mut harness = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(1.0)
            .wgpu()
            .build_ui(|ui| {
                let mut state = state.borrow_mut();
                views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
            });
        harness.run();
        assert!(harness.query_by_label("Typst: $a/b$").is_none());
        harness.get_by_label("Formatting").click();
        harness.run();
        harness.remove_cursor();
        harness.run();
        harness.snapshot_options(name, &options());
        results.extend_harness(&mut harness);
        harness.hover_at(egui::pos2(size.x / 2.0, 100.0));
        harness.drag_at(egui::pos2(size.x / 2.0, 100.0));
        harness.drop_at(egui::pos2(size.x / 2.0, 100.0));
        harness.run();
        assert!(harness.query_by_label("Typst: $a/b$").is_none());
    }
}

/// While sharing, the settings of the share are in a card beside the
/// button that ends it. Choosing from one of its lists leaves it open, and
/// a click elsewhere closes it.
#[test]
fn room_wide_changing_how_we_share() {
    use egui::accesskit::Role;

    let mut room = room();
    room.me.share = OwnShare::Sharing(sharing(&[3, 5]));
    let state = std::cell::RefCell::new(form());
    let devices = devices();
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(WIDE)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| {
            let mut state = state.borrow_mut();
            views::draw(ui, Screen::Room(&room), &env(&devices), &mut state);
        });
    harness.run();
    harness
        .get_by_role_and_label(Role::Button, "Sharing settings")
        .click();
    harness.run();
    assert!(state.borrow().share_settings_open);
    let resolution = harness
        .get_all_by_role(Role::ComboBox)
        .filter(|picker| picker.rect().left() < 600.0)
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the settings have boxes");
    resolution.click();
    harness.run();
    harness.snapshot_options("room_wide_changing_how_we_share", &options());
    harness.get_by_label("720p").click();
    harness.run();
    assert_eq!(state.borrow().settings.share_height, Some(720));
    assert!(state.borrow().share_settings_open, "it stays open");
    harness.drag_at(egui::pos2(700.0, 500.0));
    harness.drop_at(egui::pos2(700.0, 500.0));
    harness.run();
    assert!(!state.borrow().share_settings_open, "and is closed");
}

/// Where the desktop asks what to share there is no panel with the
/// settings, and they are beside the button before sharing too.
#[test]
fn room_wide_where_the_desktop_asks_what_to_share() {
    let room = room();
    let mut state = form();
    let devices = devices();
    let env = Env {
        desktop_asks: true,
        ..env(&devices)
    };
    snapshot("room_wide_where_the_desktop_asks", WIDE, |ui| {
        views::draw(ui, Screen::Room(&room), &env, &mut state);
    });
}

/// Messages that come in while an older one is being read are counted on a
/// button that goes to them, and so does sending one.
#[test]
fn room_wide_reading_further_up() {
    use std::cell::RefCell;

    let room = RefCell::new(room());
    for number in 0..40 {
        let from = ["sam", "jo"][number / 3 % 2];
        let text = format!("message number {number}");
        room.borrow_mut().say("21:05", from.into(), text);
    }
    let state = RefCell::new(form());
    let devices = devices();
    let _turn = turn();
    let mut harness = Harness::builder()
        .with_size(WIDE)
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui(|ui| {
            let mut state = state.borrow_mut();
            let asked = views::draw(ui, Screen::Room(&room.borrow()), &env(&devices), &mut state);
            for action in asked {
                if let views::Action::SendChat(text) = action {
                    room.borrow_mut().say("21:07", "robin".into(), text);
                }
            }
        });
    harness.run();
    let up = |harness: &mut Harness<'_>| {
        harness.hover_at(egui::pos2(600.0, 300.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, 400.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
    };
    let last = |harness: &Harness<'_>, text: &str| {
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        harness.get_by_label(text).rect().bottom() < field.rect().top()
    };
    assert!(harness.query_by_label_contains("new messages").is_none());
    up(&mut harness);
    assert!(harness.query_by_label_contains("new messages").is_none());
    for text in ["one", "two", "three"] {
        room.borrow_mut().say("21:06", "alex".into(), text.into());
    }
    harness.run();
    harness.snapshot_options("room_wide_reading_further_up", &options());
    harness.get_by_label("Go to 3 new messages").click();
    harness.run();
    assert!(harness.query_by_label_contains("new messages").is_none());
    assert!(last(&harness, "three"), "the last message is in sight");

    up(&mut harness);
    assert!(!last(&harness, "three"));
    state.borrow_mut().chat_draft = "four".into();
    harness.run();
    harness.get_by_label("Send").click();
    harness.run();
    assert!(last(&harness, "four"), "what we wrote is in sight");
}
