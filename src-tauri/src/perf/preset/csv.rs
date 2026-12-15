//! Numeric schema shared with the checked-in Intel 48-round reference.
//! Only exact ready WAVs matched to a real ASR request count as consumed.
use super::*;

fn val(e: &Value, k: &str) -> u64 {
    e[k].as_u64().unwrap_or(0)
}
fn end(e: &Value) -> u64 {
    val(e, "end_us")
}
fn start(e: &Value) -> u64 {
    val(e, "start_us")
}
fn ms(us: u64) -> String {
    (us as f64 / 1e3).to_string()
}
fn sec(us: u64) -> String {
    (us as f64 / 1e6).to_string()
}

fn middle(mut events: Vec<&Value>, duration: u64) -> String {
    events.sort_by_key(|e| val(e, "source_start_us"));
    let (mut cursor, mut clock, mut a) = (0, 0, None);
    for e in events {
        if val(e, "source_start_us") != cursor {
            break;
        }
        cursor = val(e, "source_end_us");
        clock = clock.max(end(e));
        if cursor * 5 >= duration {
            let (src, t) = *a.get_or_insert((cursor, clock));
            if cursor * 5 >= 4 * duration && clock > t {
                return format!("{:.4}", (cursor - src) as f64 / (clock - t) as f64);
            }
        }
    }
    String::new()
}
fn fields(n: usize, r: &Value, d: u64) -> Result<Vec<String>> {
    let s = &r["schedule"];
    let events = r["timeline"]["events"]
        .as_array()
        .ok_or_else(receipt_error)?;
    let lane = |name: &str| {
        events
            .iter()
            .filter(|e| e["lane"] == name)
            .collect::<Vec<_>>()
    };
    let asr = lane("asr");
    let mut ready = lane("input_ready");
    let mut used = Vec::new();
    if asr.is_empty() || r["timeline"]["first_text_us"].as_u64().is_none() {
        return Err(receipt_error());
    }
    for a in &asr {
        let slot = ready
            .iter()
            .rposition(|e| {
                end(e) <= start(a)
                    && ["id", "source_start_us", "source_end_us"]
                        .iter()
                        .all(|&k| !a[k].is_null() && e[k] == a[k])
            })
            .ok_or_else(receipt_error)?;
        used.push(end(ready.remove(slot)));
    }
    let waits: Vec<_> = asr
        .iter()
        .zip(used.iter().skip(1))
        .map(|(a, b)| b.saturating_sub(end(a)))
        .collect();
    let gap: Vec<_> = asr
        .windows(2)
        .map(|p| start(p[1]).saturating_sub(end(p[0])))
        .collect();
    let buf = asr
        .iter()
        .enumerate()
        .map(|(i, a)| {
            used.iter()
                .filter(|&&b| b <= end(a))
                .count()
                .saturating_sub(i + 1)
        })
        .max()
        .unwrap();
    let early = asr
        .iter()
        .zip(used.iter().skip(2))
        .filter(|(a, c)| **c <= end(a))
        .count();
    let ops = ["transcribe", "align", "vad", "punctuate"];
    let mut v = vec![n.to_string(), sec(d), s["lookaheadWindows"].to_string()];
    v.extend(ops.map(|k| s["threads"][k].to_string()));
    v.extend([
        u8::from(s["simulatedSeek"] == true).to_string(),
        sec(val(&r["timeline"], "total_us")),
        sec(val(&r["timeline"], "first_text_us")),
        middle(
            lane("commit")
                .into_iter()
                .filter(|e| e["purpose"] == "asr")
                .collect(),
            d,
        ),
        middle(
            lane("publish")
                .into_iter()
                .filter(|e| e["label"] == "align")
                .collect(),
            d,
        ),
        format!(
            "{:.4}",
            r["cpuMs"].as_f64().ok_or_else(receipt_error)? / 1000.
        ),
    ]);
    v.extend(ops.map(|k| format!("{:.2}", val(&s["workerPeakRssBytes"], k) as f64 / 1048576.)));
    v.extend([
        r["pcmDecoderLaunches"].to_string(),
        r["prefetchedBlocks"].to_string(),
        used.len().to_string(),
        ready.len().to_string(),
        waits.iter().filter(|&&x| x == 0).count().to_string(),
        early.to_string(),
        asr.len().saturating_sub(2).to_string(),
        buf.to_string(),
    ]);
    for b in [&waits, &gap] {
        v.extend([ms(b.iter().sum()), ms(*b.iter().max().unwrap_or(&0))]);
    }
    v.extend([
        ms(lane("priority")
            .iter()
            .map(|e| end(e).saturating_sub(start(e)))
            .sum()),
        r["asrWindowCount"].to_string(),
        r["wordCount"].to_string(),
    ]);
    v.extend(
        ["done", "failed", "review", "cancelled", "queued", "running"]
            .map(|k| r["jobs"][k].to_string()),
    );
    v.extend(["words", "timestamps", "cuts", "jobCounts"].map(|k| {
        r["matchesFirst"][k]
            .as_bool()
            .map_or(String::new(), |b| u8::from(b).to_string())
    }));
    for label in ["jump", "repeat"] {
        let seek = lane("seek");
        let mut rows = seek.iter().filter(|e| e["label"] == label);
        for _ in 0..3 {
            if let Some(e) = rows.next() {
                v.extend([
                    u8::from(e["purpose"] == "miss").to_string(),
                    ms(end(e).saturating_sub(start(e))),
                ]);
            } else {
                v.extend([String::new(), String::new()]);
            }
        }
    }
    Ok(v)
}

pub(super) fn render(result: &Value) -> Result<String> {
    let head = REFERENCE.lines().next().unwrap();
    let mut out = format!("{head}\n");
    let d = val(result, "durationUs");
    let mut groups: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    for (i, r) in result["rounds"]
        .as_array()
        .ok_or_else(receipt_error)?
        .iter()
        .enumerate()
    {
        let cells = fields(i + 1, r, d)?;
        if cells.len() != head.split(',').count()
            || cells
                .iter()
                .any(|f| !f.is_empty() && !f.parse::<f64>().is_ok_and(f64::is_finite))
        {
            return Err(receipt_error());
        }
        out.push_str(&cells.join(","));
        out.push('\n');
        groups
            .entry(r["case"].as_str().ok_or_else(receipt_error)?)
            .or_default()
            .push(val(&r["timeline"], "total_us") as f64 / 1e6);
    }
    eprintln!("档位（预备窗数/转写/对齐，j 表示有静音跳听） · 轮数 · 全程中位秒");
    for (case, t) in groups {
        eprintln!("{case} · {} · {:.3}", t.len(), median(t));
    }
    Ok(out)
}
