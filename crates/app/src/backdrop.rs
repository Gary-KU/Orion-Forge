//! Decode on the background worker. The render path only clones an Arc.
//! An absent preference never enumerates pictures or triggers a file search.
use crate::{layout, theme::Theme};
mod contrast;
use gpui::RenderImage;
use image::{
    DynamicImage, Frame, ImageDecoder, ImageFormat, Limits,
    codecs::{jpeg::JpegDecoder, png::PngDecoder},
};
use std::{
    fs::{self, OpenOptions},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

const FILE: &str = "background-v1";
const MAGIC: &str = "ForgeTerm/Background/1\n";
const INVALID: &str = "背景图设置无效，已保留原配置";
const LOCAL: &str = "背景图仅支持本机普通文件，请选择本地图片";
const FORMAT: &str = "请选择完整的静态 PNG 或 JPEG 图片";
const SIZE: &str = "背景图过大，请选择 16 MiB、8192 像素单边及 1677 万像素以内的图片";
const MISSING: &str = "背景图已移动或无法读取，可重新选择本地图片";
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
const PIXELS: u64 = 4096 * 4096;
const EDGE: u32 = 8192;
const CACHE_EDGE: u32 = 2560;

/// Separate print crops keep the cabin, sun and treeline in view on the
/// narrow start pages. GPUI decodes these cached images off the UI thread.
pub(crate) fn cover(forest: bool) -> Arc<gpui::Image> {
    use std::sync::LazyLock;
    fn embedded(bytes: &[u8]) -> Arc<gpui::Image> {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            bytes.to_vec(),
        ))
    }
    static FJORD: LazyLock<Arc<gpui::Image>> =
        LazyLock::new(|| embedded(include_bytes!("../../../packaging/fjord.png")));
    static FOREST: LazyLock<Arc<gpui::Image>> =
        LazyLock::new(|| embedded(include_bytes!("../../../packaging/forest.png")));
    if forest {
        FOREST.clone()
    } else {
        FJORD.clone()
    }
}
pub(crate) const LANDSCAPES: [&str; 4] = ["雾林", "峡湾", "沙丘", "北境"];

#[derive(Clone)]
enum Source {
    File(Arc<Path>),
    Landscape(usize),
}

#[derive(Clone, Default)]
pub struct Backdrop {
    // Preserve the chosen path even while a removable disk is unplugged.
    // Saving independent sound or tab preferences must not forget it.
    source: Option<Source>,
    image: Option<Prepared>,
    warning: Option<String>,
    opacity: u8,
    hour: Option<crate::landscape::Hour>,
    pub chime: bool,
    pub minimal_tabs: bool,
    /// Wallpaper text readability veil: 0 = 均衡 (default), 1 = 清透, 2 = 护眼.
    pub scrim: u8,
}

#[cfg(windows)]
pub(crate) fn local(path: &Path) -> Result<(), String> {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err(LOCAL.into());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(LOCAL.into());
    };
    if !path.is_absolute() {
        return Err(LOCAL.into());
    }
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: a NUL-terminated UTF-16 drive root lives through this call.
    // Allow only removable, fixed, optical and RAM disks, never mapped shares.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        2 | 3 | 5 | 6 => Ok(()),
        _ => Err(LOCAL.into()),
    }
}

#[cfg(not(windows))]
pub(crate) fn local(path: &Path) -> Result<(), String> {
    if !path.is_absolute()
        || path.to_string_lossy().starts_with("//")
        || ["/dev", "/proc", "/sys"]
            .iter()
            .any(|p| path.starts_with(p))
    {
        return Err(LOCAL.into());
    }
    Ok(())
}

fn format(path: &Path) -> Result<ImageFormat, String> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => Ok(ImageFormat::Jpeg),
        Some("png") => Ok(ImageFormat::Png),
        _ => Err(FORMAT.into()),
    }
}

fn inspect_file(meta: &fs::Metadata) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_REPARSE_POINT,
        };
        if meta.file_attributes()
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_REPARSE_POINT)
            != 0
        {
            return Err(LOCAL.into());
        }
    }
    if !meta.is_file() {
        return Err(LOCAL.into());
    }
    if meta.len() > FILE_LIMIT {
        return Err(SIZE.into());
    }
    Ok(())
}

// The worker owns neither the window nor the active preview ticket. Image
// decoders are synchronous, so check on both sides of each expensive stage.
const STOPPED: &str = "已停止准备背景";
fn checkpoint(cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err(STOPPED.into())
    } else {
        Ok(())
    }
}

fn load_bytes(path: &Path, cancelled: &impl Fn() -> bool) -> Result<Vec<u8>, String> {
    checkpoint(cancelled)?;
    local(path)?;
    layout::check_existing(path).map_err(|_| MISSING)?;
    let before = fs::symlink_metadata(path).map_err(|_| MISSING)?;
    inspect_file(&before)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        opts.share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path).map_err(|_| MISSING)?;
    let meta = file.metadata().map_err(|_| MISSING)?;
    inspect_file(&meta)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.ino() != before.ino() || meta.dev() != before.dev() {
            return Err(MISSING.into());
        }
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    // Keep a sentinel byte to detect growth without accepting a larger file.
    let mut reader = file.take(meta.len() + 1);
    while reader.limit() > 0 {
        checkpoint(cancelled)?;
        let n = reader
            .by_ref()
            .take(256 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|_| MISSING)?;
        if n == 0 {
            break;
        }
    }
    if bytes.len() as u64 != meta.len() {
        return Err(MISSING.into());
    }
    Ok(bytes)
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(EDGE);
    limits.max_image_height = Some(EDGE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

#[derive(Clone)]
struct Prepared {
    frost: Arc<RenderImage>,
    image: Arc<RenderImage>,
    limits: [u8; Theme::ALL.len()],
}
fn render(
    mut decoder: impl ImageDecoder,
    cancelled: &impl Fn() -> bool,
) -> Result<Prepared, String> {
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width as u64 * height as u64 > PIXELS
        || decoder.total_bytes() > PIXELS * 4
    {
        return Err(SIZE.into());
    }
    decoder.set_limits(limits()).map_err(|_| SIZE)?;
    let orientation = decoder.orientation().map_err(|_| FORMAT)?;
    checkpoint(cancelled)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| FORMAT)?;
    checkpoint(cancelled)?;
    if width.max(height) > CACHE_EDGE {
        image = image.thumbnail(CACHE_EDGE, CACHE_EDGE);
        checkpoint(cancelled)?;
    }
    image.apply_orientation(orientation);
    checkpoint(cancelled)?;
    bgra(image.into_rgba8(), cancelled)
}

fn bgra(mut pixels: image::RgbaImage, cancelled: &impl Fn() -> bool) -> Result<Prepared, String> {
    // A bounded, soft texture shared by all chrome surfaces. Never sample the live grid.
    let thumbnail = image::imageops::thumbnail(&pixels, 96, 96);
    let mut frost = image::imageops::blur(&thumbnail, 4.);
    for pixel in frost.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    checkpoint(cancelled)?;
    let mut bounds = contrast::Range::default();
    // Match GPUI's own image loader. The atlas expects unpremultiplied BGRA.
    for block in pixels.chunks_mut(256 * 1024) {
        checkpoint(cancelled)?;
        for pixel in block.chunks_exact_mut(4) {
            bounds.include(pixel);
            pixel.swap(0, 2);
        }
    }
    checkpoint(cancelled)?;
    Ok(Prepared {
        frost: Arc::new(RenderImage::new([Frame::new(frost)])),
        image: Arc::new(RenderImage::new([Frame::new(pixels)])),
        limits: Theme::ALL.map(|theme| bounds.limit(theme)),
    })
}

fn decode(
    bytes: &[u8],
    expected: ImageFormat,
    cancelled: &impl Fn() -> bool,
) -> Result<Prepared, String> {
    checkpoint(cancelled)?;
    if image::guess_format(bytes).ok() != Some(expected) {
        return Err(FORMAT.into());
    }
    let data = Cursor::new(bytes);
    match expected {
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(data, limits()).map_err(|err| match err {
                image::ImageError::Limits(_) => SIZE,
                _ => FORMAT,
            })?;
            if decoder.is_apng().map_err(|_| FORMAT)? {
                return Err(FORMAT.into());
            }
            render(decoder, cancelled)
        }
        ImageFormat::Jpeg => render(JpegDecoder::new(data).map_err(|_| FORMAT)?, cancelled),
        _ => Err(FORMAT.into()),
    }
}

// Verify the complete record before touching the selected file. In particular,
fn parse_with_scrim(bytes: &[u8]) -> Result<(Option<Source>, u8, bool, bool, u8), String> {
    let body = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.strip_prefix(MAGIC))
        .ok_or(INVALID)?;
    let (flags, rest) = body.split_once('\n').ok_or(INVALID)?;
    let (clean_flags, scrim) = if let Some(prefix) = flags.strip_suffix(":scrim=1") {
        (prefix, 1)
    } else if let Some(prefix) = flags.strip_suffix(":scrim=2") {
        (prefix, 2)
    } else if let Some(prefix) = flags.strip_suffix(":scrim=0") {
        (prefix, 0)
    } else {
        (flags, 0)
    };
    let normalized = format!("{MAGIC}{clean_flags}\n{rest}");
    let (source, opacity, chime, minimal_tabs) = parse(normalized.as_bytes())?;
    Ok((source, opacity, chime, minimal_tabs, scrim))
}

// saving a replacement must never need to open the old (possibly missing) path.
fn parse(bytes: &[u8]) -> Result<(Option<Source>, u8, bool, bool), String> {
    let body = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.strip_prefix(MAGIC))
        .ok_or(INVALID)?;
    let (flags, body) = body.split_once('\n').ok_or(INVALID)?;
    // Existing v1 records have just a sound flag, implying classic tabs.
    let (sound, minimal_tabs) = match flags.strip_suffix(":minimal") {
        Some(value) => (value, true),
        None => (flags, false),
    };
    let chime = match sound {
        "0" => false,
        "1" => true,
        _ => return Err(INVALID.into()),
    };
    if body == "off" {
        return Ok((None, 0, chime, minimal_tabs));
    }
    let (value, name) = body.split_once('\n').ok_or(INVALID)?;
    let opacity = value
        .parse::<u8>()
        .ok()
        .filter(|v| *v <= 40 && v.to_string() == value)
        .ok_or(INVALID)?;
    if let Some(number) = name.strip_prefix("landscape:") {
        let index = number
            .parse::<usize>()
            .ok()
            .filter(|n| *n < LANDSCAPES.len() && n.to_string() == number)
            .ok_or(INVALID)?;
        return Ok((Some(Source::Landscape(index)), opacity, chime, minimal_tabs));
    }
    if name.len() > 4096 || name.chars().any(char::is_control) || !Path::new(name).is_absolute() {
        return Err(INVALID.into());
    }
    let path = Path::new(name);
    format(path)?;
    Ok((
        Some(Source::File(Arc::from(path))),
        opacity,
        chime,
        minimal_tabs,
    ))
}

impl Backdrop {
    pub fn load(path: PathBuf, cancelled: &impl Fn() -> bool) -> Result<Self, String> {
        // Only an explicit Windows picker result can supply a verbatim local drive.
        #[cfg(windows)]
        let path = match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            Some(raw) => PathBuf::from(raw),
            None => path,
        };
        Self::open(&path, 15, cancelled)
    }

    fn open(path: &Path, opacity: u8, cancelled: &impl Fn() -> bool) -> Result<Self, String> {
        let expected = format(path)?;
        let frame = decode(&load_bytes(path, cancelled)?, expected, cancelled)?;
        Ok(Self {
            source: Some(Source::File(Arc::from(path))),
            image: Some(frame),
            opacity,
            ..Self::default()
        })
    }

    pub fn landscape(index: usize, cancelled: &impl Fn() -> bool) -> Result<Self, String> {
        if index >= LANDSCAPES.len() {
            return Err(INVALID.into());
        }
        let pixels = crate::landscape::render_until(index, cancelled).ok_or(STOPPED)?;
        let image = bgra(pixels, cancelled)?;
        Ok(Self {
            source: Some(Source::Landscape(index)),
            image: Some(image),
            opacity: 28,
            hour: (index == 3).then(crate::landscape::Hour::now),
            ..Self::default()
        })
    }

    /// The Nordlys scene follows the local hour. True when the plate was
    /// painted for a different phase of the day than the current one.
    pub fn stale_hour(&self) -> bool {
        self.hour
            .is_some_and(|painted| painted != crate::landscape::Hour::now())
    }

    pub fn preset(&self) -> Option<usize> {
        match &self.source {
            Some(Source::Landscape(index)) => Some(*index),
            _ => None,
        }
    }

    fn read_at(dir: &Path) -> Result<Self, String> {
        local(dir)?;
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        let Some(raw) = layout::read_bytes(&path)? else {
            return Ok(Self::default());
        };
        let (source, opacity, chime, minimal_tabs, scrim) = parse_with_scrim(&raw)?;
        let mut background = match source {
            Some(Source::File(path)) => match Self::open(&path, opacity, &|| false) {
                Ok(selected) => selected,
                Err(reason) => Self {
                    source: Some(Source::File(path)),
                    warning: Some(reason),
                    ..Self::default()
                },
            },
            Some(Source::Landscape(index)) => Self::landscape(index, &|| false)?,
            None => Self::default(),
        };
        background.opacity = opacity;
        background.chime = chime;
        background.minimal_tabs = minimal_tabs;
        background.scrim = scrim;
        Ok(background)
    }

    pub fn read() -> Result<Self, String> {
        Self::read_at(&layout::config_directory()?)
    }

    fn save_at(&self, dir: &Path) -> Result<(), String> {
        local(dir)?;
        let _guard = layout::lock(dir, true)?;
        let before = layout::read_bytes(&dir.join(FILE))?;
        if let Some(bytes) = &before {
            parse_with_scrim(bytes)?;
        } else if self.source.is_none() && !self.chime && !self.minimal_tabs && self.scrim == 0 {
            return Ok(());
        }
        let sound = u8::from(self.chime);
        let style = if self.minimal_tabs { ":minimal" } else { "" };
        let veil = match self.scrim {
            1 => ":scrim=1",
            2 => ":scrim=2",
            _ => "",
        };
        let data = match &self.source {
            Some(Source::File(path)) => format!(
                "{MAGIC}{sound}{style}{veil}\n{}\n{}",
                self.opacity,
                path.to_str().ok_or(LOCAL)?
            ),
            Some(Source::Landscape(index)) => {
                format!(
                    "{MAGIC}{sound}{style}{veil}\n{}\nlandscape:{index}",
                    self.opacity
                )
            }
            None => format!("{MAGIC}{sound}{style}{veil}\noff"),
        };
        if before.as_deref() == Some(data.as_bytes()) {
            return Ok(());
        }
        layout::commit(dir, FILE, before.as_deref(), data.as_bytes())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?)
    }

    pub fn has_source(&self) -> bool {
        self.source.is_some()
    }
    pub fn same_image(&self, other: &Self) -> bool {
        match (&self.image, &other.image) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.image, &b.image),
            (None, None) => self.has_source() == other.has_source(),
            _ => false,
        }
    }
    pub fn frost(&self) -> Option<Arc<RenderImage>> {
        self.image.as_ref().map(|p| p.frost.clone())
    }

    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.image.as_ref().map(|p| p.image.clone())
    }

    pub fn work_opacity(&self, theme: Theme) -> u8 {
        self.image
            .as_ref()
            .map_or(0, |p| self.opacity.min(p.limits[theme as usize]))
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub fn label(&self) -> String {
        match &self.source {
            Some(Source::File(path)) => path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("本地图片"),
            Some(Source::Landscape(index)) => LANDSCAPES[*index],
            None => "纯色",
        }
        .to_owned()
    }

    pub fn opacity(&self) -> u8 {
        self.opacity
    }

    pub fn set_opacity(&mut self, value: u8) {
        self.opacity = value.min(40);
    }
}

#[cfg(test)]
mod tests;
