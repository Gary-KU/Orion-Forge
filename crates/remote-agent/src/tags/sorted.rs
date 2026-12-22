//! Byte offsets are into one already-authorized, open file, so a concurrent
//! publish by rename cannot mix generations during a lookup.
use super::{BAD, Budget, LIMIT, MAX_INDEX, MAX_LINE, record, scan};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

pub(super) const HEADER: &str = "!_TAG_FILE_SORTED\t1\t/0=unsorted, 1=sorted, 2=foldcase/\n";

fn sorted_body(
    input: &mut impl BufRead,
    line: &mut String,
    budget: &Budget<'_>,
) -> Result<Option<u64>, String> {
    let mut sorted = false;
    let mut start = 0;
    loop {
        budget.check()?;
        let len = record(input, line)?;
        if len == 0 || !line.starts_with("!_TAG_") {
            return Ok(sorted.then_some(start));
        }
        if let Some(flags) = line.strip_prefix("!_TAG_FILE_SORTED\t") {
            // A case-folded, conflicting or unknown sort order is not byte order.
            if sorted || flags.split('\t').next() != Some("1") {
                return Ok(None);
            }
            sorted = true;
        }
        start += len;
        if start > MAX_INDEX {
            return Err(LIMIT.into());
        }
    }
}

/// low is always a record boundary. high excludes unexamined record starts,
/// but can be in the middle of a record. Save a possible answer separately
/// so long records and repeated keys never require a backward linear scan.
fn lower_bound(
    input: &mut (impl BufRead + Seek),
    mut low: u64,
    end: u64,
    needle: &str,
    line: &mut String,
    budget: &Budget<'_>,
) -> Result<u64, String> {
    let mut high = end;
    let mut answer = end;
    while low < high {
        budget.check()?;
        let mid = low + (high - low) / 2;
        // Include the preceding byte so that an exact boundary isn't skipped.
        // Probe fragments can start in the middle of UTF-8. Decode only full rows.
        let at = if mid == low {
            input.seek(SeekFrom::Start(low)).map_err(|_| BAD)?;
            low
        } else {
            input.seek(SeekFrom::Start(mid - 1)).map_err(|_| BAD)?;
            let n = input
                .take(MAX_LINE + 1)
                .skip_until(b'\n')
                .map_err(|_| BAD)? as u64;
            if n == 0 || n > MAX_LINE {
                return Err(BAD.into());
            }
            mid - 1 + n
        };
        if at < answer {
            let len = record(input, line)?;
            if len == 0 || at + len > end {
                return Err(BAD.into());
            }
            let (name, _) = line.split_once('\t').ok_or(BAD)?;
            if name < needle {
                low = at + len;
                continue;
            }
            answer = at;
        }
        high = mid;
    }
    Ok(answer)
}

pub(super) fn definitions(
    input: impl Read + Seek,
    needle: &str,
    budget: &Budget<'_>,
    mut visit: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    // Most comparisons need only a single record, not a sequential scan buffer.
    let mut reader = BufReader::with_capacity(4096, input);
    let mut line = String::new();
    let Some(start) = sorted_body(&mut reader, &mut line, budget)? else {
        let mut file = reader.into_inner();
        file.rewind().map_err(|_| BAD)?;
        return scan(file, budget, visit);
    };
    let end = reader.seek(SeekFrom::End(0)).map_err(|_| BAD)?;
    if end > MAX_INDEX {
        return Err(LIMIT.into());
    }
    let mut at = lower_bound(&mut reader, start, end, needle, &mut line, budget)?;
    reader.seek(SeekFrom::Start(at)).map_err(|_| BAD)?;
    while at < end {
        budget.check()?;
        let len = record(&mut reader, &mut line)?;
        if len == 0 || at + len > end {
            return Err(BAD.into());
        }
        if line.split_once('\t').ok_or(BAD)?.0 != needle {
            break;
        }
        visit(&line)?;
        at += len;
    }
    Ok(())
}
