use super::*;
use image::{RgbImage, Rgba, RgbaImage};
use std::hash::{BuildHasher, RandomState};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ft-bg-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        #[cfg(target_os = "macos")]
        let dir = dir
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join(dir.file_name().unwrap());
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in [
            FILE,
            "workspace.lock",
            "样本.png",
            "new.jpg",
            "large.png",
            "linked.png",
        ] {
            let _ = fs::remove_file(self.0.join(name));
        }
        fs::remove_dir(&self.0).unwrap();
    }
}

#[test]
fn cached_bgra_opacity_and_missing_image_replacement() {
    let fixture = Fixture::new();
    let dir = &fixture.0;
    assert!(Backdrop::read_at(dir).unwrap().image().is_none());
    assert!(!dir.join("workspace.lock").exists());
    let path = dir.join("样本.png");
    RgbaImage::from_pixel(1, 1, Rgba([255, 100, 45, 128]))
        .save(&path)
        .unwrap();
    let mut initial = Backdrop::load(path.clone(), &|| false).unwrap();
    assert_eq!(initial.label(), "样本.png");
    assert_eq!(initial.opacity(), 15);
    assert_eq!(initial.preset(), None);
    let image = initial.image().unwrap();
    assert_eq!(image.as_bytes(0).unwrap(), &[45, 100, 255, 128]);
    initial.set_opacity(255);
    assert_eq!(initial.opacity(), 40);
    assert!(Arc::ptr_eq(&image, &initial.clone().image().unwrap()));
    initial.chime = true;
    initial.minimal_tabs = true;
    initial.save_at(dir).unwrap();
    let restored = Backdrop::read_at(dir).unwrap();
    assert_eq!(restored.opacity(), 40);
    assert!(restored.chime);
    fs::remove_file(&path).unwrap();
    let mut missing = Backdrop::read_at(dir).unwrap();
    assert!(missing.warning().is_some() && missing.image().is_none());
    assert!(missing.chime && missing.minimal_tabs);
    missing.chime = false;
    missing.save_at(dir).unwrap();
    RgbaImage::new(1, 1).save(&path).unwrap();
    let present = Backdrop::read_at(dir).unwrap();
    assert!(present.warning().is_none() && present.image().is_some());
    assert!(!present.chime && present.minimal_tabs);
    fs::remove_file(path).unwrap();
    let replacement = dir.join("new.jpg");
    RgbImage::new(12, 10).save(&replacement).unwrap();
    let mut updated = Backdrop::load(replacement, &|| false).unwrap();
    updated.set_opacity(0);
    updated.save_at(dir).unwrap();
    assert_eq!(Backdrop::read_at(dir).unwrap().label(), "new.jpg");
    assert_eq!(Backdrop::read_at(dir).unwrap().opacity(), 0);
    let sound_only = Backdrop {
        chime: true,
        ..Default::default()
    };
    sound_only.save_at(dir).unwrap();
    let empty = Backdrop::read_at(dir).unwrap();
    assert!(empty.image().is_none() && empty.chime);
    assert!(
        !fs::read_to_string(dir.join(FILE))
            .unwrap()
            .contains("new.jpg")
    );
    Backdrop::default().save_at(dir).unwrap();
    assert!(!Backdrop::read_at(dir).unwrap().chime);
}

#[test]
fn presets_have_no_filesystem_paths() {
    let fixture = Fixture::new();
    let dir = &fixture.0;
    for (i, label) in LANDSCAPES.iter().enumerate() {
        let raw = format!("{MAGIC}1\n13\nlandscape:{i}");
        let (source, opacity, chime, minimal_tabs) = parse(raw.as_bytes()).unwrap();
        assert!(!minimal_tabs);
        assert!(matches!(source, Some(Source::Landscape(index)) if index == i));
        assert!(chime && opacity == 13 && !label.is_empty());
    }
    let mut scene = Backdrop::landscape(1, &|| false).unwrap();
    assert_eq!(scene.opacity(), 28);
    assert_eq!(scene.label(), "峡湾");
    assert!(!scene.chime);
    scene.chime = true;
    scene.set_opacity(23);
    scene.save_at(dir).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join(FILE)).unwrap(),
        format!("{MAGIC}1\n23\nlandscape:1")
    );
    let restored = Backdrop::read_at(dir).unwrap();
    assert_eq!(restored.preset(), Some(1));
    assert!(restored.chime && restored.opacity() == 23);
    assert!(Backdrop::landscape(3, &|| false).is_err());
}

#[test]
fn tab_style_is_independent_of_image_and_sound() {
    let fixture = Fixture::new();
    let mut prefs = Backdrop {
        minimal_tabs: true,
        ..Default::default()
    };
    for (tabs, sound) in [(true, false), (true, true), (false, true), (false, false)] {
        prefs.minimal_tabs = tabs;
        prefs.chime = sound;
        prefs.save_at(&fixture.0).unwrap();
        let read = Backdrop::read_at(&fixture.0).unwrap();
        assert_eq!((read.minimal_tabs, read.chime), (tabs, sound));
        assert!(read.image().is_none());
    }
    assert!(parse(format!("{MAGIC}1:unknown\noff").as_bytes()).is_err());
}

#[test]
fn damaged_record_is_not_interpreted_or_overwritten() {
    let fixture = Fixture::new();
    let dir = &fixture.0;
    let file = dir.join(FILE);
    for body in [
        "off",
        "1\n0\nrelative.png",
        "0\n41\nlandscape:1",
        "1\n0\nlandscape:3",
        "1\n15\nlandscape:2\nextra",
        "1\n+1\nlandscape:0",
        "2\noff",
    ] {
        let record = format!("{MAGIC}{body}");
        fs::write(&file, &record).unwrap();
        assert!(Backdrop::read_at(dir).is_err());
        assert!(Backdrop::default().save_at(dir).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), record);
    }
}

#[test]
fn rejects_nonlocal_malformed_and_excessive_images() {
    for value in [
        r"\\host\share\image.png",
        r"\\.\C:\wall.png",
        "http://host/x.jpg",
        "file:///etc/passwd",
        "relative.png",
        "//host/share/image.jpg",
    ] {
        assert!(local(Path::new(value)).is_err());
    }
    let fixture = Fixture::new();
    let file = fixture.0.join("large.png");
    fs::File::create(&file)
        .unwrap()
        .set_len(FILE_LIMIT + 1)
        .unwrap();
    assert!(Backdrop::load(file.clone(), &|| false).is_err());
    RgbaImage::new(EDGE + 1, 1).save(&file).unwrap();
    assert!(Backdrop::load(file.clone(), &|| false).is_err());
    RgbaImage::new(CACHE_EDGE + 1, 8).save(&file).unwrap();
    let image = Backdrop::load(file.clone(), &|| false)
        .unwrap()
        .image()
        .unwrap();
    assert_eq!(image.size(0).width.0, CACHE_EDGE as i32);
    assert!(decode(&fs::read(&file).unwrap(), ImageFormat::Jpeg, &|| false).is_err());
    assert!(decode(b"\x89PNG\r\n\x1a\n", ImageFormat::Png, &|| false).is_err());
    #[cfg(unix)]
    {
        let link = fixture.0.join("linked.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(Backdrop::load(link, &|| false).is_err());
    }
}

#[test]
fn superseded_preview_stops_before_io_and_between_pixel_blocks() {
    use std::cell::Cell;
    let relative = PathBuf::from("absent.png");
    assert_eq!(
        Backdrop::load(relative, &|| true).err().as_deref(),
        Some(STOPPED)
    );
    let polls = Cell::new(0);
    let result = bgra(RgbaImage::new(1024, 512), &|| {
        polls.set(polls.get() + 1);
        polls.get() == 2
    });
    assert_eq!(result.err().as_deref(), Some(STOPPED));
    assert_eq!(polls.get(), 2);
}

#[test]
fn cancelled_file_read_stops_between_chunks() {
    use std::cell::Cell;
    let dir = Fixture::new();
    let file = dir.0.join("large.png");
    fs::File::create(&file)
        .unwrap()
        .set_len(1024 * 1024)
        .unwrap();
    let polls = Cell::new(0);
    let result = load_bytes(&file, &|| {
        polls.set(polls.get() + 1);
        polls.get() == 3
    });
    assert_eq!(result.err().as_deref(), Some(STOPPED));
    assert_eq!(polls.get(), 3);
}
