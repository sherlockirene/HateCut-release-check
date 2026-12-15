//! Observe Wry 0.58.2 without replacing the scheme handler, WK delegate,
//! asset provider or CSP. Only two pre-commit span sites, no events/formatter.
use super::{COMMITTED, RECORD, Record, Step, startup_clock};
use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
};
use tauri::{
    Assets, Wry,
    utils::assets::{AssetKey, AssetsIter, CspHash},
};
use tracing::{
    Event, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record as Fields},
    subscriber::Interest,
};

const TARGET: &str = "wry::wkwebview::class::url_scheme_handler";
const TASK: &str = "wry::custom_protocol::handle";
const CALL: &str = "wry::custom_protocol::call_handler";

pub(super) fn instrument(mut context: tauri::Context<Wry>) -> tauri::Context<Wry> {
    // Never replace an existing host subscriber. Without these sites, only
    // the local asset measurement is available and the other slots stay null.
    let _ = tracing::subscriber::set_global_default(Probe::new(RECORD.clone()));
    context.assets = Box::new(TimedAssets {
        inner: context.assets,
        data: RECORD.clone(),
    });
    context
}

type Data = Arc<Mutex<Record>>;
#[derive(Default)]
pub(super) struct Request {
    pending: Option<(u64, ThreadId, f64)>,
    home: bool,
    ambiguous: bool,
    responding: Option<ThreadId>,
    reply_id: Option<u64>,
}

#[derive(Default)]
struct IsHome(bool);
impl Visit for IsHome {
    fn record_str(&mut self, field: &Field, value: &str) {
        // Only the boolean survives. No URI, formatting, external logging or
        // storage (including for IPC and subresource requests).
        self.0 = field.name() == "uri"
            && matches!(
                value,
                "tauri://localhost" | "tauri://localhost/" | "tauri://localhost/index.html"
            );
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

struct Probe {
    next: AtomicU64,
    data: Data,
}
impl Probe {
    fn new(data: Data) -> Self {
        Self {
            next: AtomicU64::new(1),
            data,
        }
    }
    fn relevant(meta: &Metadata<'_>) -> bool {
        meta.is_span() && meta.target() == TARGET && matches!(meta.name(), TASK | CALL)
    }
}

impl Subscriber for Probe {
    fn register_callsite(&self, meta: &'static Metadata<'static>) -> Interest {
        if Self::relevant(meta) {
            Interest::sometimes()
        } else {
            Interest::never()
        }
    }
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        !COMMITTED.load(Ordering::Acquire) && Self::relevant(meta)
    }
    fn new_span(&self, attrs: &Attributes<'_>) -> Id {
        let now = startup_clock();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let here = thread::current().id();
        if let Ok(mut r) = self.data.lock() {
            if attrs.metadata().name() == TASK {
                // At WK startURLSchemeTask the URI is still empty. Wry
                // populates it before calling the registered handler.
                // No request ID crosses Tauri's spawn. If another scheme
                // task starts before the reply, do not guess which returned.
                if r.marks[Step::Dispatch as usize].is_some()
                    && r.marks[Step::Handoff as usize].is_none()
                {
                    r.request.ambiguous = true;
                    r.request.responding = None;
                }
                r.request.pending = Some((id, here, now));
                r.request.home = false;
            } else if r.request.home && r.request.pending.is_some_and(|(_, t, _)| t == here) {
                r.mark(Step::Dispatch, now);
                r.request.home = false;
            } else if r.request.responding == Some(here) && r.request.reply_id.is_none() {
                // Wry uses an identically named span on the return path.
                // Tauri 2.13.0 desktop protocol/tauri.rs builds the response
                // and invokes the responder synchronously after Assets::get,
                // with no yield. Match only that worker, not a parent span.
                r.request.reply_id = Some(id);
                r.mark(Step::Handoff, now);
            }
        }
        Id::from_u64(id)
    }
    fn record(&self, span: &Id, fields: &Fields<'_>) {
        let mut home = IsHome::default();
        fields.record(&mut home);
        if !home.0 {
            return;
        }
        if let Ok(mut r) = self.data.lock() {
            if let Some((id, _, time)) = r.request.pending {
                if id == span.into_u64() && r.marks[Step::Scheme as usize].is_none() {
                    r.mark(Step::Scheme, time);
                    r.request.home = true;
                }
            }
        }
    }
    fn exit(&self, span: &Id) {
        let now = startup_clock();
        if let Ok(mut r) = self.data.lock() {
            if r.request
                .pending
                .is_some_and(|(id, _, _)| id == span.into_u64())
            {
                r.request.pending = None;
                r.request.home = false;
            } else if r.request.reply_id == Some(span.into_u64()) {
                r.mark(Step::Returned, now);
            }
        }
    }
    fn event(&self, _: &Event<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
}

struct TimedAssets {
    inner: Box<dyn Assets<Wry>>,
    data: Data,
}
impl Assets<Wry> for TimedAssets {
    fn setup(&self, app: &tauri::App<Wry>) {
        self.inner.setup(app)
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        self.inner.iter()
    }
    fn csp_hashes(&self, key: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        self.inner.csp_hashes(key)
    }
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        if COMMITTED.load(Ordering::Acquire) || key.as_ref() != "/index.html" {
            return self.inner.get(key);
        }
        let first = self.data.lock().is_ok_and(|mut r| {
            if r.request.ambiguous
                || r.navigations != 0
                || r.marks[Step::HtmlStart as usize].is_some()
            {
                return false;
            }
            r.mark(Step::HtmlStart, startup_clock());
            true
        });
        let bytes = self.inner.get(key);
        let now = startup_clock();
        if first && bytes.is_some() {
            if let Ok(mut r) = self.data.lock() {
                r.mark(Step::HtmlReady, now);
                if !r.request.ambiguous && r.marks[Step::Dispatch as usize].is_some() {
                    r.request.responding = Some(thread::current().id());
                }
            }
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing::dispatcher::{Dispatch, with_default};

    struct Embedded;
    impl Assets<Wry> for Embedded {
        fn iter(&self) -> Box<AssetsIter<'_>> {
            Box::new(std::iter::once((
                Cow::Borrowed("/index.html"),
                Cow::Borrowed(&b"fixture"[..]),
            )))
        }
        fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
            Box::new(std::iter::once(CspHash::Script("sentinel")))
        }
        fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
            self.iter()
                .find(|(name, _)| name == key.as_ref())
                .map(|(_, bytes)| bytes)
        }
    }

    // Reproduce the locked Wry span sequence through the real tracing API,
    // with the Tauri responder on a different thread. No app/window launched.
    fn call() {
        let _span = tracing::info_span!(target:TARGET, CALL).entered();
    }
    fn task(uri: &str) {
        let span =
            tracing::info_span!(target:TARGET,parent:None,TASK,uri=tracing::field::Empty).entered();
        span.record("uri", uri.to_owned());
        call();
    }
    #[test]
    fn ambiguous_tasks_do_not_manufacture_a_handoff() {
        let data = Data::default();
        let d = Dispatch::new(Probe::new(data.clone()));
        let assets = TimedAssets {
            inner: Box::new(Embedded),
            data: data.clone(),
        };
        with_default(&d, || {
            task("tauri://localhost/");
            assert!(assets.get(&AssetKey::from("index.html")).is_some());
            task("tauri://localhost/other.js");
            call();
        });
        let r = data.lock().unwrap();
        assert!(r.marks[Step::HtmlReady as usize].is_some());
        assert!(r.marks[Step::Handoff as usize].is_none());
        assert!(r.marks[Step::Returned as usize].is_none());
    }

    #[test]
    fn matches_only_home_and_its_own_response_preserving_the_asset_provider() {
        let data = Data::default();
        let d = Dispatch::new(Probe::new(data.clone()));
        let assets = TimedAssets {
            inner: Box::new(Embedded),
            data: data.clone(),
        };
        let index = AssetKey::from("index.html");
        assert_eq!(assets.iter().count(), 1);
        assert!(matches!(
            assets.csp_hashes(&index).next(),
            Some(CspHash::Script("sentinel"))
        ));
        assert!(assets.get(&AssetKey::from("missing.js")).is_none());
        with_default(&d, || {
            task("ipc://localhost/not-startup");
            task("tauri://localhost/private/index.html");
            task("tauri://localhost/index.html?test=not-startup");
            assert!(data.lock().unwrap().marks.iter().all(Option::is_none));
            task("tauri://localhost/");
            call(); // even the right callsite is insufficient before get
            assert!(data.lock().unwrap().marks[Step::Handoff as usize].is_none());
        });
        thread::scope(|s| {
            s.spawn(|| {
                with_default(&d, || {
                    assert_eq!(assets.get(&index).unwrap().as_ref(), b"fixture");
                    thread::scope(|other| {
                        other.spawn(|| with_default(&d, call));
                    });
                    assert!(data.lock().unwrap().marks[Step::Handoff as usize].is_none());
                    call();
                })
            });
        });
        let marks = data.lock().unwrap().marks;
        let times = [
            Step::Scheme,
            Step::Dispatch,
            Step::HtmlStart,
            Step::HtmlReady,
            Step::Handoff,
            Step::Returned,
        ]
        .map(|s| marks[s as usize].unwrap());
        assert!(times.windows(2).all(|w| w[1] >= w[0]));
        with_default(&d, || {
            task("tauri://localhost/index.html");
            assert_eq!(assets.get(&index).unwrap().as_ref(), b"fixture");
            call();
        });
        let r = data.lock().unwrap();
        assert_eq!(marks, r.marks);
        let text = r.report(super::super::Sample {
            marks: [None; 12],
            sync: None,
        });
        for forbidden in [
            "sentinel",
            "private",
            "localhost",
            "fixture",
            "://",
            "index.html",
        ] {
            assert!(!text.contains(forbidden));
        }
    }
}
