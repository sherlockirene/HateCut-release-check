//! The directory is for accounting only. Mutations go through the window's own
//! persistent WebKit store, never a path or a blanket browsing-data reset.
const UNAVAILABLE: &str = "无法确认当前窗口的 WebKit 磁盘缓存，只能查看占用。";

pub(super) async fn namespace(webview: &tauri::WebviewWindow) -> Option<&'static str> {
    access(webview, false).await.ok()
}

pub(super) async fn clear_disk_cache(webview: tauri::WebviewWindow) -> Result<(), String> {
    access(&webview, true).await.map(|_| ())
}

#[cfg(not(target_os = "macos"))]
async fn access(_: &tauri::WebviewWindow, _: bool) -> Result<&'static str, String> {
    Err(UNAVAILABLE.into())
}

// WebKit's WebsiteDataStoreCocoa.mm uses applicationOrProcessIdentifier()
// for a non-containerized default store. Don't fall back to a process name
// when an unknown bundle ID is present, or infer identity from disk contents.
#[cfg(any(target_os = "macos", test))]
fn matching_namespace(
    bundle: Option<&str>,
    process: &str,
    persistent_default: bool,
    home: &std::path::Path,
    caches: &std::path::Path,
) -> Option<&'static str> {
    if !persistent_default
        || !home.is_absolute()
        || home
            .components()
            .any(|part| part.as_os_str() == "Containers")
        || caches != home.join("Library/Caches")
    {
        return None;
    }
    match bundle {
        Some(super::ID) => Some(super::ID),
        None if process == "podcast-desktop" => Some("podcast-desktop"),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn live_store(
    view: &tauri::webview::PlatformWebview,
) -> Option<(
    &'static str,
    objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore>,
)> {
    use objc2_foundation::{
        NSBundle, NSProcessInfo, NSSearchPathDirectory, NSSearchPathDomainMask,
        NSSearchPathForDirectoriesInDomains,
    };
    use objc2_web_kit::{WKWebView, WKWebsiteDataStore};

    let main = objc2::MainThreadMarker::new()?;
    if std::env::var_os("APP_SANDBOX_CONTAINER_ID").is_some() {
        return None;
    }
    // SAFETY: Tauri retains this WKWebView for the with_webview callback.
    // Never take ownership of the raw pointer or move it off the main thread.
    let (store, persistent_default) = unsafe {
        let webview = view.inner().cast::<WKWebView>().as_ref()?;
        let store = webview.configuration().websiteDataStore();
        let default_store = WKWebsiteDataStore::defaultDataStore(main);
        let matches = store.isPersistent() && std::ptr::eq(&*store, &*default_store);
        (store, matches)
    };
    let caches = NSSearchPathForDirectoriesInDomains(
        NSSearchPathDirectory::CachesDirectory,
        NSSearchPathDomainMask::UserDomainMask,
        true,
    )
    .firstObject()?;
    let bundle = NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|id| id.to_string());
    let name = matching_namespace(
        bundle.as_deref(),
        &NSProcessInfo::processInfo().processName().to_string(),
        persistent_default,
        &std::env::home_dir()?,
        std::path::Path::new(&caches.to_string()),
    )?;
    Some((name, store))
}

#[cfg(target_os = "macos")]
async fn access(webview: &tauri::WebviewWindow, clear: bool) -> Result<&'static str, String> {
    use objc2_foundation::{NSDate, NSSet};
    use objc2_web_kit::WKWebsiteDataTypeDiskCache;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    let (tx, rx) = mpsc::channel();
    webview
        .with_webview(move |view| {
            let Some((name, store)) = live_store(&view) else {
                return; // Dropping the sender returns UNAVAILABLE.
            };
            if !clear {
                let _ = tx.send(name);
                return;
            }
            // A stalled UI must not start a cleanup after the caller has timed out.
            if Instant::now() >= deadline {
                return;
            }
            let done = block2::RcBlock::new(move || {
                let _ = tx.send(name);
            });
            // SAFETY: main-thread persistent store above, macOS 10.11+ API.
            // WebKit copies the completion block. It owns only the channel sender
            // and a static name, so a late completion is harmless.
            unsafe {
                let types = NSSet::setWithObject(WKWebsiteDataTypeDiskCache);
                store.removeDataOfTypes_modifiedSince_completionHandler(
                    &types,
                    &NSDate::distantPast(),
                    &done,
                );
            }
        })
        .map_err(|_| UNAVAILABLE.to_owned())?;

    // Never wait on the UI thread: WebKit completes on that same thread.
    tauri::async_runtime::spawn_blocking(move || {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    })
    .await
    .map_err(|_| UNAVAILABLE.to_owned())?
    .map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => {
            "未收到 WebKit 完成通知，操作可能仍在进行。请稍后刷新查看。".to_owned()
        }
        mpsc::RecvTimeoutError::Disconnected => UNAVAILABLE.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::matching_namespace;
    use std::path::Path;

    const BUNDLE: &str = "com.podcasteditor.desktop";
    const DEV: &str = "podcast-desktop";

    #[test]
    fn webkit_uses_bundle_first_and_never_guesses_from_other_versions() {
        let lookup = |bundle, process| {
            matching_namespace(
                bundle,
                process,
                true,
                Path::new("/User"),
                Path::new("/User/Library/Caches"),
            )
        };
        assert_eq!(lookup(Some(BUNDLE), DEV), Some(BUNDLE));
        assert_eq!(lookup(None, DEV), Some(DEV));
        assert_eq!(lookup(Some("other.app"), DEV), None);
        assert_eq!(lookup(Some(DEV), DEV), None);
        assert_eq!(lookup(None, "podcastctl"), None);
        assert_eq!(lookup(None, BUNDLE), None);
    }

    #[test]
    fn webkit_unknown_store_or_cache_location_is_read_only() {
        let home = Path::new("/User");
        let caches = home.join("Library/Caches");
        assert_eq!(
            matching_namespace(Some(BUNDLE), DEV, false, home, &caches),
            None
        );
        assert_eq!(
            matching_namespace(Some(BUNDLE), DEV, true, home, Path::new("/other/Caches")),
            None
        );
        let container = home.join("Library/Containers/app/Data");
        assert_eq!(
            matching_namespace(
                Some(BUNDLE),
                DEV,
                true,
                &container,
                &container.join("Library/Caches")
            ),
            None
        );
    }
}
