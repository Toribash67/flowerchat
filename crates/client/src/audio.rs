//! Audio settings and devices: what can be chosen, what is plugged in, and
//! the two things a settings screen wants outside a call: a microphone level
//! and a test sound.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use gst::prelude::*;
use gstreamer as gst;
use tracing::warn;

/// The format audio has between capture and encoder, and between decoders
/// and playback. `webrtcdsp` needs exactly this layout.
pub(crate) const RAW_AUDIO: &str =
    "audio/x-raw,format=S16LE,layout=interleaved,rate=48000,channels=1";
/// How often loudness is reported, for level meters and speaking indicators.
pub(crate) const LEVEL_INTERVAL_NS: u64 = 50_000_000;
/// Largest receive buffer a call accepts.
pub const MAX_JITTER_MS: u32 = 500;

/// The element that records from a microphone, with as little held back as
/// the system allows. Its [`DEVICE`] property takes an [`AudioDevice::id`].
#[cfg(not(any(windows, target_os = "macos")))]
const MICROPHONE: &str = "pulsesrc buffer-time=20000 latency-time=10000";
#[cfg(windows)]
const MICROPHONE: &str = "wasapi2src low-latency=true";
#[cfg(target_os = "macos")]
const MICROPHONE: &str = "osxaudiosrc buffer-time=20000 latency-time=10000";
/// The element that plays on speakers, likewise.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) const SPEAKERS: &str = "pulsesink buffer-time=20000 latency-time=10000";
#[cfg(windows)]
pub(crate) const SPEAKERS: &str = "wasapi2sink low-latency=true";
#[cfg(target_os = "macos")]
pub(crate) const SPEAKERS: &str = "osxaudiosink buffer-time=20000 latency-time=10000";
/// The property of both that says which device to open. On a Mac, `device`
/// is a number that changes from one start of the machine to the next.
#[cfg(not(target_os = "macos"))]
pub(crate) const DEVICE: &str = "device";
#[cfg(target_os = "macos")]
pub(crate) const DEVICE: &str = "unique-id";

const TEST_SOUND: Duration = Duration::from_millis(600);

/// Everything about a call's audio that can change while it is under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSettings {
    /// Microphone, as an [`AudioDevice::id`], or the system default.
    pub input: Option<String>,
    /// Speakers, as an [`AudioDevice::id`], or the system default.
    pub output: Option<String>,
    /// Remove what the speakers play from what the microphone picks up.
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    /// Even out how loud the microphone is.
    pub automatic_volume: bool,
    /// Size of the receive buffer that absorbs network jitter.
    pub jitter_ms: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            echo_cancellation: true,
            noise_suppression: true,
            automatic_volume: true,
            jitter_ms: 40,
        }
    }
}

impl AudioSettings {
    /// The same settings with the microphone sent exactly as captured.
    pub fn unprocessed(mut self) -> Self {
        self.echo_cancellation = false;
        self.noise_suppression = false;
        self.automatic_volume = false;
        self
    }

    /// Whether changing from `self` to `other` needs a new capture chain.
    pub(crate) fn captures_like(&self, other: &Self) -> bool {
        self.input == other.input
            && self.echo_cancellation == other.echo_cancellation
            && self.noise_suppression == other.noise_suppression
            && self.automatic_volume == other.automatic_volume
    }
}

/// Builds the chain from the microphone to processed audio in [`RAW_AUDIO`],
/// as a bin with one source pad.
///
/// `echo_probe` names the `webrtcechoprobe` that hears what the speakers
/// play. Without one there is nothing to cancel echo against, and echo
/// cancellation stays off whatever the settings say.
pub(crate) fn capture_bin(settings: &AudioSettings, echo_probe: Option<&str>) -> Result<gst::Bin> {
    let echo = settings.echo_cancellation && echo_probe.is_some();
    let wanted = echo || settings.noise_suppression || settings.automatic_volume;
    let processing = if wanted && processing_exists() {
        let probe = echo_probe.map_or_else(String::new, |name| format!("probe={name}"));
        format!(
            "! webrtcdsp {probe} echo-cancel={echo} noise-suppression={} gain-control={} \
             high-pass-filter=true",
            settings.noise_suppression, settings.automatic_volume
        )
    } else {
        String::new()
    };
    // The microphone never supplies the pipeline's clock, so that it can be
    // replaced without the pipeline losing its clock.
    let bin = gst::parse::bin_from_description(
        &format!(
            "{MICROPHONE} name=mic provide-clock=false \
             ! audioconvert ! audioresample ! capsfilter caps={RAW_AUDIO} {processing}"
        ),
        true,
    )
    .context("cannot build the microphone chain")?;
    let mic = bin
        .by_name("mic")
        .ok_or_else(|| anyhow!("the microphone chain has no microphone"))?;
    if let Some(device) = &settings.input {
        mic.set_property(DEVICE, device);
    }
    #[cfg(target_os = "macos")]
    stamp(&mic)?;
    Ok(bin)
}

/// Gives each buffer from a Mac's microphone the time it was recorded at.
///
/// `osxaudiosrc` (GStreamer 1.28.10) counts time from when it started, and
/// only has that right while it is the pipeline's clock, which it never is
/// here. Its times are then taken for earlier than the pipeline began, and
/// every buffer is given the time zero. `webrtcdsp` goes by these times.
/// It marked every buffer it put out as the start of something new, at
/// which `level` starts counting again: the microphone showed no level at
/// all, though the other end heard it. And to cancel echo it looks up
/// what the speakers played at the microphone's time, which for a
/// microphone at zero is always long gone: by its source it is then given
/// silence to cancel against.
#[cfg(target_os = "macos")]
fn stamp(mic: &gst::Element) -> Result<()> {
    // Only the microphone's thread comes here; the lock is what lets a
    // probe keep something from one buffer to the next.
    let stamps = std::sync::Mutex::new(Stamps::default());
    mic.static_pad("src")
        .ok_or_else(|| anyhow!("the microphone has no src pad"))?
        .add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            let now = pad
                .parent_element()
                .and_then(|mic| mic.current_running_time());
            if let (Some(now), Some(gst::PadProbeData::Buffer(buffer))) = (now, &mut info.data) {
                let length = buffer.duration().unwrap_or(gst::ClockTime::ZERO);
                let began = stamps.lock().unwrap().next(now, length);
                buffer.make_mut().set_pts(began);
            }
            gst::PadProbeReturn::Ok
        });
    Ok(())
}

/// When each of a run of buffers began, told from when they arrived.
///
/// A buffer arrives when its last sample has been recorded, give or take
/// what the thread that brings it was kept waiting. Taken as they are, the
/// times would jump about by that much, and echo cancellation shifts what
/// it compares the microphone with at every jump. So each buffer is taken
/// to begin where the one before it ended, moved a 64th of the way to
/// where its arrival says it began: steady from one buffer to the next,
/// and still following a microphone whose clock is not quite the
/// pipeline's. Where the two are far apart, sound has been lost, and the
/// count starts over.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Default)]
struct Stamps {
    /// Where the next buffer begins if it follows the last one at once.
    following: Option<u64>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Stamps {
    /// How far a buffer may arrive from where it was expected and still be
    /// taken to follow the one before, in nanoseconds.
    const FAR: u64 = 40_000_000;

    /// The time for a buffer of `length` that arrived at `now`.
    fn next(&mut self, now: gst::ClockTime, length: gst::ClockTime) -> gst::ClockTime {
        let arrived = now.nseconds().saturating_sub(length.nseconds());
        let began = match self.following {
            Some(following) if following.abs_diff(arrived) < Self::FAR => {
                if arrived > following {
                    following + (arrived - following) / 64
                } else {
                    following - (following - arrived) / 64
                }
            }
            _ => arrived,
        };
        self.following = Some(began + length.nseconds());
        gst::ClockTime::from_nseconds(began)
    }
}

/// Whether this machine's GStreamer has the elements that cancel echo,
/// suppress noise and even out the volume. Homebrew's on a Mac has not
/// (1.28.10). Without them the microphone is sent as it is captured,
/// whatever the settings say.
pub fn processing_exists() -> bool {
    static EXISTS: OnceLock<bool> = OnceLock::new();
    *EXISTS.get_or_init(|| {
        let exists = ["webrtcdsp", "webrtcechoprobe"]
            .iter()
            .all(|name| gst::ElementFactory::find(name).is_some());
        if !exists {
            warn!(
                "this GStreamer has no webrtcdsp: no echo cancellation, noise suppression \
                 or automatic volume"
            );
        }
        exists
    })
}

/// A name no other echo probe in this process has.
pub(crate) fn unique_probe_name() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("echo-probe-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The loudness in a message from a `level` element, in dB below full scale.
pub(crate) fn level_db(message: &gst::Message) -> Option<f32> {
    let gst::MessageView::Element(element) = message.view() else {
        return None;
    };
    let level = element.structure().filter(|s| s.name() == "level")?;
    let rms = level.get::<&gst::glib::ValueArray>("rms").ok()?;
    let db = rms.first()?.get::<f64>().ok()?;
    Some(db as f32)
}

// --- Devices ----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    /// What [`AudioSettings`] refers to the device by.
    pub id: String,
    /// The device's name as the system shows it.
    pub label: String,
    /// Whether this is what "system default" currently means.
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

/// Keeps track of the audio devices that are plugged in.
pub struct DeviceWatch {
    monitor: gst::DeviceMonitor,
}

impl DeviceWatch {
    pub fn start() -> Result<Self> {
        let monitor = gst::DeviceMonitor::new();
        for class in ["Audio/Source", "Audio/Sink"] {
            monitor
                .add_filter(Some(class), None)
                .ok_or_else(|| anyhow!("nothing on this system lists {class} devices"))?;
        }
        monitor.start().context("cannot watch audio devices")?;
        Ok(Self { monitor })
    }

    /// The devices present right now.
    pub fn devices(&self) -> AudioDevices {
        let mut devices = AudioDevices::default();
        // The ids of the devices that "system default" stands for.
        let mut defaults = Vec::new();
        for device in self.monitor.devices() {
            let Some(properties) = device.properties() else {
                continue;
            };
            let input = device.has_classes("Audio/Source");
            let (id, is_default) = match listed(&properties) {
                Listed::Device { id, is_default } => (id, is_default),
                Listed::DefaultIs(id) => {
                    defaults.push((input, id));
                    continue;
                }
                Listed::No => continue,
            };
            let entry = AudioDevice {
                id,
                label: device.display_name().into(),
                is_default,
            };
            let list = if input {
                &mut devices.inputs
            } else {
                &mut devices.outputs
            };
            if !list.contains(&entry) {
                list.push(entry);
            }
        }
        for (input, id) in defaults {
            let list = if input {
                &mut devices.inputs
            } else {
                &mut devices.outputs
            };
            for device in list.iter_mut().filter(|device| device.id == id) {
                device.is_default = true;
            }
        }
        for list in [&mut devices.inputs, &mut devices.outputs] {
            list.sort_by(|a, b| a.label.cmp(&b.label));
        }
        devices
    }

    /// Whether anything was plugged in, unplugged or changed since the last
    /// call.
    pub fn changed(&self) -> bool {
        let bus = self.monitor.bus();
        let mut changed = false;
        while bus.pop().is_some() {
            changed = true;
        }
        changed
    }
}

/// What an entry in the system's list of devices is to us.
enum Listed {
    /// A device to offer, by the id the pipelines know it by.
    Device { id: String, is_default: bool },
    /// Not a device of its own but "system default", which is currently
    /// the device with this id.
    #[cfg_attr(not(windows), allow(dead_code))]
    DefaultIs(String),
    /// Nothing to offer.
    No,
}

#[cfg(target_os = "macos")]
fn listed(properties: &gst::StructureRef) -> Listed {
    match properties.get::<String>("unique-id") {
        Ok(id) => Listed::Device {
            id,
            is_default: properties.get::<bool>("is-default").unwrap_or(false),
        },
        Err(_) => Listed::No,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn listed(properties: &gst::StructureRef) -> Listed {
    // PipeWire's name for the device is also the name its PulseAudio side,
    // which the pipelines go through, knows it by.
    match properties.get::<String>("node.name") {
        Ok(id) => Listed::Device {
            id,
            is_default: properties.get::<bool>("is-default").unwrap_or(false),
        },
        Err(_) => Listed::No,
    }
}

#[cfg(windows)]
fn listed(properties: &gst::StructureRef) -> Listed {
    let text = |field: &str| properties.get::<String>(field).ok();
    let flag = |field: &str| properties.get::<bool>(field).unwrap_or(false);
    // Windows has older ways to reach the same devices, which list them
    // again under other ids. Speakers are also listed as something to
    // record from, which is how the sound of a shared screen is taken.
    if text("device.api").as_deref() != Some("wasapi2") || flag("wasapi2.device.loopback") {
        return Listed::No;
    }
    if flag("device.default") {
        return text("device.actual-id").map_or(Listed::No, Listed::DefaultIs);
    }
    match text("device.id") {
        Some(id) => Listed::Device {
            id,
            is_default: false,
        },
        None => Listed::No,
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        self.monitor.stop();
    }
}

// --- Outside a call ---------------------------------------------------------

/// Listens to the microphone and reports how loud it is, without sending
/// the sound anywhere. Stops when dropped.
pub struct MicCheck {
    pipeline: gst::Pipeline,
}

impl MicCheck {
    /// `on_level` gets the loudness in dB below full scale about twenty
    /// times a second, on one of GStreamer's threads.
    pub fn start(
        settings: &AudioSettings,
        on_level: impl Fn(f32) + Send + Sync + 'static,
    ) -> Result<Self> {
        let pipeline = gst::Pipeline::new();
        let capture = capture_bin(settings, None)?;
        let meter = gst::parse::bin_from_description(
            &format!("level interval={LEVEL_INTERVAL_NS} post-messages=true ! fakesink"),
            true,
        )?;
        pipeline.add_many([&capture, &meter])?;
        capture.link(&meter)?;

        let bus = pipeline.bus().expect("pipelines always have a bus");
        bus.set_sync_handler(move |_, message| {
            if let Some(db) = level_db(message) {
                on_level(db);
            } else if let gst::MessageView::Error(err) = message.view() {
                warn!("cannot listen to the microphone: {}", err.error());
            }
            gst::BusSyncReply::Drop
        });
        pipeline
            .set_state(gst::State::Playing)
            .context("cannot open the microphone")?;
        Ok(Self { pipeline })
    }
}

impl Drop for MicCheck {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(bus) = self.pipeline.bus() {
            bus.unset_sync_handler();
        }
    }
}

/// Plays a short tone on `output`, or on the default speakers. Returns as
/// soon as the tone has started.
pub fn play_test_sound(output: Option<&str>) -> Result<()> {
    let buffers = TEST_SOUND.as_millis() / 10;
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc wave=sine freq=523.25 volume=0.2 samplesperbuffer=480 \
           num-buffers={buffers} \
         ! {RAW_AUDIO} ! audioconvert ! audioresample ! {SPEAKERS} name=speakers"
    ))
    .context("cannot build the test sound")?
    .downcast::<gst::Pipeline>()
    .map_err(|_| anyhow!("the test sound is not a pipeline"))?;
    if let Some(device) = output {
        pipeline
            .by_name("speakers")
            .ok_or_else(|| anyhow!("the test sound has no speakers"))?
            .set_property(DEVICE, device);
    }
    pipeline
        .set_state(gst::State::Playing)
        .context("cannot open the speakers")?;

    // Someone has to wait for the end and close the device again.
    std::thread::spawn(move || {
        let bus = pipeline.bus().expect("pipelines always have a bus");
        let ended = [gst::MessageType::Eos, gst::MessageType::Error];
        let wait = gst::ClockTime::from_mseconds(TEST_SOUND.as_millis() as u64 + 5000);
        if let Some(message) = bus.timed_pop_filtered(wait, &ended)
            && let gst::MessageView::Error(err) = message.view()
        {
            warn!("cannot play the test sound: {}", err.error());
        }
        let _ = pipeline.set_state(gst::State::Null);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: gst::ClockTime = gst::ClockTime::from_mseconds(10);

    /// The times given to buffers that arrive at `arrivals`, in nanoseconds.
    fn stamped(arrivals: impl Iterator<Item = u64>) -> Vec<u64> {
        let mut stamps = Stamps::default();
        arrivals
            .map(|now| {
                stamps
                    .next(gst::ClockTime::from_nseconds(now), LENGTH)
                    .nseconds()
            })
            .collect()
    }

    #[test]
    fn buffers_that_arrive_unevenly_are_stamped_evenly() {
        // Every other buffer a millisecond late.
        let arrivals = (1..=1000u64).map(|i| i * 10_000_000 + (i % 2) * 1_000_000);
        let stamps = stamped(arrivals);
        for pair in stamps[100..].windows(2) {
            let step = pair[1] - pair[0];
            assert!(step.abs_diff(10_000_000) < 20_000, "a step of {step} ns");
        }
    }

    #[test]
    fn a_microphone_with_a_clock_of_its_own_is_followed() {
        // Ten minutes of buffers that each took a 10 000th longer than
        // they say, as from a microphone that runs that much slow.
        let stamps = stamped((1..=60_000u64).map(|i| i * 10_001_000));
        let began = 60_000 * 10_001_000 - 10_000_000;
        assert!(stamps[stamps.len() - 1].abs_diff(began) < 100_000);
    }

    #[test]
    fn the_count_starts_over_after_lost_sound() {
        let stamps = stamped([10, 20, 30, 230, 240].into_iter().map(|ms| ms * 1_000_000));
        assert_eq!(
            stamps,
            [0, 10_000_000, 20_000_000, 220_000_000, 230_000_000]
        );
    }
}
