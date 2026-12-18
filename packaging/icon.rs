//! ForgeTerm artwork. Build with `rustc --edition=2024 -O icon.rs` and pass the
//! output directory to the resulting executable. No fonts or assets required.
use std::{env, fs, io, path::PathBuf};

const SIZES: [usize; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

type Color = [f64; 3];

fn mix(a: Color, b: Color, t: f64) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}

// Distance to a line segment, so the stroke has round caps and joins.
fn distance(x: f64, y: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (u, v) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * u + (y - a.1) * v) / (u * u + v * v)).clamp(0., 1.);
    ((x - a.0 - u * t).powi(2) + (y - a.1 - v * t).powi(2)).sqrt()
}

fn sample(x: f64, y: f64, small: bool) -> Option<Color> {
    let dx = ((x - 128.).abs() - 64.).max(0.);
    let dy = ((y - 128.).abs() - 64.).max(0.);
    let inset = 58. - (dx * dx + dy * dy).sqrt();
    if inset < 0. {
        return None;
    }

    let navy = [9., 30., 54.];
    let radius = if small { 13.5 } else { 12. };
    if distance(x, y, (62., 80.), (113., 126.)) < radius
        || distance(x, y, (113., 126.), (62., 172.)) < radius
        || distance(x, y, (126., 172.), (194., 172.)) < radius
    {
        return Some(navy);
    }

    let t = (0.36 * x + 0.64 * y) / 256.;
    let mint = mix([167., 255., 216.], [71., 232., 210.], 2. * t);
    let base = mix(mint, [64., 147., 255.], 2. * t - 1.);
    let rim = mix([255.; 3], [0., 78., 160.], y / 256.);
    Some(mix(base, rim, 0.38 * (1. - inset / 2.)))
}

fn raster(n: usize) -> Vec<[u8; 4]> {
    const AA: usize = 8;
    let mut pixels = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let mut sum = [0.; 3];
            let mut count = 0;
            let pos = |v: usize| (v as f64 + 0.5) * 256. / (n * AA) as f64;
            for j in 0..AA {
                for i in 0..AA {
                    if let Some(rgb) = sample(pos(x * AA + i), pos(y * AA + j), n <= 24) {
                        for k in 0..3 {
                            sum[k] += rgb[k];
                        }
                        count += 1;
                    }
                }
            }
            let [r, g, b] = sum.map(|channel| (channel / count.max(1) as f64).round() as u8);
            pixels.push([r, g, b, ((255 * count + AA * AA / 2) / (AA * AA)) as u8]);
        }
    }
    pixels
}

// Smaller icon frames use 32-bit BGRA and a DWORD-aligned fallback AND mask.
fn bitmap(n: usize, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in [
        40,
        n as u32,
        (2 * n) as u32,
        (32 << 16) | 1,
        0,
        (4 * n * n) as u32,
        0,
        0,
        0,
        0,
    ] {
        out.extend(field.to_le_bytes());
    }
    for row in pixels.chunks_exact(n).rev() {
        for &[r, g, b, a] in row {
            out.extend([b, g, r, a]);
        }
    }
    for row in pixels.chunks_exact(n).rev() {
        let offset = out.len();
        out.resize(offset + n.div_ceil(32) * 4, 0);
        for (x, pixel) in row.iter().enumerate() {
            if pixel[3] < 128 {
                out[offset + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    let mut crc = !0u32;
    for &byte in kind.iter().chain(data) {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    out.extend((!crc).to_be_bytes());
}

// Deterministic RGBA PNG with uncompressed DEFLATE blocks.
fn png(n: usize, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = (n as u32).to_be_bytes().to_vec();
    header.extend(((pixels.len() / n) as u32).to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);

    let mut raw = Vec::new();
    for row in pixels.chunks_exact(n) {
        raw.push(0);
        raw.extend(row.as_flattened());
    }
    let mut stream = vec![0x78, 0x01];
    let blocks = raw.chunks(u16::MAX as usize);
    let last = blocks.len() - 1;
    for (i, block) in blocks.enumerate() {
        let len = block.len() as u16;
        stream.push(u8::from(i == last));
        stream.extend(len.to_le_bytes());
        stream.extend((!len).to_le_bytes());
        stream.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    stream.extend(((b << 16) | a).to_be_bytes());
    chunk(&mut out, b"IDAT", &stream);
    chunk(&mut out, b"IEND", &[]);
    out
}

// Two densities of orbital lines connect the terminal with distant hosts.
fn wizard() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(328 * 628);
    let logo = raster(128);
    let mint = [110., 255., 222.];
    let blue = [92., 171., 255.];
    for row in 0..628 {
        for col in 0..328 {
            let x = col as f64 - 163.5;
            let y = row as f64 - 313.5;
            let d = (x * x + y * y).sqrt();
            let mut color = mix([6., 17., 39.], [19., 48., 86.], (y + 314.) / 628.);
            let glow =
                |u: f64, v: f64, r: f64| (-((x - u).powi(2) + (y - v).powi(2)) / r.powi(2)).exp();
            color = mix(color, [15., 177., 165.], 0.29 * glow(182., -288., 165.));
            color = mix(color, [27., 115., 240.], 0.5 * glow(-212., 254., 185.));
            color = mix(color, [28., 148., 176.], 0.4 * glow(0., -6., 97.));
            let grid = |v: f64| ((v + 14.).rem_euclid(28.) - 14.).abs();
            color = mix(color, blue, 0.17 * (1.6 - grid(x).max(grid(y))));
            for (r, tint, a) in [
                (98., mint, 0.35),
                (128., blue, 0.34),
                (194., mint, 0.20),
                (270., blue, 0.2),
            ] {
                color = mix(color, tint, a * (1. - (d - r).abs()));
            }
            for (u, v, tint) in [
                (78.4, -58.8, mint),
                (-102.4, 76.8, blue),
                (-116.4, -155.2, blue),
                (116.4, 155.2, mint),
                (-75.6, 259.2, blue),
                (75.6, -259.2, mint),
            ] {
                let dist = ((x - u).powi(2) + (y - v).powi(2)).sqrt();
                color = mix(color, tint, 0.35 * glow(u, v, 8.));
                color = mix(color, tint, 3.5 - dist);
            }
            if (100..228).contains(&col) && (250..378).contains(&row) {
                let [r, g, b, a] = logo[(row - 250) * 128 + col - 100];
                color = mix(color, [r as f64, g as f64, b as f64], a as f64 / 255.);
            }
            let [r, g, b] = color.map(|v| v.round() as u8);
            pixels.push([r, g, b, 255]);
        }
    }
    png(328, &pixels)
}

fn main() -> io::Result<()> {
    let dir = PathBuf::from(
        env::args_os()
            .nth(1)
            .expect("usage: icon <output-directory>"),
    );
    let mut ico = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut frames = Vec::new();
    for n in SIZES {
        let pixels = raster(n);
        let data = if n == 256 {
            let data = png(n, &pixels);
            fs::write(dir.join("ForgeTerm.png"), &data)?;
            data
        } else {
            bitmap(n, &pixels)
        };
        // ICO encodes width and height 256 as zero.
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend(((6 + 16 * SIZES.len() + frames.len()) as u32).to_le_bytes());
        frames.extend(data);
    }
    ico.extend(frames);
    fs::write(dir.join("ForgeTerm.ico"), ico)?;
    fs::write(dir.join("wizard.png"), wizard())
}
