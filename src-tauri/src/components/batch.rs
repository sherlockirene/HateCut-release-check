//! The desktop and CLI share one mutation lock and an ordered online setup.
use super::*;
use std::sync::{Mutex, mpsc};

const DOWNLOAD_LIMIT: usize = 4;
const SETUP: [(&str, &str); 5] = [
    ("runtime", "推理运行库"),
    ("sensevoice", "语音识别"),
    ("align", "逐字对齐"),
    ("vad", "语音检测"),
    ("punctuate", "智能标点"),
];

pub(super) fn ordered_downloads<T: Send, U: Send>(
    jobs: Vec<T>,
    download: impl Fn(T) -> U + Sync,
    mut install: impl FnMut(U),
) {
    let workers = jobs.len().min(DOWNLOAD_LIMIT);
    let (queue, completions): (Vec<_>, Vec<_>) = jobs
        .into_iter()
        .map(|job| {
            let (send, receive) = mpsc::sync_channel(1);
            ((job, send), receive)
        })
        .unzip();
    let queue = Mutex::new(queue.into_iter());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some((job, send)) = next else { break };
                    let _ = send.send(download(job));
                }
            });
        }
        // Completion can be out of order; activation cannot.
        for result in completions {
            install(result.recv().expect("component download worker stopped"));
        }
    });
}

struct Job<'a> {
    transfer: Transfer<'a>,
    label: &'static str,
    prepared: (tempfile::TempDir, Package),
}

impl Job<'_> {
    fn payloads(&self) -> impl Iterator<Item = (&Entry, Option<Upstream>, u64)> {
        let transfer = &self.transfer;
        let group = models::package(transfer.id);
        let entries = &self.prepared.1.files;
        let selected = names(transfer.id).expect("known setup component");
        let online_speech = github::component_source(transfer.source) && group == "speech";
        let root = Path::new(transfer.source);
        let bundled_tokens = online_speech
            && entries
                .iter()
                .any(|e| e.name == "model.int8.onnx" && upstream(root, group, e).is_some());
        entries.iter().filter_map(move |e| {
            if !selected.contains(&e.name.as_str()) || (bundled_tokens && e.name == "tokens.txt") {
                return None;
            }
            let remote = upstream(root, group, e);
            let bytes = if online_speech && e.name == "vad.onnx" {
                e.size
            } else {
                remote.map_or(e.packed, |u| u.bytes)
            };
            Some((e, remote, bytes))
        })
    }

    fn reserve(&self) -> u64 {
        let expanded: u64 = self
            .prepared
            .1
            .files
            .iter()
            .filter(|e| names(self.transfer.id).unwrap().contains(&e.name.as_str()))
            .map(|e| e.size)
            .sum();
        self.payloads().fold(expanded, |n, (entry, remote, bytes)| {
            let path = part_path(self.transfer.dir, self.transfer.id, entry, remote);
            let cached = fs::symlink_metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= bytes)
                .map_or(0, |m| m.len());
            n.saturating_add(bytes - cached)
        })
    }

    fn download(&self) -> Result<()> {
        let mut transfer = Transfer {
            total: self.payloads().map(|(_, _, bytes)| bytes).sum(),
            ..self.transfer
        };
        let group = models::package(transfer.id);
        transfer.progress(0)?;
        for (entry, remote, bytes) in self.payloads() {
            transfer.fetch_payload(group, entry, remote)?;
            transfer.done += bytes;
            transfer.progress(0)?;
        }
        transfer.stage(0, "ready")?;
        Ok(())
    }
}

fn remember_error(first: &mut Option<Error>, label: &str, error: Error) {
    if first.is_none() {
        let mut error = error;
        error.message = format!("{label}安装未完成。{}", error.message);
        *first = Some(error);
    }
}

pub(super) fn setup(dir: &Path, id: &str, source: &str) -> Result<Value> {
    fs::create_dir_all(dir).map_err(io)?;
    let _lock = operation_lock(dir)?;
    let _ = fs::remove_file(dir.join("setup.pause"));
    let mut first = None;
    let mut jobs = Vec::new();
    let mut speech_manifest = None;
    for (part, label) in SETUP {
        if (id == "speech" && part == "punctuate") || active(part).is_some() {
            continue;
        }
        let _ = fs::remove_file(dir.join(format!("{part}.pause")));
        let transfer = Transfer {
            dir,
            id: part,
            source,
            done: 0,
            total: 0,
            batch: true,
        };
        check_pause(dir, part, true)?;
        let prepared = if models::GROUP.contains(&part) {
            // All four speech rows share the same signed manifest and version.
            (|| {
                let (manifest_dir, package) = match &speech_manifest {
                    Some(manifest) => manifest,
                    None => speech_manifest.insert(transfer.prepare_manifest()?),
                };
                transfer.check_version(package)?;
                let stage = transfer.stage_dir()?;
                for name in ["manifest.json", "signature", "public.pem"] {
                    fs::copy(manifest_dir.path().join(name), stage.path().join(name))
                        .map_err(io)?;
                }
                Ok((stage, package.clone()))
            })()
        } else {
            transfer.prepare()
        };
        match prepared {
            Ok(prepared) => jobs.push(Job {
                transfer,
                label,
                prepared,
            }),
            Err(error) => remember_error(&mut first, label, error),
        }
    }
    if !jobs.is_empty() {
        check_space(
            dir,
            jobs.iter()
                .fold(0_u64, |n, job| n.saturating_add(job.reserve())),
        )?;
    }
    ordered_downloads(
        jobs,
        |job| {
            let result = check_pause(dir, job.transfer.id, true).and_then(|()| job.download());
            (job, result)
        },
        |(job, download)| {
            let Job {
                mut transfer,
                label,
                prepared,
            } = job;
            let part = transfer.id;
            let result = download.and_then(|()| {
                check_pause(dir, part, true)?;
                if part != "runtime" && active("runtime").is_none() {
                    return Err(Error::new("COMPONENT_DEPENDENCY", "请先安装推理运行库。"));
                }
                transfer.install(false, false, Some(prepared)).map(|_| ())
            });
            let _ = fs::remove_file(dir.join(format!("{part}.progress")));
            if let Err(error) = result {
                remember_error(&mut first, label, error);
            }
        },
    );
    check_pause(dir, "setup", true)?;
    first.map_or_else(|| Ok(list(dir)), Err)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    fn headers(stream: &mut TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            request.push_str(&line.to_ascii_lowercase());
        }
        request
    }

    #[test]
    fn paused_batch_download_resumes_and_only_then_activates() {
        let store = tempfile::tempdir().unwrap();
        let dir = store.path();
        let raw = vec![b'x'; 192 * 1024];
        let mut gz = GzEncoder::new(Vec::new(), Compression::none());
        gz.write_all(&raw).unwrap();
        let gz = gz.finish().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let accept = || {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                match listener.accept() {
                    Ok((conn, _)) => {
                        conn.set_nonblocking(false).unwrap();
                        conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
                        return conn;
                    }
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("test download connection: {e}"),
                }
            }
        };
        let source = format!("http://{}", listener.local_addr().unwrap());
        let entry = Entry {
            name: "podcast-speech".into(),
            size: raw.len() as u64,
            packed: gz.len() as u64,
            sha256: Sha256::digest(&raw)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        };
        let part = part_path(dir, "runtime", &entry, None);
        let job = Job {
            transfer: Transfer {
                dir,
                id: "runtime",
                source: &source,
                done: 0,
                total: 0,
                batch: true,
            },
            label: "runtime",
            prepared: (
                tempfile::Builder::new()
                    .prefix("runtime-")
                    .tempdir_in(dir)
                    .unwrap(),
                Package {
                    id: "speech".into(),
                    version: "1.0.0".into(),
                    arch: std::env::consts::ARCH.into(),
                    files: vec![entry],
                },
            ),
        };
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut conn = accept();
                assert!(!headers(&mut conn).contains("range:"));
                write!(conn, "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n\r\n", gz.len()).unwrap();
                conn.write_all(&gz[..65536]).unwrap();
                let deadline = Instant::now() + Duration::from_secs(4);
                while size(&part) < 65536 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let received = size(&part) as usize;
                assert!(received > 0 && received < gz.len());
                fs::write(dir.join("setup.pause"), []).unwrap();
                let mut conn = accept();
                assert!(headers(&mut conn).contains(&format!("range: bytes={received}-")));
                write!(conn, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {received}-{}/{}\r\nContent-Length: {}\r\n\r\n", gz.len() - 1, gz.len(), gz.len() - received).unwrap();
                conn.write_all(&gz[received..]).unwrap();
            });
            assert_eq!(job.download().unwrap_err().code, "COMPONENT_PAUSED");
            assert!(current(dir, "runtime").is_none());
            fs::remove_file(dir.join("setup.pause")).unwrap();
            job.download().unwrap();
            server.join().unwrap();
        });
        assert!(current(dir, "runtime").is_none());
        let Job {
            mut transfer,
            prepared,
            ..
        } = job;
        transfer.install(false, false, Some(prepared)).unwrap();
        let installed = current(dir, "runtime").unwrap();
        assert_eq!(fs::read(installed.join("podcast-speech")).unwrap(), raw);
        assert!(!part.exists());
    }
}
