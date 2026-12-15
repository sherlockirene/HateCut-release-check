//! Only the desktop creates demo files. Nothing on the wire can name a path.
use crate::{
    agent::identity,
    live::{Result, Store},
    timeline::EditCommand,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) struct Fixture {
    _dir: tempfile::TempDir,
    pub path: PathBuf,
    pub revision: u64,
    id: String,
    source: PathBuf,
    source_id: String,
    modified: std::time::SystemTime,
}

impl Fixture {
    pub fn create() -> Option<Self> {
        let dir = tempfile::Builder::new()
            .prefix("podcast-live-demo-")
            .tempdir()
            .ok()?;
        let root = dir.path().canonicalize().ok()?;
        let path = root.join("临时演示.podedit");
        let source = root.join("测试信号.wav");
        signal(&source).ok()?;
        let store = prepare(&path, &source).ok()?;
        Some(Self {
            _dir: dir,
            revision: store.snapshot().ok()?.audio_revision(),
            id: identity(&path).ok()?,
            source_id: identity(&source).ok()?,
            modified: source.metadata().ok()?.modified().ok()?,
            path,
            source,
        })
    }

    pub fn valid(&self) -> bool {
        identity(&self.path).ok().as_ref() == Some(&self.id)
            && identity(&self.source).ok().as_ref() == Some(&self.source_id)
            && self.source.metadata().and_then(|m| m.modified()).ok() == Some(self.modified)
            && Store::open(&self.path).and_then(|store| store.snapshot()).is_ok_and(|snapshot| {
                snapshot.audio_revision() == self.revision
                    && matches!(&snapshot.assets[..], [a] if a.path == self.source && a.id == "asset-1" && a.media.primary_stream_index == 0)
            })
    }
}

fn prepare(path: &Path, source: &Path) -> Result<Store> {
    let store = Store::create_empty(path)?;
    store.timeline_compose(store.snapshot()?.revision, vec![])?;
    let asset = store.add_asset(source, Some(0))?;
    store.timeline_edit(
        store.snapshot()?.revision,
        EditCommand::InsertAsset {
            asset_id: asset.id.clone(),
            stream: Some(0),
            at_frame: 0,
        },
    )?;
    // Normal editor mount calls prepare automatically. Hold this one track until
    // the UI actually receives Start, instead of racing an automatic first run.
    store.speech_pause(&asset.id, 0)?;
    store.speech_enqueue(&asset.id, 0)?;
    Ok(store)
}

// A non-silent, pulsed test signal with an obvious waveform. No speech, personal
// recordings, network synthesis, playback or external command input.
fn signal(path: &Path) -> io::Result<()> {
    const HZ: u32 = 48_000;
    const BYTES: u32 = 96 * HZ * 2;
    let mut wav = io::BufWriter::new(fs::File::create_new(path)?);
    wav.write_all(b"RIFF")?;
    wav.write_all(&(36 + BYTES).to_le_bytes())?;
    wav.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0")?;
    wav.write_all(&HZ.to_le_bytes())?;
    wav.write_all(&(2 * HZ).to_le_bytes())?;
    wav.write_all(b"\x02\0\x10\0data")?;
    wav.write_all(&BYTES.to_le_bytes())?;
    let mut block = Vec::with_capacity(8 * HZ as usize);
    for amp in [6200., 2600., 8700., 0.] {
        for i in 0..HZ {
            let angle = std::f32::consts::TAU * i as f32 / HZ as f32;
            let val = amp * (angle * 196.).sin() * (angle * 2.).sin();
            block.extend_from_slice(&(val as i16).to_le_bytes());
        }
    }
    for _ in 0..24 {
        wav.write_all(&block)?;
    }
    wav.flush()
}
