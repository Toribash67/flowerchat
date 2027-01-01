//! The flowerchat window: connects the views to a session.
//NICE!
// On Windows, a program is given a console window unless it says it has
// windows of its own. Builds for trying things out keep the console, which
// is where the log goes.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Parser;
use eframe::egui;
use flowerchat_app::files;
use flowerchat_app::markdown;
use flowerchat_app::model::{Directory, EntryKind, OwnShare, RoomModel, is_picture, meter_level};
use flowerchat_app::pictures::Thumbs;
use flowerchat_app::screen::{self, Cast, Pick, Picked};
use flowerchat_app::settings::{DeviceChoice, SendMode, Settings};
use flowerchat_app::talk::Talk;
use flowerchat_app::theme;
use flowerchat_app::views::{self, Action, Env, Picture, Screen, UiState};

/// How many of the latest entries of the chat are looked through, every
/// time the window is drawn, for pictures that messages link to.
const LOOKED_AT_FOR_PICTURES: usize = 30;
use flowerchat_client::audio::{self, AudioDevice, AudioDevices, DeviceWatch, MicCheck};
use flowerchat_client::session::{
    self, AudioSettings, Codec, Command, Event, FrameSink, SessionConfig, ShareCodec,
    ShareSettings, ShareSource, VideoFrame,
};
use flowerchat_client::signaling;
use flowerchat_client::video::parse_size;
use flowerchat_protocol::PeerId;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

const DEFAULT_SERVER: &str = "wss://chat.flowerboi.se/ws";
const DEFAULT_ROOM: &str = "lounge";
/// Longest the window goes without redrawing while in a room, so that
/// timers and fading indicators keep moving when no events arrive.
const REFRESH: Duration = Duration::from_millis(250);
/// How long closing the window waits for the session to wind down.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// Voice chat for a small group of friends.
#[derive(Parser)]
#[command(name = "flowerchat", version)]
struct Args {
    /// Name to join with, instead of the one used last time.
    #[arg(long)]
    name: Option<String>,
    /// Room to join, instead of the one used last time.
    #[arg(long)]
    room: Option<String>,
    /// WebSocket address of the signaling server, instead of the one used
    /// last time.
    #[arg(long)]
    server: Option<String>,
    /// The invite token for a server that only lets invited people in,
    /// instead of the one used last time.
    #[arg(long)]
    invite: Option<String>,
    /// Join straight away instead of showing the form first.
    #[arg(long)]
    autojoin: bool,
    /// Microphone to use, as a PipeWire/PulseAudio source name, instead of
    /// the one chosen last time.
    #[arg(long)]
    input: Option<String>,
    /// Speakers to use, as a PipeWire/PulseAudio sink name, instead of the
    /// ones chosen last time.
    #[arg(long)]
    output: Option<String>,
    /// Receive buffer in milliseconds, instead of the one chosen last time.
    #[arg(long)]
    jitter_ms: Option<u32>,
    /// Turn off echo cancellation, noise suppression and automatic volume.
    #[arg(long)]
    raw_mic: bool,
    /// For testing: send one click per second instead of the microphone.
    #[arg(long)]
    test_tone: bool,
    /// For testing: play nothing, and print how long clicks took to arrive.
    #[arg(long)]
    measure: bool,
    /// Scale a shared screen down to this height if it is taller, instead
    /// of what was chosen last time. 0 sends it at the size it has.
    #[arg(long)]
    share_height: Option<u32>,
    /// Frames per second to share a screen at, instead of what was chosen
    /// last time.
    #[arg(long)]
    share_fps: Option<u32>,
    /// For testing: share a moving test picture of this size, such as
    /// 1920x1080, instead of asking which screen to share.
    #[arg(long, value_name = "WIDTHxHEIGHT", value_parser = size)]
    share_test: Option<(u32, u32)>,
    /// Encode and decode video on the processor even where the graphics
    /// card could.
    #[arg(long)]
    software_video: bool,
    /// For testing: lose this many percent of the packets that arrive, as
    /// a poor network would.
    #[arg(long, default_value_t = 0.0)]
    lose: f64,
}

fn size(text: &str) -> Result<(u32, u32), String> {
    parse_size(text).ok_or_else(|| "not a size like 1920x1080".to_owned())
}

/// A session that is being joined or is under way.
struct Active {
    commands: UnboundedSender<Command>,
    task: JoinHandle<anyhow::Result<()>>,
    shared: Arc<Mutex<Shared>>,
    /// The audio settings the session was last given.
    audio: AudioSettings,
    /// The newest frame of a watched screen that has not been drawn yet,
    /// and whose screen it is.
    frame: Arc<Mutex<Option<(PeerId, VideoFrame)>>>,
    /// The desktop's permission to read our screen, while we share it.
    cast: Arc<Mutex<Option<Cast>>>,
}

/// What the window draws. A background task keeps it current, because the
/// window is not drawn, and so runs no code, while it is hidden.
struct Shared {
    room: RoomModel,
    /// Set once the server has let us in.
    joined_at: Option<Instant>,
}

struct App {
    args: Args,
    runtime: Runtime,
    ctx: egui::Context,
    ui: UiState,
    active: Option<Active>,
    /// Why the last join or session failed, shown on the join form.
    error: Option<String>,
    /// Set when another room was picked from inside one: once this one is
    /// left, that one is joined.
    rejoin: bool,
    /// Set from then until the other room is joined. The window stays
    /// laid out as a room meanwhile, where it would otherwise show the
    /// join screen for a few frames and the whole of it would jump.
    switching: bool,
    /// What the server says about its rooms, kept current by `room_watch`.
    directory: Arc<Mutex<Directory>>,
    /// The server and invite the rooms are being asked of, and the task
    /// that asks, if there is a server to ask.
    room_watch: Option<(String, String, Option<JoinHandle<()>>)>,
    /// Absent when this system cannot list its audio devices.
    watch: Option<DeviceWatch>,
    devices: AudioDevices,
    /// Listens to the microphone while not in a room, so the join screen
    /// can show that it works. Holds the settings it was started with, and
    /// nothing more if it could not start.
    mic_check: Option<(AudioSettings, Option<MicCheck>)>,
    /// The level the microphone check last reported, as the bits of an
    /// `f32` from 0 to 1.
    lobby_level: Arc<AtomicU32>,
    talk: Arc<Talk>,
    /// The screen being watched, as far as it has arrived.
    picture: Option<egui::TextureHandle>,
    /// Whose screen the session was last told a size for, and the size.
    view_height: Option<(PeerId, u32)>,
    /// The size and rate the session was last told to share at.
    share_settings: Option<ShareSettings>,
    /// The codecs this machine can share a screen in, and whether its
    /// processor would have to encode them.
    codecs: Vec<ShareCodec>,
    /// When the list of what could be shared was last made.
    choices_listed: Instant,
    /// The pictures of the chat, as far as they have been read.
    thumbs: Thumbs,
    /// The files picked in the dialog that the attach button opens, from
    /// the task that shows it.
    picked: (Sender<Vec<PathBuf>>, Receiver<Vec<PathBuf>>),
}

/// How long a list of what could be shared is shown before it is made anew.
const CHOICES_LAST: Duration = Duration::from_secs(1);

/// Whether our windows are declared see-through, which they never are: all
/// of each is painted.
///
/// On Windows this, together with drawing to a surface that Windows
/// composes, keeps Windows from putting our frames on the screen directly.
/// When it did, the screen took its pace from our window, and every change
/// of the window's size stopped the whole desktop for a quarter of a
/// second: 3 to 6 times in 6 seconds of resizing, on an RTX 2070 SUPER at
/// 169 Hz, and never since.
const COMPOSED: bool = cfg!(windows);

/// The heights at which frames of a watched screen are asked for. The
/// smallest that is no smaller than the picture on the display is used, so
/// that resizing the window does not mean a new size every moment.
const VIEW_HEIGHTS: [u32; 9] = [360, 540, 720, 900, 1080, 1260, 1440, 1800, 2160];

impl App {
    fn new(cc: &eframe::CreationContext<'_>, args: Args) -> anyhow::Result<Self> {
        theme::install(&cc.egui_ctx);
        let saved = |key: &str| cc.storage.and_then(|storage| storage.get_string(key));
        let ui = UiState {
            name: args
                .name
                .clone()
                .or_else(|| saved("name"))
                .unwrap_or_default(),
            room: args
                .room
                .clone()
                .or_else(|| saved("room"))
                .unwrap_or_else(|| DEFAULT_ROOM.into()),
            server: args
                .server
                .clone()
                .or_else(|| saved("server"))
                .unwrap_or_else(|| DEFAULT_SERVER.into()),
            invite: args
                .invite
                .clone()
                .or_else(|| saved("invite"))
                .unwrap_or_default(),
            settings: settings_with(
                cc.storage
                    .and_then(|storage| eframe::get_value(storage, "settings"))
                    .unwrap_or_default(),
                &args,
            ),
            ..UiState::default()
        };
        let watch = DeviceWatch::start()
            .inspect_err(|err| tracing::warn!("audio devices cannot be chosen: {err:#}"))
            .ok();
        let mut app = Self {
            runtime: Runtime::new()?,
            ctx: cc.egui_ctx.clone(),
            ui,
            active: None,
            error: None,
            rejoin: false,
            switching: false,
            directory: Arc::default(),
            room_watch: None,
            devices: AudioDevices::default(),
            watch,
            mic_check: None,
            lobby_level: Arc::default(),
            talk: Arc::default(),
            picture: None,
            view_height: None,
            share_settings: None,
            choices_listed: Instant::now(),
            thumbs: Thumbs::default(),
            picked: channel(),
            codecs: Codec::for_sharing(args.software_video),
            args,
        };
        app.list_devices();
        if app.args.autojoin {
            app.perform(Action::Join);
        }
        Ok(app)
    }

    /// Notices when the session has ended, and why.
    fn reap(&mut self) {
        let finished = self
            .active
            .as_ref()
            .is_some_and(|active| active.task.is_finished());
        if finished && let Some(active) = self.active.take() {
            self.talk.detach();
            self.error = match self.runtime.block_on(active.task) {
                Ok(Ok(())) => None,
                Ok(Err(err)) => Some(sentence(&format!("{err:#}"))),
                Err(_) => Some("The session stopped unexpectedly.".into()),
            };
            if std::mem::take(&mut self.rejoin) && self.error.is_none() {
                self.join();
                self.switching = true;
            }
        }
    }

    /// Keeps asking the server in the form for its rooms, and starts over
    /// when the server or the invite there has changed.
    fn sync_rooms(&mut self, ctx: &egui::Context) {
        let server = self.ui.server.trim();
        let invite = self.ui.invite.trim();
        if let Some((asked, with, _)) = &self.room_watch {
            // Not at every letter of an address that is being typed.
            if (asked.as_str(), with.as_str()) == (server, invite) || ctx.text_edit_focused() {
                return;
            }
        }
        if let Some((_, _, Some(task))) = self.room_watch.take() {
            task.abort();
        }
        *self.directory.lock().unwrap() = Directory::Asking;
        let task = (!server.is_empty()).then(|| {
            self.runtime.spawn(watch_rooms(
                server.to_owned(),
                invite.to_owned(),
                self.directory.clone(),
                ctx.clone(),
            ))
        });
        self.room_watch = Some((server.to_owned(), invite.to_owned(), task));
    }

    /// Asks which files to share with the room. The answer comes to
    /// `picked`, and the window goes on being drawn meanwhile.
    fn attach_files(&self) {
        let (picked, ctx) = (self.picked.0.clone(), self.ctx.clone());
        self.runtime.spawn(async move {
            let dialog = rfd::AsyncFileDialog::new().set_title("Share with the room");
            if let Some(files) = dialog.pick_files().await {
                let paths = files.iter().map(|file| file.path().to_owned()).collect();
                let _ = picked.send(paths);
                ctx.request_repaint();
            }
        });
    }

    /// Shares the files that were picked in the dialog since the last
    /// time, if we are still in a room.
    fn share_picked_files(&mut self) {
        let picked: Vec<PathBuf> = self.picked.1.try_iter().flatten().collect();
        if !picked.is_empty() {
            self.perform(Action::ShareFiles(picked));
        }
    }

    /// Reads the pictures of the chat that are on this machine and have
    /// not been read yet.
    fn sync_pictures(&mut self, ctx: &egui::Context) {
        self.thumbs.collect(ctx);
        let Some(active) = &self.active else {
            return;
        };
        let shared = active.shared.lock().unwrap();
        for file in shared.room.files().filter(|file| file.is_picture()) {
            if let Some(path) = file.path() {
                self.thumbs.want(path, ctx);
            }
        }
        // The pictures that messages link to. What is new is at the end,
        // and this runs whenever something arrives.
        let recent = shared
            .room
            .timeline
            .iter()
            .rev()
            .take(LOOKED_AT_FOR_PICTURES);
        for entry in recent {
            if let EntryKind::Message { text, .. } = &entry.kind {
                for url in markdown::picture_addresses(text) {
                    self.thumbs.want_linked(&url, ctx);
                }
            }
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Join => return self.join(),
            Action::TestSpeakers => return self.test_speakers(),
            Action::ShareScreen => return self.share_screen(),
            Action::Share(picked) => return self.share_picked(Some(picked)),
            Action::ShareNothing => return self.share_picked(None),
            Action::AttachFiles => return self.attach_files(),
            Action::RevealFile(path) => return files::reveal(&path),
            Action::OpenFile(path) => return files::open(&path),
            _ => {}
        }
        let Some(active) = &self.active else {
            return;
        };
        // Giving back the permission to read the screen needs the runtime.
        let _runtime = self.runtime.enter();
        let room = &mut active.shared.lock().unwrap().room;
        let command = match action {
            Action::Join
            | Action::TestSpeakers
            | Action::ShareScreen
            | Action::Share(_)
            | Action::ShareNothing
            | Action::AttachFiles
            | Action::RevealFile(_)
            | Action::OpenFile(_) => return,
            Action::ShareFiles(paths) => {
                for path in paths {
                    let _ = active.commands.send(Command::OfferFile(path));
                }
                return;
            }
            Action::FetchFile { from, id } => {
                let Some(name) = room.file(Some(from), id).map(|file| file.name.clone()) else {
                    return;
                };
                let to = files::free_path(&files::downloads(), &name);
                room.fetching(from, id, true);
                Command::FetchFile { from, id, to }
            }
            Action::KeepFile { from, id } => {
                // It is here already, where pictures are put to be shown.
                let Some(file) = room.file(Some(from), id) else {
                    return;
                };
                let Some(shown) = file.path().map(ToOwned::to_owned) else {
                    return;
                };
                let to = files::free_path(&files::downloads(), &file.name);
                match std::fs::copy(&shown, &to) {
                    Ok(_) => room.keep(Some(from), id, to),
                    Err(err) => {
                        let text = format!("{} could not be saved: {err}", file.name);
                        room.notice(&clock(), text);
                    }
                }
                return;
            }
            Action::StopSharing => {
                active.cast.lock().unwrap().take();
                Command::StopShare
            }
            Action::Watch(id) => {
                if let Some(watching) = &room.watching {
                    if watching.id == id {
                        return;
                    }
                    let previous = watching.id;
                    room.stop_watching(&clock());
                    let _ = active.commands.send(Command::Watch {
                        id: previous,
                        watch: false,
                    });
                }
                room.watch(id, &clock());
                // What is left of the last screen is not this one.
                self.picture = None;
                self.view_height = None;
                Command::Watch { id, watch: true }
            }
            Action::StopWatching => {
                let Some(id) = room.watching.as_ref().map(|watching| watching.id) else {
                    return;
                };
                room.stop_watching(&clock());
                Command::Watch { id, watch: false }
            }
            Action::Leave => Command::Leave,
            Action::SetMuted(muted) => {
                room.me.muted = muted;
                Command::SetMuted(muted)
            }
            Action::SetDeafened(deafened) => {
                room.me.deafened = deafened;
                Command::SetDeafened(deafened)
            }
            Action::SetPeerVolume { id, volume } => {
                if let Some(peer) = room.peers.iter_mut().find(|peer| peer.id == id) {
                    peer.volume = volume;
                }
                Command::SetPeerVolume {
                    id,
                    volume: f64::from(volume),
                }
            }
            Action::SetStreamVolume { id, volume } => {
                if let Some(peer) = room.peers.iter_mut().find(|peer| peer.id == id) {
                    peer.stream_volume = volume;
                }
                Command::SetStreamVolume {
                    id,
                    volume: f64::from(volume),
                }
            }
            Action::SendChat(text) => {
                let me = room.me.name.clone();
                room.say(&clock(), me, text.clone());
                Command::SendChat(text)
            }
        };
        let _ = active.commands.send(command);
    }

    /// Asks which screen to share, and shares it.
    fn share_screen(&mut self) {
        let Some(active) = &self.active else {
            return;
        };
        let settings = self.ui.settings.share();
        self.share_settings = Some(settings);
        active.shared.lock().unwrap().room.me.share = OwnShare::Starting;
        if let Some((width, height)) = self.args.share_test {
            let source = ShareSource::TestPicture { width, height };
            let _ = active
                .commands
                .send(Command::StartShare { source, settings });
            return;
        }

        // Where the system leaves the asking to us, the window asks.
        if let Some(choices) = screen::choices() {
            self.ui.share_choices = Some(choices);
            self.choices_listed = Instant::now();
            return;
        }

        let (commands, shared) = (active.commands.clone(), active.shared.clone());
        let (cast_slot, ctx) = (active.cast.clone(), self.ctx.clone());
        self.runtime.spawn(async move {
            let outcome = screen::pick().await;
            let mut shared = shared.lock().unwrap();
            match outcome {
                Ok(Pick::Chosen { source, cast }) => {
                    *cast_slot.lock().unwrap() = Some(cast);
                    let source = ShareSource::Screen(source);
                    let _ = commands.send(Command::StartShare { source, settings });
                }
                Ok(Pick::Cancelled) => shared.room.me.share = OwnShare::NotSharing,
                Err(reason) => {
                    shared.room.me.share = OwnShare::NotSharing;
                    let problem = format!("the screen cannot be shared, because {reason}");
                    shared.room.notice(&clock(), sentence(&problem));
                }
            }
            ctx.request_repaint();
        });
    }

    /// Carries out the answer to what to share: one of the choices, or
    /// with `None` nothing after all.
    fn share_picked(&mut self, picked: Option<Picked>) {
        self.ui.share_choices = None;
        let Some(active) = &self.active else {
            return;
        };
        let chosen = picked.map(screen::listed);
        if let Some(Err(reason)) = &chosen {
            let problem = format!("the screen cannot be shared, because {reason}");
            let mut shared = active.shared.lock().unwrap();
            shared.room.notice(&clock(), sentence(&problem));
        }
        let chosen = chosen.and_then(Result::ok);
        let Some(Pick::Chosen { source, cast }) = chosen else {
            active.shared.lock().unwrap().room.me.share = OwnShare::NotSharing;
            return;
        };
        // As they are now: they are set in the panel that asked.
        let settings = self.ui.settings.share();
        self.share_settings = Some(settings);
        *active.cast.lock().unwrap() = Some(cast);
        let source = ShareSource::Screen(source);
        let _ = active
            .commands
            .send(Command::StartShare { source, settings });
    }

    /// Keeps the list of what could be shared current while it is shown:
    /// windows open and close.
    fn sync_choices(&mut self) {
        if self.ui.share_choices.is_none() {
            return;
        }
        if self.active.is_none() {
            self.ui.share_choices = None;
        } else if self.choices_listed.elapsed() >= CHOICES_LAST {
            self.ui.share_choices = screen::choices();
            self.choices_listed = Instant::now();
        }
    }

    /// Brings the picture of the watched screen up to date, and says what
    /// there is to draw.
    fn update_picture(&mut self, ctx: &egui::Context) -> Option<Picture> {
        let watched = self.active.as_ref().and_then(|active| {
            let shared = active.shared.lock().unwrap();
            shared.room.watching.as_ref().map(|watching| watching.id)
        });
        let frame = self
            .active
            .as_ref()
            .and_then(|active| active.frame.lock().unwrap().take());
        let Some(watched) = watched else {
            self.picture = None;
            return None;
        };
        if let Some((from, frame)) = frame
            && from == watched
        {
            let size = [frame.width as usize, frame.height as usize];
            // Frames have no transparency, so their colours are already
            // what egui calls premultiplied.
            let image = egui::ColorImage::from_rgba_premultiplied(size, frame.rgba());
            let options = egui::TextureOptions::LINEAR;
            match &mut self.picture {
                Some(texture) => texture.set(image, options),
                None => self.picture = Some(ctx.load_texture("shared-screen", image, options)),
            }
        }
        self.picture.as_ref().map(|texture| Picture {
            texture: texture.id(),
            size: texture.size_vec2(),
        })
    }

    /// Brings a share under way in line with the size and rate chosen.
    fn sync_share(&mut self) {
        let Some(active) = &self.active else {
            return;
        };
        let sharing = matches!(
            active.shared.lock().unwrap().room.me.share,
            OwnShare::Sharing(_)
        );
        let settings = self.ui.settings.share();
        if sharing && self.share_settings != Some(settings) {
            self.share_settings = Some(settings);
            let _ = active.commands.send(Command::SetShareSettings(settings));
        }
    }

    /// Asks for the frames of the watched screen at about the size they are
    /// drawn at. Larger ones would cost time to prepare, for nothing.
    fn sync_view_height(&mut self) {
        let Some(active) = &self.active else {
            self.view_height = None;
            return;
        };
        let watched = {
            let shared = active.shared.lock().unwrap();
            shared.room.watching.as_ref().map(|watching| watching.id)
        };
        let (Some(id), Some(drawn)) = (watched, self.ui.picture_height) else {
            return;
        };
        // Past the largest step, frames come at whatever size is sent.
        let max_height = VIEW_HEIGHTS
            .into_iter()
            .find(|height| *height >= drawn)
            .unwrap_or(0);
        if self.view_height != Some((id, max_height)) {
            self.view_height = Some((id, max_height));
            let _ = active
                .commands
                .send(Command::SetViewHeight { id, max_height });
        }
    }

    /// Shows the watched screen in a window of its own, for as long as the
    /// user wants it there.
    fn popped_out_window(&mut self, ctx: &egui::Context, picture: Option<Picture>) {
        let name = self.active.as_ref().and_then(|active| {
            let shared = active.shared.lock().unwrap();
            let watching = shared.room.watching.as_ref()?;
            Some(shared.room.peer(watching.id)?.name.clone())
        });
        let Some(name) = name else {
            self.ui.popped_out = false;
            return;
        };
        let viewport = egui::ViewportBuilder::default()
            .with_title(format!("{name}'s screen · flowerchat"))
            .with_app_id("flowerchat")
            .with_inner_size([1280.0, 720.0])
            .with_transparent(COMPOSED);
        let id = egui::ViewportId::from_hash_of("shared-screen");
        let closed = ctx.show_viewport_immediate(id, viewport, |ui, _| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::colors().stage))
                .show(ui, |ui| {
                    if let Some(picture) = picture {
                        let height = views::draw_picture(ui, ui.max_rect(), picture);
                        self.ui.picture_height = Some(height);
                    }
                });
            ui.input(|input| input.viewport().close_requested())
        });
        if closed {
            self.ui.popped_out = false;
        }
    }

    /// The audio settings to use, given what is chosen and plugged in.
    fn audio(&self) -> AudioSettings {
        self.ui.settings.audio(&self.devices)
    }

    /// Looks up which audio devices are plugged in.
    fn list_devices(&mut self) {
        let Some(watch) = &self.watch else {
            return;
        };
        self.devices = watch.devices();
        // A device named on the command line can be chosen even when the
        // system does not list it, as is the case for monitors of outputs.
        for (flag, list) in [
            (&self.args.input, &mut self.devices.inputs),
            (&self.args.output, &mut self.devices.outputs),
        ] {
            if let Some(name) = flag
                && !list.iter().any(|device| device.id == *name)
            {
                list.push(AudioDevice {
                    id: name.clone(),
                    label: name.clone(),
                    is_default: false,
                });
            }
        }
    }

    fn test_speakers(&mut self) {
        let output = self.audio().output;
        let Err(err) = audio::play_test_sound(output.as_deref()) else {
            return;
        };
        let problem = sentence(&format!("{err:#}"));
        match &self.active {
            Some(active) => active.shared.lock().unwrap().room.notice(&clock(), problem),
            None => self.error = Some(problem),
        }
    }

    /// Brings the session in line with the audio settings, and decides
    /// whether the microphone is let out.
    fn sync_audio(&mut self, ctx: &egui::Context) {
        if self.watch.as_ref().is_some_and(DeviceWatch::changed) {
            self.list_devices();
        }

        let push_to_talk = self.ui.settings.send == SendMode::WhileKeyHeld;
        if push_to_talk {
            let ctx = ctx.clone();
            self.talk
                .register_global(&self.runtime, move || ctx.request_repaint());
        }
        self.talk.set_window(
            self.ui.settings.talk_key(),
            ctx.input(|input| input.focused),
        );
        self.talk
            .set_local(push_to_talk, views::talk_key_down(ctx, &self.ui));

        let audio = self.audio();
        match &mut self.active {
            Some(active) => {
                self.mic_check = None;
                if active.audio != audio {
                    active.audio = audio.clone();
                    let _ = active.commands.send(Command::SetAudio(audio));
                }
            }
            None => self.check_microphone(audio),
        }
    }

    /// Keeps a microphone check running with the settings given.
    fn check_microphone(&mut self, audio: AudioSettings) {
        if self.args.test_tone {
            return;
        }
        // The check plays nothing, so only the capturing side matters.
        let wanted = AudioSettings {
            output: None,
            jitter_ms: 0,
            ..audio
        };
        if self
            .mic_check
            .as_ref()
            .is_some_and(|(running, _)| *running == wanted)
        {
            return;
        }
        // The old check has to let go of the microphone first.
        self.mic_check = None;
        self.lobby_level.store(0, Ordering::Relaxed);
        let (level, ctx) = (self.lobby_level.clone(), self.ctx.clone());
        let check = MicCheck::start(&wanted, move |db| {
            level.store(meter_level(db).to_bits(), Ordering::Relaxed);
            ctx.request_repaint();
        })
        .inspect_err(|err| tracing::warn!("cannot check the microphone: {err:#}"))
        .ok();
        self.mic_check = Some((wanted, check));
    }

    fn join(&mut self) {
        if let Some(active) = &self.active {
            // From one room to another: this one is left first, and `reap`
            // joins the other once it is.
            let shared = active.shared.lock().unwrap();
            let elsewhere = shared.room.room != self.ui.room.trim();
            if shared.joined_at.is_some() && elsewhere && !self.rejoin {
                self.rejoin = true;
                let _ = active.commands.send(Command::Leave);
            }
            return;
        }
        self.error = None;
        // The call needs the microphone that the check is holding.
        self.mic_check = None;
        let (name, room, server) = (
            self.ui.name.trim().to_owned(),
            self.ui.room.trim().to_owned(),
            self.ui.server.trim().to_owned(),
        );
        let audio = self.audio();
        let transmitting = self.talk.transmitting();
        // Only the newest frame is kept: the window draws when it can, and
        // has no use for frames it was too late for.
        let frame: Arc<Mutex<Option<(PeerId, VideoFrame)>>> = Arc::default();
        let (slot, ctx) = (frame.clone(), self.ctx.clone());
        let frames: FrameSink = Arc::new(move |from, frame| {
            *slot.lock().unwrap() = Some((from, frame));
            ctx.request_repaint();
        });
        let config = SessionConfig {
            server: server.clone(),
            room: room.clone(),
            name: name.clone(),
            invite: Some(self.ui.invite.trim().to_owned()).filter(|invite| !invite.is_empty()),
            audio: audio.clone(),
            transmitting,
            test_tone: self.args.test_tone,
            measure: self.args.measure,
            frames: Some(frames),
            software_video: self.args.software_video,
            incoming_loss: self.args.lose / 100.0,
        };

        let (commands, command_rx) = unbounded_channel();
        let (event_tx, events) = unbounded_channel();
        let shared = Arc::new(Mutex::new(Shared {
            room: RoomModel::new(&room, host_of(&server), &name),
            joined_at: None,
        }));
        let cast: Arc<Mutex<Option<Cast>>> = Arc::default();
        self.runtime.spawn(follow(
            events,
            commands.clone(),
            shared.clone(),
            cast.clone(),
            self.ctx.clone(),
        ));
        self.talk.attach(commands.clone(), transmitting);
        self.active = Some(Active {
            commands,
            task: self
                .runtime
                .spawn(session::run(config, command_rx, event_tx)),
            shared,
            audio,
            frame,
            cast,
        });
    }
}

/// How long to wait before asking a server for its rooms again, after it
/// could not be reached or would not say.
const ROOMS_RETRY: Duration = Duration::from_secs(10);

/// Keeps `directory` to what the server says about its rooms, for as long
/// as the task runs.
async fn watch_rooms(
    server: String,
    invite: String,
    directory: Arc<Mutex<Directory>>,
    ctx: egui::Context,
) {
    let invite = Some(invite.as_str()).filter(|invite| !invite.is_empty());
    loop {
        let listed = |rooms| {
            *directory.lock().unwrap() = Directory::Listed(rooms);
            ctx.request_repaint();
        };
        if let Err(err) = signaling::watch(&server, invite, listed).await {
            *directory.lock().unwrap() = Directory::Unavailable(sentence(&format!("{err:#}")));
            ctx.request_repaint();
        }
        tokio::time::sleep(ROOMS_RETRY).await;
    }
}

/// Keeps the model up to date with the session until the session ends.
async fn follow(
    mut events: UnboundedReceiver<Event>,
    commands: UnboundedSender<Command>,
    shared: Arc<Mutex<Shared>>,
    cast: Arc<Mutex<Option<Cast>>>,
    ctx: egui::Context,
) {
    while let Some(event) = events.recv().await {
        let now = Instant::now();
        {
            let mut shared = shared.lock().unwrap();
            match &event {
                Event::Joined { .. } => shared.joined_at = Some(now),
                Event::ClickDelay(delay_ns) => {
                    println!("click delay {:.1} ms", *delay_ns as f64 / 1e6);
                }
                // However a share ends, the screen is no longer ours to
                // read.
                Event::OwnShare(None) | Event::ShareFailed(_) => {
                    cast.lock().unwrap().take();
                }
                _ => {}
            }
            // A picture is fetched as soon as it is offered, to be shown
            // in the chat, unless it is a very large one.
            let unasked = match &event {
                Event::FileOffered { from, file }
                    if is_picture(&file.name) && file.size <= files::SHOWN_UNASKED_AT_MOST =>
                {
                    Some((*from, file.id, file.name.clone()))
                }
                _ => None,
            };
            shared.room.apply(event, now, &clock());
            if let Some((from, id, name)) = unasked {
                let folder = files::shown();
                match std::fs::create_dir_all(&folder) {
                    Ok(()) => {
                        let to = files::free_path(&folder, &name);
                        shared.room.fetching(from, id, false);
                        let _ = commands.send(Command::FetchFile { from, id, to });
                    }
                    Err(err) => tracing::warn!("cannot keep pictures to show: {err}"),
                }
            }
        }
        ctx.request_repaint();
    }
    // The session is over, and with it any share.
    cast.lock().unwrap().take();
    // The window has to redraw to notice.
    ctx.request_repaint();
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.reap();
        self.sync_rooms(ui.ctx());
        self.sync_audio(ui.ctx());
        self.sync_choices();
        self.share_picked_files();
        self.sync_pictures(ui.ctx());
        let picture = self.update_picture(ui.ctx());
        if self.ui.popped_out {
            self.popped_out_window(ui.ctx(), picture);
        }
        let directory = self.directory.lock().unwrap().clone();
        let env = Env {
            rooms: &directory,
            devices: &self.devices,
            global_key: self.talk.global_key(),
            transmitting: self.talk.transmitting(),
            picture,
            codecs: &self.codecs,
            desktop_asks: screen::DESKTOP_ASKS,
            thumbs: &self.thumbs,
        };
        let mic_level = f32::from_bits(self.lobby_level.load(Ordering::Relaxed));
        let actions = match &self.active {
            Some(active) => {
                let mut shared = active.shared.lock().unwrap();
                let screen = match shared.joined_at {
                    Some(joined_at) => {
                        self.switching = true;
                        shared.room.tick(Instant::now(), joined_at);
                        Screen::Room(&shared.room)
                    }
                    // On the way from another room: the one being joined,
                    // with nobody in it yet.
                    None if self.switching => Screen::Room(&shared.room),
                    None => Screen::Lobby {
                        connecting: true,
                        error: None,
                        mic_level: 0.0,
                    },
                };
                views::draw(ui, screen, &env, &mut self.ui)
            }
            None => {
                self.switching = true;
                let screen = Screen::Lobby {
                    connecting: false,
                    error: self.error.as_deref(),
                    mic_level,
                };
                views::draw(ui, screen, &env, &mut self.ui)
            }
        };
        self.sync_view_height();
        self.sync_share();
        for action in actions {
            self.perform(action);
        }
        if self.active.is_some() {
            ui.ctx().request_repaint_after(REFRESH);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("name", self.ui.name.clone());
        storage.set_string("room", self.ui.room.clone());
        storage.set_string("server", self.ui.server.clone());
        storage.set_string("invite", self.ui.invite.clone());
        eframe::set_value(storage, "settings", &self.ui.settings);
    }

    fn on_exit(&mut self) {
        // The pictures that were fetched to be shown are not kept.
        let _ = std::fs::remove_dir_all(files::shown());
        // Leave properly, so the others see us go and audio devices close.
        self.mic_check = None;
        if let Some(active) = self.active.take() {
            let _ = active.commands.send(Command::Leave);
            // The timer is made inside the runtime: made out here, where
            // none is running, it panics, and closing the window while in
            // a room ended the app with an error.
            let _ = self
                .runtime
                .block_on(async { tokio::time::timeout(EXIT_GRACE, active.task).await });
        }
    }
}

/// The saved settings with the command line's choices on top.
fn settings_with(mut settings: Settings, args: &Args) -> Settings {
    let named = |name: &String| DeviceChoice {
        id: name.clone(),
        label: name.clone(),
    };
    if let Some(input) = &args.input {
        settings.microphone = Some(named(input));
    }
    if let Some(output) = &args.output {
        settings.speakers = Some(named(output));
    }
    if let Some(jitter_ms) = args.jitter_ms {
        settings.receive_buffer_ms = jitter_ms;
    }
    if args.raw_mic {
        settings.echo_cancellation = false;
        settings.noise_suppression = false;
        settings.automatic_volume = false;
    }
    if let Some(height) = args.share_height {
        settings.share_height = (height > 0).then_some(height);
    }
    if let Some(fps) = args.share_fps {
        settings.share_fps = fps;
    }
    settings
}

/// The current wall-clock time as `HH:MM`.
fn clock() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// The host part of a server address, for display.
fn host_of(server: &str) -> &str {
    let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
    rest.split(['/', '?']).next().unwrap_or(rest)
}

/// Turns an error chain into something that reads as a sentence.
fn sentence(error: &str) -> String {
    let mut chars = error.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut text: String = first.to_uppercase().chain(chars).collect();
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    text
}

/// The icon for the Dock, which is where macOS shows the one a program
/// sets while it runs. The picture fills its square, and the Dock draws it
/// as it comes, so it stood larger than every icon beside it: those leave
/// a margin, 100 of every 1024 pixels on each side. Here it gets the same.
///
/// Started from `flowerchat.app` none is set at all, and the Dock keeps
/// the app's own icon, which macOS has shaped like the others.
#[cfg(target_os = "macos")]
fn dock_icon(icon: egui::IconData) -> egui::IconData {
    let in_an_app = std::env::current_exe()
        .is_ok_and(|program| program.to_string_lossy().contains(".app/Contents/MacOS/"));
    // The empty icon is how eframe is told to set none.
    let none = egui::IconData::default();
    if in_an_app {
        return none;
    }
    let Some(picture) = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba) else {
        return none;
    };
    let (width, height) = picture.dimensions();
    let inner = image::imageops::resize(
        &picture,
        width * 824 / 1024,
        height * 824 / 1024,
        image::imageops::FilterType::Lanczos3,
    );
    let mut padded = image::RgbaImage::new(width, height);
    image::imageops::overlay(
        &mut padded,
        &inner,
        i64::from(width - inner.width()) / 2,
        i64::from(height - inner.height()) / 2,
    );
    egui::IconData {
        rgba: padded.into_raw(),
        width,
        height,
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    gstreamer::init()?;

    // The icon in the corner of the window. On Windows the program file
    // carries the same one (see build.rs), which is what the taskbar shows
    // for a program started from a shortcut or pinned there.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .map_err(|err| anyhow::anyhow!("the icon cannot be read: {err}"))?;
    #[cfg(target_os = "macos")]
    let icon = dock_icon(icon);
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("flowerchat")
            .with_app_id("flowerchat")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([340.0, 480.0])
            .with_icon(icon)
            .with_transparent(COMPOSED),
        ..Default::default()
    };
    // On Windows the window is drawn through Direct3D, not Vulkan, which
    // would be picked first. On a desktop in HDR, Windows dims ordinary
    // windows to the brightness set for them; a window drawn through Vulkan
    // is left out of that, and the whole of it glares. `WGPU_BACKEND` still
    // overrides this.
    //
    // What is drawn is handed to Windows to put together with the rest of
    // the desktop (see `COMPOSED`). `WGPU_DX12_PRESENTATION_SYSTEM=hwnd`
    // brings the usual way back.
    #[cfg(windows)]
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        use eframe::wgpu::{Backends, Dx12SwapchainKind};
        let descriptor = &mut setup.instance_descriptor;
        descriptor.backends = Backends::from_env().unwrap_or(Backends::DX12);
        descriptor.backend_options.dx12.presentation_system =
            Dx12SwapchainKind::from_env().unwrap_or(Dx12SwapchainKind::DxgiFromVisual);
    }
    eframe::run_native(
        "flowerchat",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, args)?))),
    )
    .map_err(|err| anyhow::anyhow!("cannot open the window: {err}"))
}

#[cfg(test)]
mod e2e;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_is_cut_out_of_the_address() {
        assert_eq!(host_of("wss://chat.example.org/ws"), "chat.example.org");
        assert_eq!(host_of("ws://127.0.0.1:8080/ws"), "127.0.0.1:8080");
        assert_eq!(host_of("example.org"), "example.org");
    }

    #[test]
    fn errors_become_sentences() {
        assert_eq!(
            sentence("cannot reach x: refused"),
            "Cannot reach x: refused."
        );
        assert_eq!(sentence("Already fine."), "Already fine.");
    }
}
