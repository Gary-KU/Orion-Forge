//! Deterministic differential runner for toolchains without libFuzzer.
use forge_editor::Document;
use std::{env, fs, path::Path};

const UNDO_LIMIT: usize = 512;
const CORPUS: &[&str] = &[
    "",
    "z",
    "测",
    "💡",
    "e\u{301}",
    "👩‍💻",
    "🇨🇳",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "x\n\ny",
    "甲\r\nβ",
    "🦀啊",
    "aaaa",
    "مرحبا",
    "\u{200b}",
    "नमस्ते",
    "\0",
];

/// SplitMix64. Reproducible on both 32- and 64-bit hosts.
struct Generator(u64);
impl Generator {
    fn pick(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((n ^ (n >> 31)) % bound as u64) as usize
    }

    fn mutated_text(&mut self) -> String {
        let mut data: Vec<char> = CORPUS[self.pick(CORPUS.len())].chars().collect();
        let pos = self.pick(data.len() + 1);
        match self.pick(5) {
            0 if !data.is_empty() => {
                data.remove(pos % data.len());
            }
            1 => data.insert(
                pos,
                char::from_u32(self.pick(0x110000) as u32).unwrap_or('�'),
            ),
            2 => {
                let extra = CORPUS[self.pick(CORPUS.len())];
                data.splice(pos..pos, extra.chars());
            }
            3 => data.reverse(),
            _ => {}
        }
        data.into_iter().collect()
    }
}

#[derive(Clone)]
struct Reference {
    // Each logical line break is one scalar, including in a CRLF document.
    text: Vec<char>,
    index: usize,
    revision: usize,
}

impl Reference {
    fn cursor(&self) -> (usize, usize) {
        let prefix = &self.text[..self.index];
        let row = prefix.iter().filter(|&&c| c == '\n').count();
        let col = prefix.iter().rev().take_while(|&&c| c != '\n').count();
        (row, col)
    }

    fn check(&self, doc: &Document, saved: usize, seed: u64, step: usize) {
        assert_eq!(
            doc.cursor(),
            self.cursor(),
            "cursor seed={seed} step={step}"
        );
        assert_eq!(
            doc.dirty(),
            self.revision != saved,
            "dirty seed={seed} step={step}"
        );
        let mut count = 0;
        for (row, line) in self.text.split(|&c| c == '\n').enumerate() {
            assert_eq!(
                doc.line(row),
                line.iter().collect::<String>(),
                "line={row} seed={seed} step={step}"
            );
            count += 1;
        }
        assert_eq!(
            doc.line_count(),
            count,
            "line count seed={seed} step={step}"
        );
    }
}

fn run(seed: u64, steps: usize, path: &Path) -> usize {
    let mut rng = Generator(seed);
    let eol = if seed & 1 == 0 { "\n" } else { "\r\n" };
    let bom = if seed & 2 == 0 { "" } else { "\u{feff}" };
    let initial = if seed & 4 == 0 {
        "甲🙂\n\nabc\n".to_string()
    } else {
        "e\u{301}界🦀".repeat(170) + "\n"
    };
    let serialize = |text: &str| format!("{bom}{}", text.replace('\n', eol));
    fs::write(path, serialize(&initial)).unwrap();
    let mut doc = Document::open(path).unwrap();
    let mut model = Reference {
        text: initial.chars().collect(),
        index: 0,
        revision: 0,
    };
    // Linear timeline plus a position, distinct from the editor's two stacks.
    let mut history = vec![model.clone()];
    let mut at = 0;
    let mut saved = 0;
    let mut total = 0;
    for step in 1..=steps + 2 * (UNDO_LIMIT + 1) {
        let op = if step <= steps {
            rng.pick(16)
        } else if step <= steps + UNDO_LIMIT + 1 {
            10
        } else {
            11
        };
        let mut edit = false;
        history[at].index = model.index;
        match op {
            0..=5 => {
                let input = rng.mutated_text();
                doc.insert(&input);
                let mut raw = input.chars().peekable();
                while let Some(c) = raw.next() {
                    if c == '\r' && raw.peek() == Some(&'\n') {
                        raw.next();
                    }
                    model
                        .text
                        .insert(model.index, if c == '\r' { '\n' } else { c });
                    model.index += 1;
                    edit = true;
                }
            }
            6 | 7 => {
                doc.backspace();
                if model.index > 0 {
                    model.index -= 1;
                    model.text.remove(model.index);
                    edit = true;
                }
            }
            8 | 9 => {
                doc.delete();
                if model.index < model.text.len() {
                    model.text.remove(model.index);
                    edit = true;
                }
            }
            10 => {
                doc.undo();
                at = at.saturating_sub(1);
                model = history[at].clone();
            }
            11 => {
                doc.redo();
                at = (at + 1).min(history.len() - 1);
                model = history[at].clone();
            }
            12 => {
                let dx = rng.pick(101) as i32 - 50;
                doc.move_by(dx, 0);
                model.index = model
                    .index
                    .saturating_add_signed(dx as isize)
                    .min(model.text.len());
            }
            _ => {
                model.index = rng.pick(model.text.len() + 1);
                let (row, col) = model.cursor();
                doc.set_cursor(row, col);
            }
        }
        if edit {
            model.revision = step;
            history.truncate(at + 1);
            history.push(model.clone());
            if history.len() > UNDO_LIMIT + 1 {
                history.remove(0);
            }
            at = history.len() - 1;
        }
        if step == steps / 2 || step == steps || step == steps + 2 * (UNDO_LIMIT + 1) {
            doc.save().unwrap();
            saved = model.revision;
            let bytes = serialize(&model.text.iter().collect::<String>());
            assert_eq!(
                fs::read(path).unwrap(),
                bytes.as_bytes(),
                "persist seed={seed} step={step}"
            );
        }
        model.check(&doc, saved, seed, step);
        total += 1;
    }
    total
}

fn main() {
    let mut args = env::args().skip(1);
    let first: u64 = args
        .next()
        .map_or(20261218, |s| s.parse().expect("invalid seed"));
    let count: usize = args
        .next()
        .map_or(16, |s| s.parse().expect("invalid count"));
    let steps: usize = args
        .next()
        .map_or(1400, |s| s.parse().expect("invalid steps"));
    assert!(count > 0 && (1..=100000).contains(&steps));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("editor-fuzz.txt");
    let mut checked = 0;
    for index in 0..count {
        let seed = first.wrapping_add(index as u64);
        eprintln!("seed={seed} steps={steps}");
        checked += run(seed, steps, &path);
    }
    println!("PASS editor differential first={first} seeds={count} checked={checked}");
}
