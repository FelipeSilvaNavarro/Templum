//! Image blocks (docs/specs/image-blocks.md): what Ctrl+V on the canvas takes from the clipboard
//! (an image, or image files copied in a file manager), the file each one is kept in, in
//! `<data>/images/` under its bytes' hash, the block's size, its body, and the sweep at start of
//! the files no block names. The workspace's side is `Workspace::paste_images`.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardEntry, ClipboardItem, Image, ImageFormat, ObjectFit, SvgRenderer, div,
    img, px,
};
use templum_canvas::{Size, chrome};

use crate::attachments::{self, IMAGES};
use crate::theme::Ui;

/// The biggest image a block takes: a card's attachment's limit.
pub(crate) const MAX: u64 = attachments::MAX;

/// The largest image content a paste makes, in world units: a bigger image is scaled down into
/// it, keeping its shape.
pub(crate) const FIT: Size = Size::new(800.0, 600.0);

/// The smallest image block.
pub(crate) const MIN: Size = Size::new(80.0, 80.0);

/// An image block: its file in `<data>/images/`, by name and as the path drawn.
pub(crate) struct Picture {
    pub file: String,
    pub path: PathBuf,
}

/// Where the images are.
pub(crate) fn dir(data: &Path) -> PathBuf {
    data.join("images")
}

/// What the clipboard holds that pastes as an image.
pub(crate) enum Pasted {
    Image(Image),
    File(PathBuf),
}

/// The images on the clipboard: image files copied in a file manager (as files, or as the text
/// of their paths or `file://` links, one per line), else an image when no text with words
/// comes with it (that text is a terminal's or a field's). Empty when there is none.
pub(crate) fn pasted(item: &ClipboardItem) -> Vec<Pasted> {
    let mut files: Vec<PathBuf> = item
        .entries()
        .iter()
        .filter_map(|e| match e {
            ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
            _ => None,
        })
        .flatten()
        .collect();
    let text = item.text().unwrap_or_default();
    if files.is_empty() && !text.trim().is_empty() {
        let lines: Vec<Option<PathBuf>> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(file_of)
            .collect();
        if lines.iter().all(Option::is_some) {
            files = lines.into_iter().flatten().collect();
        } else {
            return Vec::new();
        }
    }
    if !files.is_empty() {
        return files
            .into_iter()
            .filter(|f| format_of(f).is_some())
            .map(Pasted::File)
            .collect();
    }
    item.entries()
        .iter()
        .find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(Pasted::Image(image.clone())),
            _ => None,
        })
        .into_iter()
        .collect()
}

/// The file a line names: an absolute path, or a `file://` link (its `%XX` decoded).
fn file_of(line: &str) -> Option<PathBuf> {
    let path = match line.strip_prefix("file://") {
        Some(rest) => PathBuf::from(unescape(rest)?),
        None => PathBuf::from(line),
    };
    path.is_absolute().then_some(path)
}

/// `%XX` escapes decoded; None when one is malformed or the result isn't UTF-8.
fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The image kind of a file, by its extension: one GPUI decodes (`attachments::IMAGES`).
fn format_of(file: &Path) -> Option<ImageFormat> {
    let ext = file.extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGES.contains(&ext.as_str()) {
        return None;
    }
    Some(match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        _ => ImageFormat::Bmp,
    })
}

/// The image `pasted` stands for: read from its file (at most `MAX`), or as it came.
pub(crate) fn read(pasted: Pasted) -> Result<Image, String> {
    let file = match pasted {
        Pasted::Image(image) => return within_max(image),
        Pasted::File(file) => file,
    };
    let format = format_of(&file).ok_or("not an image")?;
    let mut bytes = Vec::new();
    fs::File::open(&file)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("couldn't read it: {e}"))?;
    within_max(Image::from_bytes(format, bytes))
}

fn within_max(image: Image) -> Result<Image, String> {
    if image.bytes.len() as u64 > MAX {
        return Err("over 50 MB".into());
    }
    Ok(image)
}

/// The image's size in pixels, decoded (which also tells an image that can't be drawn).
pub(crate) fn natural(image: &Image, svg: SvgRenderer) -> Result<Size, String> {
    let decoded = image
        .to_image_data(svg)
        .map_err(|e| format!("couldn't read it: {e}"))?;
    let size = decoded.size(0);
    match (size.width.0, size.height.0) {
        (w, h) if w > 0 && h > 0 => Ok(Size::new(w as f32, h as f32)),
        _ => Err("it is empty".into()),
    }
}

/// The name of `image`'s file: its bytes' hash and length, so the same image pasted twice is one
/// file, and its kind.
fn name_of(image: &Image) -> String {
    format!(
        "{:016x}-{}.{}",
        image.id,
        image.bytes.len(),
        image.format.extension()
    )
}

/// Writes `image` into `<data>/images/` (through a temporary file, so a cut-short write never
/// has the name) unless it is there already; its file's name.
pub(crate) fn keep(data: &Path, image: &Image) -> Result<String, String> {
    let folder = dir(data);
    let name = name_of(image);
    let path = folder.join(&name);
    if path.is_file() {
        return Ok(name);
    }
    let kept = (|| {
        fs::create_dir_all(&folder)?;
        let part = folder.join(format!("{name}.part"));
        let mut out = fs::File::create(&part)?;
        out.write_all(&image.bytes)?;
        out.sync_all()?;
        fs::rename(&part, &path)
    })();
    kept.map(|()| name)
        .map_err(|e| format!("couldn't keep it: {e}"))
}

/// The block's size for an image of `natural` pixels: one world unit a pixel, scaled down into
/// `FIT`, with the block's chrome around it and never under `MIN`.
pub(crate) fn block_size(natural: Size) -> Size {
    let scale = (FIT.w / natural.w).min(FIT.h / natural.h).min(1.0);
    Size::new(
        (natural.w * scale + 2.0 * chrome::PAD).max(MIN.w),
        (natural.h * scale + chrome::TITLE_H + 2.0 * chrome::PAD).max(MIN.h),
    )
}

/// Deletes in `<data>/images/` every file `named` doesn't hold: an image no block shows any
/// more, a write cut short. Says how many it removed; no folder is 0. It runs once, at start,
/// when every canvas was read cleanly.
pub(crate) fn sweep(data: &Path, named: &HashSet<String>) -> io::Result<usize> {
    let entries = match fs::read_dir(dir(data)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        let keep = entry
            .file_name()
            .to_str()
            .is_some_and(|n| named.contains(n));
        // A link goes as a link, never followed; a folder nobody put there stays.
        let kind = entry.file_type()?;
        if !keep && (kind.is_file() || kind.is_symlink()) {
            fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// The block's body: the image inside its frame, whole, at its shape; a mark in its place when
/// its file is gone or can't be drawn.
pub(crate) fn body(picture: &Picture, ui: Ui, z: f32) -> AnyElement {
    let missing = move || {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(IconName::Image)
                    .size(px(24.0 * z))
                    .text_color(ui.title_dim),
            )
            .into_any_element()
    };
    img(picture.path.clone())
        .size_full()
        .object_fit(ObjectFit::Contain)
        .with_fallback(missing)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{ClipboardString, ExternalPaths};

    fn png() -> Image {
        Image::from_bytes(ImageFormat::Png, b"png".to_vec())
    }

    fn files(pasted: &[Pasted]) -> Vec<PathBuf> {
        pasted
            .iter()
            .filter_map(|p| match p {
                Pasted::File(f) => Some(f.clone()),
                Pasted::Image(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_screenshot_pastes_and_text_with_words_does_not() {
        let alone = ClipboardItem::from(png());
        assert!(matches!(pasted(&alone)[..], [Pasted::Image(_)]));
        let with_words = ClipboardItem {
            entries: vec![
                ClipboardEntry::Image(png()),
                ClipboardEntry::String(ClipboardString::new("copied words".into())),
            ],
        };
        assert!(pasted(&with_words).is_empty());
        let blank = ClipboardItem {
            entries: vec![
                ClipboardEntry::String(ClipboardString::new(" \n".into())),
                ClipboardEntry::Image(png()),
            ],
        };
        assert!(matches!(pasted(&blank)[..], [Pasted::Image(_)]));
        assert!(pasted(&ClipboardItem::new_string("ls -la".into())).is_empty());
    }

    #[test]
    fn copied_image_files_paste_and_other_files_do_not() {
        let links = "file:///home/me/Pictures/My%20shot.PNG\n/tmp/b.jpeg\n";
        assert_eq!(
            files(&pasted(&ClipboardItem::new_string(links.into()))),
            [
                PathBuf::from("/home/me/Pictures/My shot.PNG"),
                PathBuf::from("/tmp/b.jpeg")
            ]
        );
        // Only the images among them.
        let mixed = "/tmp/notes.txt\n/tmp/c.webp";
        assert_eq!(
            files(&pasted(&ClipboardItem::new_string(mixed.into()))),
            [PathBuf::from("/tmp/c.webp")]
        );
        // A path among words is text.
        let words = "see /tmp/c.png";
        assert!(pasted(&ClipboardItem::new_string(words.into())).is_empty());
        assert!(pasted(&ClipboardItem::new_string("relative/c.png".into())).is_empty());
        assert!(pasted(&ClipboardItem::new_string("file:///bad%zz.png".into())).is_empty());
        let dropped = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/tmp/d.gif"), PathBuf::from("/tmp/e.pdf")]
                    .into_iter()
                    .collect(),
            ))],
        };
        assert_eq!(files(&pasted(&dropped)), [PathBuf::from("/tmp/d.gif")]);
    }

    #[test]
    fn an_image_file_is_read_up_to_50_mb() {
        let src = tempfile::tempdir().unwrap();
        let file = src.path().join("shot.JPG");
        fs::write(&file, b"jpeg bytes").unwrap();
        let image = read(Pasted::File(file)).unwrap();
        assert_eq!(
            (image.format, &image.bytes[..]),
            (ImageFormat::Jpeg, &b"jpeg bytes"[..])
        );
        let big = src.path().join("big.png");
        fs::File::create(&big).unwrap().set_len(MAX + 1).unwrap();
        assert_eq!(read(Pasted::File(big)).unwrap_err(), "over 50 MB");
        let gone = read(Pasted::File(src.path().join("gone.png"))).unwrap_err();
        assert!(gone.starts_with("couldn't read it"), "{gone}");
    }

    #[test]
    fn an_image_is_kept_once_under_its_hash() {
        let data = tempfile::tempdir().unwrap();
        let a = keep(data.path(), &png()).unwrap();
        assert_eq!(keep(data.path(), &png()).unwrap(), a, "the same file");
        let other = Image::from_bytes(ImageFormat::Gif, b"gif".to_vec());
        let b = keep(data.path(), &other).unwrap();
        assert_ne!(a, b);
        assert!(a.ends_with("-3.png") && b.ends_with("-3.gif"), "{a} {b}");
        assert!(attachments::plain_name(&a));
        assert_eq!(fs::read(dir(data.path()).join(&a)).unwrap(), b"png");
        let left: Vec<_> = fs::read_dir(dir(data.path())).unwrap().collect();
        assert_eq!(left.len(), 2, "no temporary file stays");
    }

    #[test]
    fn a_block_fits_the_image_scaled_down_and_never_under_the_least() {
        let (ex, ey) = (2.0 * chrome::PAD, chrome::TITLE_H + 2.0 * chrome::PAD);
        assert_eq!(
            block_size(Size::new(300.0, 200.0)),
            Size::new(300.0 + ex, 200.0 + ey)
        );
        // 1600 x 600 is twice too wide: halved, its shape kept.
        assert_eq!(
            block_size(Size::new(1600.0, 600.0)),
            Size::new(800.0 + ex, 300.0 + ey)
        );
        assert_eq!(
            block_size(Size::new(800.0, 1200.0)),
            Size::new(400.0 + ex, 600.0 + ey)
        );
        assert_eq!(block_size(Size::new(4.0, 4.0)), MIN);
    }

    #[test]
    fn the_sweep_removes_the_files_no_block_names() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(sweep(data.path(), &HashSet::new()).unwrap(), 0, "no folder");
        let kept = keep(data.path(), &png()).unwrap();
        let gone = keep(
            data.path(),
            &Image::from_bytes(ImageFormat::Gif, b"g".into()),
        )
        .unwrap();
        fs::write(dir(data.path()).join("x.png.part"), b"cut").unwrap();
        let named = HashSet::from([kept.clone()]);
        assert_eq!(sweep(data.path(), &named).unwrap(), 2);
        assert!(dir(data.path()).join(&kept).exists());
        assert!(!dir(data.path()).join(&gone).exists());
    }
}
