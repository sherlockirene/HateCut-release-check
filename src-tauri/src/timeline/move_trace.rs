use super::{Clip, EditTrace, Sequence, TraceText};
use crate::{
    live::{Error, Result},
    wave::Range,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Movement {
    pub(super) id: String,
    before: Option<Clip>,
    after: Option<Clip>,
    material: Vec<Clip>,
}

pub(crate) struct RestorePortion {
    pub(crate) source: Range,
    pub(crate) left: String,
    pub(crate) right: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TraceView {
    #[serde(rename = "id", skip_serializing_if = "Option::is_none")]
    fallback_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    pub(crate) frame: u64,
    kind: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    move_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_frame: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    can_restore: Option<bool>,
}

impl TraceView {
    pub(crate) fn review_id(&self) -> Option<&str> {
        self.move_id
            .as_deref()
            .or(self.delete_id.as_deref())
            .or(self.fallback_id.as_deref())
    }

    pub(crate) fn is_reviewable(&self) -> bool {
        self.kind != "insert"
    }

    pub(crate) fn has_deleted_text(&self) -> bool {
        self.kind == "delete"
    }
}

impl Sequence {
    fn source_pieces(&self, range: Range) -> Vec<Clip> {
        let mut pieces: Vec<Clip> = Vec::new();
        for (clip, placed) in self.placed() {
            let Some(overlap) = placed.intersect(range) else {
                continue;
            };
            let from = clip.source_start_frame + overlap.start - placed.start;
            let to = from + overlap.len();
            let occurrence = self.root(clip);
            if let Some(last) = pieces.last_mut().filter(|previous| {
                previous.id == occurrence
                    && previous.source_id == clip.source_id
                    && previous.stream == clip.stream
                    && previous.source_end_frame == from
            }) {
                last.source_end_frame = to;
            } else {
                pieces.push(Clip {
                    id: occurrence.to_owned(),
                    source_start_frame: from,
                    source_end_frame: to,
                    ..clip.clone()
                });
            }
        }
        pieces
    }

    fn sample_anchor(&self, frame: u64) -> Option<Clip> {
        self.source_pieces(Range {
            start: frame,
            end: frame + 1,
        })
        .pop()
    }

    fn resolve_sample(&self, anchor: &Clip) -> Option<u64> {
        let mut matches = self.placed().filter_map(|(clip, placed)| {
            let source = anchor.source_start_frame;
            (self.root(clip) == anchor.id
                && clip.source_id == anchor.source_id
                && clip.stream == anchor.stream
                && (clip.source_start_frame..clip.source_end_frame).contains(&source))
            .then(|| placed.start + source - clip.source_start_frame)
        });
        let frame = matches.next()?;
        matches.next().is_none().then_some(frame)
    }

    pub(super) fn capture_move(&self, start: u64, end: u64, revision: u64) -> Movement {
        Movement {
            id: (0..)
                .map(|index| format!("move-{revision}-{index}"))
                .find(|id| {
                    !self.edit_traces.iter().any(|trace| {
                        trace
                            .movement
                            .as_ref()
                            .is_some_and(|movement| movement.id == *id)
                    })
                })
                .expect("each edit has a finite number of moves"),
            before: start
                .checked_sub(1)
                .and_then(|frame| self.sample_anchor(frame)),
            after: self.sample_anchor(end),
            material: self.source_pieces(Range { start, end }),
        }
    }

    pub(super) fn capture_deletion(&self, cut: Range, revision: u64, index: usize) -> Movement {
        Movement {
            id: format!("delete-{revision}-{index}"),
            before: cut
                .start
                .checked_sub(1)
                .and_then(|frame| self.sample_anchor(frame)),
            after: self.sample_anchor(cut.end),
            material: self.source_pieces(cut),
        }
    }

    fn deletion_point(&self, deletion: &Movement) -> Option<u64> {
        if self.clips.is_empty() && deletion.before.is_none() && deletion.after.is_none() {
            return Some(0);
        }
        let (frame, exact) = self.move_origin(deletion);
        frame.filter(|_| exact)
    }

    fn move_origin(&self, movement: &Movement) -> (Option<u64>, bool) {
        let before = movement
            .before
            .as_ref()
            .and_then(|sample| self.resolve_sample(sample))
            .map(|frame| frame + 1);
        let after = movement
            .after
            .as_ref()
            .and_then(|sample| self.resolve_sample(sample));
        let exact = match (&movement.before, &movement.after, before, after) {
            (Some(_), Some(_), Some(left), Some(right)) => left == right,
            (None, Some(_), _, Some(right)) => right == 0,
            (Some(_), None, Some(left), _) => left == self.frame_count(),
            _ => false,
        };
        (after.or(before), exact)
    }

    fn moved_range(&self, movement: &Movement) -> Option<Range> {
        let start = self.resolve_sample(movement.material.first()?)?;
        let length = movement
            .material
            .iter()
            .map(|clip| clip.source_end_frame - clip.source_start_frame)
            .sum::<u64>();
        let range = Range {
            start,
            end: start + length,
        };
        (range.end <= self.frame_count() && self.source_pieces(range) == movement.material)
            .then_some(range)
    }

    fn legacy_gap(&self, index: usize) -> Option<Movement> {
        let trace = self.edit_traces.get(index)?;
        if trace.kind != "delete" || trace.deletion.is_some() || trace.frame == 0 {
            return None;
        }
        let left = self.sample_anchor(trace.frame - 1)?;
        let right = self.sample_anchor(trace.frame)?;
        if left.id != right.id
            || left.source_id != right.source_id
            || left.stream != right.stream
            || left.source_end_frame >= right.source_start_frame
        {
            return None;
        }
        let material = vec![Clip {
            source_start_frame: left.source_end_frame,
            source_end_frame: right.source_start_frame,
            ..left.clone()
        }];
        Some(Movement {
            id: format!("legacy-delete-{index}"),
            before: Some(left),
            after: Some(right),
            material,
        })
    }

    pub(crate) fn recover_legacy_delete(
        &mut self,
        id: &str,
        prior: &Self,
        applied: &Self,
        verify_text: impl FnOnce(Range, &str) -> Result<bool>,
    ) -> Result<bool> {
        let Some(index) = id
            .strip_prefix("legacy-delete-")
            .and_then(|index| index.parse::<usize>().ok())
        else {
            return Ok(false);
        };
        let Some(deletion) = self.legacy_gap(index) else {
            return Ok(false);
        };
        let Some(start) = deletion
            .before
            .as_ref()
            .and_then(|anchor| prior.resolve_sample(anchor))
            .map(|frame| frame + 1)
        else {
            return Ok(false);
        };
        let Some(end) = deletion
            .after
            .as_ref()
            .and_then(|anchor| prior.resolve_sample(anchor))
        else {
            return Ok(false);
        };
        let range = Range { start, end };
        let text = &self.edit_traces[index].text;
        let applied_trace = applied.deletion_point(&deletion).is_some_and(|frame| {
            applied
                .edit_traces
                .iter()
                .any(|trace| trace.kind == "delete" && trace.frame == frame && trace.text == *text)
        });
        if start >= end
            || !applied_trace
            || prior.source_pieces(range) != deletion.material
            || !verify_text(range, text)?
        {
            return Ok(false);
        }
        let frame = self.edit_traces[index].frame;
        self.edit_traces[index].deletion = Some(deletion.clone());
        // Old cuts through a cue can carry both a text trace and an audio-only badge.
        let same = self
            .edit_traces
            .iter()
            .filter(|trace| trace.frame == frame)
            .count();
        if same == 2
            && let Some(trace) = self.edit_traces.iter_mut().find(|trace| {
                trace.frame == frame && trace.kind == "delete_partial" && trace.deletion.is_none()
            })
        {
            trace.deletion = Some(deletion);
        }
        Ok(true)
    }

    pub(crate) fn projected_edit_traces(&self) -> Vec<TraceView> {
        self.edit_traces
            .iter()
            .enumerate()
            .map(|(index, trace)| {
                let mut view = TraceView {
                    fallback_id: None,
                    reason: trace.reason.clone(),
                    frame: trace.frame,
                    kind: trace.kind.clone(),
                    text: trace.text.clone(),
                    move_id: None,
                    delete_id: None,
                    from_frame: None,
                    can_restore: None,
                };
                if let Some(movement) = &trace.movement {
                    let (origin, exact) = self.move_origin(movement);
                    let moved = self.moved_range(movement);
                    let destination = movement
                        .material
                        .first()
                        .and_then(|clip| self.resolve_sample(clip));
                    view.frame = destination.unwrap_or(trace.frame);
                    view.move_id = Some(movement.id.clone());
                    view.from_frame = origin;
                    view.can_restore = Some(exact && moved.is_some());
                }
                if let Some(deletion) = &trace.deletion {
                    let point = self.deletion_point(deletion);
                    view.frame = point.unwrap_or(trace.frame);
                    view.delete_id = Some(deletion.id.clone());
                    view.can_restore = Some(point.is_some());
                }
                if view.delete_id.is_none() && self.legacy_gap(index).is_some() {
                    view.delete_id = Some(format!("legacy-delete-{index}"));
                    view.can_restore = Some(true);
                }
                if view.is_reviewable() && view.review_id().is_none() {
                    view.fallback_id = Some(format!("trace-{index}"));
                }
                view
            })
            .collect()
    }

    pub(crate) fn deletion_text_source(&self, id: &str) -> Option<(&Clip, &str)> {
        let mut matches = self
            .edit_traces
            .iter()
            .filter(|trace| trace.deletion.as_ref().is_some_and(|item| item.id == id));
        let trace = matches.next()?;
        let [piece] = trace.deletion.as_ref()?.material.as_slice() else {
            return None;
        };
        (trace.kind == "delete" && matches.next().is_none()).then_some((piece, trace.text.as_str()))
    }

    pub(crate) fn restore_delete(
        &mut self,
        id: &str,
        revision: u64,
        portion: Option<RestorePortion>,
    ) -> Result<()> {
        let trace = self
            .edit_traces
            .iter()
            .find(|trace| {
                trace
                    .deletion
                    .as_ref()
                    .is_some_and(|deletion| deletion.id == id)
            })
            .ok_or_else(|| Error::new("DELETE_NOT_FOUND", "找不到这条可恢复的删除记录。"))?;
        let mut deletion = trace.deletion.clone().expect("matched deletion");
        let reason = trace.reason.clone();
        let conflict = || {
            Error::new(
                "DELETE_RESTORE_CONFLICT",
                "剪口附近已再次编辑，无法安全恢复。",
            )
        };
        let at = self.deletion_point(&deletion).ok_or_else(conflict)?;
        let mut remaining = Vec::new();
        if let Some(portion) = portion {
            let [piece] = deletion.material.as_mut_slice() else {
                return Err(conflict());
            };
            let restored = Clip {
                source_start_frame: portion.source.start,
                source_end_frame: portion.source.end,
                ..piece.clone()
            };
            if restored.source_start_frame >= restored.source_end_frame
                || piece.source().intersect(restored.source()) != Some(restored.source())
            {
                return Err(conflict());
            }
            if piece.source_start_frame < restored.source_start_frame {
                remaining.push(EditTrace {
                    reason: reason.clone(),
                    frame: at,
                    kind: "delete".into(),
                    text: portion.left,
                    movement: None,
                    deletion: Some(Movement {
                        id: format!("delete-{revision}-left"),
                        before: deletion.before.clone(),
                        after: Some(Clip {
                            source_end_frame: restored.source_start_frame + 1,
                            ..restored.clone()
                        }),
                        material: vec![Clip {
                            source_end_frame: restored.source_start_frame,
                            ..piece.clone()
                        }],
                    }),
                });
            }
            if restored.source_end_frame < piece.source_end_frame {
                remaining.push(EditTrace {
                    reason: reason.clone(),
                    frame: at + restored.source().len(),
                    kind: "delete".into(),
                    text: portion.right,
                    movement: None,
                    deletion: Some(Movement {
                        id: format!("delete-{revision}-right"),
                        before: Some(Clip {
                            source_start_frame: restored.source_end_frame - 1,
                            ..restored.clone()
                        }),
                        after: deletion.after.clone(),
                        material: vec![Clip {
                            source_start_frame: restored.source_end_frame,
                            ..piece.clone()
                        }],
                    }),
                });
            }
            *piece = restored;
        }
        if deletion.material.iter().any(|piece| {
            self.clips.iter().any(|clip| {
                self.root(clip) == piece.id
                    && clip.source_id == piece.source_id
                    && clip.stream == piece.stream
                    && clip.source().intersect(piece.source()).is_some()
            })
        }) {
            return Err(conflict());
        }
        let length: u64 = deletion
            .material
            .iter()
            .map(|clip| clip.source().len())
            .sum();
        let mut ids = self
            .clips
            .iter()
            .map(|clip| clip.id.clone())
            .collect::<HashSet<_>>();
        let mut allowed = (0..).map(|index| format!("restore-{revision}-{index}"));
        let mut allocate = || allowed.by_ref().find(|id| ids.insert(id.clone())).unwrap();
        let mut origins = Vec::new();
        let cut = self
            .placed()
            .enumerate()
            .find_map(|(index, (_, span))| (at < span.end).then(|| (index, at - span.start)));
        let index = match cut {
            Some((index, 0)) => index,
            Some((index, offset)) => {
                let left = &mut self.clips[index];
                let mut right = left.clone();
                right.id = allocate();
                right.source_start_frame += offset;
                left.source_end_frame = right.source_start_frame;
                origins.push((right.id.clone(), left.id.clone()));
                self.clips.insert(index + 1, right);
                index + 1
            }
            None => self.clips.len(),
        };
        self.clips.splice(
            index..index,
            deletion.material.into_iter().map(|mut clip| {
                let root = std::mem::replace(&mut clip.id, allocate());
                origins.push((clip.id.clone(), root));
                clip
            }),
        );
        self.remember_origins(origins);
        self.edit_traces
            .retain(|trace| !trace.deletion.as_ref().is_some_and(|item| item.id == id));
        for trace in &mut self.edit_traces {
            if trace.frame >= at {
                trace.frame += length;
            }
        }
        self.edit_traces.extend(remaining);
        Ok(())
    }

    pub(super) fn restore_move(&mut self, id: &str, revision: u64) -> Result<()> {
        let missing = || Error::new("MOVE_NOT_FOUND", "找不到这条可恢复的移动记录。");
        let conflict = || {
            Error::new(
                "MOVE_RESTORE_CONFLICT",
                "原位或移动内容已再次编辑，无法安全放回。",
            )
        };
        let index = self
            .edit_traces
            .iter()
            .position(|trace: &EditTrace| {
                trace
                    .movement
                    .as_ref()
                    .is_some_and(|movement| movement.id == id)
            })
            .ok_or_else(missing)?;
        let movement = self.edit_traces[index].movement.as_ref().unwrap();
        let (origin, exact) = self.move_origin(movement);
        let before = origin.filter(|_| exact).ok_or_else(conflict)?;
        let range = self.moved_range(movement).ok_or_else(conflict)?;
        if (range.start + 1..range.end).contains(&before) {
            return Err(conflict());
        }
        self.move_range(range.start, range.end, before, revision, None, |_, _| {
            Ok(TraceText::default())
        })?;
        self.edit_traces.remove(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::EditCommand;

    #[test]
    fn cuts_in_the_same_transaction_have_distinct_restore_ids() {
        let mut seq = Sequence {
            clips: vec![Clip {
                id: "first".into(),
                source_id: "source".into(),
                source_start_frame: 0,
                source_end_frame: 1000,
                stream: None,
            }],
            ..Sequence::default()
        };
        for range in [Range { start: 10, end: 20 }, Range { start: 30, end: 40 }] {
            seq.edit(
                EditCommand::DeleteRanges {
                    ranges: vec![range],
                },
                7,
                |_, _| Ok(TraceText::default()),
            )
            .unwrap();
        }
        let id = seq.edit_traces[0].deletion.as_ref().unwrap().id.clone();
        assert_ne!(seq.edit_traces[1].deletion.as_ref().unwrap().id, id);
        seq.restore_delete(&id, 8, None).unwrap();
        assert_eq!(seq.frame_count(), 990);
        assert_eq!(seq.edit_traces.len(), 1);
    }
}
