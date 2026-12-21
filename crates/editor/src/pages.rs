//! Read-only text windows. Keep byte addresses 64-bit even when the current
//! window is tiny. Both sides adjust each seam by the same number of bytes.
use std::io::{Read, Result, Seek, SeekFrom};

pub const CHUNK: u64 = 64 * 1024;
pub const EDIT_LIMIT: u64 = 16 * 1024 * 1024;
pub fn read_page(file: &mut (impl Read + Seek), page: u64, len: u64) -> Result<String> {
    let start = page.saturating_mul(CHUNK);
    if start >= len {
        return Err(std::io::Error::other("文件页超出范围"));
    }
    let end = start.saturating_add(CHUNK).min(len);
    let base = start.saturating_sub(1);
    let mut data = vec![0; (end.saturating_add(4).min(len) - base) as usize];
    file.seek(SeekFrom::Start(base))?;
    file.read_exact(&mut data)?;
    let visible = boundaries(start, end, len, &data);
    Ok(String::from_utf8_lossy(&data[visible]).into_owned())
}

fn boundaries(start: u64, end: u64, len: u64, data: &[u8]) -> std::ops::Range<usize> {
    let base = start.saturating_sub(1);
    let seam = |pos: u64| {
        let mut i = (pos - base) as usize;
        if pos == 0 || pos == len {
            return i;
        }
        if data[i - 1] == b'\r' && data[i] == b'\n' {
            return i + 1;
        }
        for _ in 0..3 {
            if data.get(i).is_some_and(|b| b & 0xc0 == 0x80) {
                i += 1;
            } else {
                break;
            }
        }
        i
    };
    seam(start)..seam(end)
}

mod log;
pub use log::{LogQuery, log_range, page_index};

#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::Document;
    #[test]
    fn log_seam_match_is_visible_only_once() {
        let text = format!("{}错误: FAIL\r\nnext", "a".repeat(CHUNK as usize - 2));
        let len = text.len() as u64;
        let page = |i, word: &str| {
            let bytes = log_range(i, len);
            Document::log_page(
                i,
                len,
                &text.as_bytes()[bytes.start as usize..bytes.end as usize],
                Some(LogQuery {
                    terms: &[word],
                    backward: false,
                    from: None,
                    sensitive: false,
                }),
            )
            .unwrap()
        };
        let mut doc = page(0, "错误: fail").unwrap();
        assert_eq!(doc.selected_text().as_deref(), Some("错误: FAIL"));
        assert!(doc.save().is_err());
        assert!(page(1, "错误: fail").is_none());
        assert!(page(0, "next").is_none());
        assert!(page(1, "next").is_some());
    }
    #[test]
    fn log_bounds_and_reverse_search() {
        assert_eq!(log_range(u64::MAX, 0), 0..0);
        assert!(log_range(u64::MAX, u64::MAX).start > u64::MAX - CHUNK - 2);
        let bytes = b"fail\r\nnone\r\nERROR";
        let q = LogQuery {
            terms: &["error", "fail"],
            backward: true,
            from: None,
            sensitive: false,
        };
        let doc = Document::log_page(0, bytes.len() as u64, bytes, Some(q))
            .unwrap()
            .unwrap();
        assert_eq!(doc.selected_text().as_deref(), Some("ERROR"));
        assert!(Document::log_page(0, 9, b"short", None).is_err());
        let empty = Document::log_page(u64::MAX, 0, b"", None).unwrap().unwrap();
        assert_eq!(empty.page(), Some((0, 1)));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_join_at_unicode_and_crlf() {
        for tail in ["中", "🙂", "é", "\r\n"] {
            let s = format!("{}{}ABC", "a".repeat(CHUNK as usize - 1), tail);
            let mut reader = std::io::Cursor::new(s.as_bytes());
            let mut all = read_page(&mut reader, 0, s.len() as u64).unwrap();
            all.push_str(&read_page(&mut reader, 1, s.len() as u64).unwrap());
            assert_eq!(all, s);
        }
    }
    #[test]
    fn address_above_four_gib() {
        struct Virtual(u64);
        impl Read for Virtual {
            fn read(&mut self, b: &mut [u8]) -> Result<usize> {
                assert!(self.0 > 9 * 1024 * 1024 * 1024);
                assert!(b.len() <= CHUNK as usize + 5);
                b.fill(b'A');
                Ok(b.len())
            }
        }
        impl Seek for Virtual {
            fn seek(&mut self, p: SeekFrom) -> Result<u64> {
                if let SeekFrom::Start(n) = p {
                    self.0 = n;
                    Ok(n)
                } else {
                    panic!()
                }
            }
        }
        let size = 10u64 * 1024 * 1024 * 1024 + 37;
        assert_eq!(
            read_page(&mut Virtual(0), size / CHUNK, size).unwrap(),
            "A".repeat(37)
        );
    }
}
