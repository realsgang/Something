//! The icons in front of file and folder names: Windows' own, as Explorer shows them, or simple
//! one-colour ones by kind of file.

use eframe::egui::{self, Align2, Color32, FontId, Rect};
#[cfg(windows)]
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::{Mutex, Weak, mpsc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconStyle {
    /// The icons of the operating system. Only on Windows; elsewhere the simple ones are shown.
    System,
    Simple,
}

impl IconStyle {
    pub fn from_key(key: &str) -> Self {
        if key == "simple" { Self::Simple } else { Self::System }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Simple => "simple",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Folder,
    Document,
    Picture,
    Video,
    Music,
    Archive,
    Program,
    Other,
}

impl Kind {
    fn of(name: &str, is_dir: bool) -> Self {
        if is_dir {
            return Self::Folder;
        }
        match extension(name).as_str() {
            "txt" | "md" | "rtf" | "log" | "pdf" | "hwp" | "hwpx" | "hwt" | "doc" | "docx" | "docm" | "dot" | "dotx" | "odt"
            | "xls" | "xlsx" | "xlsm" | "xlsb" | "csv" | "ods" | "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp" | "epub" | "xps" => {
                Self::Document
            }
            "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "svg" | "ico"
            | "psd" | "ai" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" => Self::Picture,
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "m2ts" | "mts" | "3gp" | "vob" => {
                Self::Video
            }
            "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" | "aiff" | "ape" | "mid" | "midi" => Self::Music,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "alz" | "egg" | "cab" | "iso" => Self::Archive,
            "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "com" | "ps1" | "scr" | "lnk" => Self::Program,
            _ => Self::Other,
        }
    }

    /// All of them are in the fonts bundled with egui.
    fn glyph(self) -> &'static str {
        match self {
            Self::Folder => "🗀",
            Self::Document => "🖹",
            Self::Picture => "🖼",
            Self::Video => "🎞",
            Self::Music => "♫",
            Self::Archive => "📦",
            Self::Program => "⚙",
            Self::Other => "🗋",
        }
    }
}

/// The lower-case extension of `name`; empty without one, or when it is too long to be one.
fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, ext)) if ext.len() <= 32 => ext.to_lowercase(),
        _ => String::new(),
    }
}

/// Paints icons. Shared by the main window and the quick search bar.
pub struct Icons {
    simple: AtomicBool,
    #[cfg(windows)]
    system: Arc<Mutex<Loaded>>,
    /// Whether programs and shortcuts show the icon of their own instead of their type's.
    #[cfg(windows)]
    own: bool,
}

impl Icons {
    /// `elevated`: whether this process runs as administrator. It then reads no icons out of
    /// files, which could be anyone's.
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub fn new(style: IconStyle, elevated: bool) -> Arc<Self> {
        Arc::new(Self {
            simple: AtomicBool::new(style == IconStyle::Simple),
            #[cfg(windows)]
            system: Arc::default(),
            #[cfg(windows)]
            own: !elevated,
        })
    }

    pub fn style(&self) -> IconStyle {
        if self.simple.load(Ordering::Relaxed) { IconStyle::Simple } else { IconStyle::System }
    }

    pub fn set_style(&self, style: IconStyle) {
        self.simple.store(style == IconStyle::Simple, Ordering::Relaxed);
    }

    /// Paints the icon of a file or folder into the square `rect`. `path` gives its full path, or
    /// `None` to show the icon of its type only; `color` is for simple icons other than folders.
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub fn paint(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        (name, is_dir): (&str, bool),
        path: impl FnOnce() -> Option<String>,
        color: Color32,
        dim: bool,
    ) {
        #[cfg(windows)]
        if self.style() == IconStyle::System {
            match self.system_icon(painter.ctx(), rect.width() > 20.0, name, is_dir, path) {
                Icon::Ready(texture) => {
                    let tint = if dim { Color32::from_white_alpha(128) } else { Color32::WHITE };
                    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    painter.image(texture.id(), rect, uv, tint);
                    return;
                }
                // Blank for the moment it takes, rather than another icon flashing up.
                Icon::Pending => return,
                Icon::Failed => {}
            }
        }
        let kind = Kind::of(name, is_dir);
        let color = if kind == Kind::Folder {
            let yellow = if painter.ctx().global_style().visuals.dark_mode {
                Color32::from_rgb(255, 202, 40)
            } else {
                Color32::from_rgb(230, 160, 0)
            };
            if dim { yellow.gamma_multiply(0.5) } else { yellow }
        } else {
            color
        };
        painter.text(rect.center(), Align2::CENTER_CENTER, kind.glyph(), FontId::proportional(rect.height() * 0.875), color);
    }

    #[cfg(windows)]
    fn system_icon(&self, ctx: &egui::Context, large: bool, name: &str, is_dir: bool, path: impl FnOnce() -> Option<String>) -> Icon {
        let ext = extension(name);
        if self.own
            && !is_dir
            && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "scr")
            && let Some(path) = path().filter(|path| !crate::util::win32_alias(path))
            // Until it is read, or if it cannot be: the icon of the type.
            && let icon @ Icon::Ready(_) = self.get(ctx, (Source::File(path), large))
        {
            return icon;
        }
        self.get(ctx, (if is_dir { Source::Folder } else { Source::Type(ext) }, large))
    }

    /// The icon if it is loaded; otherwise a thread is asked for it, once.
    #[cfg(windows)]
    fn get(&self, ctx: &egui::Context, key: Key) -> Icon {
        /// 1 KB each at 16 pixels, 4 KB at 32.
        const LIMIT: usize = 4000;
        let mut dropped = None;
        let mut loaded = self.system.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(icon) = loaded.icons.get(&key) {
            return icon.clone();
        }
        if loaded.icons.len() >= LIMIT {
            // Those on screen are asked for again.
            dropped = Some(std::mem::take(&mut loaded.icons));
        }
        // Reading files can hang (a shortcut to a dead network drive), so types have their own thread.
        let queue = &mut loaded.queues[usize::from(matches!(key.0, Source::File(_)))];
        let request = Request { key: key.clone(), ctx: ctx.clone(), viewport: ctx.viewport_id() };
        let queue = queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let to = Arc::downgrade(&self.system);
            // If it does not start, `rx` is gone and sending fails.
            let _ = std::thread::Builder::new().name("icons".into()).spawn(move || load_icons(rx, to));
            tx
        });
        let icon = if queue.send(request).is_ok() { Icon::Pending } else { Icon::Failed };
        loaded.icons.insert(key, icon.clone());
        drop(loaded);
        drop(dropped);
        icon
    }
}

#[cfg(windows)]
#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    Folder,
    /// Any file with this extension.
    Type(String),
    /// The file at this path.
    File(String),
}

/// An icon, and whether it is the large one.
#[cfg(windows)]
type Key = (Source, bool);

#[cfg(windows)]
#[derive(Clone)]
enum Icon {
    Pending,
    Ready(egui::TextureHandle),
    Failed,
}

#[cfg(windows)]
#[derive(Default)]
struct Loaded {
    icons: HashMap<Key, Icon>,
    /// To the thread for types, and to the one that reads files.
    queues: [Option<mpsc::Sender<Request>>; 2],
}

#[cfg(windows)]
struct Request {
    key: Key,
    ctx: egui::Context,
    /// Where the icon is waited for.
    viewport: egui::ViewportId,
}

/// Runs until the [`Icons`] are gone.
#[cfg(windows)]
fn load_icons(requests: mpsc::Receiver<Request>, to: Weak<Mutex<Loaded>>) {
    let _com = crate::actions::ComApartment::enter();
    for Request { key, ctx, viewport } in requests {
        let icon = match shell_icon(&key.0, key.1) {
            Some(image) => Icon::Ready(ctx.load_texture("file icon", image, egui::TextureOptions::LINEAR)),
            None => Icon::Failed,
        };
        let Some(to) = to.upgrade() else { return };
        to.lock().unwrap_or_else(|e| e.into_inner()).icons.insert(key, icon);
        ctx.request_repaint_of(viewport);
    }
}

#[cfg(windows)]
fn shell_icon(source: &Source, large: bool) -> Option<egui::ColorImage> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
    };
    use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    // For a type, the shell looks at the name and the attributes given, not at the disk.
    let (name, attributes, how) = match source {
        Source::Folder => (wide("folder"), FILE_ATTRIBUTE_DIRECTORY, SHGFI_USEFILEATTRIBUTES),
        Source::Type(ext) if ext.is_empty() => (wide("file"), FILE_ATTRIBUTE_NORMAL, SHGFI_USEFILEATTRIBUTES),
        Source::Type(ext) => (wide(&format!("file.{ext}")), FILE_ATTRIBUTE_NORMAL, SHGFI_USEFILEATTRIBUTES),
        Source::File(path) => {
            let path = wide(path);
            // SAFETY: `path` is NUL-terminated.
            let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
            // Reading a file that is only in the cloud would download it.
            let away = FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
            if attributes == INVALID_FILE_ATTRIBUTES || attributes & away != 0 {
                return None;
            }
            (path, 0, 0)
        }
    };
    // SAFETY: a plain struct for which all zeroes is valid.
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let flags = SHGFI_ICON | how | if large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
    // The shell now and then fails on a busy computer, and succeeds when asked again.
    let found = (0..4).any(|attempt| {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(50 * attempt));
        }
        // SAFETY: `name` is NUL-terminated and `info` is as large as stated.
        let result = unsafe { SHGetFileInfoW(name.as_ptr(), attributes, &mut info, size_of::<SHFILEINFOW>() as u32, flags) };
        result != 0 && !info.hIcon.is_null()
    });
    if !found {
        return None;
    }
    let image = icon_pixels(info.hIcon);
    // SAFETY: the shell made this icon for us, and it is used no further.
    unsafe { DestroyIcon(info.hIcon) };
    image
}

#[cfg(windows)]
fn icon_pixels(icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Option<egui::ColorImage> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    /// The top-down BGRA pixels of `bitmap`.
    fn pixels(bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
        // SAFETY: a plain struct for which all zeroes is valid.
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..info.bmiHeader
        };
        let mut out = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: `out` holds `height` rows of `width` 32-bit pixels, as `info` states; the screen
        // DC is released again.
        let rows = unsafe {
            let dc = GetDC(std::ptr::null_mut());
            let rows = GetDIBits(dc, bitmap, 0, height as u32, out.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            ReleaseDC(std::ptr::null_mut(), dc);
            rows
        };
        (rows == height).then_some(out)
    }

    // SAFETY: a plain struct for which all zeroes is valid.
    let mut parts: ICONINFO = unsafe { std::mem::zeroed() };
    // SAFETY: `icon` is a live icon.
    if unsafe { GetIconInfo(icon, &mut parts) } == 0 {
        return None;
    }
    let image = (|| {
        // SAFETY: a plain struct for which all zeroes is valid.
        let mut size: BITMAP = unsafe { std::mem::zeroed() };
        // SAFETY: `size` is as large as stated. A black and white icon has no colour bitmap: this fails.
        let got = unsafe { GetObjectW(parts.hbmColor, size_of::<BITMAP>() as i32, (&raw mut size).cast()) };
        let (width, height) = (size.bmWidth, size.bmHeight);
        if got == 0 || !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let mut rgba = pixels(parts.hbmColor, width, height)?;
        // Icons without an alpha channel have a mask instead, white where they are transparent.
        if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            let mask = pixels(parts.hbmMask, width, height)?;
            for (p, m) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(mask.as_chunks::<4>().0) {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba))
    })();
    // SAFETY: `GetIconInfo` made both bitmaps for us; deleting a null one does nothing.
    unsafe {
        DeleteObject(parts.hbmColor);
        DeleteObject(parts.hbmMask);
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_extension() {
        for (name, kind) in [
            ("보고서.HWP", Kind::Document),
            ("a.b.pdf", Kind::Document),
            ("사진.JPG", Kind::Picture),
            ("clip.mkv", Kind::Video),
            ("song.flac", Kind::Music),
            ("backup.7z", Kind::Archive),
            ("setup.exe", Kind::Program),
            ("Makefile", Kind::Other),
            ("strange.xyz", Kind::Other),
        ] {
            assert_eq!(Kind::of(name, false), kind, "{name}");
        }
        assert_eq!(Kind::of("folder.zip", true), Kind::Folder);
    }

    /// A glyph the fonts lack would show as a box.
    #[test]
    fn the_fonts_have_every_simple_icon() {
        use Kind::*;
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            for kind in [Folder, Document, Picture, Video, Music, Archive, Program, Other] {
                let has = ui.fonts_mut(|f| f.has_glyphs(&FontId::proportional(14.0), kind.glyph()));
                assert!(has, "{kind:?}");
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn styles_survive_saving() {
        for style in [IconStyle::System, IconStyle::Simple] {
            assert_eq!(IconStyle::from_key(style.key()), style);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_gives_icons_for_types_folders_and_programs() {
        let _com = crate::actions::ComApartment::enter();
        let program = std::env::var("WINDIR").unwrap() + r"\explorer.exe";
        for source in [Source::Folder, Source::Type("txt".into()), Source::Type(String::new()), Source::File(program)] {
            for large in [false, true] {
                let image = shell_icon(&source, large).expect("an icon");
                assert!(image.width() >= if large { 32 } else { 16 });
                assert!(image.pixels().iter().any(|p| p.a() == 255), "something to see");
            }
        }
        assert!(shell_icon(&Source::File(r"C:\no such file.exe".into()), false).is_none());
    }
}
