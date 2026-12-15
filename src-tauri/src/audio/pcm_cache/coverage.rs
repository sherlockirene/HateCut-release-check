//! Validate playable coverage using only the files visible to this read.
//! Never hold an inventory between calls or start decoder work here.
use super::{FRAME_BYTES, SEEK_BLOCK_FRAMES, cached_prefix, io_error, media_key};
use crate::{
    live::Result,
    media::Asset,
    wave::{Range, source_frames},
};
use std::{collections::BTreeMap, path::Path};

pub(crate) fn ready_ranges(root: &Path, asset: &Asset, stream: usize) -> Result<Vec<Range>> {
    Ok(ready_for(root, [((), asset, stream)])?
        .remove(&())
        .unwrap_or_default())
}

// One directory walk per view, not per participating stream. This index lives
// ONLY for this request: even in-place corruption must be caught on the next
// poll. Different asset IDs can reference the same source with different ends.
pub(crate) fn ready_for<'a, K: Ord + Copy>(
    root: &Path,
    tracks: impl IntoIterator<Item = (K, &'a Asset, usize)>,
) -> Result<BTreeMap<K, Vec<Range>>> {
    let mut ranges = BTreeMap::<K, Vec<Range>>::new();
    let mut targets = BTreeMap::<String, Vec<(K, u64)>>::new();
    for (id, asset, stream) in tracks {
        let std::collections::btree_map::Entry::Vacant(entry) = ranges.entry(id) else {
            continue;
        };
        let coverage = entry.insert(Vec::new());
        let length = source_frames(asset)?;
        let key = media_key(asset, stream)?;
        if let Some((_, end)) = cached_prefix(&root.join(format!("{key}.f32le")), 1, length)? {
            coverage.push(Range { start: 0, end });
            if end == length {
                continue;
            }
        }
        targets.entry(key).or_default().push((id, length));
    }
    if targets.is_empty() {
        return Ok(ranges);
    }
    let entries = match root.read_dir() {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(ranges),
        Err(error) => return Err(io_error(error)),
    };
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let Some((key, raw)) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".f32le"))
            .and_then(|s| s.split_once('-'))
        else {
            continue;
        };
        let Some(tracks) = targets.get(key) else {
            continue;
        };
        // Reject signs/leading zeroes, not just values failing u64 parsing.
        if raw != "0" && !matches!(raw.as_bytes().first(), Some(b'1'..=b'9')) {
            continue;
        }
        let Some(start) = raw
            .parse::<u64>()
            .ok()
            .filter(|s| s % SEEK_BLOCK_FRAMES == 0)
        else {
            continue;
        };
        let Ok(info) = entry.metadata() else { continue };
        // DirEntry::metadata does not follow symlinks.
        if !info.is_file() {
            continue;
        }
        for &(id, length) in tracks {
            if start >= length {
                continue;
            }
            let end = (start + SEEK_BLOCK_FRAMES).min(length);
            if info.len() == (end - start) * FRAME_BYTES {
                ranges
                    .get_mut(&id)
                    .expect("requested stream")
                    .push(Range { start, end });
            }
        }
    }
    for coverage in ranges.values_mut() {
        if coverage.len() > 1 {
            coverage.sort_by_key(|range| range.start);
            *coverage = crate::wave::merge_ranges(std::mem::take(coverage).into_iter());
        }
    }
    Ok(ranges)
}
