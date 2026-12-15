//! A developer build can pin a separate instrumented ASR executable. The
//! production loader, installed component directory and preferences never change.
//! Neither CLI flags nor the runtime environment accept an executable path.
pub(crate) mod ort;
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, sync::Mutex};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Trace {
    threads: u8,
    init_ms: f64,
    read_ms: f64,
    accept_ms: f64,
    decode_ms: f64,
    result_ms: f64,
    request_cpu_ms: f64,
    process_cpu_ms: f64,
    peak_rss_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    first: bool,
    exchange_ms: f64,
    // A signed difference, not IPC: remaining startup may overlap the first request.
    residual_ms: f64,
    #[serde(flatten)]
    trace: Trace,
}

pub(crate) struct Diagnostic {
    pub(crate) threads: u8,
    pub(crate) program: std::path::PathBuf,
    pub(crate) ort: Option<ort::Profile>,
    pub(crate) digest: &'static str,
    samples: Mutex<Vec<Request>>,
}

pub(crate) fn unavailable() -> Error {
    Error::new(
        "PERF_ASR_DIAGNOSTIC",
        "需要匹配当前原生运行库的独立诊断构建。",
    )
}

pub(crate) fn ready() -> bool {
    option_env!("PODCAST_DIAG_FA").is_none() && pinned_program()
}
fn pinned_program() -> bool {
    cfg!(all(target_os = "macos", debug_assertions))
        && option_env!("PODCAST_DIAG_ASR_SHA256").is_some()
        && option_env!("PODCAST_DIAG_ASR_PROGRAM").is_some()
        && option_env!("PODCAST_DIAG_ASR_RUNTIME").is_some()
}

fn invalid() -> Error {
    Error::new(
        "PERF_ASR_TRACE",
        "诊断请求、线程数或计时回执不一致，停止比较。",
    )
}

impl Diagnostic {
    // This worker runs only inside the fresh, private trial directory. Libraries
    // come from the verified component route, never from command-line paths.
    #[cfg(target_os = "macos")]
    pub(super) fn bundled(runtime: &Path, dir: &Path) -> Result<Self> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (bytes, digest) = super::preset::worker()?;
        let program = dir.join("podcast-speech");
        symlink(runtime, dir.join("runtime")).map_err(|_| unavailable())?;
        fs::write(&program, bytes).map_err(|_| unavailable())?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700))
            .map_err(|_| unavailable())?;
        Ok(Self {
            threads: 4,
            program,
            digest,
            ort: None,
            samples: Default::default(),
        })
    }

    pub(super) fn pinned(runtime: &Path, six: bool) -> Result<Self> {
        if !pinned_program()
            || Some(runtime.to_str().ok_or_else(unavailable)?)
                != option_env!("PODCAST_DIAG_ASR_RUNTIME")
        {
            return Err(unavailable());
        }
        let program = option_env!("PODCAST_DIAG_ASR_PROGRAM").ok_or_else(unavailable)?;
        let digest = option_env!("PODCAST_DIAG_ASR_SHA256").ok_or_else(unavailable)?;
        let path = Path::new(program);
        if !path.is_absolute()
            || !fs::symlink_metadata(path).is_ok_and(|s| s.is_file() && s.len() <= 4 << 20)
            || Sha256::digest(fs::read(path).map_err(|_| unavailable())?)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                != digest
        {
            return Err(unavailable());
        }
        Ok(Self {
            threads: if six { 6 } else { 4 },
            program: program.into(),
            digest,
            ort: None,
            samples: Default::default(),
        })
    }

    pub(crate) fn record(&self, first: bool, exchange_ms: f64, value: Option<Value>) -> Result<()> {
        let trace: Trace =
            serde_json::from_value(value.ok_or_else(invalid)?).map_err(|_| invalid())?;
        if self.threads != trace.threads
            || (trace.init_ms > 0.) != first
            || trace.peak_rss_bytes == 0
            || [
                trace.init_ms,
                trace.read_ms,
                trace.accept_ms,
                trace.decode_ms,
                trace.result_ms,
                trace.request_cpu_ms,
                trace.process_cpu_ms,
                exchange_ms,
            ]
            .iter()
            .any(|ms| !ms.is_finite() || *ms < 0.)
        {
            return Err(invalid());
        }
        let residual_ms = exchange_ms
            - trace.init_ms
            - trace.read_ms
            - trace.accept_ms
            - trace.decode_ms
            - trace.result_ms;
        self.samples.lock().map_err(|_| invalid())?.push(Request {
            first,
            exchange_ms,
            residual_ms,
            trace,
        });
        Ok(())
    }

    pub(super) fn report(&self, stages: &Value) -> Result<Value> {
        let samples = self.samples.lock().map_err(|_| invalid())?;
        let count = |group: &str| {
            stages[group]
                .as_array()?
                .iter()
                .find(|row| row["event"] == "transcribe")?["count"]
                .as_u64()
        };
        if samples.is_empty()
            || ["requests", "successful"]
                .into_iter()
                .any(|g| count(g) != Some(samples.len() as u64))
        {
            return Err(invalid());
        }
        let mut cpu = 0.;
        let mut request_cpu = 0.;
        let mut peak = 0;
        let mut warm = Vec::new();
        for (i, sample) in samples.iter().enumerate() {
            if i == 0 && !sample.first {
                return Err(invalid());
            }
            if !sample.first {
                warm.push(sample);
            }
            if samples.get(i + 1).is_none_or(|next| next.first) {
                cpu += sample.trace.process_cpu_ms;
            }
            request_cpu += sample.trace.request_cpu_ms;
            peak = peak.max(sample.trace.peak_rss_bytes);
        }
        let average = |f: fn(&Request) -> f64| {
            (!warm.is_empty()).then(|| warm.iter().map(|s| f(s)).sum::<f64>() / warm.len() as f64)
        };
        let mut report = json!({
            "threads":self.threads,"workerSha256":self.digest,"peakRssBytes":peak,
            "processCpuMs":cpu,"requestCpuMs":request_cpu,
            "warmCount":warm.len(),"warmMeanMs":{
                "read":average(|s|s.trace.read_ms),"accept":average(|s|s.trace.accept_ms),
                "decode":average(|s|s.trace.decode_ms),"result":average(|s|s.trace.result_ms),
                "residual":average(|s|s.residual_ms),"exchange":average(|s|s.exchange_ms),
                "requestCpu":average(|s|s.trace.request_cpu_ms)
            },
            "requests": &*samples
        });
        if let Some(ort) = &self.ort {
            report["ort"] = ort.report(&samples)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diag() -> Diagnostic {
        Diagnostic {
            threads: 4,
            program: "/never-read".into(),
            digest: "pinned",
            ort: None,
            samples: Default::default(),
        }
    }
    fn trace(init: f64, cpu: f64) -> Value {
        json!({"threads":4,"initMs":init,"readMs":1.,"acceptMs":2.,"decodeMs":20.,"resultMs":1.,
            "requestCpuMs":40.,"processCpuMs":cpu,"peakRssBytes":1000})
    }
    fn stages(n: usize) -> Value {
        let count = [json!({"event":"transcribe","count":n})];
        json!({"requests":count,"successful":count})
    }
    #[test]
    fn split_accounts_for_startup_and_each_worker_once() {
        let d = diag();
        d.record(true, 33., Some(trace(10., 80.))).unwrap();
        d.record(false, 26., Some(trace(0., 130.))).unwrap();
        d.record(true, 36., Some(trace(11., 75.))).unwrap();
        let data = d.report(&stages(3)).unwrap();
        assert_eq!(data["warmCount"], 1);
        assert_eq!(data["processCpuMs"], 205.);
        assert_eq!(data["requestCpuMs"], 120.);
        assert_eq!(data["warmMeanMs"]["decode"], 20.);
        assert_eq!(data["warmMeanMs"]["residual"], 2.);
        assert_eq!(data["requests"][0]["residualMs"], -1.);
        assert!(!data.to_string().contains("never-read"));
        assert!(d.report(&stages(4)).is_err());
    }
    #[test]
    fn requires_exact_numeric_reply_and_actual_config() {
        let d = diag();
        assert!(d.record(true, 33., None).is_err());
        for (field, value) in [
            ("threads", json!(6)),
            ("initMs", json!(0)),
            ("readMs", json!(-1)),
            ("text", json!("private")),
        ] {
            let mut bad = trace(10., 80.);
            bad[field] = value;
            assert!(d.record(true, 33., Some(bad)).is_err());
        }
        assert!(d.report(&stages(0)).is_err());
    }
}
