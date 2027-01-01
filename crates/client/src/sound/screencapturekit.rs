//! Collecting what plays on a Mac.
//!
//! The system records what the machine plays along with the screen, and
//! leaves out what this process plays when asked to, so the people in the
//! call do not get their own voices back. See `crate::screencapturekit`.
//!
//! Another copy of flowerchat on the same machine is a program like any
//! other here, and its side of the call is recorded.

use anyhow::{Result, anyhow};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;

use crate::screencapturekit::{SoundCapture, sound_caps};

/// The element the recorded sound comes in through, named `capture`, and
/// what turns it into a format we can ask for.
pub(super) fn description() -> String {
    format!(
        "appsrc name=capture is-live=true format=time do-timestamp=true caps=\"{}\" \
         ! audioconvert ! audioresample",
        sound_caps()
    )
}

/// The recording, which runs for as long as this is kept.
pub(super) struct Collector(#[allow(dead_code)] SoundCapture);

pub(super) fn collect(capture: &gst::Element) -> Result<Collector> {
    let into = capture
        .clone()
        .downcast::<gst_app::AppSrc>()
        .map_err(|_| anyhow!("the recorded sound has no way in"))?;
    Ok(Collector(SoundCapture::start(&into)?))
}
