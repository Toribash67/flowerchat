//! What the interface shows about a room, built up from session events.
//!
//! The views only read this, so a model filled in by hand renders exactly
//! like a live one. The snapshot tests rely on that.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use flowerchat_client::session::{
    ConnectionState, Event, FileId, FileInfo, PeerStats, Sharing, WatchStats,
};
use flowerchat_protocol::{PeerId, RoomInfo};

use crate::timeline::Happening;

/// Louder than this counts as speaking.
const SPEAKING_ABOVE_DB: f32 = -40.0;
/// How long the speaking indicator stays lit after the last loud moment, so
/// it does not flicker between syllables.
const SPEAKING_HOLD: Duration = Duration::from_millis(300);
/// The bottom of the level meters. Quieter than this shows as empty.
const METER_FLOOR_DB: f32 = -60.0;

/// What the server has said about its rooms and who is in them.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Directory {
    /// Asked, and not answered yet.
    #[default]
    Asking,
    Listed(Vec<RoomInfo>),
    /// There is no list, and this is why: the server cannot be reached, or
    /// is from before it listed its rooms.
    Unavailable(String),
}

impl Directory {
    /// The rooms to choose from, if the server named any.
    pub fn rooms(&self) -> Option<&[RoomInfo]> {
        match self {
            Self::Listed(rooms) if !rooms.is_empty() => Some(rooms),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RoomModel {
    pub room: String,
    /// Host name of the signaling server.
    pub server: String,
    pub in_room: Duration,
    pub me: Me,
    pub peers: Vec<PeerRow>,
    /// Chat messages and room events, oldest first.
    pub timeline: Vec<Entry>,
    /// The screen we are watching, if any.
    pub watching: Option<Watching>,
    /// Who we are to the others, once the server has said.
    my_id: Option<PeerId>,
    /// The files being fetched to where they stay.
    kept: Vec<(PeerId, FileId)>,
}

/// Someone's shared screen, open on ours.
#[derive(Debug, Clone, PartialEq)]
pub struct Watching {
    pub id: PeerId,
    /// How it has gone over the last second.
    pub stats: WatchStats,
}

/// Where sharing our own screen stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum OwnShare {
    #[default]
    NotSharing,
    /// Asked for, and not under way yet: the desktop may still be asking
    /// which screen it is to be.
    Starting,
    Sharing(Sharing),
}

#[derive(Debug, Clone)]
pub struct Me {
    pub name: String,
    pub muted: bool,
    pub deafened: bool,
    /// Microphone level from 0 (silent) to 1 (full scale).
    pub mic_level: f32,
    /// Whether the microphone hears us speak. Whether anyone else does is
    /// up to push-to-talk, which the model does not know of.
    pub speaking: bool,
    pub sending_kbps: Option<f64>,
    pub share: OwnShare,
    /// When the microphone was last loud enough to count as speaking.
    last_loud: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct PeerRow {
    pub id: PeerId,
    pub name: String,
    pub state: ConnectionState,
    pub muted: bool,
    pub speaking: bool,
    pub stats: PeerStats,
    /// What this peer shares of its screen, if anything.
    pub sharing: Option<Sharing>,
    /// Playback gain, 1.0 being unchanged.
    pub volume: f32,
    /// The same for the sound of this peer's shared screen.
    pub stream_volume: f32,
    /// When this peer was last loud enough to count as speaking.
    last_loud: Option<Instant>,
}

impl PeerRow {
    pub fn new(id: PeerId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            state: ConnectionState::Connecting,
            muted: false,
            speaking: false,
            stats: PeerStats::default(),
            sharing: None,
            volume: 1.0,
            stream_volume: 1.0,
            last_loud: None,
        }
    }

    pub fn connected(&self) -> bool {
        self.state == ConnectionState::Connected
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Wall-clock time as `HH:MM`.
    pub time: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone)]
pub enum EntryKind {
    /// Something that happened in the room.
    Event(Happening),
    /// Something that went wrong, or that only we need to know. It has a
    /// line of its own, where the happenings around it share theirs.
    Notice(String),
    /// What someone wrote. The text is Markdown, as [`RoomModel::say`]
    /// prepares it. `by` tells two people of one name apart, and is
    /// `None` for ourselves.
    Message {
        from: String,
        by: Option<PeerId>,
        text: String,
    },
    /// A file someone shares with the room.
    File { from: String, file: SharedFile },
}

/// A file in the timeline: one of ours, or one to fetch from whoever
/// shares it.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedFile {
    /// Who shares it, or `None` if we do.
    pub owner: Option<PeerId>,
    pub id: FileId,
    pub name: String,
    /// In bytes.
    pub size: u64,
    pub state: FileState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileState {
    /// Offered, and not asked for.
    Offered,
    /// On its way to us, with this many bytes here.
    Fetching { received: u64 },
    /// On this machine. `kept` says whether it is somewhere it stays: our
    /// own files and what was downloaded are, and a picture that was
    /// fetched only to be shown is not.
    Here { path: PathBuf, kept: bool },
    /// It could not be fetched, and this is why.
    Failed(String),
    /// Whoever shared it left before we had it.
    Gone,
}

/// The endings of the files that are shown as pictures.
const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Whether a file of this name is a picture that the chat can show.
pub fn is_picture(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            PICTURES
                .iter()
                .any(|known| ending.eq_ignore_ascii_case(known))
        })
}

impl SharedFile {
    /// Whether the file is a picture, going by its name.
    pub fn is_picture(&self) -> bool {
        is_picture(&self.name)
    }

    /// Where the file is on this machine, if it is.
    pub fn path(&self) -> Option<&Path> {
        match &self.state {
            FileState::Here { path, .. } => Some(path),
            _ => None,
        }
    }
}

impl RoomModel {
    pub fn new(room: &str, server: &str, my_name: &str) -> Self {
        Self {
            room: room.to_owned(),
            server: server.to_owned(),
            in_room: Duration::ZERO,
            me: Me {
                name: my_name.to_owned(),
                muted: false,
                deafened: false,
                mic_level: 0.0,
                speaking: false,
                sending_kbps: None,
                share: OwnShare::NotSharing,
                last_loud: None,
            },
            peers: Vec::new(),
            timeline: Vec::new(),
            watching: None,
            my_id: None,
            kept: Vec::new(),
        }
    }

    pub fn peer(&self, id: PeerId) -> Option<&PeerRow> {
        self.peers.iter().find(|peer| peer.id == id)
    }

    /// How many of the others share a screen.
    pub fn sharing_count(&self) -> usize {
        self.peers
            .iter()
            .filter(|peer| peer.sharing.is_some())
            .count()
    }

    /// The names of those in `ids`, with ourselves left out: the list
    /// comes from someone who knows us by our id, which we do not show.
    fn names(&self, ids: &[PeerId]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.peer(*id))
            .map(|peer| peer.name.clone())
            .collect()
    }

    /// Who watches the screen that `id` shares, for display. We come first
    /// if we are among them.
    pub fn watchers_of(&self, id: PeerId) -> Vec<String> {
        let Some(sharing) = self.peer(id).and_then(|peer| peer.sharing.as_ref()) else {
            return Vec::new();
        };
        let others = self.names(&sharing.watchers);
        let we_watch = self.watching.as_ref().is_some_and(|w| w.id == id);
        we_watch
            .then(|| "you".to_owned())
            .into_iter()
            .chain(others)
            .collect()
    }

    /// Who watches our screen, for display.
    pub fn my_watchers(&self) -> Vec<String> {
        match &self.me.share {
            OwnShare::Sharing(sharing) => self.names(&sharing.watchers),
            _ => Vec::new(),
        }
    }

    /// Opens `id`'s screen. The caller tells the session.
    pub fn watch(&mut self, id: PeerId, clock: &str) {
        let Some(name) = self.peer(id).map(|peer| peer.name.clone()) else {
            return;
        };
        self.watching = Some(Watching {
            id,
            stats: WatchStats::default(),
        });
        self.other(clock, format!("You started watching {name}'s screen"));
    }

    /// Closes the screen we are watching. The caller tells the session.
    pub fn stop_watching(&mut self, clock: &str) {
        if let Some(watching) = self.watching.take()
            && let Some(name) = self.peer(watching.id).map(|peer| peer.name.clone())
        {
            self.other(clock, format!("You stopped watching {name}'s screen"));
        }
    }

    pub fn connected_count(&self) -> usize {
        self.peers.iter().filter(|peer| peer.connected()).count()
    }

    /// Folds one session event into the model. `clock` is the current
    /// wall-clock time as `HH:MM`, for the timeline.
    pub fn apply(&mut self, event: Event, now: Instant, clock: &str) {
        match event {
            Event::Joined { id } => {
                self.my_id = Some(id);
                let room = self.room.clone();
                let with = Vec::new();
                self.happened(clock, Happening::WeJoined { room, with });
            }
            Event::PeerJoined { id, name } => {
                // Ids only grow, so who has a lower one than ours was here
                // first. They are told of right after we joined.
                let before_us = self.my_id.is_some_and(|mine| id < mine);
                match self.timeline.last_mut().map(|entry| &mut entry.kind) {
                    Some(EntryKind::Event(Happening::WeJoined { with, .. })) if before_us => {
                        with.push(name.clone());
                    }
                    _ => self.happened(clock, Happening::Arrived(name.clone())),
                }
                self.peers.push(PeerRow::new(id, name));
            }
            Event::PeerLeft { id } => {
                if let Some(index) = self.peers.iter().position(|peer| peer.id == id) {
                    let peer = self.peers.remove(index);
                    self.happened(clock, Happening::Left(peer.name));
                }
                // What they shared and we do not have went with them.
                for file in self.files_mut().filter(|file| file.owner == Some(id)) {
                    if !matches!(file.state, FileState::Here { .. }) {
                        file.state = FileState::Gone;
                    }
                }
                if self.watching.as_ref().is_some_and(|w| w.id == id) {
                    self.watching = None;
                }
            }
            Event::PeerState { id, state } => {
                let Some(peer) = self.peer_mut(id) else {
                    return;
                };
                if peer.state == state {
                    return;
                }
                peer.state = state;
                let name = peer.name.clone();
                let what = match state {
                    ConnectionState::Connected => Happening::Connected(name),
                    ConnectionState::Disconnected => Happening::LostConnection(name),
                    ConnectionState::Failed => Happening::Unreachable(name),
                    ConnectionState::Connecting | ConnectionState::Closed => return,
                };
                self.happened(clock, what);
            }
            // The list of people shows it. In the timeline a line for each
            // time someone mutes would come between what is said.
            Event::PeerMuted { id, muted } => {
                if let Some(peer) = self.peer_mut(id) {
                    peer.muted = muted;
                }
            }
            Event::PeerLevel { id, db } => {
                if let Some(peer) = self.peer_mut(id)
                    && db > SPEAKING_ABOVE_DB
                {
                    peer.last_loud = Some(now);
                }
            }
            Event::MicLevel { db } => {
                self.me.mic_level = meter_level(db);
                if db > SPEAKING_ABOVE_DB {
                    self.me.last_loud = Some(now);
                }
            }
            Event::PeerStats { id, stats } => {
                if stats.sending_kbps.is_some() {
                    self.me.sending_kbps = stats.sending_kbps;
                }
                if let Some(peer) = self.peer_mut(id) {
                    peer.stats = stats;
                }
            }
            Event::Chat { from, text } => {
                let name = self
                    .peer(from)
                    .map_or_else(|| format!("peer {from}"), |peer| peer.name.clone());
                self.message(clock, name, Some(from), text);
            }
            Event::FileShared { file, path } => {
                let from = self.me.name.clone();
                let state = FileState::Here { path, kept: true };
                self.share(clock, from, None, file, state);
            }
            Event::FileNotShared { path, reason } => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                self.notice(clock, format!("{name} could not be shared: {reason}"));
            }
            Event::FileOffered { from, file } => {
                let name = self
                    .peer(from)
                    .map_or_else(|| format!("peer {from}"), |peer| peer.name.clone());
                self.share(clock, name, Some(from), file, FileState::Offered);
            }
            Event::FileProgress { from, id, received } => {
                if let Some(file) = self.file_mut(Some(from), id) {
                    file.state = FileState::Fetching { received };
                }
            }
            Event::FileReceived { from, id, path } => {
                // What went to the folder for downloads stays there.
                let kept = self.kept.contains(&(from, id));
                if let Some(file) = self.file_mut(Some(from), id) {
                    file.state = FileState::Here { path, kept };
                }
            }
            Event::FileFailed { from, id, reason } => {
                if let Some(file) = self.file_mut(Some(from), id)
                    && file.state != FileState::Gone
                {
                    file.state = FileState::Failed(reason);
                }
            }
            Event::ClickDelay(_) => {}
            Event::OwnShare(Some(sharing)) => {
                let before = match &self.me.share {
                    OwnShare::Sharing(before) => before.watchers.clone(),
                    _ => {
                        self.other(clock, "You started sharing your screen".into());
                        Vec::new()
                    }
                };
                for (ids, others, what) in [
                    (&sharing.watchers, &before, "started watching your screen"),
                    (&before, &sharing.watchers, "stopped watching your screen"),
                ] {
                    for id in ids.iter().filter(|id| !others.contains(id)) {
                        // Someone who has left is not also reported to
                        // have stopped watching.
                        if let Some(name) = self.peer(*id).map(|peer| peer.name.clone()) {
                            self.other(clock, format!("{name} {what}"));
                        }
                    }
                }
                self.me.share = OwnShare::Sharing(sharing);
            }
            Event::OwnShare(None) => {
                if matches!(self.me.share, OwnShare::Sharing(_)) {
                    self.other(clock, "You stopped sharing your screen".into());
                }
                self.me.share = OwnShare::NotSharing;
            }
            Event::ShareFailed(reason) => {
                self.me.share = OwnShare::NotSharing;
                self.notice(clock, format!("Your screen could not be shared: {reason}"));
            }
            Event::PeerSharing { id, sharing } => {
                let Some(peer) = self.peer_mut(id) else {
                    return;
                };
                let (was, is) = (peer.sharing.is_some(), sharing.is_some());
                peer.sharing = sharing;
                let name = peer.name.clone();
                if is && !was {
                    self.other(clock, format!("{name} started sharing a screen"));
                } else if was && !is {
                    self.other(clock, format!("{name} stopped sharing"));
                    if self.watching.as_ref().is_some_and(|w| w.id == id) {
                        self.watching = None;
                    }
                }
            }
            Event::StreamLevel { .. } => {}
            Event::Watching { id, stats } => {
                if let Some(watching) = &mut self.watching
                    && watching.id == id
                {
                    watching.stats = stats;
                }
            }
            Event::WatchFailed { id, reason } => {
                if self.watching.as_ref().is_some_and(|w| w.id == id) {
                    self.watching = None;
                }
                let name = self
                    .peer(id)
                    .map_or_else(|| format!("peer {id}"), |peer| peer.name.clone());
                self.notice(clock, format!("{name}'s screen cannot be shown: {reason}"));
            }
        }
    }

    /// Updates everything that changes with time alone.
    pub fn tick(&mut self, now: Instant, joined_at: Instant) {
        self.in_room = now.saturating_duration_since(joined_at);
        let recently = |loud: Option<Instant>| {
            loud.is_some_and(|at| now.saturating_duration_since(at) < SPEAKING_HOLD)
        };
        self.me.speaking = recently(self.me.last_loud) && !self.me.muted;
        for peer in &mut self.peers {
            peer.speaking = recently(peer.last_loud) && !peer.muted && peer.connected();
        }
    }

    /// Adds what we wrote to the timeline, as we wrote it.
    pub fn say(&mut self, clock: &str, from: String, text: String) {
        self.message(clock, from, None, text);
    }

    fn message(&mut self, clock: &str, from: String, by: Option<PeerId>, text: String) {
        let text = crate::markdown::prepare(&text);
        self.timeline.push(Entry {
            time: clock.to_owned(),
            kind: EntryKind::Message { from, by, text },
        });
    }

    fn share(
        &mut self,
        clock: &str,
        from: String,
        owner: Option<PeerId>,
        file: FileInfo,
        state: FileState,
    ) {
        let file = SharedFile {
            owner,
            id: file.id,
            name: file.name,
            size: file.size,
            state,
        };
        self.timeline.push(Entry {
            time: clock.to_owned(),
            kind: EntryKind::File { from, file },
        });
    }

    /// The files in the timeline.
    pub fn files(&self) -> impl Iterator<Item = &SharedFile> {
        self.timeline.iter().filter_map(|entry| match &entry.kind {
            EntryKind::File { file, .. } => Some(file),
            _ => None,
        })
    }

    fn files_mut(&mut self) -> impl Iterator<Item = &mut SharedFile> {
        self.timeline
            .iter_mut()
            .filter_map(|entry| match &mut entry.kind {
                EntryKind::File { file, .. } => Some(file),
                _ => None,
            })
    }

    pub fn file(&self, owner: Option<PeerId>, id: FileId) -> Option<&SharedFile> {
        self.files()
            .find(|file| file.owner == owner && file.id == id)
    }

    fn file_mut(&mut self, owner: Option<PeerId>, id: FileId) -> Option<&mut SharedFile> {
        self.files_mut()
            .find(|file| file.owner == owner && file.id == id)
    }

    /// Notes that a file is being fetched. The caller tells the session.
    /// `keep` says that it goes where it stays, and not just where a
    /// picture is put to be shown.
    pub fn fetching(&mut self, from: PeerId, id: FileId, keep: bool) {
        if keep {
            self.kept.push((from, id));
        }
        if let Some(file) = self.file_mut(Some(from), id) {
            file.state = FileState::Fetching { received: 0 };
        }
    }

    /// Notes that a file we had is now kept at `path`.
    pub fn keep(&mut self, owner: Option<PeerId>, id: FileId, path: PathBuf) {
        if let Some(file) = self.file_mut(owner, id) {
            file.state = FileState::Here { path, kept: true };
        }
    }

    /// Says something in the timeline on a line of its own: that something
    /// went wrong, mostly.
    pub fn notice(&mut self, clock: &str, text: String) {
        self.timeline.push(Entry {
            time: clock.to_owned(),
            kind: EntryKind::Notice(text),
        });
    }

    /// Records something that happened in the room.
    fn happened(&mut self, clock: &str, happening: Happening) {
        self.timeline.push(Entry {
            time: clock.to_owned(),
            kind: EntryKind::Event(happening),
        });
    }

    /// The same, for what there is no more to say about than this.
    fn other(&mut self, clock: &str, text: String) {
        self.happened(clock, Happening::Other(text));
    }

    fn peer_mut(&mut self, id: PeerId) -> Option<&mut PeerRow> {
        self.peers.iter_mut().find(|peer| peer.id == id)
    }
}

/// Maps decibels to a meter position from 0 to 1.
pub fn meter_level(db: f32) -> f32 {
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use flowerchat_client::session::Codec;

    use super::*;

    fn room() -> RoomModel {
        let mut room = RoomModel::new("lounge", "example.org", "robin");
        let now = Instant::now();
        room.apply(
            Event::PeerJoined {
                id: 2,
                name: "alex".into(),
            },
            now,
            "21:00",
        );
        room.apply(
            Event::PeerState {
                id: 2,
                state: ConnectionState::Connected,
            },
            now,
            "21:00",
        );
        room
    }

    /// What happened since alex came into the room and was connected.
    fn events(room: &RoomModel) -> Vec<&str> {
        let texts = room.timeline.iter().filter_map(|entry| match &entry.kind {
            EntryKind::Event(Happening::Other(text)) | EntryKind::Notice(text) => {
                Some(text.as_str())
            }
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn speaking_lights_up_and_fades() {
        let mut room = room();
        let start = Instant::now();
        room.apply(Event::PeerLevel { id: 2, db: -20.0 }, start, "21:00");
        room.tick(start + Duration::from_millis(100), start);
        assert!(room.peers[0].speaking);
        room.tick(start + Duration::from_millis(500), start);
        assert!(!room.peers[0].speaking);
    }

    #[test]
    fn our_own_speaking_lights_up_unless_muted() {
        let mut room = room();
        let start = Instant::now();
        room.apply(Event::MicLevel { db: -20.0 }, start, "21:00");
        room.tick(start + Duration::from_millis(100), start);
        assert!(room.me.speaking);
        room.tick(start + Duration::from_millis(500), start);
        assert!(!room.me.speaking);

        room.me.muted = true;
        let later = start + Duration::from_secs(1);
        room.apply(Event::MicLevel { db: -20.0 }, later, "21:00");
        room.tick(later, start);
        assert!(!room.me.speaking);
    }

    #[test]
    fn quiet_audio_is_not_speaking() {
        let mut room = room();
        let start = Instant::now();
        room.apply(Event::PeerLevel { id: 2, db: -55.0 }, start, "21:00");
        room.tick(start, start);
        assert!(!room.peers[0].speaking);
    }

    #[test]
    fn muting_is_shown_and_not_told() {
        let mut room = room();
        let before = room.timeline.len();
        let muted = Event::PeerMuted { id: 2, muted: true };
        room.apply(muted, Instant::now(), "21:01");
        assert!(room.peers[0].muted);
        assert_eq!(room.timeline.len(), before);
    }

    #[test]
    fn who_was_here_before_us_is_told_from_who_comes_after() {
        let mut room = RoomModel::new("lounge", "example.org", "robin");
        let now = Instant::now();
        let peer = |id, name: &str| Event::PeerJoined {
            id,
            name: name.into(),
        };
        room.apply(Event::Joined { id: 7 }, now, "20:58");
        for event in [peer(2, "alex"), peer(3, "sam"), peer(8, "jo")] {
            room.apply(event, now, "20:58");
        }
        let told: Vec<_> = room.timeline.iter().map(|entry| &entry.kind).collect();
        let [EntryKind::Event(first), EntryKind::Event(second)] = told[..] else {
            panic!("two things happened: {told:?}");
        };
        let with = vec!["alex".into(), "sam".into()];
        let room = "lounge".into();
        assert_eq!(*first, Happening::WeJoined { room, with });
        assert_eq!(*second, Happening::Arrived("jo".into()));
    }

    #[test]
    fn chat_is_attributed_by_name() {
        let mut room = room();
        let chat = Event::Chat {
            from: 2,
            text: "hi".into(),
        };
        room.apply(chat, Instant::now(), "21:03");
        let last = room.timeline.last().unwrap();
        assert!(
            matches!(&last.kind, EntryKind::Message { from, by: Some(2), text } if from == "alex" && text == "hi")
        );
    }

    fn sharing(watchers: &[PeerId]) -> Sharing {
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

    #[test]
    fn a_share_is_logged_once_however_often_it_is_reported() {
        let mut room = room();
        let now = Instant::now();
        let report = |watchers: &[PeerId]| Event::PeerSharing {
            id: 2,
            sharing: Some(sharing(watchers)),
        };
        room.apply(report(&[]), now, "21:04");
        room.apply(report(&[3]), now, "21:04");
        assert_eq!(events(&room), ["alex started sharing a screen"]);
        assert_eq!(room.sharing_count(), 1);

        room.watch(2, "21:05");
        assert_eq!(room.watchers_of(2), ["you"]);
        let stopped = Event::PeerSharing {
            id: 2,
            sharing: None,
        };
        room.apply(stopped, now, "21:06");
        assert_eq!(room.watching, None, "nothing is left to watch");
        assert_eq!(
            events(&room)[1..],
            ["You started watching alex's screen", "alex stopped sharing"]
        );
    }

    #[test]
    fn our_own_watchers_come_and_go_in_the_timeline() {
        let mut room = room();
        let now = Instant::now();
        room.me.share = OwnShare::Starting;
        room.apply(Event::OwnShare(Some(sharing(&[]))), now, "21:04");
        room.apply(Event::OwnShare(Some(sharing(&[2]))), now, "21:05");
        room.apply(Event::OwnShare(Some(sharing(&[2]))), now, "21:05");
        assert_eq!(room.my_watchers(), ["alex"]);
        room.apply(Event::OwnShare(Some(sharing(&[]))), now, "21:06");
        room.apply(Event::OwnShare(None), now, "21:07");
        assert_eq!(
            events(&room),
            [
                "You started sharing your screen",
                "alex started watching your screen",
                "alex stopped watching your screen",
                "You stopped sharing your screen"
            ]
        );
        assert_eq!(room.me.share, OwnShare::NotSharing);
    }

    fn file(id: FileId, name: &str) -> FileInfo {
        FileInfo {
            id,
            name: name.into(),
            size: 1000,
        }
    }

    #[test]
    fn a_file_goes_from_offered_to_here() {
        let mut room = room();
        let now = Instant::now();
        let offered = |name| Event::FileOffered {
            from: 2,
            file: file(1, name),
        };
        room.apply(offered("notes.txt"), now, "21:08");
        let state = |room: &RoomModel| room.file(Some(2), 1).unwrap().state.clone();
        assert_eq!(state(&room), FileState::Offered);
        assert!(matches!(
            &room.timeline.last().unwrap().kind,
            EntryKind::File { from, file } if from == "alex" && !file.is_picture()
        ));

        room.fetching(2, 1, true);
        assert_eq!(state(&room), FileState::Fetching { received: 0 });
        let progress = Event::FileProgress {
            from: 2,
            id: 1,
            received: 400,
        };
        room.apply(progress, now, "21:08");
        assert_eq!(state(&room), FileState::Fetching { received: 400 });
        let path = PathBuf::from("downloads/notes.txt");
        let received = Event::FileReceived {
            from: 2,
            id: 1,
            path: path.clone(),
        };
        room.apply(received, now, "21:08");
        assert_eq!(state(&room), FileState::Here { path, kept: true });
    }

    #[test]
    fn a_picture_fetched_to_be_shown_is_not_kept_until_it_is_saved() {
        let mut room = room();
        let now = Instant::now();
        let offered = Event::FileOffered {
            from: 2,
            file: file(1, "Holiday.JPG"),
        };
        room.apply(offered, now, "21:08");
        assert!(room.file(Some(2), 1).unwrap().is_picture());
        room.fetching(2, 1, false);
        let received = Event::FileReceived {
            from: 2,
            id: 1,
            path: "cache/Holiday.JPG".into(),
        };
        room.apply(received, now, "21:08");
        let cached = FileState::Here {
            path: "cache/Holiday.JPG".into(),
            kept: false,
        };
        assert_eq!(room.file(Some(2), 1).unwrap().state, cached);
        room.keep(Some(2), 1, "downloads/Holiday.JPG".into());
        let path = room.file(Some(2), 1).unwrap().path().unwrap();
        assert_eq!(path, Path::new("downloads/Holiday.JPG"));
    }

    #[test]
    fn what_someone_shared_goes_with_them_unless_it_is_here() {
        let mut room = room();
        let now = Instant::now();
        for (id, name) in [(1, "here.txt"), (2, "coming.txt"), (3, "offered.txt")] {
            let offered = Event::FileOffered {
                from: 2,
                file: file(id, name),
            };
            room.apply(offered, now, "21:08");
        }
        let received = Event::FileReceived {
            from: 2,
            id: 1,
            path: "here.txt".into(),
        };
        room.apply(received, now, "21:08");
        room.fetching(2, 2, true);
        room.apply(Event::PeerLeft { id: 2 }, now, "21:09");
        // The session reports the fetch as failed, after the fact.
        let failed = Event::FileFailed {
            from: 2,
            id: 2,
            reason: "they left before it was all here".into(),
        };
        room.apply(failed, now, "21:09");
        let states: Vec<_> = room.files().map(|file| file.state.clone()).collect();
        assert!(matches!(states[0], FileState::Here { .. }));
        assert_eq!(states[1..], [FileState::Gone, FileState::Gone]);
    }

    #[test]
    fn our_own_files_are_in_the_timeline_too() {
        let mut room = room();
        let now = Instant::now();
        let shared = Event::FileShared {
            file: file(1, "plan.png"),
            path: "pictures/plan.png".into(),
        };
        room.apply(shared, now, "21:08");
        let ours = room.file(None, 1).unwrap();
        assert_eq!(ours.path(), Some(Path::new("pictures/plan.png")));
        assert!(matches!(
            &room.timeline.last().unwrap().kind,
            EntryKind::File { from, .. } if from == "robin"
        ));
        let failed = Event::FileNotShared {
            path: "pictures/a folder".into(),
            reason: "it is not a file".into(),
        };
        room.apply(failed, now, "21:08");
        assert_eq!(
            events(&room).last().unwrap(),
            &"a folder could not be shared: it is not a file"
        );
    }

    #[test]
    fn what_is_written_is_kept_as_chat_reads() {
        let mut room = room();
        room.say(
            "21:03",
            "robin".into(),
            "see https://example.org\nbye".into(),
        );
        let EntryKind::Message { text, .. } = &room.timeline.last().unwrap().kind else {
            panic!("a message was added");
        };
        assert_eq!(text, "see <https://example.org>\\\nbye");
    }

    #[test]
    fn meter_runs_from_floor_to_full_scale() {
        assert_eq!(meter_level(-90.0), 0.0);
        assert_eq!(meter_level(-30.0), 0.5);
        assert_eq!(meter_level(0.0), 1.0);
    }
}
