//! The last ASR input can satisfy a contained alignment window. Retain only
//! the app's own fixed-format PCM16 payload, not a reader, project lock or path.
use super::*;
use std::{cell::RefCell, path::Path, sync::Arc};

pub(super) struct Proxy {
    revision: String,
    asset: String,
    stream: usize,
    start: u64,
    data: Vec<u8>,
}
thread_local! { static INPUT:RefCell<Option<Arc<Proxy>>>=const{RefCell::new(None)}; }

pub(super) fn bind(proxy: Option<Arc<Proxy>>) {
    INPUT.set(proxy);
}

impl Proxy {
    pub(super) fn load(
        wav: &Path,
        chunk: &Chunk,
        window: Range<u64>,
        revision: String,
    ) -> Option<Arc<Self>> {
        let start = wave::to_frame(window.start);
        let count = (wave::to_frame(window.end).checked_sub(start)? / 3) as usize;
        if count > 28 * 16000 || count == 0 {
            return None;
        }
        let bytes = std::fs::read(wav).ok()?;
        if bytes.len() != 44 + count * 2
            || &bytes[..4] != b"RIFF"
            || &bytes[8..40]
                != b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data"
            || bytes[40..44] != ((count * 2) as u32).to_le_bytes()
        {
            return None;
        }
        Some(Arc::new(Self {
            revision,
            asset: chunk.asset.clone(),
            stream: chunk.stream,
            start,
            data: bytes,
        }))
    }
    fn extract(
        &self,
        asset: &str,
        stream: usize,
        key: &str,
        start: u64,
        samples: usize,
    ) -> Option<Vec<u8>> {
        if self.asset != asset || self.stream != stream || self.revision != key {
            return None;
        }
        let shift = start.checked_sub(self.start)?;
        if shift % 3 != 0 {
            return None;
        }
        let begin = (shift / 3).checked_mul(2)?.checked_add(44)? as usize;
        let end = begin.checked_add(samples.checked_mul(2)?)?;
        self.data.get(begin..end).map(<[u8]>::to_vec)
    }
}

pub(super) fn slice(asset: &Asset, stream: usize, start: u64, samples: usize) -> Option<Vec<u8>> {
    INPUT.with_borrow(|input| {
        let input = input.as_ref()?;
        let key = crate::pcm_cache::media_key(asset, stream).ok()?;
        let result = input.extract(&asset.id, stream, &key, start, samples)?;
        (crate::pcm_cache::media_key(asset, stream).ok()? == key).then_some(result)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::AlignmentStatus;
    use std::process::Command;
    #[test]
    fn same_clock_subwindows_equal_original_wav_and_stale_offsets_fall_back() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("pcm.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=48000:d=3"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let asset = Asset {
            id: "fixture".into(),
            media: crate::media::probe(&path).unwrap(),
            path,
            alignment_status: AlignmentStatus::Pending,
            aligned_streams: vec![],
        };
        let cache = t.path().join("cache");
        let chunk = Chunk {
            id: 1,
            asset: asset.id.clone(),
            stream: 0,
            start: 500_000,
            end: 1_750_000,
            source: source_key(&asset).unwrap(),
            cues: Cues(vec![]),
        };
        let key = crate::pcm_cache::media_key(&asset, 0).unwrap();
        let window = 250_000..2_500_000;
        let source = speech_audio(&cache, &asset, 0, window.clone(), || false).unwrap();
        let partial = speech_audio(&cache, &asset, 0, chunk.start..chunk.end, || false).unwrap();
        let input = Proxy::load(source.path(), &chunk, window.clone(), key.clone()).unwrap();
        let p = wave::to_frame(chunk.start);
        assert!(input.extract("fixture", 0, &key, p, 20000).is_some());
        assert!(input.extract("fixture", 0, &key, p + 1, 20000).is_none());
        assert!(input.extract("fixture", 0, &key, p + 2, 20000).is_none());
        assert!(input.extract("fixture", 0, &key, p, 32001).is_none());
        assert!(input.extract("fixture", 0, &key, p, 32000).is_some());
        assert!(input.extract("fixture", 1, &key, p, 1).is_none());
        assert!(input.extract("other", 0, &key, p, 1).is_none());
        assert!(input.extract("fixture", 0, "other", p, 1).is_none());
        bind(Some(input));
        let sliced = speech_audio(&cache, &asset, 0, chunk.start..chunk.end, || false).unwrap();
        assert!(std::fs::read(partial.path()).unwrap() == std::fs::read(sliced.path()).unwrap());
        assert!(speech_audio(&cache, &asset, 0, chunk.start..chunk.end, || true).is_err());
        bind(None);
        let mut invalid = std::fs::read(source.path()).unwrap();
        for at in [22, 24, 34, 40] {
            invalid[at] ^= 1;
            std::fs::write(source.path(), &invalid).unwrap();
            assert!(Proxy::load(source.path(), &chunk, window.clone(), key.clone()).is_none());
            invalid[at] ^= 1;
        }
    }
}
