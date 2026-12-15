// Synthetic signed, executable fixtures only. No user directories, keys,
// installations, model weights, configuration, or network access.
use super::*;
use crate::speech::{Profiles, Request, Worker, performance};
use std::os::unix::fs::{PermissionsExt, symlink};

struct Fixture {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    public: Vec<u8>,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap();
        let key = path.join("fixture-key");
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["genrsa", "-out"])
                .arg(&key)
                .arg("2048")
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        let public = Command::new("/usr/bin/openssl")
            .args(["rsa", "-in"])
            .arg(&key)
            .arg("-pubout")
            .output()
            .unwrap();
        assert!(public.status.success());
        let dir = path.join("components");
        fs::create_dir_all(dir.join("native-profiles")).unwrap();
        Self {
            _tmp: tmp,
            dir,
            public: public.stdout,
        }
    }
    fn package(&self, leaf: &str, tag: &str, arch: &str, provider: &str) -> PathBuf {
        let path = self.dir.join(leaf);
        fs::create_dir_all(&path).unwrap();
        let mut files = vec![];
        for name in names("speech").unwrap() {
            let file = path.join(name);
            if *name == "podcast-speech" {
                fs::write(
                    &file,
                    r#"#!/bin/sh
case "$1" in
    transcribe) test -f "$2/tokens.txt" || exit 3 ;;
    align) test -f "$2/align.onnx" || exit 3 ;;
    vad) test -f "$2/vad.onnx" || exit 3 ;;
    punctuate) test -f "$2/punc.onnx" || exit 3 ;;
    *) exit 4 ;;
esac
while IFS= read -r request; do
    if [ "$1" = transcribe ]; then
        printf '{"items":[{"text":"%s-%s","startMs":0,"endMs":1}]}\n' 'TAG' "$(cat "$2/tokens.txt")"
    else
        echo '{"items":[]}'
    fi
done
"#
                    .replace("TAG", tag),
                )
                .unwrap();
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            } else {
                fs::write(&file, tag).unwrap();
            }
            files.push(
                json!({"name":name,"sha256":digest(&file).unwrap(),"size":size(&file),"packed":1}),
            );
        }
        let mut body = json!({"id":"speech","arch":arch,"version":"1.0.4","files":files});
        if !provider.is_empty() {
            body["provider"] = provider.into();
        }
        let manifest = path.join("manifest.json");
        fs::write(&manifest, body.to_string()).unwrap();
        fs::write(path.join("public.pem"), &self.public).unwrap();
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["dgst", "-sha256", "-sign"])
                .arg(self.dir.parent().unwrap().join("fixture-key"))
                .arg("-out")
                .arg(path.join("signature"))
                .arg(&manifest)
                .status()
                .unwrap()
                .success()
        );
        path
    }
    fn punctuation(&self) {
        let dir = self.dir.join("punctuate-current");
        fs::create_dir(&dir).unwrap();
        let model = dir.join("punc.onnx");
        fs::write(&model, "P").unwrap();
        let manifest = dir.join("manifest.json");
        fs::write(
            &manifest,
            json!({"id":"punctuate","arch":std::env::consts::ARCH,"version":"1.0.1",
            "files":[{"name":"punc.onnx","sha256":digest(&model).unwrap(),"size":1,"packed":1}]})
            .to_string(),
        )
        .unwrap();
        fs::write(dir.join("public.pem"), &self.public).unwrap();
        assert!(
            Command::new("/usr/bin/openssl")
                .args(["dgst", "-sha256", "-sign"])
                .arg(self.dir.parent().unwrap().join("fixture-key"))
                .arg("-out")
                .arg(dir.join("signature"))
                .arg(&manifest)
                .status()
                .unwrap()
                .success()
        );
        fs::write(pointer(&self.dir, "punctuate"), "punctuate-current").unwrap();
    }
    fn add(&self, name: &str, tag: &str) -> PathBuf {
        self.package(
            &format!("native-profiles/{name}"),
            tag,
            std::env::consts::ARCH,
            "onnx-cpu",
        )
    }
    fn split(&self) {
        for id in models::GROUP {
            let leaf = format!("{id}-current");
            let dir = self.package(&leaf, "A", std::env::consts::ARCH, "");
            for file in names("speech").unwrap() {
                if !names(id).unwrap().contains(file) {
                    fs::remove_file(dir.join(file)).unwrap();
                }
            }
            fs::write(pointer(&self.dir, id), leaf).unwrap();
        }
    }
    fn list(&self) -> Value {
        registry_at(&self.dir, None, &self.public, None).unwrap()
    }
    fn select(&self, id: &str) -> Result<Value> {
        registry_at(&self.dir, Some(id), &self.public, None)
    }
    fn route(&self) -> Route {
        resolve(&self.dir, &self.public).unwrap()
    }
}

fn transcribe(profiles: &Profiles) -> String {
    let audio = Path::new("private.wav");
    profiles.bind_timings();
    if let Some(timer) = performance::start() {
        performance::prepared(audio, 16000, timer.elapsed());
    }
    let mut worker = Worker::start(&profiles.transcribe).unwrap();
    worker
        .infer(
            Request::Transcribe {
                audio,
                owned_start_ms: 0,
                owned_end_ms: 1,
            },
            || false,
        )
        .unwrap()[0]
        .text
        .clone()
}

#[test]
fn native_switch_uses_worker_and_models_together_groups_timings_and_rejects_busy() {
    let f = Fixture::new();
    f.split();
    assert!(f.list()["automatic"].as_str().unwrap().contains("1.0.4"));
    assert!(!f.dir.join(CHOICE).exists());
    let alt = f.add("beta", "B");
    let report = f.list();
    assert_eq!(report["profiles"].as_array().unwrap().len(), 2);
    let a = report["profiles"][0]["id"].as_str().unwrap();
    let b = report["profiles"][1]["id"].as_str().unwrap();
    assert_eq!(report["current"], a);
    assert_ne!(a, b);
    let project = f.dir.join("test-project");
    performance::snapshot(&project, performance::Action::Start);
    let _scope = performance::enter(&project);
    let first = Profiles::from_native(f.route());
    assert_eq!(transcribe(&first), "A-A");
    let shared = File::open(&f.dir).unwrap();
    shared.try_lock_shared().unwrap();
    assert_eq!(f.select(b).unwrap_err().code, "PROFILE_BUSY");
    assert!(!f.dir.join(CHOICE).exists());
    drop(shared);
    let installing = operation_lock(&f.dir).unwrap();
    assert_eq!(f.select(b).unwrap_err().code, "PROFILE_BUSY");
    drop(installing);
    assert_eq!(f.select(b).unwrap()["current"], b);
    assert_eq!(fs::read_to_string(f.dir.join(CHOICE)).unwrap(), b);
    assert_eq!(f.route().runtime, alt);
    let next = Profiles::from_native(f.route());
    assert!(
        first.transcribe != next.transcribe && first.align != next.align && first.vad != next.vad
    );
    assert_eq!(transcribe(&next), "B-B");
    let output = performance::snapshot(&project, performance::Action::Stop);
    if performance::available() {
        let text = output.text();
        assert!(text.contains(&a[..8]) && text.contains(&b[..8]) && text.contains("worker"));
        assert_eq!(text.matches("speech_audio_proxy").count(), 2);
        assert_eq!(text.matches("transcribe").count(), 2);
        assert!(
            !text.contains("private")
                && !text.contains("native-profiles")
                && !text.contains("test-project")
        );
    }
    // A changed file of identical length must invalidate cached authorization.
    fs::write(alt.join("tokens.txt"), "X").unwrap();
    assert_eq!(f.list()["fallback"], true);
    assert_eq!(transcribe(&Profiles::from_native(f.route())), "A-A");
    assert_eq!(f.select(b).unwrap_err().code, "PROFILE_UNAVAILABLE");
    assert_eq!(fs::read_to_string(f.dir.join(CHOICE)).unwrap(), b);
    assert_eq!(f.select("auto").unwrap()["fallback"], false);
    assert!(!f.dir.join(CHOICE).exists());
}

#[test]
fn only_distinct_complete_compatible_signed_profiles_are_selectable() {
    let f = Fixture::new();
    f.split();
    let duplicate = f.add("duplicate", "A");
    f.package(
        "native-profiles/wrong",
        "C",
        if cfg!(target_arch = "x86_64") {
            "aarch64"
        } else {
            "x86_64"
        },
        "",
    );
    f.package(
        "native-profiles/future",
        "D",
        std::env::consts::ARCH,
        "core-ml",
    );
    let incomplete = f.add("partial", "E");
    fs::remove_file(incomplete.join("align.onnx")).unwrap();
    let unsigned = f.add("unsigned", "F");
    fs::write(unsigned.join("signature"), "not-a-signature").unwrap();
    let broken = f.add("incompatible", "G");
    fs::set_permissions(
        broken.join("podcast-speech"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let linked = f.add("linked", "H");
    fs::remove_file(linked.join("tokens.txt")).unwrap();
    symlink(duplicate.join("tokens.txt"), linked.join("tokens.txt")).unwrap();
    let arbitrary = f.add("extra", "I");
    fs::write(arbitrary.join("extra.dylib"), "unexpected").unwrap();
    let unrelated = f.package("runtime-staging", "J", std::env::consts::ARCH, "");
    symlink(unrelated, f.dir.join("native-profiles/link")).unwrap();
    let report = f.list();
    assert_eq!(report["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(
        f.select(report["current"].as_str().unwrap())
            .unwrap_err()
            .code,
        "PROFILE_UNAVAILABLE"
    );
    assert!(!f.dir.join(CHOICE).exists());
    assert!(
        registry_at(&f.dir, None, TRUSTED, None).unwrap()["profiles"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn default_keeps_optional_and_mixed_slots_but_does_not_offer_them_as_alternatives() {
    let f = Fixture::new();
    f.split();
    let old = f.route().identity;
    f.add("beta", "B");
    let another = f.package("align-mixed", "C", std::env::consts::ARCH, "");
    for name in names("speech").unwrap() {
        if *name != "align.onnx" {
            fs::remove_file(another.join(name)).unwrap();
        }
    }
    fs::write(pointer(&f.dir, "align"), "align-mixed").unwrap();
    assert_eq!(f.list()["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(f.route().align.as_deref(), Some(another.as_path()));
    assert_ne!(f.route().identity, old);
    let full = f.route().identity;
    fs::remove_file(pointer(&f.dir, "vad")).unwrap();
    assert!(f.route().vad.is_none());
    assert_ne!(f.route().identity, full);
    let punc = f.dir.join("punctuate-current");
    fs::create_dir(&punc).unwrap();
    fs::write(punc.join("punc.onnx"), "test").unwrap();
    fs::write(pointer(&f.dir, "punctuate"), "punctuate-current").unwrap();
    let with_punctuation = f.route().identity;
    assert_eq!(f.route().punctuate, Some(punc));
    fs::remove_file(pointer(&f.dir, "punctuate")).unwrap();
    assert_ne!(f.route().identity, with_punctuation);
    fs::remove_file(pointer(&f.dir, "runtime")).unwrap();
    assert!(resolve(&f.dir, &f.public).is_none());
}

#[test]
fn combined_bundle_and_punctuation_use_one_id_but_distinct_measured_configuration() {
    let f = Fixture::new();
    f.split();
    let standalone = f.package("speech-complete", "B", std::env::consts::ARCH, "");
    fs::write(pointer(&f.dir, "speech"), "speech-complete").unwrap();
    f.punctuation();
    let report = f.list();
    assert_eq!(report["profiles"].as_array().unwrap().len(), 2);
    let id = report["profiles"][1]["id"].as_str().unwrap();
    assert_eq!(f.select(id).unwrap()["current"], id);
    let route = f.route();
    assert_eq!(route.runtime, standalone);
    assert_eq!(route.punctuate, Some(f.dir.join("punctuate-current")));
    fs::remove_file(pointer(&f.dir, "punctuate")).unwrap();
    assert_eq!(f.list()["current"], id);
    let without = f.route();
    assert_eq!(without.runtime, standalone);
    assert!(without.punctuate.is_none());
    assert_ne!(route.identity, without.identity);
    assert_eq!(f.select("auto").unwrap()["current"], report["current"]);
    assert_eq!(f.route().runtime, f.dir.join("runtime-current"));
}

fn python_fixture(f: &Fixture) -> PathBuf {
    let base = f.dir.parent().unwrap();
    let bin = base.join("venv/bin/python");
    let site = base.join("venv/lib/python3.12/site-packages");
    let weights = base.join("models");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("scripts");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(
        &bin,
        r#"#!/bin/sh
[ "$1" = '-u' ] || exit 4
[ "$3" = 'transcribe' ] || exit 5
while IFS= read -r request; do
  printf '{"items":[{"text":"python-%s","startMs":0,"endMs":1}]}\n' "$(cat "$4/tokens.txt")"
done
"#,
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(base.join("venv/pyvenv.cfg"), "test only").unwrap();
    for dep in [
        "sherpa_onnx",
        "numpy",
        "funasr",
        "torch",
        "faster_whisper",
        "onnxruntime",
    ] {
        fs::create_dir_all(site.join(dep)).unwrap();
        fs::write(site.join(dep).join("__init__.py"), "").unwrap();
    }
    fs::create_dir_all(site.join("faster_whisper/assets")).unwrap();
    fs::write(site.join("faster_whisper/assets/silero_vad_v6.onnx"), "vad").unwrap();
    fs::create_dir(&weights).unwrap();
    for file in ["tokens.txt", "model.int8.onnx", "config.yaml", "model.pt"] {
        fs::write(weights.join(file), "X").unwrap();
    }
    let profile =
        |args: Value| json!({"program":bin,"args":args,"model":"private-label-do-not-report"});
    let config = base.join("speech.json");
    fs::write(&config,json!({
        "transcribe":profile(json!(["-u",scripts.join("speech-worker.py"),"transcribe",weights,"--provider","sensevoice"])),
        "align":profile(json!(["-u",scripts.join("speech-worker.py"),"align",weights])),
        "vad":profile(json!(["-u",scripts.join("vad-worker.py")])),
        "punctuate":profile(json!(["-u",scripts.join("punctuation-worker.py"),weights]))
    }).to_string()).unwrap();
    config
}

#[test]
fn native_python_native_selects_real_ipc_paths_and_separates_measurements() {
    let f = Fixture::new();
    f.split();
    let config = python_fixture(&f);
    let original = fs::read(&config).unwrap();
    let select = |id| registry_at(&f.dir, id, &f.public, Some(&config));
    let load = || engine(&f.dir, &f.public, Some(&config)).unwrap().unwrap();
    let choices = select(None).unwrap();
    assert_eq!(choices["python"]["available"], true);
    assert!(choices["current"].is_null());
    assert!(
        choices["automatic"]
            .as_str()
            .unwrap()
            .starts_with("原生 ONNX")
    );
    let project = f.dir.join("audit.podedit");
    performance::snapshot(&project, performance::Action::Start);
    let _scope = performance::enter(&project);
    let native = load();
    assert_eq!(transcribe(&native), "A-A");
    let job = File::open(&f.dir).unwrap();
    job.try_lock_shared().unwrap();
    assert_eq!(select(Some("python")).unwrap_err().code, "PROFILE_BUSY");
    assert!(!f.dir.join(CHOICE).exists());
    drop(job);
    assert_eq!(select(Some("python")).unwrap()["current"], "python");
    assert_eq!(fs::read_to_string(f.dir.join(CHOICE)).unwrap(), "python");
    assert_eq!(select(None).unwrap()["python"]["pinned"], true);
    let python = load();
    assert!(
        python.transcribe != native.transcribe
            && python.align != native.align
            && python.vad != native.vad
    );
    assert!(python.punctuate.is_some());
    assert_eq!(transcribe(&python), "python-X");
    // Same config text and model name; changing a weight must start a fresh group.
    fs::write(config.parent().unwrap().join("models/tokens.txt"), "XY").unwrap();
    let changed = load();
    assert!(python.transcribe != changed.transcribe);
    assert_eq!(transcribe(&changed), "python-XY");
    assert_eq!(select(Some("auto")).unwrap()["python"]["pinned"], false);
    assert!(!f.dir.join(CHOICE).exists());
    assert_eq!(transcribe(&load()), "A-A");
    let report = performance::snapshot(&project, performance::Action::Stop);
    if performance::available() {
        let text = report.text();
        assert!(text.contains("Python") && text.contains("原生 ONNX"));
        assert_eq!(text.matches("speech_audio_proxy").count(), 3);
        assert_eq!(text.matches("transcribe").count(), 3);
        assert!(
            !text.contains("private")
                && !text.contains("speech-worker.py")
                && !text.contains("audit.podedit")
        );
        let rows = serde_json::to_value(&report).unwrap();
        assert!(rows["rows"].as_array().unwrap().iter().all(|r| r["count"]
            == if r["backend"].as_str().unwrap().contains("Python") {
                1
            } else {
                2
            }));
    }
    assert_eq!(fs::read(config).unwrap(), original);
}

#[test]
fn stale_python_is_explained_and_falls_back_without_launching_invalid_configuration() {
    let f = Fixture::new();
    f.split();
    let config = python_fixture(&f);
    let base = config.parent().unwrap();
    let select = |id| registry_at(&f.dir, id, &f.public, Some(&config));
    select(Some("python")).unwrap();
    for (rel, why) in [
        ("models/model.pt", "对齐"),
        (
            "venv/lib/python3.12/site-packages/funasr/__init__.py",
            "依赖",
        ),
        (
            "venv/lib/python3.12/site-packages/faster_whisper/assets/silero_vad_v6.onnx",
            "检测",
        ),
        ("models/model.int8.onnx", "转写"),
        ("venv/bin/python", "虚拟环境"),
    ] {
        let original = base.join(rel);
        let moved = base.join("held");
        fs::rename(&original, &moved).unwrap();
        let info = select(None).unwrap();
        assert_eq!(info["fallback"], true);
        assert_eq!(info["python"]["available"], false);
        assert!(info["python"]["reason"].as_str().unwrap().contains(why));
        assert_eq!(
            select(Some("python")).unwrap_err().code,
            "PROFILE_UNAVAILABLE"
        );
        assert_eq!(
            transcribe(&engine(&f.dir, &f.public, Some(&config)).unwrap().unwrap()),
            "A-A"
        );
        fs::rename(&moved, &original).unwrap();
    }
    let mut unknown: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    unknown["align"]["args"] = json!(["-c", "arbitrary"]);
    fs::write(&config, unknown.to_string()).unwrap();
    assert_eq!(select(None).unwrap()["python"]["available"], false);
    fs::remove_file(pointer(&f.dir, "runtime")).unwrap();
    assert!(
        matches!(engine(&f.dir,&f.public,Some(&config)),Err(e) if e.code=="PROFILE_UNAVAILABLE")
    );
    assert_eq!(select(Some("auto")).unwrap()["fallback"], false);
}
