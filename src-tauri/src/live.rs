//! Compatibility entry point for the project editing API.

pub use crate::project::{
    error::{Error, Result},
    legacy::{apply_operations, document, find_marks, spans},
    model::{
        Clip, Draft, Group, Intent, IntentStatus, Mark, MarkAnchor, Operation, Placement,
        ProjectData, Snapshot, Span, dictionary,
    },
    store::Store,
    text_delete::{QuotedDeletion, TextDeletePlan, TextDeleteSlice},
};
