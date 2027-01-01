//! Seeing a Mac's screens and windows and hearing what it plays, through
//! the system's ScreenCaptureKit.
//!
//! GStreamer has an element for a Mac's screen (`avfvideosrc`), but it
//! knows whole displays only, hands out every frame at the display's own
//! size for the processor to convert and scale, and records no sound.
//! ScreenCaptureKit captures windows too, scales and converts on the
//! graphics card, and records what the machine plays with what we play
//! ourselves left out. It is not part of GStreamer, so it is called from
//! here, and what it delivers is put into an `appsrc`.
//!
//! The system asks the person at the Mac, once, whether flowerchat may
//! record the screen. That covers the sound as well.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList};
use objc2_core_graphics::kCGDisplayStreamYCbCrMatrix_ITU_R_709_2;
use objc2_core_media::{CMBlockBuffer, CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString,
};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamFrameInfoContentRect, SCStreamFrameInfoContentScale,
    SCStreamFrameInfoScaleFactor, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
    SCWindow,
};
use tracing::{debug, warn};

use crate::video::ScreenSource;

/// How long the system gets to answer a question that it answers on a
/// thread of its own. It takes about 50 ms.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// How often a picture that is not changing is sent again anyway. The
/// system only delivers a frame when something has changed, and someone
/// who starts watching needs a frame to start from.
const STILL_SCREEN_REFRESH: Duration = Duration::from_millis(100);
/// How far the size of what is captured may be off from the size last
/// reported before it counts as another size. The system gives the size as
/// a fraction of the frame's, which does not divide back evenly.
const SAME_SIZE_WITHIN: u32 = 2;
/// The least time between two frames to ask the system for, to get `fps`
/// frames per second where the screen shows that many.
///
/// Asked for a frame every 60th of a second, it delivered 57.7 a second of
/// a window that changed with every one of the screen's 60 (macOS 27.2,
/// M3), evenly spaced. Asked for a tenth less time between them it
/// delivers every one, and half of them at 30. The pipeline's own limit
/// (`videorate`) still holds the rate to what was asked.
fn at_most(fps: u32) -> CMTime {
    unsafe { CMTime::new(10, fps.max(1) as i32 * 11) }
}

/// The sound as the system is asked to deliver it.
const SOUND_RATE: i32 = 48_000;
const SOUND_CHANNELS: usize = 2;

/// The format of a frame once it is in an `appsrc`.
const PICTURE_FORMAT: &str = "NV12";

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
}

/// Something of the system's that is handed from one thread to another.
///
/// ScreenCaptureKit's objects may be used from any thread: the system
/// itself hands them to us on threads of its own. The bindings do not know
/// that, so this says it.
struct Anywhere<T>(T);

unsafe impl<T> Send for Anywhere<T> {}
unsafe impl<T> Sync for Anywhere<T> {}

/// A window that could be shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// What the system knows it by (`CGWindowID`).
    pub id: u32,
    pub title: String,
    /// The name of the program it belongs to.
    pub program: String,
}

/// The windows there are to share: those on the screen first, then those
/// that are minimized or on another desktop, which can be captured all the
/// same. Our own are left out.
pub fn windows() -> Result<Vec<Window>> {
    let content = content()?;
    let ours = std::process::id() as i32;
    let mut listed = Vec::new();
    for window in unsafe { content.0.windows() } {
        let Some(choice) = (unsafe { window_choice(&window, ours) }) else {
            continue;
        };
        listed.push((!unsafe { window.isOnScreen() }, choice));
    }
    // Stable, so each half keeps the order the system gave it.
    listed.sort_by_key(|(hidden, _)| *hidden);
    Ok(listed.into_iter().map(|(_, choice)| choice).collect())
}

/// What to call a window, if it is one a person would think of as a
/// window: an ordinary one with a title, and not ours.
unsafe fn window_choice(window: &SCWindow, ours: i32) -> Option<Window> {
    unsafe {
        // Menus, the dock and what floats above the others have layers of
        // their own.
        if window.windowLayer() != 0 {
            return None;
        }
        let title = window.title()?.to_string();
        if title.trim().is_empty() {
            return None;
        }
        let program = window.owningApplication()?;
        if program.processID() == ours {
            return None;
        }
        Some(Window {
            id: window.windowID(),
            title,
            program: program.applicationName().to_string(),
        })
    }
}

/// Everything the system would let us capture right now.
fn content() -> Result<Anywhere<Retained<SCShareableContent>>> {
    let (answer, answered) = mpsc::channel();
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let outcome = match unsafe { Retained::retain(content) } {
                Some(content) => Ok(Anywhere(content)),
                None => Err(reason(error)),
            };
            let _ = answer.send(outcome);
        },
    );
    unsafe {
        // A program without windows of its own has no connection to what
        // draws the screen until it asks for something there, and the
        // question below is never answered without one.
        CGMainDisplayID();
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &handler,
        );
    }
    match answered.recv_timeout(ANSWER_WITHIN) {
        Ok(Ok(content)) => Ok(content),
        Ok(Err(reason)) => bail!("the system does not say what is on the screen: {reason}"),
        Err(_) => bail!("the system did not say what is on the screen"),
    }
}

/// What the system says went wrong.
fn reason(error: *mut NSError) -> String {
    match unsafe { error.as_ref() } {
        Some(error) => error.localizedDescription().to_string(),
        None => "no reason given".to_owned(),
    }
}

/// What the system is to capture for `source`, and a first idea of its
/// size in pixels. The frames say what it really is: see [`Framing`].
fn filter(source: ScreenSource) -> Result<(Retained<SCContentFilter>, (u32, u32))> {
    let content = content()?.0;
    let displays = unsafe { content.displays() };
    let display = |wanted: u32| -> Result<Retained<SCDisplay>> {
        displays
            .iter()
            .find(|display| unsafe { display.displayID() } == wanted)
            .ok_or_else(|| anyhow!("the screen is no longer there"))
    };
    let whole = |display: Retained<SCDisplay>| unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::new(),
        )
    };
    let filter = match source {
        ScreenSource::MainDisplay => whole(display(unsafe { CGMainDisplayID() })?),
        ScreenSource::Display(id) => whole(display(id)?),
        ScreenSource::DisplayNumber(number) => whole(
            displays
                .iter()
                .nth(number as usize)
                .ok_or_else(|| anyhow!("there is no screen number {number}"))?,
        ),
        ScreenSource::Window(id) => {
            let window = unsafe { content.windows() }
                .iter()
                .find(|window| unsafe { window.windowID() } == id)
                .ok_or_else(|| anyhow!("the window is no longer there"))?;
            unsafe {
                SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
            }
        }
    };
    let (area, scale) = unsafe { (filter.contentRect(), f64::from(filter.pointPixelScale())) };
    let pixels = |points: f64| (points * scale).round().max(2.0) as u32;
    Ok((filter, (pixels(area.size.width), pixels(area.size.height))))
}

/// What a running capture hands to us, on a thread of the system's.
struct Handlers {
    sample: Box<dyn Fn(&CMSampleBuffer) + Send + Sync>,
    /// The capture has ended without being told to, for the reason given.
    stopped: Box<dyn Fn(String) + Send + Sync>,
}

define_class!(
    // SAFETY: `NSObject` asks nothing of its subclasses, and this one has
    // no `Drop` of its own.
    #[unsafe(super(NSObject))]
    #[name = "FlowerchatCaptureOutput"]
    #[ivars = Handlers]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _stream: &SCStream, sample: &CMSampleBuffer, _kind: SCStreamOutputType) {
            (self.ivars().sample)(sample);
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            (self.ivars().stopped)(error.localizedDescription().to_string());
        }
    }
);

impl Output {
    fn new(handlers: Handlers) -> Retained<Self> {
        let this = Self::alloc().set_ivars(handlers);
        unsafe { msg_send![super(this), init] }
    }
}

/// A capture that runs for as long as this lives.
struct Stream {
    stream: Anywhere<Retained<SCStream>>,
    _output: Anywhere<Retained<Output>>,
    /// Where the system calls the handlers, one call at a time.
    _queue: DispatchRetained<DispatchQueue>,
}

impl Stream {
    /// Starts capturing what `filter` names, the way `configuration` says,
    /// and waits until the system has said that it runs. `kind` is what
    /// the handler gets: pictures or sound.
    fn start(
        filter: &SCContentFilter,
        configuration: &SCStreamConfiguration,
        kind: SCStreamOutputType,
        handlers: Handlers,
    ) -> Result<Self> {
        let output = Output::new(handlers);
        let queue = DispatchQueue::new("flowerchat.capture", None);
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                filter,
                configuration,
                Some(ProtocolObject::from_ref(&*output)),
            )
        };
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                kind,
                Some(&queue),
            )
        }
        .map_err(|error| anyhow!("{}", error.localizedDescription()))?;

        let (answer, answered) = mpsc::channel();
        let handler = RcBlock::new(move |error: *mut NSError| {
            let _ = answer.send(if error.is_null() {
                Ok(())
            } else {
                Err(reason(error))
            });
        });
        unsafe { stream.startCaptureWithCompletionHandler(Some(&handler)) };
        match answered.recv_timeout(ANSWER_WITHIN) {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => bail!("{reason}"),
            Err(_) => bail!("the system did not start capturing"),
        }
        Ok(Self {
            stream: Anywhere(stream),
            _output: Anywhere(output),
            _queue: queue,
        })
    }

    /// Makes the running capture follow `configuration` from here on.
    fn update(&self, configuration: &SCStreamConfiguration) {
        let handler = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                warn!("the screen capture keeps its settings: {}", reason(error));
            }
        });
        unsafe {
            self.stream
                .0
                .updateConfiguration_completionHandler(configuration, Some(&handler))
        };
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Nobody waits for it: what still arrives meanwhile goes into an
        // `appsrc` that no longer takes anything.
        unsafe { self.stream.0.stopCaptureWithCompletionHandler(None) };
    }
}

// --- Pictures ---------------------------------------------------------------

/// A screen or a window on its way into an `appsrc`, as frames of the size
/// asked for.
pub(crate) struct ScreenCapture {
    filter: Anywhere<Retained<SCContentFilter>>,
    configuration: Anywhere<Retained<SCStreamConfiguration>>,
    /// The size and rate asked for, and the capture once it runs.
    running: Mutex<Running>,
    frames: Arc<Frames>,
    refresh: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Running {
    format: Option<(u32, u32, u32)>,
    stream: Option<Stream>,
}

/// What is told the size of what is captured.
type Resized = Box<dyn Fn((u32, u32)) + Send + Sync>;

/// What the handler of frames works with.
struct Frames {
    into: gst_app::AppSrc,
    state: Mutex<FrameState>,
    /// Told the size of what is captured, when a frame shows it to be
    /// another than was thought.
    resized: Mutex<Option<Resized>>,
    over: AtomicBool,
}

struct FrameState {
    /// The size of what is captured, in its own pixels.
    source: (u32, u32),
    /// The size of the frames the `appsrc` has been told to expect.
    announced: Option<(u32, u32)>,
    /// The last frame, and when it went out.
    last: Option<(gst::Buffer, Instant)>,
}

impl ScreenCapture {
    /// Finds `source` and prepares to capture it into `into`. Nothing is
    /// captured until [`Self::start`].
    pub fn open(source: ScreenSource, into: &gst_app::AppSrc) -> Result<Self> {
        let (filter, size) = filter(source)?;
        let configuration = unsafe {
            let configuration = SCStreamConfiguration::new();
            configuration.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            configuration.setColorMatrix(kCGDisplayStreamYCbCrMatrix_ITU_R_709_2);
            // The pointer is drawn into the picture, so that viewers can
            // see what is being pointed at.
            configuration.setShowsCursor(true);
            // A window comes with its shadow otherwise, in a frame that
            // much larger than the window.
            configuration.setIgnoreShadowsSingleWindow(true);
            configuration
        };
        let frames = Arc::new(Frames {
            into: into.clone(),
            state: Mutex::new(FrameState {
                source: size,
                announced: None,
                last: None,
            }),
            resized: Mutex::new(None),
            over: AtomicBool::new(false),
        });
        Ok(Self {
            filter: Anywhere(filter),
            configuration: Anywhere(configuration),
            running: Mutex::new(Running::default()),
            frames,
            refresh: None,
        })
    }

    /// The size of what is captured, in its own pixels, as far as is known.
    pub fn source(&self) -> (u32, u32) {
        self.frames.state.lock().unwrap().source
    }

    /// Asks for frames of this size, at most `fps` of them per second. The
    /// system scales to it, on the graphics card.
    pub fn set_format(&self, width: u32, height: u32, fps: u32) {
        let mut running = self.running.lock().unwrap();
        let format = (width, height, fps.max(1));
        if running.format == Some(format) {
            return;
        }
        running.format = Some(format);
        let configuration = &self.configuration.0;
        unsafe {
            configuration.setWidth(width as usize);
            configuration.setHeight(height as usize);
            configuration.setMinimumFrameInterval(at_most(format.2));
        }
        if let Some(stream) = &running.stream {
            stream.update(configuration);
        }
    }

    /// Starts capturing, in the format last asked for. `resized` is told
    /// the size of what is captured whenever a frame shows it to be
    /// another than [`Self::source`] said, on a thread of the system's;
    /// `ended` is told why if the system stops the capture.
    pub fn start(
        &mut self,
        resized: impl Fn((u32, u32)) + Send + Sync + 'static,
        ended: impl Fn(String) + Send + Sync + 'static,
    ) -> Result<()> {
        *self.frames.resized.lock().unwrap() = Some(Box::new(resized));
        let frames = self.frames.clone();
        let handlers = Handlers {
            sample: Box::new(move |sample| frames.take(sample)),
            stopped: Box::new(ended),
        };
        let mut running = self.running.lock().unwrap();
        running.stream = Some(
            Stream::start(
                &self.filter.0,
                &self.configuration.0,
                SCStreamOutputType::Screen,
                handlers,
            )
            .map_err(|err| anyhow!("the system refuses to capture the screen: {err}"))?,
        );
        drop(running);
        let frames = self.frames.clone();
        self.refresh = std::thread::Builder::new()
            .name("still-screen".into())
            .spawn(move || frames.keep_fresh())
            .ok();
        Ok(())
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.frames.over.store(true, Ordering::Relaxed);
        self.frames.resized.lock().unwrap().take();
        self.running.lock().unwrap().stream.take();
        if let Some(refresh) = self.refresh.take() {
            refresh.thread().unpark();
            let _ = refresh.join();
        }
    }
}

/// Where in a frame the captured screen or window is, and how large that
/// is in its own pixels.
///
/// The system fits what it captures into a frame of the size asked for,
/// and does not stretch it: a frame of another shape has the picture at
/// its left or in its middle and nothing in the rest. A window that is
/// resized keeps arriving in frames of the old size until another is asked
/// for. So each frame says where its picture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Framing {
    /// The part of the frame with the picture in it, in pixels: left, top,
    /// width, height. All even, as the format has one colour sample for
    /// every two pixels each way.
    part: (usize, usize, usize, usize),
    /// The size of what was captured, before the system scaled it.
    source: (u32, u32),
}

impl Framing {
    /// `content` is where the system says the picture is, in points of
    /// which `density` pixels make one; `scale` is how many pixels of the
    /// frame one pixel of the source has become.
    fn new(content: (f64, f64, f64, f64), density: f64, scale: f64, frame: (usize, usize)) -> Self {
        let (frame_width, frame_height) = (frame.0 & !1, frame.1 & !1);
        let even = |pixels: f64, most: usize| ((pixels.max(0.0).round() as usize) & !1).min(most);
        let left = even(content.0 * density, frame_width.saturating_sub(2));
        let top = even(content.1 * density, frame_height.saturating_sub(2));
        // A frame of the size that was asked for holds the picture but for
        // a pixel's worth of rounding. It is then taken whole, so that
        // nothing after it has to scale it again.
        let side = |pixels: f64, start: usize, most: usize| {
            let room = most - start;
            let wanted = (pixels.round() as usize).clamp(2, room);
            if room - wanted <= SAME_SIZE_WITHIN as usize {
                room
            } else {
                wanted & !1
            }
        };
        let width = side(content.2 * density, left, frame_width);
        let height = side(content.3 * density, top, frame_height);
        let source = |pixels: f64| (pixels * density / scale).round().max(2.0) as u32;
        Self {
            part: (left, top, width, height),
            source: (source(content.2), source(content.3)),
        }
    }

    /// What the system says about `sample`, if it is a frame with a
    /// picture in it: one that says nothing has changed has none.
    fn of(sample: &CMSampleBuffer, frame: (usize, usize)) -> Option<Self> {
        let attachments = unsafe { sample.sample_attachments_array(false) }?;
        // SAFETY: the array holds one dictionary per frame, and Foundation
        // knows both by other names.
        let attachments: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*(&raw const *attachments).cast() };
        let about = attachments.firstObject()?;
        let number = |key: &NSString| -> Option<f64> {
            Some(
                about
                    .objectForKey(key)?
                    .downcast::<NSNumber>()
                    .ok()?
                    .as_f64(),
            )
        };
        let status = number(unsafe { SCStreamFrameInfoStatus })?;
        if status as isize != SCFrameStatus::Complete.0 {
            return None;
        }
        let area = about
            .objectForKey(unsafe { SCStreamFrameInfoContentRect })?
            .downcast::<NSDictionary>()
            .ok()?;
        let side = |name: &str| -> Option<f64> {
            let value = area.objectForKey(&*NSString::from_str(name))?;
            Some(value.downcast::<NSNumber>().ok()?.as_f64())
        };
        let content = (side("X")?, side("Y")?, side("Width")?, side("Height")?);
        let density = number(unsafe { SCStreamFrameInfoScaleFactor })?;
        let scale = number(unsafe { SCStreamFrameInfoContentScale })?;
        if density <= 0.0 || scale <= 0.0 || content.2 < 1.0 || content.3 < 1.0 {
            return None;
        }
        Some(Self::new(content, density, scale, frame))
    }
}

impl Frames {
    /// Puts a frame from the system into the `appsrc`.
    fn take(&self, sample: &CMSampleBuffer) {
        if self.over.load(Ordering::Relaxed) {
            return;
        }
        // Before the pipeline runs there is no time to give a frame.
        let Some(captured) = self.into.current_running_time() else {
            return;
        };
        let Some(image) = (unsafe { sample.image_buffer() }) else {
            return;
        };
        let frame = (
            CVPixelBufferGetWidth(&image),
            CVPixelBufferGetHeight(&image),
        );
        let Some(framing) = Framing::of(sample, frame) else {
            return;
        };
        let Some(mut buffer) = copied(&image, framing.part) else {
            return;
        };
        buffer
            .get_mut()
            .expect("a new buffer is ours alone")
            .set_pts(captured);

        let (_, _, width, height) = framing.part;
        let size = (width as u32, height as u32);
        let mut state = self.state.lock().unwrap();
        if state.announced != Some(size) {
            state.announced = Some(size);
            self.into.set_caps(Some(&picture_caps(size)));
        }
        let near = |a: u32, b: u32| a.abs_diff(b) <= SAME_SIZE_WITHIN;
        let resized =
            !(near(state.source.0, framing.source.0) && near(state.source.1, framing.source.1));
        if resized {
            debug!(from = ?state.source, to = ?framing.source, "what is captured has another size");
            state.source = framing.source;
        }
        state.last = Some((buffer.clone(), Instant::now()));
        drop(state);
        let _ = self.into.push_buffer(buffer);
        if resized && let Some(resized) = &*self.resized.lock().unwrap() {
            resized(framing.source);
        }
    }

    /// Sends the last frame again whenever none has gone out for a while,
    /// until the capture is over.
    fn keep_fresh(&self) {
        while !self.over.load(Ordering::Relaxed) {
            std::thread::park_timeout(STILL_SCREEN_REFRESH / 4);
            let mut state = self.state.lock().unwrap();
            let Some((frame, sent)) = &mut state.last else {
                continue;
            };
            if sent.elapsed() < STILL_SCREEN_REFRESH {
                continue;
            }
            let Some(now) = self.into.current_running_time() else {
                continue;
            };
            // The picture is shared between the two, the time is not.
            let mut again = frame.copy();
            again.make_mut().set_pts(now);
            *sent = Instant::now();
            drop(state);
            let _ = self.into.push_buffer(again);
        }
    }
}

/// The caps of frames of this size, as [`copied`] lays them out.
fn picture_caps(size: (u32, u32)) -> gst::Caps {
    gst::Caps::builder("video/x-raw")
        .field("format", PICTURE_FORMAT)
        .field("width", size.0 as i32)
        .field("height", size.1 as i32)
        // The system delivers a frame when the picture has changed.
        .field("framerate", gst::Fraction::new(0, 1))
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .field("colorimetry", "bt709")
        .build()
}

/// A copy of `part` of the system's frame (left, top, width, height, all
/// even), laid out the way GStreamer expects the format without being
/// told: both planes with rows a multiple of four bytes long.
///
/// The frame itself goes back to the system at once. It has only a few to
/// hand out, and stops delivering when they are all held on to. On an M3
/// the copy takes 1 ms for a frame of 2940x1912 that the system did not
/// scale, and 3.6 ms on average for one it scaled to 1660x1080: looking
/// into a frame waits for the graphics card to be done with it.
fn copied(image: &CVPixelBuffer, part: (usize, usize, usize, usize)) -> Option<gst::Buffer> {
    let (left, top, width, height) = part;
    let row = width.next_multiple_of(4);
    let mut buffer = gst::Buffer::with_size(row * height * 3 / 2).ok()?;
    let read_only = CVPixelBufferLockFlags::ReadOnly;
    if unsafe { CVPixelBufferLockBaseAddress(image, read_only) } != 0 {
        return None;
    }
    let complete = (|| {
        if CVPixelBufferGetPlaneCount(image) != 2 {
            return None;
        }
        let mut map = buffer.get_mut()?.map_writable().ok()?;
        let (brightness, colour) = map.as_mut_slice().split_at_mut(row * height);
        // The colour plane has half the rows, each as long as a row of the
        // brightness plane: two bytes for every two pixels.
        for (plane, into, first, rows) in [
            (0, brightness, top, height),
            (1, colour, top / 2, height / 2),
        ] {
            let from = CVPixelBufferGetBaseAddressOfPlane(image, plane).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane);
            if from.is_null() || stride < left + width {
                return None;
            }
            for (line, into) in into.chunks_exact_mut(row).take(rows).enumerate() {
                // SAFETY: `part` lies within the frame, so the plane has
                // the row, and the row the bytes.
                let from = unsafe {
                    std::slice::from_raw_parts(from.add((first + line) * stride + left), width)
                };
                into[..width].copy_from_slice(from);
            }
        }
        Some(())
    })();
    unsafe { CVPixelBufferUnlockBaseAddress(image, read_only) };
    complete.map(|()| buffer)
}

// --- Sound ------------------------------------------------------------------

/// The caps of the sound that [`SoundCapture`] puts into its `appsrc`.
pub(crate) fn sound_caps() -> String {
    format!(
        "audio/x-raw,format=F32LE,layout=interleaved,rate={SOUND_RATE},channels={SOUND_CHANNELS}"
    )
}

/// What the machine plays, on its way into an `appsrc`, with what this
/// process plays left out.
pub(crate) struct SoundCapture {
    _stream: Stream,
}

impl SoundCapture {
    pub fn start(into: &gst_app::AppSrc) -> Result<Self> {
        // The system records sound along with a screen and not without
        // one, so it gets a screen to capture, as small and as seldom as
        // it will.
        let (filter, _) = filter(ScreenSource::MainDisplay)?;
        let configuration = unsafe {
            let configuration = SCStreamConfiguration::new();
            configuration.setCapturesAudio(true);
            configuration.setExcludesCurrentProcessAudio(true);
            configuration.setSampleRate(SOUND_RATE as isize);
            configuration.setChannelCount(SOUND_CHANNELS as isize);
            configuration.setWidth(2);
            configuration.setHeight(2);
            configuration.setMinimumFrameInterval(CMTime::new(1, 1));
            configuration
        };
        let into = into.clone();
        let handlers = Handlers {
            sample: Box::new(move |sample| {
                if let Some(buffer) = interleaved(sample) {
                    let _ = into.push_buffer(buffer);
                }
            }),
            stopped: Box::new(|reason| warn!("the stream's sound has stopped: {reason}")),
        };
        let stream = Stream::start(&filter, &configuration, SCStreamOutputType::Audio, handlers)
            .map_err(|err| anyhow!("the system refuses to record what plays: {err}"))?;
        Ok(Self { _stream: stream })
    }
}

/// The sound in `sample` with the channels taking turns, sample by sample.
/// The system delivers one channel after the other.
fn interleaved(sample: &CMSampleBuffer) -> Option<gst::Buffer> {
    /// Room for as many channels as are asked for.
    #[repr(C)]
    struct Channels {
        count: u32,
        each: [AudioBuffer; SOUND_CHANNELS],
    }
    let mut channels = Channels {
        count: 0,
        each: [AudioBuffer {
            mNumberChannels: 0,
            mDataByteSize: 0,
            mData: std::ptr::null_mut(),
        }; SOUND_CHANNELS],
    };
    // The memory the channels point into, which is ours to let go of.
    let mut memory: *mut CMBlockBuffer = std::ptr::null_mut();
    let failed = unsafe {
        sample.audio_buffer_list_with_retained_block_buffer(
            std::ptr::null_mut(),
            (&raw mut channels).cast::<AudioBufferList>(),
            size_of::<Channels>(),
            None,
            None,
            0,
            &raw mut memory,
        )
    };
    if failed != 0 {
        return None;
    }
    // SAFETY: the call above succeeded, so it has given us this to release.
    let _memory = NonNull::new(memory)
        .map(|memory| unsafe { objc2_core_foundation::CFRetained::from_raw(memory) })?;
    const SAMPLE: usize = size_of::<f32>();
    let filled = &channels.each[..(channels.count as usize).min(SOUND_CHANNELS)];
    let bytes = |channel: &AudioBuffer| -> &[u8] {
        if channel.mData.is_null() {
            return &[];
        }
        // SAFETY: the system says how many bytes there are at the address.
        unsafe {
            std::slice::from_raw_parts(
                channel.mData.cast::<u8>().cast_const(),
                channel.mDataByteSize as usize,
            )
        }
    };
    match filled {
        // Taking turns already.
        [both] if both.mNumberChannels as usize == SOUND_CHANNELS => {
            Some(gst::Buffer::from_slice(bytes(both).to_vec()))
        }
        [left, right] => {
            let (left, right) = (bytes(left), bytes(right));
            let mut turns = Vec::with_capacity(left.len() + right.len());
            let (left, right) = (left.as_chunks::<SAMPLE>().0, right.as_chunks::<SAMPLE>().0);
            for (left, right) in left.iter().zip(right) {
                turns.extend_from_slice(left);
                turns.extend_from_slice(right);
            }
            Some(gst::Buffer::from_slice(turns))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Framing;

    /// The figures are what an M3 MacBook Air's screen of 2940x1912 pixels
    /// (1470x956 points) and a Safari window on it gave.
    #[test]
    fn a_frame_of_the_size_asked_for_is_taken_whole() {
        // The window, asked for at 1468x1012: the system made it 1011.6
        // pixels tall.
        let framing = Framing::new(
            (0.0, 0.0, 734.0000063180923, 505.8108887076378),
            2.0,
            0.4993197321891785,
            (1468, 1012),
        );
        assert_eq!(framing.part, (0, 0, 1468, 1012));
        assert_eq!(framing.source, (2940, 2026));
    }

    #[test]
    fn a_frame_of_another_shape_is_cut_to_the_picture() {
        // The screen in a frame of 1280x720: in the middle, with nothing
        // to its left and right.
        let framing = Framing::new(
            (43.22175732217573, 0.0, 553.5564853556484, 360.0),
            2.0,
            0.3765690326690674,
            (1280, 720),
        );
        assert_eq!(framing.part, (86, 0, 1106, 720));
        assert_eq!(framing.source, (2940, 1912));
        // The window in a square frame: at the top, with nothing below.
        let framing = Framing::new(
            (0.0, 0.0, 499.9999952316284, 344.55781984329224),
            2.0,
            0.3401360511779785,
            (1000, 1000),
        );
        assert_eq!(framing.part, (0, 0, 1000, 688));
        assert_eq!(framing.source, (2940, 2026));
    }
}
