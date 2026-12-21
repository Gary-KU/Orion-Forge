//! ForgeTerm artwork. Build with `rustc --edition=2024 -O icon.rs` and pass the
//! output directory to the resulting executable. No fonts or assets required.
use std::{env, fs, io, path::PathBuf};
#[path = "../crates/app/src/landscape/north.rs"]
mod north;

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

const PAPER: Color = [245., 243., 238.];
const GRAPHITE: Color = [32., 32., 34.];
const BRASS: Color = [207., 148., 85.];

fn sample(x: f64, y: f64, small: bool) -> Option<Color> {
    let dx = ((x - 128.).abs() - 72.).max(0.);
    let dy = ((y - 128.).abs() - 72.).max(0.);
    let inset = 50. - (dx * dx + dy * dy).sqrt();
    if inset < 0. {
        return None;
    }

    // The same 24-unit mark as the workspace. Increase the smaller strokes
    // at notification-area sizes so the check and the cursor stay distinct.
    let scale = if small { 8.9 } else { 8.4 };
    let x = (x - 128.) / scale + 12.35;
    let y = (y - 128.) / scale + 12.;
    let r = if small { 1.83 } else { 1.7 };
    if distance(x, y, (4.5, 5.4), (11.1, 12.)) < r || distance(x, y, (11.1, 12.), (4.5, 18.6)) < r {
        return Some(PAPER);
    }
    let check = if small { 1.23 } else { 0.97 };
    if distance(x, y, (15.3, 5.7), (17.6, 8.1)) < check
        || distance(x, y, (17.6, 8.1), (21.1, 4.6)) < check
        || ((y - 18.6).abs() < r && x + y > 32.1 && x <= 20.2)
        || (x - 20.2).powi(2) + (y - 18.6).powi(2) < r * r
    {
        return Some(BRASS);
    }

    // A narrow edge distinguishes the tile on a dark Windows taskbar.
    let edge = if small { 5. } else { 1.8 };
    Some(if inset < edge {
        [93., 90., 86.]
    } else {
        GRAPHITE
    })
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
    finish(out, &raw)
}

fn finish(mut out: Vec<u8>, raw: &[u8]) -> Vec<u8> {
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
    for &byte in raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    stream.extend(((b << 16) | a).to_be_bytes());
    chunk(&mut out, b"IDAT", &stream);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn art(width: usize, height: usize, mist: bool) -> Vec<u8> {
    let mut pixels = vec![0; 4 * width * height];
    north::paint(&mut pixels, width as u32, height as u32, mist, &|| false).unwrap();
    pixels
}

// The installation plate keeps the terminal mark in the calm upper sky.
fn wizard(dark: bool) -> Vec<u8> {
    const WIDTH: usize = 328;
    const HEIGHT: usize = 628;
    const SIZE: usize = 68;
    let mark = raster(SIZE);
    let mut art = art(WIDTH, HEIGHT, false);
    if dark {
        // Preserve the paper sun and cedar while printing a cooler dusk.
        for pixel in art.chunks_exact_mut(4) {
            let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(f64::from);
            let veil = if r > b + 28. { 0.2 } else { 0.43 };
            let dusk = mix([r, g, b], [21., 37., 45.], veil);
            for i in 0..3 {
                pixel[i] = dusk[i] as u8;
            }
        }
    }
    for row in 0..SIZE {
        for col in 0..SIZE {
            let at = 4 * ((row + 24) * WIDTH + 24 + col);
            let [r, g, b, a] = mark[row * SIZE + col];
            let c = mix(
                std::array::from_fn(|i| art[at + i] as f64),
                [r as f64, g as f64, b as f64],
                a as f64 / 255.,
            );
            for i in 0..3 {
                art[at + i] = c[i].round() as u8;
            }
        }
    }
    png(WIDTH, art.as_chunks::<4>().0)
}

// One indexed print per screen. Group similar hues by luminance and store
// their mean ink. Each full-resolution app plate costs one byte per pixel.
fn poster(mist: bool) -> Vec<u8> {
    const W: usize = 720;
    const H: usize = 872;
    let art = art(W, H, mist);
    let mut sums = [[0u32; 4]; 256];
    let mut raw = Vec::with_capacity((W + 1) * H);
    for row in art.chunks_exact(W * 4) {
        raw.push(0);
        for pixel in row.chunks_exact(4) {
            let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
            let hue = if r > b + 48 {
                3
            } else if r > b + 12 {
                2
            } else if b > r + 15 {
                0
            } else {
                1
            };
            let i = (hue * 64 + (r + g * 2 + b) / 16) as usize;
            for (sum, c) in sums[i].iter_mut().zip([r, g, b, 1]) {
                *sum += c;
            }
            raw.push(i as u8);
        }
    }
    let palette = sums
        .into_iter()
        .flat_map(|[r, g, b, n]| [r, g, b].map(|c| ((c + n / 2) / n.max(1)) as u8))
        .collect::<Vec<_>>();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = (W as u32).to_be_bytes().to_vec();
    header.extend((H as u32).to_be_bytes());
    header.extend([8, 3, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"PLTE", &palette);
    finish(out, &raw)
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
    fs::write(dir.join("wizard.png"), wizard(false))?;
    fs::write(dir.join("wizard-dark.png"), wizard(true))?;
    fs::write(dir.join("fjord.png"), poster(false))?;
    fs::write(dir.join("forest.png"), poster(true))
}
