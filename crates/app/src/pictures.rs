//! The pictures in the chat, made small enough to draw: those in files
//! that were shared, and those that messages link to.
//!
//! A picture is somebody else's, so it is read with a limit on how much
//! memory it may ask for, and off the thread that draws: a large one takes
//! a while. One that a message links to is fetched from wherever the
//! message says, which tells that place that someone here read the
//! message; no more than a picture's worth is taken from it, and not for
//! long.

use std::collections::HashMap;
use std::io::{BufRead, Cursor, Seek};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use egui::{ColorImage, TextureHandle, TextureOptions};

/// The largest a picture is kept at, in pixels. It is drawn smaller than
/// this, and this leaves it sharp on a display with small pixels.
const LARGEST: (u32, u32) = (1280, 960);
/// The most memory reading one picture may take.
const MEMORY_AT_MOST: u64 = 512 * 1024 * 1024;
/// The most that is taken from an address a message links to.
const FETCHED_AT_MOST: u64 = 25 * 1024 * 1024;
/// How long fetching a linked picture may take, all in all.
const FETCHED_WITHIN: Duration = Duration::from_secs(20);
/// How many linked pictures are kept. Past this, no more are fetched: a
/// room that has shown this many has shown enough to fill the memory.
const LINKED_AT_MOST: usize = 200;

/// How far a picture has come.
pub enum Thumb {
    /// Being read.
    Reading,
    Ready(TextureHandle),
    /// There is no picture there that can be read.
    Unreadable,
}

/// Where a picture is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    File(PathBuf),
    /// A web address.
    Linked(String),
}

/// The pictures of the chat, by where they are.
pub struct Thumbs {
    thumbs: HashMap<Source, Thumb>,
    read: Sender<(Source, Option<ColorImage>)>,
    /// Behind a lock only so that the whole can be shared between threads.
    arrived: Mutex<Receiver<(Source, Option<ColorImage>)>>,
}

impl Default for Thumbs {
    fn default() -> Self {
        let (read, arrived) = channel();
        Self {
            thumbs: HashMap::new(),
            read,
            arrived: Mutex::new(arrived),
        }
    }
}

impl Thumbs {
    /// The picture in the file at `path`, if it has been asked for.
    pub fn get(&self, path: &Path) -> Option<&Thumb> {
        self.thumbs.get(&Source::File(path.to_owned()))
    }

    /// The picture at the web address `url`, if it has been asked for.
    pub fn linked(&self, url: &str) -> Option<&Thumb> {
        self.thumbs.get(&Source::Linked(url.to_owned()))
    }

    /// Starts reading the picture at `path`, unless that was done before.
    /// The window is drawn again when it is ready.
    pub fn want(&mut self, path: &Path, ctx: &egui::Context) {
        self.read_from(Source::File(path.to_owned()), ctx);
    }

    /// Starts fetching the picture at the web address `url`, unless that
    /// was done before. The window is drawn again when it is here.
    pub fn want_linked(&mut self, url: &str, ctx: &egui::Context) {
        let linked = |source: &Source| matches!(source, Source::Linked(_));
        if self.thumbs.keys().filter(|source| linked(source)).count() < LINKED_AT_MOST {
            self.read_from(Source::Linked(url.to_owned()), ctx);
        }
    }

    fn read_from(&mut self, source: Source, ctx: &egui::Context) {
        if self.thumbs.contains_key(&source) {
            return;
        }
        self.thumbs.insert(source.clone(), Thumb::Reading);
        let (read, ctx, from) = (self.read.clone(), ctx.clone(), source.clone());
        let spawned = std::thread::Builder::new()
            .name("picture".into())
            .spawn(move || {
                let image = match &from {
                    Source::File(path) => from_file(path),
                    Source::Linked(url) => fetched(url),
                }
                .inspect_err(|err| tracing::debug!("cannot show {from:?}: {err:#}"))
                .ok();
                let _ = read.send((from, image));
                ctx.request_repaint();
            });
        if spawned.is_err() {
            self.thumbs.insert(source, Thumb::Unreadable);
        }
    }

    /// Takes in the pictures that have been read since the last time.
    pub fn collect(&mut self, ctx: &egui::Context) {
        let arrived: Vec<_> = self.arrived.lock().unwrap().try_iter().collect();
        for (source, image) in arrived {
            let thumb = match image {
                Some(image) => {
                    let name = match &source {
                        Source::File(path) => path.to_string_lossy().into_owned(),
                        Source::Linked(url) => url.clone(),
                    };
                    Thumb::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR))
                }
                None => Thumb::Unreadable,
            };
            self.thumbs.insert(source, thumb);
        }
    }

    /// Puts in a picture that is drawn already, as the tests have them.
    pub fn insert(&mut self, path: impl Into<PathBuf>, picture: TextureHandle) {
        self.thumbs
            .insert(Source::File(path.into()), Thumb::Ready(picture));
    }

    /// Puts in a linked picture that is drawn already, or with `None` one
    /// that is still on its way, as the tests have them.
    pub fn insert_linked(&mut self, url: &str, picture: Option<TextureHandle>) {
        let thumb = picture.map_or(Thumb::Reading, Thumb::Ready);
        self.thumbs.insert(Source::Linked(url.to_owned()), thumb);
    }
}

/// Reads the picture in the file at `path`.
fn from_file(path: &Path) -> anyhow::Result<ColorImage> {
    small(image::ImageReader::open(path)?)
}

/// Fetches the picture at the web address `url`: over HTTP or HTTPS only,
/// within a time, and no more of it than a picture's worth.
fn fetched(url: &str) -> anyhow::Result<ColorImage> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(FETCHED_WITHIN))
        .max_redirects(5)
        .https_only(false)
        .tls_config(tls)
        .build();
    let mut reply = ureq::Agent::new_with_config(config).get(url).call()?;
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(FETCHED_AT_MOST)
        .read_to_vec()?;
    small(image::ImageReader::new(Cursor::new(bytes)))
}

/// Reads a picture and makes it no larger than [`LARGEST`]. What kind of
/// picture it is goes by what is in it, not by what it is called.
fn small<R: BufRead + Seek>(reader: image::ImageReader<R>) -> anyhow::Result<ColorImage> {
    let mut reader = reader.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MEMORY_AT_MOST);
    reader.limits(limits);
    let picture = reader.decode()?;
    let (width, height) = LARGEST;
    let picture = if picture.width() > width || picture.height() > height {
        picture.thumbnail(width, height)
    } else {
        picture
    };
    let pixels = picture.to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, pixels.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("flowerchat-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_large_picture_is_made_small_and_keeps_its_shape() {
        let path = folder().join("wide.png");
        image::RgbImage::from_pixel(4000, 1000, image::Rgb([200, 30, 30]))
            .save(&path)
            .unwrap();
        let picture = from_file(&path).unwrap();
        assert_eq!(picture.size, [1280, 320]);
        assert_eq!(picture.pixels[0], egui::Color32::from_rgb(200, 30, 30));
    }

    #[test]
    fn a_small_picture_is_left_as_it_is() {
        let path = folder().join("small.png");
        image::RgbaImage::from_pixel(40, 30, image::Rgba([0, 0, 0, 0]))
            .save(&path)
            .unwrap();
        assert_eq!(from_file(&path).unwrap().size, [40, 30]);
    }

    #[test]
    fn what_is_no_picture_is_said_to_be_none() {
        let path = folder().join("not really.png");
        std::fs::write(&path, b"MZ this is a program, whatever its name says").unwrap();
        assert!(from_file(&path).is_err());
        assert!(from_file(&folder().join("missing.png")).is_err());
    }

    /// Answers every request on a port of this machine with `body`, and
    /// returns the address to ask at.
    fn serve(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut asked = [0; 2048];
                let _ = stream.read(&mut asked);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        address
    }

    #[test]
    fn a_linked_picture_is_fetched_and_what_is_none_is_not_shown() {
        let mut png = Vec::new();
        image::RgbImage::from_pixel(64, 48, image::Rgb([10, 200, 90]))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let picture = fetched(&format!("{}/a.png", serve(png))).unwrap();
        assert_eq!(picture.size, [64, 48]);
        assert_eq!(picture.pixels[0], egui::Color32::from_rgb(10, 200, 90));

        let page = b"<html>not a picture, whatever the address ends in</html>".to_vec();
        assert!(fetched(&format!("{}/b.png", serve(page))).is_err());
        assert!(fetched("http://127.0.0.1:1/nobody-listens.png").is_err());
        assert!(fetched("file:///C:/Windows/win.ini").is_err());
    }
}
