use crate::{
    editing::manuscript_projection::{Heading, Projection, Word},
    live::{Error, Mark, Result, dictionary},
    media::StructureKind,
    timeline::{EditCommand, TextTarget},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manuscript {
    revision: u64,
    change: u64,
    words: Vec<Word>,
    marks: Vec<Mark>,
    #[serde(skip)]
    scope: u64,
    #[serde(skip)]
    paragraphs: Vec<Paragraph>,
    #[serde(skip)]
    sections: Vec<Section>,
}

struct Paragraph {
    first: usize,
    end: usize,
    heading: Option<Heading>,
}
struct Section {
    first: usize,
    end: usize,
    heading: Heading,
    parent: Option<usize>,
}

#[derive(serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Anchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paragraph: Option<String>,
    quote: String,
    #[serde(default)]
    preceded_by: String,
    #[serde(default)]
    followed_by: String,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Organize {
    AddHeading {
        at: Quote,
        level: u8,
        title: String,
        summary: Option<String>,
    },
    UpdateHeading {
        section: String,
        title: Option<String>,
        level: Option<u8>,
        summary: Option<String>,
    },
    RemoveHeading {
        section: String,
    },
    SplitParagraph {
        at: Quote,
    },
    JoinParagraph {
        paragraph: String,
    },
    AddMark {
        at: Quote,
        kind: String,
        #[serde(default)]
        note: String,
    },
    UpdateMark {
        mark: String,
        kind: Option<String>,
        note: Option<String>,
    },
    RemoveMark {
        mark: String,
    },
    CorrectText {
        at: Quote,
        text: String,
    },
}

impl Manuscript {
    pub(crate) fn bind_project(mut self, project: &std::path::Path) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        project
            .canonicalize()
            .as_deref()
            .unwrap_or(project)
            .hash(&mut hasher);
        self.scope = hasher.finish();
        self
    }
    pub fn from_projection(value: Value) -> Result<Self> {
        Ok(serde_json::from_value::<Self>(value)?.with_structure())
    }

    pub(crate) fn from_document(revision: u64, change: u64, projection: Projection) -> Self {
        Self {
            revision,
            change,
            words: projection.words,
            marks: projection.marks,
            scope: 0,
            paragraphs: Vec::new(),
            sections: Vec::new(),
        }
        .with_structure()
    }

    fn with_structure(mut self) -> Self {
        let mut length = 0;
        for (index, word) in self.words.iter().enumerate() {
            let reset = index == 0
                || word.heading.is_some()
                || !word.paragraph_join
                    && (word.paragraph_start
                        || length >= 160
                        || self
                            .words
                            .get(index.wrapping_sub(1))
                            .is_some_and(|previous| {
                                previous.source_id != word.source_id
                                    || word.source_start_frame < previous.source_end_frame
                            }));
            if reset {
                self.paragraphs.push(Paragraph {
                    first: index,
                    end: index,
                    heading: word.heading.clone(),
                });
                length = 0;
            }
            self.paragraphs.last_mut().unwrap().end = index + 1;
            length += word.text.chars().count();
        }
        let mut ancestors: Vec<usize> = Vec::new();
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            let Some(heading) = &paragraph.heading else {
                continue;
            };
            while ancestors
                .last()
                .is_some_and(|&parent| self.sections[parent].heading.level >= heading.level)
            {
                self.sections[ancestors.pop().unwrap()].end = index;
            }
            let section = Section {
                first: index,
                end: self.paragraphs.len(),
                heading: heading.clone(),
                parent: ancestors.last().copied(),
            };
            ancestors.push(self.sections.len());
            self.sections.push(section);
        }
        self
    }

    pub fn info(&self) -> Value {
        let timed = self
            .words
            .iter()
            .filter(|word| word.character_timed && !word.partial)
            .count();
        let mut end = 0;
        let mut covered = 0;
        for word in &self.words {
            covered += word.end_frame.saturating_sub(end.max(word.start_frame));
            end = end.max(word.end_frame);
        }
        json!({"sequenceId":"main","alignment":{"totalUnits":self.words.len(),"characterTimedUnits":timed,"remainingUnits":self.words.len()-timed},
            "textCoverageMs":covered*1000/crate::wave::RATE,"revision":self.revision,"change":self.change,
            "charCount":self.words.iter().map(|word| word.text.chars().count()).sum::<usize>(),
            "paragraphCount":self.paragraphs.len(),"sectionCount":self.sections.len(),"markCount":self.marks.len()})
    }

    pub fn outline(&self) -> Value {
        let mut children = vec![Vec::new(); self.sections.len()];
        let mut roots = Vec::new();
        for (index, section) in self.sections.iter().enumerate().rev() {
            children[index].reverse();
            let node = json!({"ref":format!("S{}",index+1),"title":section.heading.title,"level":section.heading.level,"summary":section.heading.summary,
                "charCount":self.paragraphs[section.first..section.end].iter().map(|p| self.paragraph_len(p)).sum::<usize>(),
                "children":std::mem::take(&mut children[index])});
            match section.parent {
                Some(parent) => children[parent].push(node),
                None => roots.push(node),
            }
        }
        roots.reverse();
        json!({"revision":self.revision,"change":self.change,"sections":roots})
    }

    fn paragraph_len(&self, p: &Paragraph) -> usize {
        self.words[p.first..p.end]
            .iter()
            .map(|word| word.text.chars().count())
            .sum()
    }

    fn section(&self, reference: Option<&str>) -> Result<std::ops::Range<usize>> {
        match reference {
            Some(reference) => {
                let section = &self.sections[index(reference, 'S', self.sections.len())?];
                Ok(section.first..section.end)
            }
            None => Ok(0..self.paragraphs.len()),
        }
    }

    pub fn read(
        &self,
        maximum: Option<usize>,
        cursor: Option<&str>,
        section: Option<&str>,
        mark: Option<&str>,
        emotion: Option<&str>,
    ) -> Result<Value> {
        let emotion_filter = emotion
            .map(|value| {
                crate::speech::Emotion::parse(value).ok_or_else(|| {
                    Error::new(
                        "INVALID_ARGUMENT",
                        "--emotion 可选 happy、sad、angry、fearful、disgusted、surprised。",
                    )
                })
            })
            .transpose()?;
        if maximum == Some(0) {
            return Err(Error::new("INVALID_ARGUMENT", "--max-chars 必须大于零。"));
        }
        let prefix = format!(
            "{:x}.{}.{}.{}.{}.",
            self.scope,
            self.revision,
            self.change,
            section.unwrap_or("all"),
            mark.unwrap_or("all")
        );
        let prefix = emotion.map_or_else(|| prefix.clone(), |value| format!("{prefix}{value}."));
        let mut skip = match cursor {
            Some(cursor) => cursor
                .strip_prefix(&prefix)
                .and_then(|rest| rest.parse::<usize>().ok())
                .ok_or_else(|| {
                    Error::new("STALE_CURSOR", "文稿或筛选已更新，请重新读取这一范围。")
                })?,
            None => 0,
        };
        let offset = skip;
        let ids = mark
            .map(|reference| {
                index(reference, 'M', self.marks.len()).map(|i| {
                    self.marks[i]
                        .anchor
                        .ids
                        .iter()
                        .map(String::as_str)
                        .collect::<HashSet<_>>()
                })
            })
            .transpose()?;
        let mut total = 0;
        let mut emitted = 0;
        let limit = maximum.unwrap_or(usize::MAX);
        let mut paragraphs = Vec::new();
        for number in self.section(section)? {
            let p = &self.paragraphs[number];
            let mut source_offset = 0;
            let mut first_offset = None;
            let mut text = String::new();
            for word in &self.words[p.first..p.end] {
                let chars = word.text.chars().count();
                if ids
                    .as_ref()
                    .is_none_or(|ids| ids.contains(word.id.as_str()))
                    && emotion_filter.is_none_or(|filter| {
                        word.emotion
                            .as_ref()
                            .is_some_and(|note| note.emotion == filter)
                    })
                {
                    total += chars;
                    let ignored = skip.min(chars);
                    skip -= ignored;
                    let count = (chars - ignored).min(limit - emitted);
                    if count > 0 {
                        first_offset.get_or_insert(source_offset + ignored);
                        text.extend(word.text.chars().skip(ignored).take(count));
                        emitted += count;
                    }
                } else if let Some(first_offset) = first_offset.take() {
                    paragraphs.push(json!({"ref":format!("P{}",number+1),"text":std::mem::take(&mut text),"fromChar":first_offset}));
                }
                source_offset += chars;
            }
            if let Some(first_offset) = first_offset {
                paragraphs.push(
                    json!({"ref":format!("P{}",number+1),"text":text,"fromChar":first_offset}),
                );
            }
        }
        let next = offset.saturating_add(emitted);
        Ok(
            json!({"revision":self.revision,"change":self.change,"charCount":emitted,"totalChars":total,
            "paragraphs":paragraphs,"nextCursor":(next < total).then(|| format!("{prefix}{next}"))}),
        )
    }

    pub fn find(&self, query: &str, section: Option<&str>, limit: usize) -> Result<Value> {
        if query.is_empty() {
            return Err(Error::new("INVALID_ARGUMENT", "请输入要查找的原话。"));
        }
        let mut matches = Vec::new();
        for number in self.section(section)? {
            let paragraph = &self.paragraphs[number];
            let text: String = self.words[paragraph.first..paragraph.end]
                .iter()
                .map(|word| word.text.as_str())
                .collect();
            for (start, _) in text.match_indices(query) {
                if matches.len() == limit {
                    break;
                }
                let before: String = text[..start]
                    .chars()
                    .rev()
                    .take(24)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let after: String = text[start + query.len()..].chars().take(24).collect();
                matches.push(json!({"paragraph":format!("P{}",number+1),"quote":query,"before":before,"followedBy":after,
                    "fromChar":text[..start].chars().count()}));
            }
            if matches.len() == limit {
                break;
            }
        }
        Ok(json!({"revision":self.revision,"change":self.change,"matches":matches}))
    }

    pub fn find_marks(
        &self,
        kind: Option<&str>,
        origin: Option<&str>,
        section: Option<&str>,
        preset: Option<&str>,
    ) -> Result<Value> {
        let dictionary = dictionary()?;
        let types = preset
            .map(|name| {
                dictionary["presets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["code"] == name)
                    .and_then(|item| item["types"].as_array())
                    .ok_or_else(|| Error::new("UNKNOWN_PRESET", "标记预设不存在。"))
            })
            .transpose()?;
        let range = self.section(section)?;
        let mut output = Vec::new();
        for (index, mark) in self.marks.iter().enumerate() {
            if kind.is_some_and(|kind| kind != mark.kind)
                || origin.is_some_and(|origin| origin != mark.origin)
                || types.is_some_and(|types| !types.iter().any(|kind| kind == &mark.kind))
            {
                continue;
            }
            let ids: HashSet<_> = mark.anchor.ids.iter().map(String::as_str).collect();
            let paragraphs: Vec<_> = range
                .clone()
                .filter(|&number| {
                    let p = &self.paragraphs[number];
                    self.words[p.first..p.end]
                        .iter()
                        .any(|word| ids.contains(word.id.as_str()))
                })
                .map(|number| format!("P{}", number + 1))
                .collect();
            if !paragraphs.is_empty() {
                output.push(json!({"ref":format!("M{}",index+1),"type":mark.kind,"origin":mark.origin,"note":mark.note,"paragraphs":paragraphs}));
            }
        }
        Ok(json!({"revision":self.revision,"change":self.change,"matches":output}))
    }

    pub(crate) fn resolve(&self, operation: Organize) -> Result<EditCommand> {
        match operation {
            Organize::AddHeading {
                at,
                level,
                title,
                summary,
            } => Ok(EditCommand::SetStructure {
                target: self.targets(at)?.remove(0),
                structure: StructureKind::Heading { level, title },
                summary,
            }),
            Organize::UpdateHeading {
                section,
                title,
                level,
                summary,
            } => {
                let section = &self.sections[index(&section, 'S', self.sections.len())?];
                Ok(EditCommand::SetStructure {
                    target: target(&self.words[self.paragraphs[section.first].first]),
                    structure: StructureKind::Heading {
                        level: level.unwrap_or(section.heading.level),
                        title: title.unwrap_or_else(|| section.heading.title.clone()),
                    },
                    summary,
                })
            }
            Organize::RemoveHeading { section } => {
                let section = &self.sections[index(&section, 'S', self.sections.len())?];
                Ok(EditCommand::SetStructure {
                    target: target(&self.words[self.paragraphs[section.first].first]),
                    structure: StructureKind::Remove,
                    summary: None,
                })
            }
            Organize::SplitParagraph { at } => Ok(EditCommand::SetStructure {
                target: self.targets(at)?.remove(0),
                structure: StructureKind::Paragraph,
                summary: None,
            }),
            Organize::JoinParagraph { paragraph } => {
                let i = index(&paragraph, 'P', self.paragraphs.len())?;
                let paragraph = &self.paragraphs[i];
                if i == 0 || paragraph.heading.is_some() {
                    return Err(Error::new(
                        "INVALID_STRUCTURE",
                        "请选择有上一段且不带标题的正文段落。",
                    ));
                }
                Ok(EditCommand::SetStructure {
                    target: target(&self.words[paragraph.first]),
                    structure: StructureKind::Join,
                    summary: None,
                })
            }
            Organize::AddMark { at, kind, note } => Ok(EditCommand::AddMark {
                targets: self.targets(at)?,
                kind,
                origin: "agent".to_owned(),
                note,
            }),
            Organize::UpdateMark { mark, kind, note } => Ok(EditCommand::ChangeMark {
                key: self.marks[index(&mark, 'M', self.marks.len())?].id.clone(),
                kind,
                note,
                remove: false,
            }),
            Organize::RemoveMark { mark } => Ok(EditCommand::ChangeMark {
                key: self.marks[index(&mark, 'M', self.marks.len())?].id.clone(),
                kind: None,
                note: None,
                remove: true,
            }),
            Organize::CorrectText { at, text } => {
                let expected = self.selected_text(&at)?;
                let mut targets = self.targets(at)?;
                let target = targets.remove(0);
                Ok(EditCommand::CorrectText {
                    target,
                    through: targets.pop(),
                    expected,
                    text,
                })
            }
        }
    }

    fn selected_text(&self, anchor: &Quote) -> Result<String> {
        let (text, offsets) = self.quote_text();
        let (from, to) = self.locate(&text, &offsets, anchor)?;
        Ok(text[from..to].into())
    }
    fn targets(&self, anchor: Quote) -> Result<Vec<TextTarget>> {
        let words = &self.words;
        let (text, offsets) = self.quote_text();
        let (from, to) = self.locate(&text, &offsets, &anchor)?;
        let mut offset = 0;
        Ok(words
            .iter()
            .filter_map(|word| {
                let start = offset;
                offset += word.text.len();
                if offset <= from || start >= to {
                    return None;
                }
                Some(target(word))
            })
            .collect())
    }
}

fn target(word: &Word) -> TextTarget {
    TextTarget {
        clip_id: word.clip_id.clone(),
        word_id: word.word_id.clone(),
        expected_start_frame: Some(word.source_start_frame),
        expected_end_frame: Some(word.source_end_frame),
    }
}

fn index(reference: &str, prefix: char, length: usize) -> Result<usize> {
    reference
        .strip_prefix(prefix)
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .filter(|&i| i < length)
        .ok_or_else(|| Error::new("UNKNOWN_REFERENCE", "该文稿版本没有这个引用。"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportSelection {
    pub base_revision: u64,
    pub base_change: u64,
    pub at: Quote,
}

#[derive(serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Patch {
    pub base_revision: u64,
    pub base_change: u64,
    pub operations: Vec<PatchOperation>,
}

#[derive(serde::Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PatchOperation {
    Delete {
        at: Quote,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Replace {
        at: Quote,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Move {
        at: Quote,
        before: Option<Quote>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(serde::Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Quote {
    Exact(Anchor),
    Span { from: Anchor, through: Anchor },
}

impl Quote {
    fn scoped(&self) -> bool {
        match self {
            Self::Exact(a) => a.paragraph.is_some(),
            Self::Span { from, through } => from.paragraph.is_some() || through.paragraph.is_some(),
        }
    }
}

impl PatchOperation {
    pub(crate) fn reason(&self) -> Option<&str> {
        match self {
            Self::Delete { reason, .. }
            | Self::Replace { reason, .. }
            | Self::Move { reason, .. } => reason
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        }
    }

    pub(crate) fn scoped(&self) -> bool {
        match self {
            Self::Delete { at, .. } | Self::Replace { at, .. } => at.scoped(),
            Self::Move { at, before, .. } => {
                at.scoped() || before.as_ref().is_some_and(Quote::scoped)
            }
        }
    }
}

pub(crate) struct ResolvedPatch {
    pub command: EditCommand,
    pub change: Value,
    pub before_frame: u64,
    pub after_frame: u64,
}

impl Manuscript {
    // Only patch resolution reads this transient projection. Refresh from the sequence
    // for moves, overlapping cues and requests using paragraph references.
    pub(crate) fn advance_deletions(&mut self, cuts: &[crate::wave::Range]) -> bool {
        if cuts.is_empty()
            || self
                .words
                .windows(2)
                .any(|pair| pair[0].end_frame > pair[1].start_frame)
            || cuts.windows(2).any(|pair| pair[0].end > pair[1].start)
        {
            return false;
        }
        let mut pending = cuts.iter().peekable();
        let mut shift = 0;
        let mut safe = true;
        self.words.retain_mut(|word| {
            while let Some(cut) = pending.next_if(|cut| cut.end <= word.start_frame) {
                shift += cut.end - cut.start;
            }
            if let Some(cut) = pending.peek()
                && word.end_frame > cut.start
            {
                safe &= word.start_frame >= cut.start && word.end_frame <= cut.end;
                return false;
            }
            word.start_frame -= shift;
            word.end_frame -= shift;
            true
        });
        safe
    }

    pub(crate) fn context(&self, frame: u64) -> (String, String) {
        let index = self.words.partition_point(|w| w.start_frame < frame);
        let left = self.words[..index]
            .iter()
            .rev()
            .flat_map(|w| w.text.chars().rev())
            .take(32)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let right = self.words[index..]
            .iter()
            .flat_map(|w| w.text.chars())
            .take(32)
            .collect();
        (left, right)
    }

    fn quote_text(&self) -> (String, Vec<usize>) {
        let mut text = String::new();
        let mut offsets = vec![0];
        for word in &self.words {
            text.push_str(&word.text);
            offsets.push(text.len());
        }
        (text, offsets)
    }

    fn locate(&self, text: &str, offsets: &[usize], selection: &Quote) -> Result<(usize, usize)> {
        let resolve = |anchor: &Anchor| {
            let (lo, hi) = if let Some(reference) = &anchor.paragraph {
                let p = &self.paragraphs[index(reference, 'P', self.paragraphs.len())?];
                (offsets[p.first], offsets[p.end])
            } else {
                (0, text.len())
            };
            let (from, to) = Self::locate_quote(&text[lo..hi], anchor)?;
            Ok::<_, Error>((lo + from, lo + to))
        };
        match selection {
            Quote::Exact(anchor) => resolve(anchor),
            Quote::Span { from, through } => {
                let (start, first_end) = resolve(from)?;
                let (last_start, end) = resolve(through)?;
                if start > last_start || first_end > end {
                    return Err(Error::new("INVALID_TEXT_TARGET", "首尾引文顺序不正确。"));
                }
                Ok((start, end))
            }
        }
    }

    fn locate_quote(text: &str, anchor: &Anchor) -> Result<(usize, usize)> {
        if anchor.quote.is_empty() {
            return Err(Error::new("INVALID_TEXT_TARGET", "请提供定位用的原话。"));
        }
        let mut matches = text.char_indices().filter_map(|(from, _)| {
            let after = text[from..].strip_prefix(&anchor.quote)?;
            (after.starts_with(&anchor.followed_by) && text[..from].ends_with(&anchor.preceded_by))
                .then_some((from, from + anchor.quote.len()))
        });
        let (from, to) = matches
            .next()
            .ok_or_else(|| Error::new("UNKNOWN_RANGE", "文稿找不到指定原话及上下文。"))?;
        if matches.next().is_some() {
            return Err(Error::new(
                "AMBIGUOUS_TEXT",
                "原话出现多次，请补充前文或后文。",
            ));
        }
        Ok((from, to))
    }

    pub(crate) fn deletion_selection(
        &self,
        quote: &Quote,
    ) -> Result<Vec<crate::live::TextDeleteSlice>> {
        self.deletion_selections(std::slice::from_ref(quote))
    }

    pub(crate) fn deletion_selections(
        &self,
        quotes: &[Quote],
    ) -> Result<Vec<crate::live::TextDeleteSlice>> {
        let (text, offsets) = self.quote_text();
        let mut result = Vec::new();
        for quote in quotes {
            let (from, to) = self.locate(&text, &offsets, quote)?;
            let first = offsets.partition_point(|&offset| offset <= from) - 1;
            let end = offsets.partition_point(|&offset| offset < to);
            result.extend((first..end).map(|index| {
                let word = &self.words[index];
                let offset = offsets[index];
                let local_from = from.saturating_sub(offset);
                let local_to = (to - offset).min(word.text.len());
                crate::live::TextDeleteSlice {
                    id: word.id.clone(),
                    text: word.text.clone(),
                    from: word.text[..local_from].encode_utf16().count(),
                    to: word.text[..local_to].encode_utf16().count(),
                    clip_id: Some(word.clip_id.clone()),
                    word_id: Some(word.word_id.clone()),
                }
            }));
        }
        Ok(result)
    }

    fn quote(&self, anchor: &Quote) -> Result<&[Word]> {
        let (text, offsets) = self.quote_text();
        let (from, to) = self.locate(&text, &offsets, anchor)?;
        let alignment_error = || {
            Error::new(
                "ALIGNMENT_REQUIRED",
                "剪口落在现有字幕单元内部，需要更细的字词对齐。",
            )
        };
        let first = offsets
            .binary_search(&from)
            .map_err(|_| alignment_error())?;
        let end = offsets.binary_search(&to).map_err(|_| alignment_error())?;
        let words = &self.words[first..end];
        if words.iter().any(|word| word.partial) {
            return Err(alignment_error());
        }
        Ok(words)
    }

    pub(crate) fn quote_range(&self, anchor: &Quote) -> Result<crate::wave::Range> {
        let words = self.quote(anchor)?;
        Ok(crate::wave::Range {
            start: words.first().unwrap().start_frame,
            end: words.last().unwrap().end_frame,
        })
    }

    pub(crate) fn resolve_patch(
        &self,
        operation: &PatchOperation,
        total: u64,
    ) -> Result<ResolvedPatch> {
        use crate::wave::Range;
        let at = match operation {
            PatchOperation::Delete { at, .. }
            | PatchOperation::Replace { at, .. }
            | PatchOperation::Move { at, .. } => at,
        };
        let words = self.quote(at)?;
        let original_text = words.iter().map(|w| w.text.as_str()).collect::<String>();
        let start = words.first().unwrap().start_frame;
        let end = words.last().unwrap().end_frame;
        if let PatchOperation::Move { before, .. } = operation {
            let destination = before
                .as_ref()
                .map(|quote| self.quote(quote).map(|words| words[0].start_frame))
                .transpose()?
                .unwrap_or(total);
            if (start..=end).contains(&destination) {
                return Err(Error::new(
                    "EMPTY_EDIT",
                    "移动位置与原话所在区间重叠或紧邻。",
                ));
            }
            let placed = if destination > end {
                destination - (end - start)
            } else {
                destination
            };
            return Ok(ResolvedPatch {
                command: EditCommand::MoveRange {
                    start,
                    end,
                    before: destination,
                },
                change: json!({"op":"move","original":original_text,"before":before.as_ref().map(|q|self.selected_text(q)).transpose()?}),
                before_frame: start,
                after_frame: placed,
            });
        }
        let target = match operation {
            PatchOperation::Replace { target, .. } => target.as_str(),
            _ => "",
        };
        if target == original_text {
            return Err(Error::new("EMPTY_EDIT", "目标与原话相同。"));
        }
        let keep = retained_units(words, target)?;
        let mut deleted = Vec::<(Range, String)>::new();
        let mut consecutive = false;
        for (index, word) in words.iter().enumerate() {
            if keep.contains(&index) {
                consecutive = false;
                continue;
            }
            if consecutive {
                let (range, text) = deleted.last_mut().unwrap();
                range.end = word.end_frame;
                text.push_str(&word.text);
            } else {
                deleted.push((
                    Range {
                        start: word.start_frame,
                        end: word.end_frame,
                    },
                    word.text.clone(),
                ));
            }
            consecutive = true;
        }
        if target.is_empty() && end - start == total {
            return Err(Error::new("EMPTY_EDIT", "删除会移除主序列全部音频。"));
        }
        let original = (0..words.len()).collect::<Vec<_>>();
        let retained = original
            .iter()
            .copied()
            .filter(|index| keep.contains(index))
            .collect::<Vec<_>>();
        // Compare alignment-unit identities so identical pronunciations remain distinguishable.
        let changes = similar::capture_diff_slices(similar::Algorithm::Myers, &original, &retained)
            .into_iter()
            .map(|change| {
                let text = words[change.old_range()]
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<String>();
                let kind = if change.tag() == similar::DiffTag::Equal {
                    "equal"
                } else {
                    "delete"
                };
                json!({"kind":kind,"text":text})
            })
            .collect::<Vec<_>>();
        Ok(ResolvedPatch {
            before_frame: deleted[0].0.start,
            after_frame: deleted[0].0.start,
            command: EditCommand::DeleteRanges {
                ranges: deleted.iter().map(|(range, _)| *range).collect(),
            },
            change: json!({"op":if target.is_empty() {"delete"} else {"replace"},"original":original_text,
                "target":target,"removed":deleted.iter().map(|(_, text)| text).collect::<Vec<_>>(),"diff":changes}),
        })
    }
}

fn retained_units(words: &[Word], target: &str) -> Result<HashSet<usize>> {
    if target.is_empty() {
        return Ok(HashSet::new());
    }
    // Column n is reachable when the first n bytes of the goal can be spoken
    // by a subsequence of complete alignment units. Reverse traversal prefers
    // later repeated units without giving up a feasible earlier predecessor.
    let width = target.len() + 1;
    if (words.len() + 1).saturating_mul(width) > 4_000_000 {
        return Err(Error::new(
            "INVALID_TEXT_TARGET",
            "请把单条替换拆成较短的原话。",
        ));
    }
    let mut rows = vec![vec![false; width]];
    rows[0][0] = true;
    for word in words {
        let prior = rows.last().unwrap();
        let mut next = prior.clone();
        for (offset, suffix) in target
            .char_indices()
            .map(|(offset, _)| (offset, &target[offset..]))
        {
            if prior[offset] && suffix.starts_with(&word.text) {
                next[offset + word.text.len()] = true;
            }
        }
        rows.push(next);
    }
    let mut offset = target.len();
    if !rows.last().unwrap()[offset] {
        return Err(Error::new(
            "UNREACHABLE_TEXT_TARGET",
            "目标无法通过删除完整对齐单元得到。请检查目标是否增字、调序或需要更细对齐。",
        ));
    }
    let mut keep = HashSet::new();
    for (index, word) in words.iter().enumerate().rev() {
        if let Some(prefix) = target[..offset].strip_suffix(&word.text)
            && rows[index][prefix.len()]
        {
            keep.insert(index);
            offset = prefix.len();
        }
    }
    Ok(keep)
}
