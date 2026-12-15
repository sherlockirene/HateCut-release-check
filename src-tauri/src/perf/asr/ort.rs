//! One diagnostic-only CPU session. Pair chronological model_run events with
//! synchronous worker exchanges; never copy raw event names or profile arguments.
use super::*;
use std::{collections::BTreeMap, path::PathBuf, process::Child, sync::atomic::AtomicU64};

const SIZE_LIMIT: u64 = 192 << 20;
fn bad() -> Error {
    Error::new(
        "PERF_ORT_TRACE",
        "未获得完整、顺序匹配的 CPU 模型轨迹，不能拆分耗时。",
    )
}

pub(crate) struct Profile {
    pub(crate) config: PathBuf,
    shutdown_us: AtomicU64,
}
impl Profile {
    pub(in crate::perf) fn create(root: &Path) -> Result<Self> {
        let dir = root.join("ort");
        fs::create_dir(&dir).map_err(|_| bad())?;
        let config = dir.join("session.cfg");
        let path = dir.to_str().ok_or_else(bad)?;
        if !path.starts_with("/private/tmp/podcast-perf-speech-") || path.contains(['\r', '\n']) {
            return Err(bad());
        }
        fs::write(&config, format!("ProfilingFilePrefix={path}/trace\n")).map_err(|_| bad())?;
        Ok(Self {
            config,
            shutdown_us: AtomicU64::new(0),
        })
    }

    // ORT serializes the trace on destruction. Only the opt-in, dedicated ASR
    // worker is allowed this grace period; all other workers keep their teardown.
    pub(crate) fn finish(&self, child: &mut Child) -> bool {
        let start = Instant::now();
        drop(child.stdin.take());
        while !scope::cancelled() && start.elapsed() < Duration::from_secs(10) {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    self.shutdown_us
                        .store(start.elapsed().as_micros().max(1) as u64, Ordering::Relaxed);
                    return true;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(3)),
                _ => break,
            }
        }
        false
    }

    pub(super) fn report(&self, samples: &[Request]) -> Result<Value> {
        let shutdown = self.shutdown_us.load(Ordering::Relaxed);
        if shutdown == 0 || samples.iter().filter(|s| s.first).count() != 1 {
            return Err(bad());
        }
        let mut path = None;
        for entry in fs::read_dir(self.config.parent().ok_or_else(bad)?).map_err(|_| bad())? {
            let f = entry.map_err(|_| bad())?;
            if f.path() == self.config {
                continue;
            }
            let name = f.file_name();
            if path.is_some()
                || !f.file_type().is_ok_and(|s| s.is_file())
                || !name
                    .to_str()
                    .is_some_and(|s| s.starts_with("trace_") && s.ends_with(".json"))
                || f.metadata().map_err(|_| bad())?.len() > SIZE_LIMIT
            {
                return Err(bad());
            }
            path = Some(f.path());
        }
        let file = fs::read(path.ok_or_else(bad)?).map_err(|_| bad())?;
        let mut report = split(
            &file,
            &samples
                .iter()
                .map(|s| s.trace.decode_ms)
                .collect::<Vec<_>>(),
        )?;
        report["shutdownMs"] = json!(shutdown as f64 / 1000.);
        Ok(report)
    }
}

#[derive(Deserialize)]
struct Event {
    cat: String,
    name: String,
    ts: u64,
    dur: u64,
    args: Option<Args>,
}
#[derive(Deserialize)]
struct Args {
    op_name: Option<String>,
    provider: Option<String>,
}
impl Event {
    fn end(&self) -> Result<u64> {
        self.ts.checked_add(self.dur).ok_or_else(bad)
    }
}
fn kind(op: &str) -> &str {
    match op {
        "DynamicQuantizeMatMul"
        | "MatMul"
        | "MatMulInteger"
        | "Softmax"
        | "LayerNormalization"
        | "Transpose"
        | "Reshape"
        | "Unsqueeze"
        | "Concat"
        | "Gather"
        | "Split"
        | "Where"
        | "Add"
        | "Mul"
        | "Conv"
        | "Relu"
        | "Shape" => op,
        _ => "Other",
    }
}
fn split(bytes: &[u8], decode: &[f64]) -> Result<Value> {
    let mut events: Vec<Event> = serde_json::from_slice(bytes).map_err(|_| bad())?;
    events.sort_by_key(|e| e.ts);
    let sessions = |name: &str| {
        events
            .iter()
            .filter(|e| e.cat == "Session" && e.name == name)
            .collect::<Vec<_>>()
    };
    let runs = sessions("model_run");
    let load = sessions("model_loading_uri");
    let init = sessions("session_initialization");
    if runs.len() != decode.len()
        || runs.is_empty()
        || load.len() != 1
        || init.len() != 1
        || init[0].end()? > runs[0].ts
        || load[0].end()? > runs[0].ts
    {
        return Err(bad());
    }
    let mut nodes = events.iter().filter(|e| e.cat == "Node").peekable();
    let mut requests = vec![];
    let mut end = 0;
    let mut warm_us = 0;
    let mut warm_nodes = BTreeMap::<&str, u64>::new();
    for (i, (run, &decode_ms)) in runs.into_iter().zip(decode).enumerate() {
        let ms = run.dur as f64 / 1000.;
        // Profilers use clocks rounded independently to microseconds.
        if run.ts < end || run.dur == 0 || ms > decode_ms + 0.01 {
            return Err(bad());
        }
        end = run.end()?;
        let mut next = run.ts;
        let mut count = 0;
        let mut busy = 0;
        while let Some(node) = nodes.next_if(|n| n.ts < end) {
            let args = node.args.as_ref().ok_or_else(bad)?;
            if node.ts < next
                || node.end()? > end
                || args.provider.as_deref() != Some("CPUExecutionProvider")
            {
                return Err(bad());
            }
            next = node.end()?;
            let op = kind(args.op_name.as_deref().ok_or_else(bad)?);
            count += 1;
            busy += node.dur;
            if i > 0 {
                *warm_nodes.entry(op).or_default() += node.dur;
            }
        }
        if count == 0 {
            return Err(bad());
        }
        if i > 0 {
            warm_us += run.dur;
        }
        requests.push(
            json!({"modelRunMs":ms,"outsideRunMs":decode_ms-ms,"nodeCount":count,
            "nodeWallMs":busy as f64/1000.}),
        );
    }
    if nodes.next().is_some() {
        return Err(bad());
    }
    let warm = (decode.len() > 1).then(|| {
        let n = (decode.len() - 1) as f64;
        let mean = warm_us as f64 / (1000. * n);
        let node_mean = warm_nodes.values().sum::<u64>() as f64 / (1000. * n);
        let ops: BTreeMap<_, _> = warm_nodes
            .iter()
            .map(|(k, t)| (*k, *t as f64 / (1000. * n)))
            .collect();
        json!({"modelRun":mean,"outsideRun":decode[1..].iter().sum::<f64>()/n-mean,
            "nodeWall":node_mean,"unattributedInRun":mean-node_mean,"ops":ops})
    });
    Ok(
        json!({"modelLoadMs":load[0].dur as f64/1000.,"sessionInitMs":init[0].dur as f64/1000.,
        "warmMeanMs":warm,"requests":requests}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, ts: u64, dur: u64) -> Value {
        json!({"cat":"Session","name":name,"ts":ts,"dur":dur})
    }

    fn node(op: &str, ts: u64, dur: u64) -> Value {
        json!({"cat":"Node","ts":ts,"dur":dur,"name":"private-node",
            "args":{"provider":"CPUExecutionProvider","op_name":op,
                "thread_scheduling_stats":{"worker":{"dur":999999}}}})
    }

    fn fixture() -> Vec<Value> {
        vec![
            session("model_loading_uri", 0, 300),
            session("session_initialization", 350, 400),
            node("MatMul", 1100, 1800),
            session("model_run", 1000, 2000),
            node("DynamicQuantizeMatMul", 4100, 500),
            node("private-op", 4650, 50),
            session("SequentialExecutor::Execute", 4050, 850),
            session("model_run", 4000, 1000),
        ]
    }

    #[test]
    fn pairs_chronologically_and_never_sums_worker_threads_or_nested_executor() {
        let mut data = fixture();
        data.reverse();
        let result = split(&serde_json::to_vec(&data).unwrap(), &[2.5, 1.25]).unwrap();
        assert_eq!(result["requests"][0]["modelRunMs"], 2.);
        assert_eq!(result["requests"][1]["outsideRunMs"], 0.25);
        let warm = &result["warmMeanMs"];
        assert_eq!(warm["ops"]["DynamicQuantizeMatMul"], 0.5);
        assert_eq!(warm["ops"]["Other"], 0.05);
        assert_eq!(warm["nodeWall"], 0.55);
        assert!(warm["ops"]["MatMul"].is_null());
        assert!(!result.to_string().contains("private"));
    }

    #[test]
    fn rejects_unmatched_or_ambiguous_runs() {
        let reject =
            |v: &[Value], d: &[f64]| assert!(split(&serde_json::to_vec(v).unwrap(), d).is_err());
        let data = fixture();
        reject(&data, &[2.5]);
        reject(&data, &[2.5, 0.9]);
        for node in [
            node("Mul", 4450, 300),
            node("Add", 4900, 110),
            node("Add", 6000, 100),
        ] {
            let mut changed = data.clone();
            changed.push(node);
            reject(&changed, &[2.5, 1.25]);
        }
        let mut changed = data.clone();
        changed[2]["args"]["provider"] = json!("unknown");
        reject(&changed, &[2.5, 1.25]);
        let mut changed = data;
        changed[7]["ts"] = json!(2500);
        reject(&changed, &[2.5, 1.25]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn only_private_trace_directories_and_graceful_eof() {
        use std::process::{Command, Stdio};
        let tmp = tempfile::Builder::new()
            .prefix("podcast-perf-speech-")
            .tempdir_in("/private/tmp")
            .unwrap();
        let cfg = Profile::create(tmp.path()).unwrap();
        assert!(cfg.config.starts_with(tmp.path()));
        assert!(cfg.report(&[]).is_err());
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(cfg.finish(&mut child));
        assert!(cfg.shutdown_us.load(Ordering::Relaxed) > 0);
        assert!(child.try_wait().unwrap().unwrap().success());
        let owned = tmp.path().to_path_buf();
        tmp.close().unwrap();
        assert!(!owned.exists());
    }
}
