// Keep the CLI contract tests in the same integration crate and namespace.
// Grouped includes preserve individual name filters and --exact for media_cli.
include!("media_cli/fixtures.rs");
include!("media_cli/sources_and_documents.rs");
include!("media_cli/track_edits.rs");
include!("media_cli/playback_cache.rs");
include!("media_cli/timeline_edits.rs");
include!("media_cli/manuscript_edits.rs");
include!("media_cli/speech_queue.rs");
include!("media_cli/speech_models.rs");
include!("media_cli/speech_review.rs");
