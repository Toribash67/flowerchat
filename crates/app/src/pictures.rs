//! The pictures in the chat, read from their files and made small enough
//! to draw.
//!
//! A picture is somebody else's file, so it is read with a limit on how
//! much memory it may ask for, and off the thread that draws: a large one
//! takes a while.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, TextureHandle, TextureOptions};

/// The largest a picture is kept at, in pixels. It is drawn smaller than
/// this, and this leaves it sharp on a display with small pixels.
const LARGEST: (u32, u32) = (1280, 960);
/// The most memory reading one picture may take.
const MEMORY_AT_MOST: u64 = 512 * 1024 * 1024;

/// How far a picture has come.
pub enum Thumb {
    /// Being read.
    Reading,
    Ready(TextureHandle),
    /// The file is no picture that can be read.
    Unreadable,
}

/// The pictures of the chat, by the path of their files.
pub struct Thumbs {
    thumbs: HashMap<PathBuf, Thumb>,
    read: Sender<(PathBuf, Option<ColorImage>)>,
    /// Behind a lock only so that the whole can be shared between threads.
    arrived: Mutex<Receiver<(PathBuf, Option<ColorImage>)>>,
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
    pub fn get(&self, path: &Path) -> Option<&Thumb> {
        self.thumbs.get(path)
    }

    /// Starts reading the picture at `path`, unless that was done before.
    /// The window is drawn again when it is ready.
    pub fn want(&mut self, path: &Path, ctx: &egui::Context) {
        if self.thumbs.contains_key(path) {
            return;
        }
        self.thumbs.insert(path.to_owned(), Thumb::Reading);
        let (read, ctx, from) = (self.read.clone(), ctx.clone(), path.to_owned());
        let spawned = std::thread::Builder::new()
            .name("picture".into())
            .spawn(move || {
                let image = small(&from)
                    .inspect_err(|err| tracing::debug!("cannot show {}: {err}", from.display()))
                    .ok();
                let _ = read.send((from, image));
                ctx.request_repaint();
            });
        if spawned.is_err() {
            self.thumbs.insert(path.to_owned(), Thumb::Unreadable);
        }
    }

    /// Takes in the pictures that have been read since the last time.
    pub fn collect(&mut self, ctx: &egui::Context) {
        let arrived: Vec<_> = self.arrived.lock().unwrap().try_iter().collect();
        for (path, image) in arrived {
            let thumb = match image {
                Some(image) => {
                    let name = path.to_string_lossy();
                    Thumb::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR))
                }
                None => Thumb::Unreadable,
            };
            self.thumbs.insert(path, thumb);
        }
    }

    /// Puts in a picture that is drawn already, as the tests have them.
    pub fn insert(&mut self, path: impl Into<PathBuf>, picture: TextureHandle) {
        self.thumbs.insert(path.into(), Thumb::Ready(picture));
    }
}

/// Reads the picture at `path` and makes it no larger than [`LARGEST`].
fn small(path: &Path) -> image::ImageResult<ColorImage> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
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
        let picture = small(&path).unwrap();
        assert_eq!(picture.size, [1280, 320]);
        assert_eq!(picture.pixels[0], egui::Color32::from_rgb(200, 30, 30));
    }

    #[test]
    fn a_small_picture_is_left_as_it_is() {
        let path = folder().join("small.png");
        image::RgbaImage::from_pixel(40, 30, image::Rgba([0, 0, 0, 0]))
            .save(&path)
            .unwrap();
        assert_eq!(small(&path).unwrap().size, [40, 30]);
    }

    #[test]
    fn what_is_no_picture_is_said_to_be_none() {
        let path = folder().join("not really.png");
        std::fs::write(&path, b"MZ this is a program, whatever its name says").unwrap();
        assert!(small(&path).is_err());
        assert!(small(&folder().join("missing.png")).is_err());
    }
}
