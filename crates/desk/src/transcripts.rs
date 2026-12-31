//! Bounded transcript sampling shared by Claude Code and WorkBuddy.
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const KIB: usize = 1024;
const HEAD: usize = 64 * KIB;

pub(crate) fn window(rank: usize) -> usize {
    if rank < 8 {
        4096 * KIB
    } else {
        256 * KIB
    }
}

// Preserve the opening title and recent turns. Discard both partial records
// around a gap and do not attempt to follow parent UUIDs across that gap.
pub(crate) fn sample(path: &Path, limit: usize) -> anyhow::Result<(Vec<u8>, Option<usize>)> {
    sample_parts(trellis_local::storage::open_regular(path)?, HEAD, limit)
}

pub(crate) fn sample_parts(
    mut file: fs::File,
    head: usize,
    limit: usize,
) -> anyhow::Result<(Vec<u8>, Option<usize>)> {
    anyhow::ensure!(limit > head && head != 0, "读取范围过小");
    let size = file.metadata()?.len();
    let mut data = vec![];
    if size <= limit as u64 {
        file.take(limit as u64).read_to_end(&mut data)?;
        return Ok((data, None));
    }
    (&mut file).take(head as u64).read_to_end(&mut data)?;
    let gap = data.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
    data.truncate(gap);
    let tail = (limit - head) as u64;
    file.seek(SeekFrom::Start(size - tail))?;
    file.take(tail).read_to_end(&mut data)?;
    let first = data[gap..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(data.len(), |n| gap + n + 1);
    data.drain(gap..first);
    Ok((data, Some(gap)))
}
