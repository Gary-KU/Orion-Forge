//! Never treat a server URI as an instruction to open a file. Resolve each
//! group against one bounded local snapshot and recheck it on selection.
use super::*;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Access {
    pub root: PathBuf,
    pub server: PathBuf,
    pub language: &'static str,
}

pub(super) struct ResultSet {
    pub feature: Feature,
    pub language: &'static str,
    versions: HashMap<PathBuf, u64>,
}

// A change detector, never a substitute for the path/content checks.
fn version(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl ResultSet {
    pub fn matches(&self, path: &Path, text: &str) -> bool {
        self.versions.get(path) == Some(&version(text))
    }
}

fn column(line: &str, mut units: usize) -> Option<usize> {
    let mut count = 0;
    for c in line.chars() {
        if units == 0 {
            break;
        }
        units = units.checked_sub(c.len_utf16())?;
        count += 1;
    }
    (units == 0).then_some(count)
}

pub(super) fn query(q: Query, session: &mut Session, cancel: &AtomicBool) -> Reply {
    let root = q.project.ok_or(STALE)?.root;
    let feature = q.feature.ok_or(STALE)?;
    if q.remote || !css::allowed_source(&root, &q.path) {
        return Err("请选择项目内普通、非敏感的本地源码文件（最多 1 MiB）".into());
    }
    let language = workspace::language(&q.path).ok_or(STALE)?;
    let access = Access {
        root: root.clone(),
        server: workspace::server(&q.path)?,
        language,
    };
    if q.access.as_ref() != Some(&access) {
        return Ok(Response::Permission(access, feature));
    }
    if cancel.load(Ordering::Acquire) {
        return Err(STALE.into());
    }
    let text = q.input.into_text();
    let (_, row, col) = q.stamp;
    let mut locations = session.query(&root, &q.path, &text, row, col, feature)?;
    locations.sort_unstable_by(|a, b| (&a.path, a.row, a.utf16).cmp(&(&b.path, b.row, b.utf16)));
    let mut versions = HashMap::new();
    let mut entries = Vec::with_capacity(locations.len());
    let source_key = layout::local_key(&q.path);
    for group in locations.chunk_by(|a, b| a.path == b.path) {
        if cancel.load(Ordering::Acquire) {
            return Err(STALE.into());
        }
        let path = &group[0].path;
        let Some(disk) = css::source_text(&root, path) else {
            continue;
        };
        let body = if layout::local_key(path) == source_key {
            text.as_str()
        } else {
            disk.strip_prefix('\u{feff}').unwrap_or(&disk)
        };
        versions.insert(path.clone(), version(body));
        let mut lines = body.split('\n').enumerate().peekable();
        for loc in group {
            while lines.peek().is_some_and(|(row, _)| *row < loc.row) {
                lines.next();
            }
            let Some((_, line)) = lines.peek() else { break };
            if let Some(column) = column(line.strip_suffix('\r').unwrap_or(line), loc.utf16) {
                entries.push(Definition {
                    path: path.clone(),
                    row: loc.row,
                    column,
                });
            }
        }
    }
    Ok(Response::Project(
        Kind::Code(ResultSet {
            language,
            feature,
            versions,
        }),
        entries,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        Definition, Document, Feature, HashMap, Kind, PathBuf, ResultSet, column, validate_target,
        version,
    };

    #[test]
    fn coordinates_reject_split_surrogates_and_overrun() {
        let line = "🌱文x";
        assert_eq!(column(line, 1), None);
        assert_eq!(column(line, 3), Some(2));
        assert_eq!(column(line, 4), Some(3));
        assert_eq!(column(line, 5), None);
    }

    #[test]
    fn another_dirty_tab_cannot_be_navigated_with_disk_coordinates() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let path = root.join("language.rs");
        let mut doc = Document::open(&path).unwrap();
        let hit = Definition {
            path: path.clone(),
            row: 0,
            column: 0,
        };
        let kind = Kind::Code(ResultSet {
            language: "rust",
            feature: Feature::Definition,
            versions: HashMap::from([(path, version(&doc.syntax_input().unwrap().into_text()))]),
        });
        assert!(validate_target(&root, hit.clone(), &kind, true, doc.syntax_input()).is_ok());
        doc.insert("// changed");
        assert!(validate_target(&root, hit, &kind, true, doc.syntax_input()).is_err());
    }
}
