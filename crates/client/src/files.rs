//! Files passed between the people in a room.
//!
//! Nothing goes through the server. Whoever shares a file tells the others
//! its name and size on the control channel, and keeps it where it is.
//! Whoever wants it asks for it there, and gets it in pieces on a second
//! data channel, each piece headed by the number of the file it belongs
//! to. A file that nobody asks for is never sent.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use flowerchat_protocol::PeerId;
use gst::glib;
use gstreamer as gst;
use gstreamer_webrtc as gst_webrtc;
use gstreamer_webrtc::WebRTCDataChannelState;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

use crate::call::CallEvent;

/// Tells apart the files one person shares during a session.
pub type FileId = u64;

/// What the others are told of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub id: FileId,
    /// The name alone, without the folder it is in.
    pub name: String,
    /// In bytes.
    pub size: u64,
}

/// Bytes of a file in one message. With the number of the file in front
/// that makes 16 KiB, which every implementation of data channels takes.
const PIECE: usize = 16 * 1024 - HEADER;
/// The number of the file, in front of every piece.
const HEADER: usize = 8;
/// How much may wait in a channel before the sender pauses.
const WAITING_AT_MOST: u64 = 1024 * 1024;
/// How often the receiver says how far a file has come.
const REPORT_EVERY: Duration = Duration::from_millis(100);
/// The longest name a file is received under, in characters.
const NAME_AT_MOST: usize = 120;

impl FileInfo {
    pub(crate) fn to_json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "size": self.size })
    }

    /// Reads what a peer says of a file. The name is the peer's to choose,
    /// and is made safe to save under.
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["id"].as_u64()?,
            name: safe_name(value["name"].as_str()?),
            size: value["size"].as_u64()?,
        })
    }
}

/// A name for a file from someone else that stays in the folder it is
/// saved to and that every system accepts: no folders, no characters with
/// a meaning of their own, none of the names Windows keeps for devices.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            other => other,
        })
        .take(NAME_AT_MOST)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        return "file".into();
    }
    let stem = cleaned.split('.').next().unwrap_or_default();
    let device = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
        || (stem.len() == 4
            && (stem[..3].eq_ignore_ascii_case("COM") || stem[..3].eq_ignore_ascii_case("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        format!("_{cleaned}")
    } else {
        cleaned.to_owned()
    }
}

/// A file on its way to us.
struct Incoming {
    file: File,
    /// Where it is written while it is incomplete, and where it goes then.
    part: PathBuf,
    to: PathBuf,
    size: u64,
    received: u64,
    reported: Instant,
}

/// The files we share, and those we know of and fetch.
pub(crate) struct Files {
    next_id: AtomicU64,
    /// What we have offered, and where it is.
    offered: Mutex<HashMap<FileId, PathBuf>>,
    /// What each peer has offered.
    known: Mutex<HashMap<(PeerId, FileId), FileInfo>>,
    incoming: Mutex<HashMap<(PeerId, FileId), Incoming>>,
    events: UnboundedSender<CallEvent>,
}

impl Files {
    pub fn new(events: UnboundedSender<CallEvent>) -> Self {
        Self {
            next_id: AtomicU64::new(1),
            offered: Mutex::default(),
            known: Mutex::default(),
            incoming: Mutex::default(),
            events,
        }
    }

    /// Takes note of a file of ours to share. The caller tells the peers.
    pub fn offer(&self, path: &Path) -> Result<FileInfo> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
        if !meta.is_file() {
            bail!("{} is not a file", path.display());
        }
        let name = path
            .file_name()
            .map(|name| safe_name(&name.to_string_lossy()))
            .unwrap_or_else(|| "file".into());
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.offered.lock().unwrap().insert(id, path.to_owned());
        Ok(FileInfo {
            id,
            name,
            size: meta.len(),
        })
    }

    /// A peer says it shares a file.
    pub fn on_offer(&self, from: PeerId, value: &Value) {
        let Some(file) = FileInfo::from_json(value) else {
            return debug!(peer = from, "ignoring a file we cannot make sense of");
        };
        self.known
            .lock()
            .unwrap()
            .insert((from, file.id), file.clone());
        let _ = self.events.send(CallEvent::FileOffered { from, file });
    }

    /// Gets ready to receive a file `from` has offered, into `to`. The
    /// caller asks the peer for it.
    pub fn expect(&self, from: PeerId, id: FileId, to: &Path) -> Result<()> {
        let key = (from, id);
        let Some(info) = self.known.lock().unwrap().get(&key).cloned() else {
            bail!("no such file has been offered");
        };
        let mut incoming = self.incoming.lock().unwrap();
        if incoming.contains_key(&key) {
            bail!("it is on its way already");
        }
        let mut part = to.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let file =
            File::create(&part).with_context(|| format!("cannot write {}", part.display()))?;
        let mut arriving = Incoming {
            file,
            part,
            to: to.to_owned(),
            size: info.size,
            received: 0,
            reported: Instant::now(),
        };
        if info.size == 0 {
            // Nothing will come for it.
            drop(incoming);
            return self.finish(from, id, &mut arriving);
        }
        incoming.insert(key, arriving);
        Ok(())
    }

    /// A piece of a file arrived from a peer.
    pub fn on_piece(&self, from: PeerId, piece: &[u8]) {
        let Some((header, bytes)) = piece.split_first_chunk::<HEADER>() else {
            return;
        };
        let id = u64::from_be_bytes(*header);
        let key = (from, id);
        let mut incoming = self.incoming.lock().unwrap();
        let Some(arriving) = incoming.get_mut(&key) else {
            // Not asked for, or given up on.
            return;
        };
        let room = arriving.size - arriving.received;
        let outcome = if bytes.len() as u64 > room {
            Err(anyhow::anyhow!(
                "more arrived than the file was said to hold"
            ))
        } else {
            arriving
                .file
                .write_all(bytes)
                .context("cannot write the file")
        };
        if let Err(err) = outcome {
            let failed = incoming.remove(&key).expect("it was there just now");
            drop(incoming);
            return self.fail(from, id, failed, format!("{err:#}"));
        }
        arriving.received += bytes.len() as u64;
        if arriving.received == arriving.size {
            let mut done = incoming.remove(&key).expect("it was there just now");
            drop(incoming);
            if let Err(err) = self.finish(from, id, &mut done) {
                self.fail(from, id, done, format!("{err:#}"));
            }
        } else if arriving.reported.elapsed() >= REPORT_EVERY {
            arriving.reported = Instant::now();
            let received = arriving.received;
            let _ = self
                .events
                .send(CallEvent::FileProgress { from, id, received });
        }
    }

    /// The whole file is here: it gets its name.
    fn finish(&self, from: PeerId, id: FileId, done: &mut Incoming) -> Result<()> {
        done.file.flush().context("cannot write the file")?;
        std::fs::rename(&done.part, &done.to)
            .with_context(|| format!("cannot name the file {}", done.to.display()))?;
        let path = done.to.clone();
        let _ = self.events.send(CallEvent::FileReceived { from, id, path });
        Ok(())
    }

    fn fail(&self, from: PeerId, id: FileId, failed: Incoming, reason: String) {
        let part = failed.part.clone();
        drop(failed);
        let _ = std::fs::remove_file(part);
        let _ = self.events.send(CallEvent::FileFailed { from, id, reason });
    }

    /// The peer cannot send a file we asked for after all.
    pub fn on_gone(&self, from: PeerId, id: FileId) {
        if let Some(failed) = self.incoming.lock().unwrap().remove(&(from, id)) {
            let reason = "it is no longer where it was shared from".to_owned();
            self.fail(from, id, failed, reason);
        }
    }

    /// A peer left: what it was sending us will not be completed, and what
    /// it offered cannot be fetched any more.
    pub fn peer_left(&self, peer: PeerId) {
        self.known
            .lock()
            .unwrap()
            .retain(|(from, _), _| *from != peer);
        let mut incoming = self.incoming.lock().unwrap();
        let ids: Vec<FileId> = incoming
            .keys()
            .filter(|(from, _)| *from == peer)
            .map(|(_, id)| *id)
            .collect();
        let failed: Vec<(FileId, Incoming)> = ids
            .into_iter()
            .filter_map(|id| Some((id, incoming.remove(&(peer, id))?)))
            .collect();
        drop(incoming);
        for (id, failed) in failed {
            self.fail(peer, id, failed, "they left before it was all here".into());
        }
    }

    /// A peer asks for a file of ours. It is sent from a thread of its own,
    /// at the pace `channel` takes it, and `gone` is called if it cannot be.
    pub fn serve(
        &self,
        to: PeerId,
        id: FileId,
        channel: gst_webrtc::WebRTCDataChannel,
        gone: impl FnOnce() + Send + 'static,
    ) {
        // Only what we offered is ever read, whatever number is asked for.
        let Some(path) = self.offered.lock().unwrap().get(&id).cloned() else {
            return gone();
        };
        let spawned = std::thread::Builder::new()
            .name(format!("file-{id}-to-{to}"))
            .spawn(move || {
                if let Err(err) = send(&path, id, &channel) {
                    warn!(peer = to, file = id, "cannot send the file: {err:#}");
                    gone();
                }
            });
        if let Err(err) = spawned {
            warn!("cannot start sending a file: {err}");
        }
    }
}

/// Sends the file at `path` down `channel`, piece by piece. Stops without
/// a word when the channel closes: then there is nobody to tell.
fn send(path: &Path, id: FileId, channel: &gst_webrtc::WebRTCDataChannel) -> Result<()> {
    let mut file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    loop {
        let mut message = vec![0; HEADER + PIECE];
        message[..HEADER].copy_from_slice(&id.to_be_bytes());
        let mut filled = HEADER;
        // A read may bring less than was asked for, long before the end.
        while filled < message.len() {
            match file
                .read(&mut message[filled..])
                .context("cannot read it")?
            {
                0 => break,
                read => filled += read,
            }
        }
        if filled == HEADER {
            return Ok(());
        }
        message.truncate(filled);
        while channel.buffered_amount() > WAITING_AT_MOST {
            if channel.ready_state() != WebRTCDataChannelState::Open {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if channel.ready_state() != WebRTCDataChannelState::Open {
            return Ok(());
        }
        channel
            .send_data_full(Some(&glib::Bytes::from_owned(message)))
            .context("the connection did not take it")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_others_stay_in_their_folder() {
        assert_eq!(safe_name("holiday.jpg"), "holiday.jpg");
        assert_eq!(safe_name("../../.ssh/authorized_keys"), "authorized_keys");
        assert_eq!(safe_name(r"C:\Windows\system32\evil.dll"), "evil.dll");
        assert_eq!(safe_name("a<b>c:d\"e|f?g*h.txt"), "a_b_c_d_e_f_g_h.txt");
        assert_eq!(safe_name("tab\tand\nnewline"), "tabandnewline");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("folder/"), "file");
        assert_eq!(safe_name("notes.txt. . ."), "notes.txt");
        assert_eq!(safe_name("NUL"), "_NUL");
        assert_eq!(safe_name("com1.txt"), "_com1.txt");
        assert_eq!(safe_name("common.txt"), "common.txt");
        assert_eq!(safe_name(&"x".repeat(500)).chars().count(), NAME_AT_MOST);
    }

    #[test]
    fn what_is_said_of_a_file_survives_the_trip() {
        let file = FileInfo {
            id: 7,
            name: "räksmörgås.png".into(),
            size: 5_000_000_000,
        };
        assert_eq!(FileInfo::from_json(&file.to_json()), Some(file));
        assert_eq!(FileInfo::from_json(&json!({ "id": 1, "name": "x" })), None);
    }
}
