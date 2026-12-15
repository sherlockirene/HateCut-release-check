//! Offline, fixed presets for the signed ARM bundle. Neither arguments nor
//! environment variables can select a worker, component location or output file.
use super::*;
use sha2::{Digest, Sha256};
use std::fs;
mod csv;

const REFERENCE: &str = include_str!("../../../docs/spec/assets/speech-pipeline-matrix-302s.csv");
const QUICK: &str = "144,144j,144j,144,144,144j";
const MATRIX: &str = concat!(
    "144,244,162j,262j,242,142,264j,164j,142j,242j,164,264,244j,144j,262,162,",
    "162,262,144j,244j,264,164,242j,142j,164j,264j,142,242,262j,162j,244,144,",
    "242j,142j,264,164,144j,244j,162,262,244,144,262j,162j,164j,264j,142,242"
);

pub(super) fn plan(quick: bool) -> &'static str {
    if quick { QUICK } else { MATRIX }
}

fn bad() -> Error {
    Error::new(
        "PERF_PRESET",
        format!(
            "需要带匹配诊断工具的 Apple Silicon 版 {}，请使用应用内置的 podcastctl。",
            crate::product_name()
        ),
    )
}
fn receipt_error() -> Error {
    Error::new(
        "PERF_RECEIPT",
        "无法验证四个模型的线程、准备过程或三次跳听。请使用有足够语音的五分钟原片（第 0 流）。",
    )
}
fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
fn hash(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}
pub(super) fn worker() -> Result<(Vec<u8>, &'static str)> {
    if !cfg!(all(
        target_os = "macos",
        target_arch = "aarch64",
        not(debug_assertions),
        feature = "speech-perf-preview"
    )) {
        return Err(bad());
    }
    let digest = option_env!("PODCAST_ARM_MATRIX_SHA256").ok_or_else(bad)?;
    let program = std::env::current_exe()
        .map_err(|_| bad())?
        .with_file_name("PodcastMedia")
        .join("podcast-speech");
    let meta = fs::symlink_metadata(&program).map_err(|_| bad())?;
    if !meta.is_file() || meta.len() > 4 << 20 {
        return Err(bad());
    }
    let bytes = fs::read(program).map_err(|_| bad())?;
    if hash(&bytes) != digest {
        return Err(bad());
    }
    Ok((bytes, digest))
}

// benchmark() has already verified the signed component and installed bytes.
// Pin the exact known ABI too: never bind a guessed or partially compatible one.
pub(super) fn verify_runtime(runtime: &Path) -> Result<()> {
    let err = || {
        Error::new(
            "PERF_ABI",
            "此矩阵仅支持已验证的 Apple Silicon 原生 ONNX 1.0.3 运行库，不会替换组件。",
        )
    };
    let data = fs::read(runtime.join("manifest.json")).map_err(|_| err())?;
    let doc: Value = serde_json::from_slice(&data).map_err(|_| err())?;
    let files = doc["files"].as_array().ok_or_else(err)?;
    if doc["arch"] != "aarch64"
        || doc["version"] != "1.0.3"
        || ![
            (
                "libonnxruntime.dylib",
                "e6c9a98afeffd7c628e8203960ee6790019299f68806404d1765156fd496d85b",
            ),
            (
                "libsherpa-onnx-c-api.dylib",
                "72fe6150a47e3cd4d2e6fd6c37e522b5c36f0a59547050df47e9cbb8297161a4",
            ),
        ]
        .iter()
        .all(|(name, sha)| {
            files
                .iter()
                .any(|entry| entry["name"] == *name && entry["sha256"] == *sha)
        })
    {
        return Err(err());
    }
    Ok(())
}

pub fn check(quick: bool) -> Result<Value> {
    let (_, digest) = worker()?;
    let count = matrix::parse(plan(quick))?.len();
    Ok(
        json!({"rounds": count,"arch":std::env::consts::ARCH,"workerSha256":digest,"referenceRows":REFERENCE.lines().count()-1,
             "check":"bundled-worker-and-plan-only","requiredComponent":"1.0.3"}),
    )
}
pub(super) fn receipt(row: &Value, c: matrix::Case) -> Result<()> {
    let s = &row["schedule"];
    let events = row["timeline"]["events"]
        .as_array()
        .ok_or_else(receipt_error)?;
    let seek: Vec<_> = events
        .iter()
        .filter(|e| e["lane"] == "seek")
        .map(|e| e["label"].as_str().unwrap_or(""))
        .collect();
    let models = json!({"transcribe":c.asr,"align":c.align,"vad":1,"punctuate":1});
    if row["pipeline"] != true
        || s["lookaheadWindows"] != c.windows
        || s["simulatedSeek"] != c.seek
        || s["evidence"] != "worker_reply"
        || s["threads"] != models
        || !["transcribe", "align", "vad", "punctuate"]
            .iter()
            .all(|&op| s["workerPeakRssBytes"][op].as_u64().is_some_and(|v| v > 0))
        || (if c.seek {
            seek != ["jump", "repeat", "jump", "repeat", "jump", "repeat"]
        } else {
            !seek.is_empty()
        })
    {
        return Err(receipt_error());
    }
    Ok(())
}

fn save_err() -> Error {
    Error::new(
        "PERF_SAVE",
        "无法保存本地测试结果，请检查下载目录的权限和可用空间。",
    )
}
fn machine(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn run(input: &Path, quick: bool) -> Result<Value> {
    check(quick)?;
    let name = if quick { "quick" } else { "matrix" };
    let output = std::env::home_dir().ok_or_else(save_err)?.join("Downloads");
    let out = tempfile::Builder::new()
        .prefix("PodcastResults-")
        .tempdir_in(output)
        .map_err(|_| save_err())?;
    let changed = || Error::new("PERF_INPUT", "素材不可读或已改变，停止比较。");
    let id = || {
        let m = input.metadata().map_err(|_| changed())?;
        if !m.is_file() {
            return Err(changed());
        }
        Ok((
            crate::agent::identity(input).map_err(|_| changed())?,
            m.len(),
            m.modified().ok(),
        ))
    };
    let before = id()?;
    let result = speech(input, Some(0), 1, Comparison::Preset(quick))?;
    let rows = csv::render(&result)?;
    let mut digest = Sha256::new();
    let mut file = fs::File::open(input).map_err(|_| changed())?;
    use std::io::Read;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|_| changed())?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    if id()? != before {
        return Err(changed());
    }
    let doc = json!({"schemaVersion":1,"ok":true,"result":result,
        "machine":{"cpu":machine("/usr/sbin/sysctl",&["-n","machdep.cpu.brand_string"]),
                   "macOS":machine("/usr/bin/sw_vers",&["-productVersion"]),
                   "inputSha256":hex(&digest.finalize()),
                   "sherpaOnnx":"1.13.4","onnxRuntime":"1.24.4"}});
    let file =
        fs::File::create_new(out.path().join(format!("{name}.json"))).map_err(|_| save_err())?;
    serde_json::to_writer(file, &doc).map_err(|_| save_err())?;
    for (file, body) in [
        (format!("{name}.csv"), rows.as_str()),
        ("intel-matrix.csv".to_string(), REFERENCE),
    ] {
        fs::write(out.path().join(file), body).map_err(|_| save_err())?;
    }
    let dir = out.keep();
    let folder = dir.file_name().unwrap().to_string_lossy();
    eprintln!("结果已保存到「下载」/{folder}/：{name}.json、{name}.csv 和 intel-matrix.csv。");
    eprintln!(
        "Intel 参照为调试构建、ONNX 1.0.4；本机为正式构建、ONNX 1.0.3。差异不能只归因于芯片。"
    );
    if result["durationUs"] != 302881000 {
        eprintln!("时长与参考片不同，不能当作严格同源对比。");
    }
    if result["matches"] != true || result["hasFailuresOrReview"] == true {
        eprintln!("有输出差异、失败或待复核任务，请检查结果；相对一致不代表绝对正确。");
    }
    Ok(
        json!({"directory": format!("~/Downloads/{folder}"),"preset":name,
               "rounds":result["rounds"].as_array().unwrap().len(),"matches":result["matches"],
               "hasFailuresOrReview":result["hasFailuresOrReview"],"profile":result["profile"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_error_identifies_current_product() {
        let config: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert!(
            bad()
                .message
                .contains(config["productName"].as_str().unwrap())
        );
    }
    #[test]
    fn fixed_plans_and_intel_csv_match() {
        let plan = matrix::parse(MATRIX).unwrap();
        assert_eq!(plan.len(), 48);
        assert_eq!(matrix::parse(QUICK).unwrap().len(), 6);
        let intel: Vec<_> = REFERENCE
            .lines()
            .skip(1)
            .map(|row| {
                let f: Vec<_> = row.split(',').collect();
                format!(
                    "{}{}{}{}",
                    f[2],
                    f[3],
                    f[4],
                    if f[7] == "1" { "j" } else { "" }
                )
            })
            .collect();
        assert_eq!(intel.join(","), MATRIX);
    }
    #[test]
    fn preset_rejects_wrong_abi_before_launch() {
        let tmp = tempfile::tempdir().unwrap();
        for arch in ["x86_64", "aarch64"] {
            fs::write(
                tmp.path().join("manifest.json"),
                json!({"version":"1.0.3","arch":arch,"files":[]}).to_string(),
            )
            .unwrap();
            assert_eq!(verify_runtime(tmp.path()).unwrap_err().code, "PERF_ABI");
        }
    }
    #[test]
    fn receipts_need_actual_models_and_both_sides_of_every_jump() {
        let mut r = json!({"pipeline":true,"schedule":{"evidence":"worker_reply","simulatedSeek":false,"lookaheadWindows":1,
        "threads":{"transcribe":4,"align":4,"vad":1,"punctuate":1},
        "workerPeakRssBytes":{"transcribe":10,"align":20,"vad":30,"punctuate":40}},
        "timeline":{"events":[]}
        });
        let c = matrix::parse("144,144j").unwrap();
        assert!(receipt(&r, c[0]).is_ok());
        r["schedule"]["threads"]["align"] = json!(2);
        assert!(receipt(&r, c[0]).is_err());
        r["schedule"]["threads"]["align"] = json!(4);
        r["schedule"]["simulatedSeek"] = json!(true);
        assert!(receipt(&r, c[1]).is_err());
        r["timeline"]["events"] = json!(
            ["jump", "repeat"]
                .repeat(3)
                .iter()
                .map(|s| json!({"lane":"seek","label":s}))
                .collect::<Vec<_>>()
        );
        assert!(receipt(&r, c[1]).is_ok());
    }
    #[test]
    #[ignore = "explicitly provide a prior local anonymous Intel matrix JSON"]
    fn replay_anonymous_reference() {
        let p = std::env::var_os("PODCAST_MATRIX_REFERENCE_JSON").unwrap();
        let src: Value = serde_json::from_slice(&fs::read(p).unwrap()).unwrap();
        let result = &src["result"];
        let plan = matrix::parse(MATRIX).unwrap();
        for (row, c) in result["rounds"].as_array().unwrap().iter().zip(plan) {
            receipt(row, c).unwrap();
        }
        let actual = csv::render(result).unwrap();
        assert_eq!(actual.lines().count(), REFERENCE.lines().count());
        for (a, b) in actual.lines().zip(REFERENCE.lines()).skip(1) {
            for (x, y) in a.split(',').zip(b.split(',')) {
                if x != y {
                    assert!(
                        (x.parse::<f64>().unwrap() - y.parse::<f64>().unwrap()).abs() < 0.000001,
                        "{x} != {y}"
                    );
                }
            }
        }
    }
}
