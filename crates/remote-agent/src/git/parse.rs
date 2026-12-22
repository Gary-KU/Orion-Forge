//! NUL-delimited records from fixed Git formats. Never interpret quoting,
//! diff hunk text or localized Git diagnostic strings as filenames.
use super::{BAD, Change, Commit, Detail, FILES, LARGE, MAX_FIELD, Reply, Status, path_valid};
use std::str::SplitTerminator;

type Fields<'a> = SplitTerminator<'a, char>;

fn fields(text: &str) -> Result<Fields<'_>, String> {
    if !text.is_empty() && !text.ends_with('\0') {
        return Err(BAD.into());
    }
    Ok(text.split_terminator('\0'))
}
fn take<'a>(fields: &mut Fields<'a>) -> Result<&'a str, String> {
    fields.next().ok_or_else(|| BAD.into())
}

fn commit(fields: &mut Fields<'_>, sha: &str) -> Result<Commit, String> {
    let parents = take(fields)?
        .split_ascii_whitespace()
        .take(129)
        .map(str::to_owned)
        .collect();
    let refs = take(fields)?
        .split(", ")
        .filter(|s| !s.is_empty())
        .take(64)
        .map(str::to_owned)
        .collect();
    let subject = take(fields)?;
    let subject = subject[..subject.floor_char_boundary(MAX_FIELD)].replace('\t', " ");
    let author = take(fields)?.to_owned();
    let time = take(fields)?.parse().map_err(|_| BAD)?;
    Ok(Commit {
        sha: sha.to_owned(),
        parents,
        refs,
        subject,
        author,
        time,
    })
}

pub(super) fn log(text: &str, limit: usize, search: Option<&str>) -> Result<Reply, String> {
    let mut entries = Vec::new();
    let mut scanned = 0;
    let needle = search.map(str::to_lowercase);
    let mut records = fields(text)?;
    while let Some(sha) = records.next() {
        if scanned == limit {
            return Err(LARGE.into());
        }
        let item = commit(&mut records, sha)?;
        scanned += 1;
        if let Some(needle) = &needle {
            // Git combines --author and --grep as AND. Match OR in Rust instead,
            // keeping both the search text out of argv and bodies off the wire.
            let message = take(&mut records)?;
            if !sha.contains(needle)
                && !item.author.to_lowercase().contains(needle)
                && !message.to_lowercase().contains(needle)
            {
                continue;
            }
        }
        entries.push(item);
    }
    Ok(if needle.is_some() {
        Reply::Search { entries, scanned }
    } else {
        Reply::Log(entries)
    })
}

fn change(status: char, path: &str, old_path: Option<&str>) -> Change {
    Change {
        status,
        path: path.to_owned(),
        old_path: old_path.map(str::to_owned),
        added: None,
        deleted: None,
    }
}
fn visible(change: &Change) -> bool {
    path_valid(&change.path) && change.old_path.as_deref().is_none_or(path_valid)
}

pub(super) fn status(text: &str) -> Result<Status, String> {
    let mut records = fields(text)?;
    let mut branch = None;
    let mut head = None;
    let mut files = Vec::new();
    while let Some(line) = records.next() {
        if let Some(value) = line.strip_prefix("# branch.oid ") {
            head = Some(value);
            continue;
        }
        if let Some(value) = line.strip_prefix("# branch.head ") {
            branch = Some(value.to_owned());
            continue;
        }
        if line.starts_with("# ") {
            continue;
        }
        // Porcelain v2 "1", "2" and "u" have different fixed field counts.
        // The final field is the raw path, which can itself contain spaces.
        let item = match line.as_bytes().first() {
            Some(b'1') => {
                let mut row = line.splitn(9, ' ');
                let xy = row.nth(1).ok_or(BAD)?;
                let status = if xy.contains('D') {
                    'D'
                } else if xy.contains('A') {
                    'A'
                } else {
                    'M'
                };
                change(status, row.nth(6).ok_or(BAD)?, None)
            }
            Some(b'2') => change(
                'R',
                line.splitn(10, ' ').nth(9).ok_or(BAD)?,
                Some(take(&mut records)?),
            ),
            Some(b'u') => change('U', line.splitn(11, ' ').nth(10).ok_or(BAD)?, None),
            Some(b'?') => change('A', line.strip_prefix("? ").ok_or(BAD)?, None),
            _ => return Err(BAD.into()),
        };
        if visible(&item) {
            if files.len() == FILES {
                return Err(LARGE.into());
            }
            files.push(item);
        }
    }
    let head = match head.ok_or(BAD)? {
        "(initial)" => None,
        oid => Some(oid.to_owned()),
    };
    Ok(Status {
        branch: branch.ok_or(BAD)?,
        head,
        files,
    })
}

pub(super) fn detail(text: &str) -> Result<Detail, String> {
    let mut records = fields(text)?;
    let sha = take(&mut records)?;
    let commit = commit(&mut records, sha)?;
    let message = take(&mut records)?.replace("\r\n", "\n");
    let mut files = Vec::new();
    let mut counts = 0usize;
    // --raw --numstat uses the same diff queue twice, including the original
    // and destination path on renames. Reject any disagreement between them.
    while let Some(row) = records.next() {
        let row = row.strip_prefix('\n').unwrap_or(row);
        if row.starts_with(':') && counts == 0 {
            if files.len() == FILES {
                return Err(LARGE.into());
            }
            let code = row
                .rsplit_once(' ')
                .and_then(|(_, status)| status.chars().next())
                .ok_or(BAD)?;
            let first = take(&mut records)?;
            let file = match code {
                'R' | 'C' => change('R', take(&mut records)?, Some(first)),
                'T' => change('M', first, None),
                'A' | 'D' | 'M' | 'U' => change(code, first, None),
                _ => return Err(BAD.into()),
            };
            files.push(file);
        } else {
            let mut stats = row.splitn(3, '\t');
            let added = stats.next().ok_or(BAD)?;
            let deleted = stats.next().ok_or(BAD)?;
            let path = stats.next().ok_or(BAD)?;
            let file = files.get_mut(counts).ok_or(BAD)?;
            let (old, path) = if path.is_empty() {
                (Some(take(&mut records)?), take(&mut records)?)
            } else {
                (None, path)
            };
            if file.path != path || file.old_path.as_deref() != old {
                return Err(BAD.into());
            }
            if (added, deleted) != ("-", "-") {
                file.added = Some(added.parse().map_err(|_| BAD)?);
                file.deleted = Some(deleted.parse().map_err(|_| BAD)?);
            }
            counts += 1;
        }
    }
    if counts != files.len() {
        return Err(BAD.into());
    }
    files.retain(visible);
    Ok(Detail {
        commit,
        message,
        files,
    })
}
