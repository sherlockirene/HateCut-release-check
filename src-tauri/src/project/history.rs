use crate::{
    live::{Draft, Error, Mark, Result, Snapshot},
    media::TrackDocument,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS edit_history (
    id INTEGER PRIMARY KEY, stack INTEGER NOT NULL, actor TEXT NOT NULL, draft TEXT NOT NULL,
    result TEXT, marks TEXT
); CREATE INDEX IF NOT EXISTS edit_history_stack ON edit_history(stack, id);";

#[derive(Serialize, Deserialize)]
pub(crate) struct HistoryMark {
    pub(crate) asset_id: String,
    pub(crate) stream: usize,
    pub(crate) mark: Mark,
}

struct Entry {
    id: i64,
    actor: String,
    prior: String,
    result: Option<String>,
    marks: Option<String>,
}

pub(crate) fn initialize(transaction: &Transaction<'_>) -> Result<()> {
    transaction.execute_batch(SCHEMA)?;
    Ok(())
}

pub(crate) fn migrate(
    transaction: &Transaction<'_>,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
) -> Result<()> {
    initialize(transaction)?;
    transaction.execute("DELETE FROM edit_history", [])?;
    for (stack, drafts) in [undo, redo].into_iter().enumerate() {
        for draft in drafts {
            transaction.execute(
                "INSERT INTO edit_history(stack,actor,draft) VALUES (?1,'legacy',?2)",
                params![stack as i64, serde_json::to_string(&draft)?],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn record(
    transaction: &Transaction<'_>,
    actor: &str,
    prior: Option<Draft>,
    current: &Draft,
    marks: &[HistoryMark],
) -> Result<()> {
    if prior.is_none() && marks.is_empty() {
        return Ok(());
    }
    transaction.execute(
        "DELETE FROM edit_history WHERE stack=1 AND (?1='desktop' OR actor!='desktop')",
        [actor],
    )?;
    let result = (actor == "desktop" && prior.is_some())
        .then(|| serde_json::to_string(current))
        .transpose()?;
    let marks = (!marks.is_empty())
        .then(|| serde_json::to_string(marks))
        .transpose()?;
    let prior = prior.as_ref().map(serde_json::to_string).transpose()?;
    transaction.execute(
        "INSERT INTO edit_history(stack,actor,draft,result,marks) VALUES (0,?1,?2,?3,?4)",
        params![actor, prior.as_deref().unwrap_or_default(), result, marks],
    )?;
    Ok(())
}

pub(crate) fn availability(connection: &Connection, desktop: bool) -> Result<(bool, bool)> {
    let sql = if desktop {
        "SELECT EXISTS(SELECT 1 FROM edit_history WHERE stack=0 AND actor='desktop'), EXISTS(SELECT 1 FROM edit_history WHERE stack=1 AND actor='desktop')"
    } else {
        "SELECT EXISTS(SELECT 1 FROM edit_history WHERE stack=0), EXISTS(SELECT 1 FROM edit_history WHERE stack=1)"
    };
    Ok(connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?)
}

pub(crate) fn travel(
    transaction: &Transaction<'_>,
    snapshot: &mut Snapshot,
    forward: bool,
    desktop: bool,
    mut read_track: impl FnMut(&str, usize) -> Result<TrackDocument>,
    mut write_track: impl FnMut(&str, usize, &TrackDocument) -> Result<()>,
) -> Result<bool> {
    let from = i64::from(forward);
    let entry = transaction.query_row(
        "SELECT id,actor,draft,result,marks FROM edit_history WHERE stack=?1 AND (?2=0 OR actor='desktop') ORDER BY id DESC LIMIT 1",
        params![from, desktop],
        |row| Ok(Entry { id: row.get(0)?, actor: row.get(1)?, prior: row.get(2)?, result: row.get(3)?, marks: row.get(4)? }),
    ).optional()?;
    let Some(entry) = entry else {
        return if desktop {
            Err(Error::new(
                "NO_DESKTOP_HISTORY",
                "没有可撤销或重做的本次桌面剪辑。",
            ))
        } else {
            Ok(false)
        };
    };
    if let Some(marks) = entry.marks {
        for item in serde_json::from_str::<Vec<HistoryMark>>(&marks)? {
            let mut document = read_track(&item.asset_id, item.stream)?;
            restore_mark(&mut document, item.mark, forward)?;
            write_track(&item.asset_id, item.stream, &document)?;
        }
        transaction.execute("DELETE FROM edit_history WHERE id=?1", [entry.id])?;
        transaction.execute(
            "INSERT INTO edit_history(stack,actor,draft,marks) VALUES (?1,?2,'',?3)",
            params![1 - from, entry.actor, marks],
        )?;
        return Ok(true);
    }

    let draft: Draft = serde_json::from_str(&entry.prior)?;
    let current = &snapshot.draft;
    let next =
        if desktop {
            let expected: Draft =
                serde_json::from_str(entry.result.as_deref().ok_or_else(|| {
                    Error::new("UNDO_CONFLICT", "这条历史缺少独立撤销所需的数据。")
                })?)?;
            if *current == expected {
                draft
            } else {
                let assets = &snapshot.assets;
                let current_sequence = current.project_sequence(assets)?;
                let expected_sequence = expected.project_sequence(assets)?;
                let desired_sequence = draft.project_sequence(assets)?;
                let mut next = current.clone();
                next.main_sequence =
                    Some(current_sequence.reverse_change(&expected_sequence, &desired_sequence)?);
                next
            }
        } else {
            draft
        };
    let prior = serde_json::to_string(current)?;
    let result = (entry.actor == "desktop")
        .then(|| serde_json::to_string(&next))
        .transpose()?;
    transaction.execute("DELETE FROM edit_history WHERE id=?1", [entry.id])?;
    transaction.execute(
        "INSERT INTO edit_history(stack,actor,draft,result) VALUES (?1,?2,?3,?4)",
        params![1 - from, entry.actor, prior, result],
    )?;
    snapshot.replace_draft(next);
    Ok(true)
}

fn restore_mark(document: &mut TrackDocument, mark: Mark, forward: bool) -> Result<()> {
    let found = document
        .marks
        .iter()
        .position(|existing| existing.id == mark.id);
    let conflict = || {
        Error::new(
            "UNDO_CONFLICT",
            "该标记或对应文字已发生变化，当前标记没有改动。",
        )
    };
    if forward {
        if found.is_some()
            || mark
                .anchor
                .ids
                .iter()
                .any(|id| !document.words.iter().any(|word| &word.id == id))
        {
            return Err(conflict());
        }
        document.marks.push(mark);
    } else {
        let index = found
            .filter(|&index| document.marks[index] == mark)
            .ok_or_else(conflict)?;
        document.marks.remove(index);
    }
    Ok(())
}

pub(super) fn refine_mark_anchors(
    transaction: &Transaction<'_>,
    asset: &str,
    stream: usize,
    before: &[Mark],
    after: &[Mark],
) -> Result<()> {
    let changed: Vec<_> = before
        .iter()
        .zip(after)
        .filter(|(old, new)| old != new)
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let mut query =
        transaction.prepare("SELECT id,marks FROM edit_history WHERE marks IS NOT NULL")?;
    let rows = query
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (id, json) in rows {
        let mut marks: Vec<HistoryMark> = serde_json::from_str(&json)?;
        let mut updated = false;
        for entry in &mut marks {
            if entry.asset_id == asset
                && entry.stream == stream
                && let Some((_, new)) = changed.iter().find(|(old, _)| **old == entry.mark)
            {
                entry.mark.clone_from(new);
                updated = true;
            }
        }
        if updated {
            transaction.execute(
                "UPDATE edit_history SET marks=?2 WHERE id=?1",
                params![id, serde_json::to_string(&marks)?],
            )?;
        }
    }
    Ok(())
}
