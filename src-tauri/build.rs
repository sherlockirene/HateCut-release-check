use std::env;

fn setting(name: &str) -> String {
    println!("cargo:rerun-if-env-changed={name}");
    env::var(name).unwrap_or_default()
}

fn repository(slug: &str) -> bool {
    let Some((owner, name)) = slug.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && owner.len() <= 39
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && !matches!(name, "" | "." | "..")
        && name.len() <= 100
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(hatecut_internal)");
    println!("cargo:rustc-check-cfg=cfg(hatecut_release_check)");
    println!("cargo:rustc-check-cfg=cfg(hatecut_manual_preview)");
    // Only a validated tag build or the isolated verification workflow may
    // opt a client into updates. A checkout, PR or repository slug alone cannot.
    let mut updates = String::new();
    let mut components = String::new();
    let mut oss = String::new();
    let mut key = String::new();
    let release = setting("HATECUT_RELEASE_BUILD");
    let release_check = setting("HATECUT_RELEASE_CHECK_BUILD");
    if setting("HATECUT_MANUAL_PREVIEW_BUILD") == "1" {
        assert!(
            release.is_empty() && release_check.is_empty(),
            "manual preview must not enable publishing or A/B"
        );
        assert_eq!(setting("GITHUB_ACTIONS"), "true");
        assert_eq!(setting("GITHUB_SERVER_URL"), "https://github.com");
        assert_eq!(setting("GITHUB_EVENT_NAME"), "workflow_dispatch");
        assert_eq!(setting("GITHUB_REF"), "refs/heads/main");
        assert_eq!(setting("GITHUB_ACTOR"), "sherlockirene");
        assert_eq!(
            setting("GITHUB_REPOSITORY"),
            "sherlockirene/HateCut-release-check"
        );
        assert_eq!(setting("GITHUB_REPOSITORY_ID"), "1498260482");
        assert_eq!(
            setting("GITHUB_WORKFLOW_REF"),
            "sherlockirene/HateCut-release-check/.github/workflows/manual-preview.yml@refs/heads/main"
        );
        assert!(matches!(
            setting("CARGO_CFG_TARGET_ARCH").as_str(),
            "x86_64" | "aarch64"
        ));
        assert_eq!(setting("CARGO_FEATURE_INTEL_ARTIFACT_PREVIEW"), "1");
        println!("cargo:rustc-cfg=hatecut_manual_preview");
    } else if release_check == "1" {
        assert!(release.is_empty(), "separate verification channel required");
        assert_eq!(setting("GITHUB_ACTIONS"), "true");
        assert_eq!(setting("GITHUB_SERVER_URL"), "https://github.com");
        assert_eq!(setting("GITHUB_EVENT_NAME"), "workflow_dispatch");
        assert_eq!(setting("GITHUB_REF"), "refs/heads/main");
        assert_eq!(setting("GITHUB_ACTOR"), "sherlockirene");
        assert_eq!(
            setting("GITHUB_REPOSITORY"),
            "sherlockirene/HateCut-release-check"
        );
        assert_eq!(setting("GITHUB_REPOSITORY_ID"), "1498260482");
        assert_eq!(setting("HATECUT_REPO_FORK"), "false");
        assert_eq!(setting("HATECUT_REPO_PRIVATE"), "false");
        assert!(matches!(
            setting("CARGO_CFG_TARGET_ARCH").as_str(),
            "x86_64" | "aarch64"
        ));
        assert_eq!(
            setting("GITHUB_WORKFLOW_REF"),
            "sherlockirene/HateCut-release-check/.github/workflows/intel-release-check.yml@refs/heads/main"
        );
        assert!(matches!(env!("CARGO_PKG_VERSION"), "0.1.1701" | "0.1.1702"));
        assert_eq!(setting("CARGO_FEATURE_INTEL_ARTIFACT_PREVIEW"), "1");
        let keys =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/release-check");
        let update_key = keys.join("updater.pub");
        let component_key = keys.join("components.pem");
        println!("cargo:rerun-if-changed={}", update_key.display());
        println!("cargo:rerun-if-changed={}", component_key.display());
        key = std::fs::read_to_string(update_key)
            .expect("verification updater public key")
            .trim()
            .to_owned();
        assert!(!key.is_empty() && component_key.is_file());
        println!(
            "cargo:rustc-env=HATECUT_CLIENT_COMPONENT_KEY={}",
            component_key.display()
        );
        println!("cargo:rustc-cfg=hatecut_release_check");
        updates = setting("GITHUB_REPOSITORY");
        components = updates.clone();
    } else if release == "1" {
        let channel = setting("HATECUT_RELEASE_CHANNEL");
        let internal = channel == "internal";
        assert!(internal || channel == "public", "missing release channel");
        assert_eq!(setting("GITHUB_ACTIONS"), "true");
        assert_eq!(setting("GITHUB_SERVER_URL"), "https://github.com");
        assert_eq!(setting("GITHUB_EVENT_NAME"), "push");
        assert_eq!(setting("HATECUT_REPO_FORK"), "false");
        assert_eq!(
            setting("HATECUT_REPO_PRIVATE"),
            if internal { "true" } else { "false" }
        );
        let tag = format!("refs/tags/v{}", env!("CARGO_PKG_VERSION"));
        let reference = setting("GITHUB_REF");
        assert!(
            reference == tag
                || (internal
                    && reference
                        .strip_prefix(&(tag + "-beta."))
                        .is_some_and(|v| v.parse::<u32>().is_ok_and(|n| n > 0)))
        );
        updates = setting("GITHUB_REPOSITORY");
        assert!(repository(&updates), "invalid GitHub repository");
        components = setting("HATECUT_COMPONENT_REPOSITORY");
        assert!(
            components.is_empty() || repository(&components),
            "invalid component repository"
        );
        if internal {
            println!("cargo:rustc-cfg=hatecut_internal");
            let bucket = setting("HATECUT_OSS_BUCKET");
            if !bucket.is_empty() {
                assert!(
                    bucket
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                );
                oss = format!(
                    "https://{bucket}.oss-cn-hangzhou.aliyuncs.com/podcast-desktop/releases"
                );
            }
        } else {
            key = setting("HATECUT_UPDATER_PUBLIC_KEY");
            assert!(
                (64..=2048).contains(&key.len())
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)),
                "missing public update key"
            );
        }
    }
    println!("cargo:rustc-env=HATECUT_CLIENT_KEY={key}");
    println!("cargo:rustc-env=HATECUT_CLIENT_REPO={updates}");
    println!("cargo:rustc-env=HATECUT_CLIENT_COMPONENTS={components}");
    println!("cargo:rustc-env=HATECUT_CLIENT_OSS={oss}");
    tauri_build::build()
}
