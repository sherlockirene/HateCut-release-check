use crate::{
    live::{Error, Result, Store},
    pcm_cache::{Jump, PlaybackPressure, StreamingPcm},
    wave::{self, PlaybackPlan, RATE},
};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};
use rubato::{FftFixedInOut, Resampler};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(3);
const DEVICE_TIMEOUT: Duration = Duration::from_secs(3);
const DEVICE_IDLE: Duration = Duration::from_secs(30);
static NEXT_DEVICE_SESSION: AtomicU64 = AtomicU64::new(1);
type StereoFrame = [f32; 2];

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayRequest {
    pub revision: u64,
    #[serde(default)]
    pub audio_revision: Option<u64>,
    pub stream: Option<usize>,
    pub start_us: u64,
    pub end_us: Option<u64>,
    #[serde(default)]
    pub original: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Playing,
    Finished,
    Stopped,
    Failed,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheActivity {
    asset_id: String,
    stream: usize,
    source: wave::Range,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStatus {
    pub phase: Phase,
    pub position_us: u64,
    pub revision: u64,
    pub device_rate: Option<u64>,
    pub device_session: Option<u64>,
    pub device_reused: bool,
    pub underruns: u64,
    pub first_buffer_us: Option<u64>,
    pub error: Option<Error>,
    pub caching: Vec<CacheActivity>,
}

#[derive(Default)]
struct Counters {
    frames: AtomicU64,
    underruns: AtomicU64,
    first_buffer: AtomicU64,
    drain_wait: AtomicU64,
    cancelled: AtomicBool,
}

struct Monitor {
    counters: Arc<Counters>,
    requested_at: Instant,
    status: Mutex<PlaybackStatus>,
    window: Mutex<Option<(wave::Range, u64, u64)>>,
    cache_events: Option<tauri::ipc::Channel<Vec<CacheActivity>>>,
}

impl Monitor {
    fn new(
        request: &PlayRequest,
        cache_events: Option<tauri::ipc::Channel<Vec<CacheActivity>>>,
    ) -> Self {
        Self {
            counters: Arc::new(Counters::default()),
            requested_at: Instant::now(),
            status: Mutex::new(PlaybackStatus {
                phase: Phase::Preparing,
                position_us: request.start_us,
                revision: request.revision,
                device_rate: None,
                device_session: None,
                device_reused: false,
                underruns: 0,
                first_buffer_us: None,
                error: None,
                caching: Vec::new(),
            }),
            window: Mutex::new(None),
            cache_events,
        }
    }

    fn status(&self) -> PlaybackStatus {
        let status = self.status.lock().unwrap();
        let frames = self.counters.frames.load(Ordering::Relaxed);
        let window = *self.window.lock().unwrap();
        let position_us = window
            .map(|(range, rate, total)| {
                let frame = if frames >= total {
                    range.end
                } else {
                    range.start + rescale(frames, RATE, rate)
                };
                rescale(frame, 1_000_000, RATE)
            })
            .unwrap_or(status.position_us);
        PlaybackStatus {
            phase: status.phase,
            position_us,
            revision: status.revision,
            device_rate: status.device_rate,
            device_session: status.device_session,
            device_reused: status.device_reused,
            underruns: self.counters.underruns.load(Ordering::Relaxed),
            first_buffer_us: self
                .counters
                .first_buffer
                .load(Ordering::Acquire)
                .checked_sub(1),
            error: status.error.clone(),
            caching: status.caching.clone(),
        }
    }

    fn caching(&self, asset: &str, stream: usize, range: Option<wave::Range>) {
        let mut status = self.status.lock().unwrap();
        let active = &mut status.caching;
        let index = active
            .iter()
            .position(|value| value.asset_id == asset && value.stream == stream);
        match (index, range) {
            (Some(index), Some(range)) if active[index].source != range => {
                active[index].source = range
            }
            (Some(index), None) => {
                active.swap_remove(index);
            }
            (None, Some(source)) => active.push(CacheActivity {
                asset_id: asset.to_owned(),
                stream,
                source,
            }),
            _ => return,
        }
        if let Some(events) = &self.cache_events {
            let _ = events.send(active.clone());
        }
    }

    fn finish(&self, result: Result<()>) {
        let mut status = self.status.lock().unwrap();
        if !status.caching.is_empty() {
            status.caching.clear();
            if let Some(events) = &self.cache_events {
                let _ = events.send(vec![]);
            }
        }
        if self.counters.cancelled.load(Ordering::Acquire) {
            status.phase = Phase::Stopped;
        } else {
            match result {
                Ok(()) => status.phase = Phase::Finished,
                Err(error) => {
                    status.phase = Phase::Failed;
                    status.error = Some(error);
                }
            }
        }
    }
}

struct PlaybackJob {
    path: PathBuf,
    asset: Option<String>,
    request: PlayRequest,
    monitor: Arc<Monitor>,
}

#[derive(Default)]
struct TransportState {
    generation: u64,
    monitor: Option<Arc<Monitor>>,
    wake: Option<mpsc::SyncSender<()>>,
}

#[derive(Default)]
pub struct Transport {
    state: Mutex<TransportState>,
    pending: Arc<Mutex<Option<PlaybackJob>>>,
}

impl Transport {
    pub fn start(
        &self,
        id: u64,
        path: PathBuf,
        asset: Option<String>,
        request: PlayRequest,
        cache_events: Option<tauri::ipc::Channel<Vec<CacheActivity>>>,
    ) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if id <= state.generation {
            return Ok(());
        }
        if state.wake.is_none() {
            let (wake, incoming) = mpsc::sync_channel(1);
            let pending = Arc::clone(&self.pending);
            thread::Builder::new()
                .name("audio-playback".into())
                .spawn(move || {
                    let mut output = None;
                    let mut jump = Jump::default();
                    loop {
                        match incoming.recv_timeout(DEVICE_IDLE) {
                            Ok(()) => {}
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                output = None;
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                        let job = pending.lock().unwrap().take();
                        if let Some(job) = job {
                            let result = (|| {
                                check_active(&job.monitor.counters)?;
                                let store = Store::open(&job.path)?;
                                let plan =
                                    playback_plan(&store, job.asset.as_deref(), &job.request)?;
                                play(plan, &job.monitor, &mut output, &mut jump)
                            })();
                            if result
                                .as_ref()
                                .is_err_and(|error| error.code == "AUDIO_DEVICE")
                            {
                                output = None;
                            } else if let Some(session) = &mut output {
                                session.reclaim();
                            }
                            job.monitor.finish(result);
                        }
                        // Keep only one interrupted cold block across an actual replacement.
                        if pending.lock().unwrap().is_none() {
                            jump.clear();
                        }
                    }
                })
                .map_err(audio_error)?;
            state.wake = Some(wake);
        }
        let monitor = Arc::new(Monitor::new(&request, cache_events));
        let mut pending = self.pending.lock().unwrap();
        if let Some(active) = &state.monitor {
            active.counters.cancelled.store(true, Ordering::Release);
        }
        *pending = Some(PlaybackJob {
            path,
            asset,
            request,
            monitor: Arc::clone(&monitor),
        });
        drop(pending);
        state.generation = id;
        state.monitor = Some(monitor);
        if let Err(mpsc::TrySendError::Disconnected(_)) = state.wake.as_ref().unwrap().try_send(())
        {
            state.wake = None;
            self.pending.lock().unwrap().take();
            return Err(audio_error("音频播放线程已退出，请重试。"));
        }
        Ok(())
    }

    pub fn status(&self, id: u64) -> Option<PlaybackStatus> {
        let state = self.state.lock().unwrap();
        if state.generation == id {
            state.monitor.as_ref().map(|monitor| monitor.status())
        } else {
            None
        }
    }

    pub fn stop(&self, id: u64) -> Option<PlaybackStatus> {
        let mut state = self.state.lock().unwrap();
        if id < state.generation {
            return None;
        }
        let same_generation = id == state.generation;
        state.generation = id;
        self.pending.lock().unwrap().take();
        state.monitor.take().and_then(|monitor| {
            monitor.counters.cancelled.store(true, Ordering::Release);
            same_generation.then(|| {
                let mut status = monitor.status();
                status.phase = Phase::Stopped;
                status
            })
        })
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.stop(u64::MAX);
    }
}

pub fn play_to_end(
    store: &Store,
    asset: Option<&str>,
    request: PlayRequest,
) -> Result<PlaybackStatus> {
    let monitor = Monitor::new(&request, None);
    let plan = playback_plan(store, asset, &request)?;
    play(plan, &monitor, &mut None, &mut Jump::default())?;
    monitor.finish(Ok(()));
    Ok(monitor.status())
}

pub fn play_series(
    path: PathBuf,
    asset: Option<String>,
    mut requests: Vec<PlayRequest>,
    follow_latest: bool,
) -> Result<Vec<PlaybackStatus>> {
    if requests.is_empty() {
        return Err(Error::new(
            "EMPTY_PLAYBACK_SERIES",
            "请至少提供一次播放请求。",
        ));
    }
    let store = Store::open(&path)?;
    for request in &mut requests {
        request.audio_revision = None;
    }
    if !follow_latest {
        for request in &requests {
            playback_plan(&store, asset.as_deref(), request)?;
        }
    }
    let count = requests.len();
    let transport = Transport::default();
    let mut observations = Vec::with_capacity(count);
    let mut generation = 0;
    for (index, mut request) in requests.into_iter().enumerate() {
        let mut retries = 0;
        'seek: loop {
            if follow_latest {
                request.revision = store.snapshot()?.revision;
            }
            generation += 1;
            transport.start(generation, path.clone(), asset.clone(), request, None)?;
            loop {
                let state = transport
                    .status(generation)
                    .ok_or_else(|| audio_error("播放定位已失效。"))?;
                if let Some(error) = state.error {
                    if follow_latest && error.code == "VERSION_CONFLICT" && retries < 8 {
                        retries += 1;
                        continue 'seek;
                    }
                    return Err(error);
                }
                if state.phase == Phase::Finished
                    || (index + 1 < count && state.first_buffer_us.is_some())
                {
                    observations.push(state);
                    break 'seek;
                }
                thread::sleep(POLL);
            }
        }
    }
    Ok(observations)
}

fn playback_plan(
    store: &Store,
    asset: Option<&str>,
    request: &PlayRequest,
) -> Result<PlaybackPlan> {
    match asset {
        Some(id) => store.wave_playback_plan(id, request),
        None => store.timeline_playback_plan(request),
    }
}

fn audio_error(error: impl ToString) -> Error {
    Error::new("AUDIO_DEVICE", error.to_string())
}

fn check_active(counters: &Counters) -> Result<()> {
    if counters.cancelled.load(Ordering::Acquire) {
        return Err(Error::new("PLAYBACK_STOPPED", "试听已停止。"));
    }
    Ok(())
}

fn check_device(counters: &Counters, failed: &AtomicBool) -> Result<()> {
    check_active(counters)?;
    if failed.load(Ordering::Acquire) {
        return Err(audio_error("音频输出设备发生错误或已断开。"));
    }
    Ok(())
}

fn rescale(frames: u64, to: u64, from: u64) -> u64 {
    ((u128::from(frames) * u128::from(to) + u128::from(from / 2)) / u128::from(from)) as u64
}

fn play(
    plan: PlaybackPlan,
    monitor: &Monitor,
    output: &mut Option<OutputSession>,
    jump: &mut Jump,
) -> Result<()> {
    check_active(&monitor.counters)?;
    let pressure = PlaybackPressure::preparing(&plan.cache_root);
    let reusable = output
        .as_ref()
        .is_some_and(|session| !session.failed.load(Ordering::Acquire));
    if !reusable {
        // Drop a disconnected CoreAudio stream before opening its replacement.
        output.take();
        *output = Some(OutputSession::open()?);
    }
    let output = output.as_mut().unwrap();
    let rate = output.rate;
    let total = rescale(plan.range.end - plan.range.start, rate, RATE).max(1);
    let counters = Arc::clone(&monitor.counters);
    let failed = Arc::clone(&output.failed);
    *monitor.window.lock().unwrap() = Some((plan.range, rate, total));
    {
        let mut status = monitor.status.lock().unwrap();
        status.revision = plan.revision;
        status.device_rate = Some(rate);
        status.device_session = Some(output.id);
        status.device_reused = reusable;
    }
    let capacity = (rate / 4) as usize;
    let (producer, consumer) = RingBuffer::new(capacity);
    let mut sink = DeviceSink {
        producer,
        capacity,
        session: output,
        monitor,
        input: Some(CallbackInput {
            consumer,
            counters: Arc::clone(&counters),
            total,
            requested_at: monitor.requested_at,
        }),
        prefill: (rate / 20).min(total) as usize,
    };
    let mut converter = RateConverter::new(rate, total)?;
    let mut readers = BTreeMap::new();
    // Use device frames, including non-48 kHz output. A callback that ran
    // during a cold read can drain the ring between two render calls.
    let submitted = std::cell::Cell::new(0u64);
    let cancelled = || {
        let played = counters.frames.load(Ordering::Relaxed);
        pressure.set(submitted.get().saturating_sub(played) < rate / 8);
        check_device(&counters, &failed).is_err()
    };
    wave::render_pcm(
        &plan.parts,
        |(asset, stream), start, block| {
            let reader = match readers.entry((asset, stream)) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                    StreamingPcm::new(&plan.cache_root, &plan.assets[asset], stream)?,
                ),
            };
            reader
                .read_jump(jump, start, block, cancelled, |range| {
                    monitor.caching(&plan.assets[asset].id, stream, range)
                })
                .or_else(|error| check_device(&counters, &failed).and(Err(error)))
        },
        |block| {
            converter.write(block, |frame| sink.push(frame))?;
            let played = counters.frames.load(Ordering::Relaxed);
            let buffered = sink.capacity - sink.producer.slots();
            submitted.set(played + buffered as u64);
            pressure.set((buffered as u64) < rate / 8);
            Ok(())
        },
    )?;
    drop(pressure);
    converter.finish(|frame| sink.push(frame))?;
    sink.start()?;
    sink.drain(total)
}

struct CallbackInput {
    consumer: Consumer<StereoFrame>,
    counters: Arc<Counters>,
    total: u64,
    requested_at: Instant,
}

/// Both queues are fixed-capacity. The work thread owns reclamation so the
/// audio callback never drops the last reference to an old PCM buffer.
struct CallbackOutput {
    updates: Consumer<CallbackInput>,
    retired: Producer<CallbackInput>,
    active: Option<CallbackInput>,
}

impl CallbackOutput {
    fn new(updates: Consumer<CallbackInput>, retired: Producer<CallbackInput>) -> Self {
        Self {
            updates,
            retired,
            active: None,
        }
    }

    // Do not format or inspect the retired payload on the audio callback's impossible error path.
    #[expect(
        clippy::ok_expect,
        reason = "retain the static invariant panic and discard the payload"
    )]
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        data: &mut [T],
        channels: usize,
        rate: u64,
        device_delay: Duration,
    ) {
        while !self.retired.is_full() {
            let Ok(next) = self.updates.pop() else {
                break;
            };
            if let Some(previous) = self.active.replace(next) {
                // Only this producer can fill the retired queue.
                self.retired
                    .push(previous)
                    .ok()
                    .expect("retired slot was reserved");
            }
        }
        let Some(input) = &mut self.active else {
            data.fill(T::from_sample(0.0));
            return;
        };
        let before = input.counters.frames.load(Ordering::Relaxed);
        consume(
            data,
            channels,
            &mut input.consumer,
            &input.counters,
            input.total,
        );
        let after = input.counters.frames.load(Ordering::Relaxed);
        if before == 0 && after > 0 {
            let elapsed = input
                .requested_at
                .elapsed()
                .as_micros()
                .min(u128::from(u64::MAX - 1)) as u64;
            input
                .counters
                .first_buffer
                .store(elapsed + 1, Ordering::Release);
        }
        if before < input.total && after == input.total {
            let buffer_us = rescale((data.len() / channels) as u64, 1_000_000, rate);
            let wait = (device_delay.as_micros() + u128::from(buffer_us)).min(3_000_000) as u64;
            input.counters.drain_wait.store(wait + 1, Ordering::Release);
        }
    }
}

struct OutputSession {
    _stream: Stream,
    controls: Producer<CallbackInput>,
    retired: Consumer<CallbackInput>,
    failed: Arc<AtomicBool>,
    rate: u64,
    id: u64,
}

impl OutputSession {
    fn open() -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| audio_error("找不到默认音频输出设备。"))?;
        let config = device.default_output_config().map_err(audio_error)?;
        let rate = u64::from(config.sample_rate());
        if rate == 0 || config.channels() == 0 {
            return Err(audio_error("音频输出设备的采样率或声道数无效。"));
        }
        let failed = Arc::new(AtomicBool::new(false));
        let (controls, updates) = RingBuffer::new(2);
        let (retire, retired) = RingBuffer::new(2);
        let callback = CallbackOutput::new(updates, retire);
        let native = config.config();
        let stream = match config.sample_format() {
            SampleFormat::F32 => build_output::<f32>(&device, native, callback, &failed),
            SampleFormat::F64 => build_output::<f64>(&device, native, callback, &failed),
            SampleFormat::I16 => build_output::<i16>(&device, native, callback, &failed),
            SampleFormat::I24 => build_output::<cpal::I24>(&device, native, callback, &failed),
            SampleFormat::I32 => build_output::<i32>(&device, native, callback, &failed),
            SampleFormat::U16 => build_output::<u16>(&device, native, callback, &failed),
            _ => Err(audio_error("默认输出设备的采样格式暂不支持。")),
        }?;
        stream.play().map_err(audio_error)?;
        Ok(Self {
            _stream: stream,
            controls,
            retired,
            failed,
            rate,
            id: NEXT_DEVICE_SESSION.fetch_add(1, Ordering::Relaxed),
        })
    }

    fn reclaim(&mut self) {
        while self.retired.pop().is_ok() {}
    }

    fn activate(&mut self, input: CallbackInput) -> Result<()> {
        let until = Instant::now() + DEVICE_TIMEOUT;
        loop {
            self.reclaim();
            check_device(&input.counters, &self.failed)?;
            if !self.controls.is_full() {
                return self
                    .controls
                    .push(input)
                    .map_err(|_| audio_error("播放控制缓冲已满。"));
            }
            if Instant::now() >= until {
                return Err(audio_error("音频设备未确认本次定位。"));
            }
            thread::sleep(POLL);
        }
    }
}

fn build_output<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut callback: CallbackOutput,
    failed: &Arc<AtomicBool>,
) -> Result<Stream> {
    let channels = usize::from(config.channels);
    let rate = u64::from(config.sample_rate);
    let errors = Arc::clone(failed);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info| {
                let time = info.timestamp();
                callback.fill(
                    data,
                    channels,
                    rate,
                    time.playback.duration_since(time.callback),
                );
            },
            move |_| errors.store(true, Ordering::Release),
            None,
        )
        .map_err(audio_error)
}

fn consume<T: SizedSample + FromSample<f32>>(
    output: &mut [T],
    channels: usize,
    consumer: &mut Consumer<StereoFrame>,
    counters: &Counters,
    total: u64,
) {
    let mut played = counters.frames.load(Ordering::Relaxed);
    let mut underrun = false;
    let cancelled = counters.cancelled.load(Ordering::Acquire);
    for device_frame in output.chunks_mut(channels) {
        let frame = if !cancelled && played < total {
            match consumer.pop() {
                Ok(frame) => {
                    played += 1;
                    frame
                }
                Err(_) => {
                    underrun = true;
                    [0.0; 2]
                }
            }
        } else {
            [0.0; 2]
        };
        if device_frame.len() == 1 {
            device_frame[0] = T::from_sample(((frame[0] + frame[1]) * 0.5).clamp(-1.0, 1.0));
        } else {
            device_frame[0] = T::from_sample(frame[0].clamp(-1.0, 1.0));
            device_frame[1] = T::from_sample(frame[1].clamp(-1.0, 1.0));
            device_frame[2..].fill(T::from_sample(0.0));
        }
    }
    if counters.cancelled.load(Ordering::Acquire) {
        output.fill(T::from_sample(0.0));
        return;
    }
    counters.frames.store(played, Ordering::Relaxed);
    if underrun {
        counters.underruns.fetch_add(1, Ordering::Relaxed);
    }
}

struct DeviceSink<'a> {
    producer: Producer<StereoFrame>,
    capacity: usize,
    session: &'a mut OutputSession,
    monitor: &'a Monitor,
    input: Option<CallbackInput>,
    prefill: usize,
}

impl DeviceSink<'_> {
    fn push(&mut self, frame: StereoFrame) -> Result<()> {
        if self.producer.is_full() {
            self.start()?;
            let until = Instant::now() + DEVICE_TIMEOUT;
            while self.producer.is_full() {
                check_device(&self.monitor.counters, &self.session.failed)?;
                if Instant::now() >= until {
                    return Err(audio_error("音频设备在等待播放缓冲时超时。"));
                }
                thread::sleep(POLL);
            }
        }
        check_device(&self.monitor.counters, &self.session.failed)?;
        self.producer
            .push(frame)
            .map_err(|_| audio_error("音频播放缓冲已满。"))?;
        if self.input.is_some() && self.capacity - self.producer.slots() >= self.prefill {
            self.start()?;
        }
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        if let Some(input) = self.input.take() {
            self.session.activate(input)?;
            self.monitor.status.lock().unwrap().phase = Phase::Playing;
        }
        Ok(())
    }

    fn drain(&self, total: u64) -> Result<()> {
        let until = Instant::now() + DEVICE_TIMEOUT;
        let wait = loop {
            check_device(&self.monitor.counters, &self.session.failed)?;
            let wait = self.monitor.counters.drain_wait.load(Ordering::Acquire);
            if self.monitor.counters.frames.load(Ordering::Relaxed) >= total && wait > 0 {
                break Duration::from_micros(wait - 1);
            }
            if Instant::now() >= until {
                return Err(audio_error("音频设备在播放收尾时超时。"));
            }
            thread::sleep(POLL);
        };
        let end = Instant::now() + wait;
        while Instant::now() < end {
            check_device(&self.monitor.counters, &self.session.failed)?;
            thread::sleep(POLL.min(end.saturating_duration_since(Instant::now())));
        }
        Ok(())
    }
}

struct RateConverter {
    resampler: Option<FftFixedInOut<f32>>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    queued: usize,
    delay: usize,
    sent: u64,
    total: u64,
}

impl RateConverter {
    fn new(rate: u64, total: u64) -> Result<Self> {
        let resampler = (rate != RATE)
            .then(|| FftFixedInOut::new(RATE as usize, rate as usize, 960, 2))
            .transpose()
            .map_err(audio_error)?;
        let input = resampler
            .as_ref()
            .map(|r| r.input_buffer_allocate(true))
            .unwrap_or_default();
        let output = resampler
            .as_ref()
            .map(|r| r.output_buffer_allocate(true))
            .unwrap_or_default();
        let delay = resampler
            .as_ref()
            .map(|r| r.output_delay())
            .unwrap_or_default();
        Ok(Self {
            resampler,
            input,
            output,
            queued: 0,
            delay,
            sent: 0,
            total,
        })
    }

    fn write(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(StereoFrame) -> Result<()>,
    ) -> Result<()> {
        for frame in bytes.as_chunks::<8>().0 {
            let left = f32::from_le_bytes(frame[..4].try_into().unwrap());
            let right = f32::from_le_bytes(frame[4..].try_into().unwrap());
            if self.resampler.is_some() {
                self.input[0][self.queued] = left;
                self.input[1][self.queued] = right;
                self.queued += 1;
                if self.queued == self.input[0].len() {
                    self.flush(&mut emit)?;
                }
            } else {
                emit([left, right])?;
                self.sent += 1;
            }
        }
        Ok(())
    }

    fn flush(&mut self, emit: &mut impl FnMut(StereoFrame) -> Result<()>) -> Result<()> {
        let (_, frames) = self
            .resampler
            .as_mut()
            .unwrap()
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_err(audio_error)?;
        let skip = self.delay.min(frames);
        self.delay -= skip;
        for i in skip..frames {
            if self.sent == self.total {
                break;
            }
            emit([self.output[0][i], self.output[1][i]])?;
            self.sent += 1;
        }
        self.queued = 0;
        Ok(())
    }

    fn finish(&mut self, mut emit: impl FnMut(StereoFrame) -> Result<()>) -> Result<()> {
        while self.resampler.is_some() && self.sent < self.total {
            for channel in &mut self.input {
                channel[self.queued..].fill(0.0);
            }
            self.flush(&mut emit)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
