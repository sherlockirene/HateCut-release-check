//! A cut can park a playback reader for minutes. The single speculative block
//! it already started must finish (or cancel) without that reader being polled.
use super::*;
use std::sync::mpsc;

pub(super) struct Prefetch {
    cancel: mpsc::Sender<()>,
    done: Option<thread::JoinHandle<Result<()>>>,
}

impl Prefetch {
    fn take(&mut self) -> Result<()> {
        self.done
            .take()
            .unwrap()
            .join()
            .map_err(|_| Error::new("PCM_CACHE_IO", "试听缓存准备线程异常退出。"))?
    }
}

impl Drop for Prefetch {
    fn drop(&mut self) {
        if self.done.is_some() {
            let _ = self.cancel.send(());
            let _ = self.take();
        }
    }
}

impl StreamingPcm<'_> {
    pub(super) fn start_prefetch(&self, part: Range) -> Result<Option<(Range, Prefetch)>> {
        let Some(decoder) = self.start_block(part)? else {
            return Ok(None);
        };
        let (cancel, stop) = mpsc::channel();
        let (asset, stream) = (self.asset.clone(), self.stream);
        let (key, path) = (self.key.clone(), self.block_path(part, "f32le"));
        let ticket = flight::Flight::join(&path, part);
        ticket.attach(decoder);
        // The owning reader joins before its project guard is released. Failure
        // to start this helper just drops the speculative decoder and its lock.
        let done = thread::Builder::new()
            .name("pcm-prefetch".into())
            .spawn(move || {
                loop {
                    if stop.try_recv().is_ok() {
                        return Ok(());
                    }
                    if ticket.poll(&asset, stream, &key, part, None)? {
                        return Ok(());
                    }
                    if stop.recv_timeout(Duration::from_millis(4)).is_ok() {
                        return Ok(());
                    }
                }
            });
        Ok(done.ok().map(|done| {
            (
                part,
                Prefetch {
                    cancel,
                    done: Some(done),
                },
            )
        }))
    }

    pub(super) fn keep_prefetch(&mut self) -> Result<()> {
        if let Some((_, task)) = &self.prefetch
            && task.done.as_ref().unwrap().is_finished()
        {
            return self.prefetch.take().unwrap().1.take();
        }
        Ok(())
    }
}

// Called only with the exclusive block lock held. Demanded and lookahead
// blocks must pass the same child exit, exact length and source identity checks.
pub(super) fn publish_if_ready(
    decoder: &mut Decoder,
    asset: &Asset,
    stream: usize,
    key: &str,
    part: Range,
    path: &Path,
) -> Result<bool> {
    let Some(status) = decoder.child.try_wait().map_err(io_error)? else {
        return Ok(false);
    };
    if !status.success()
        || decoder.output.as_file().metadata().map_err(io_error)?.len() != part.len() * FRAME_BYTES
    {
        return Err(Error::new(
            "PCM_SEEK_UNAVAILABLE",
            "无法按区间定位该源音轨。",
        ));
    }
    verify_revision(asset, stream, key)?;
    std::fs::rename(decoder.output.path(), path).map_err(io_error)?;
    let _ = maintain_block_budget(path.parent().unwrap(), path);
    Ok(true)
}
