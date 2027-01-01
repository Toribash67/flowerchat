//! The flowerchat client engine: joining a room, the calls to its peers and
//! everything they report. User interfaces drive it through [`session`].

pub mod audio;
pub mod call;
pub mod files;
pub mod ice;
pub mod latency;
#[cfg(target_os = "macos")]
pub mod screencapturekit;
pub mod session;
pub mod signaling;
pub mod sound;
pub mod video;
