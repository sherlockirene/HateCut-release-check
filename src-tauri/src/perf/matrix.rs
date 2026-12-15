//! Strictly diagnostic matrix, one temporary store and one set of workers
//! at a time. The reference output stays in memory, never in the report.
use super::*;
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Case {
    pub windows: u8,
    pub asr: u8,
    pub align: u8,
    pub seek: bool,
}
pub(super) fn parse(spec: &str) -> Result<Vec<Case>> {
    let bad = || {
        Error::new(
            "PERF_ARGUMENT",
            "矩阵为 1–48 轮，备料 1/2、转写 4/6、对齐 2/4、可选 j 静音跳听，以逗号分隔。",
        )
    };
    let mut out = Vec::new();
    for item in spec.split(',') {
        if out.len() >= 48 {
            return Err(bad());
        }
        let key = item.strip_suffix('j').unwrap_or(item).as_bytes();
        if !matches!(key, [b'1' | b'2', b'4' | b'6', b'2' | b'4']) {
            return Err(bad());
        }
        out.push(Case {
            windows: key[0] - b'0',
            asr: key[1] - b'0',
            align: key[2] - b'0',
            seek: item.ends_with('j'),
        });
    }
    Ok(out)
}
pub(super) fn describe(row: &mut Value, c: Case) -> Result<()> {
    if row["schedule"]["threads"]["transcribe"] != c.asr
        || row["schedule"]["workerPeakRssBytes"]["transcribe"]
            .as_u64()
            .is_none()
    {
        return Err(asr::unavailable());
    }
    row["case"] = json!(format!(
        "{}{}{}{}",
        c.windows,
        c.asr,
        c.align,
        if c.seek { "j" } else { "" }
    ));
    Ok(())
}

impl Output {
    // Compare only paired identical text, and never persist text, identifiers,
    // source timestamps of individual words or a transcript fingerprint.
    pub(super) fn timing_delta(&self, other: &Self) -> Value {
        let (mut starts, mut ends, mut moved, mut flags, mut only) = (0, 0, 0, 0, 0);
        let mut peak = 0;
        let mut touched = std::collections::BTreeSet::new();
        if self.words.len() != other.words.len() {
            return Value::Null;
        }
        for (a, b) in self.words.iter().zip(&other.words) {
            if a.text != b.text {
                return Value::Null;
            }
            let delta = a
                .start_us
                .abs_diff(b.start_us)
                .max(a.end_us.abs_diff(b.end_us));
            let flag = a.character_timed != b.character_timed;
            if delta == 0 && !flag {
                continue;
            }
            starts += usize::from(a.start_us != b.start_us);
            ends += usize::from(a.end_us != b.end_us);
            moved += usize::from(delta > 0);
            flags += usize::from(flag);
            only += usize::from(delta == 0);
            peak = peak.max(delta);
            if let Some(i) = self
                .cuts
                .iter()
                .position(|&(start, end)| (start..end).contains(&a.start_us))
            {
                touched.insert(i + 1);
            }
        }
        json!({"changedStarts":starts,"changedEnds":ends,"movedUnits":moved,"flagsChanged":flags,"flagOnly":only,"maxDeltaUs":peak,"sourceWindows":touched})
    }
}

#[test]
fn bounded_order_with_explicit_threads_and_jumps() {
    let m = parse("144,262j,142j,244").unwrap();
    assert_eq!(
        m[1],
        Case {
            windows: 2,
            asr: 6,
            align: 2,
            seek: true
        }
    );
    assert_eq!(
        m[0],
        Case {
            windows: 1,
            asr: 4,
            align: 4,
            seek: false
        }
    );
    for s in [
        "", "044", "144,", "144jj", "2x4", "261", " 144", "甲", "144,212j",
    ] {
        assert!(parse(s).is_err());
    }
    assert!(parse(&["144"; 49].join(",")).is_err());
}
