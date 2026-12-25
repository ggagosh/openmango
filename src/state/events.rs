//! Application events for reactive UI updates

use uuid::Uuid;

use crate::bson::DocumentKey;
use crate::state::SessionKey;
use crate::state::app_state::CollectionTransferStatus;

/// Events emitted by AppState for UI reactivity
#[derive(Debug, Clone)]
pub enum AppEvent {
    // Connection lifecycle
    ConnectionAdded,
    ConnectionUpdated,
    ConnectionSaveFinished {
        connection_id: Uuid,
        result: Result<(), String>,
    },
    ConnectionRemoved,

    // Connection state changes
    Connecting(Uuid),
    Connected(Uuid),
    Disconnected(Uuid),
    ConnectionFailed {
        connection_id: Uuid,
        error: String,
    },

    // Data loaded
    DatabasesLoaded(Vec<String>),
    CollectionsLoaded(Vec<String>),
    CollectionsFailed(String),
    DocumentsLoaded {
        session: SessionKey,
        /// Documents on the loaded page.
        shown: usize,
        /// Documents matching the query, when that is known.
        total: Option<u64>,
        elapsed: std::time::Duration,
    },
    DocumentsLoadFailed {
        session: SessionKey,
        error: String,
    },
    DocumentInserted {
        session: SessionKey,
        editor: Option<crate::state::EditorSessionId>,
    },
    DocumentInsertFailed {
        session: SessionKey,
        editor: Option<crate::state::EditorSessionId>,
        error: String,
    },
    DocumentsInserted {
        count: usize,
    },
    DocumentsInsertFailed {
        count: usize,
        error: String,
    },
    DocumentDraftChanged {
        session: SessionKey,
    },
    DocumentSaved {
        session: SessionKey,
        document: DocumentKey,
        editor: Option<crate::state::EditorSessionId>,
    },
    DocumentSaveFailed {
        session: SessionKey,
        document: DocumentKey,
        editor: Option<crate::state::EditorSessionId>,
        error: String,
    },
    DocumentDeleted {
        session: SessionKey,
        document: DocumentKey,
    },
    DocumentDeleteFailed {
        session: SessionKey,
        error: String,
    },
    IndexesLoaded {
        count: usize,
    },
    IndexesLoadFailed {
        error: String,
    },
    IndexDropped {
        name: String,
    },
    IndexDropFailed {
        error: String,
    },
    IndexCreated {
        session: SessionKey,
        name: Option<String>,
    },
    IndexCreateFailed {
        session: SessionKey,
        error: String,
    },
    DocumentsUpdated {
        session: SessionKey,
        matched: u64,
        modified: u64,
    },
    DocumentsUpdateFailed {
        session: SessionKey,
        error: String,
    },
    DocumentsDeleted {
        session: SessionKey,
        deleted: u64,
    },
    DocumentsDeleteFailed {
        session: SessionKey,
        error: String,
    },
    AggregationCompleted {
        session: SessionKey,
        count: usize,
        preview: bool,
        limited: bool,
    },
    AggregationFailed {
        session: SessionKey,
        error: String,
    },
    ExplainStarted {
        session: SessionKey,
        scope: crate::state::ExplainScope,
    },
    ExplainCompleted {
        session: SessionKey,
        scope: crate::state::ExplainScope,
    },
    ExplainFailed {
        session: SessionKey,
        scope: crate::state::ExplainScope,
        error: String,
    },

    // Transfer events
    CompareChanged {
        compare_id: Uuid,
    },
    TransferPreviewLoaded {
        transfer_id: Uuid,
    },
    TransferStarted {
        transfer_id: Uuid,
    },
    TransferCompleted {
        transfer_id: Uuid,
        count: u64,
    },
    TransferFailed {
        transfer_id: Uuid,
        error: String,
    },
    TransferCancelled {
        transfer_id: Uuid,
    },

    /// Initialize database transfer progress (for database-scope operations)
    DatabaseTransferStarted {
        transfer_id: Uuid,
        collections: Vec<String>,
    },

    /// Collection progress update (for database-scope operations)
    CollectionProgressUpdate {
        transfer_id: Uuid,
        collection_name: String,
        status: CollectionTransferStatus,
        documents_processed: u64,
        documents_total: Option<u64>,
    },

    // Schema analysis
    SchemaAnalyzed {
        session: SessionKey,
    },
    SchemaFailed {
        session: SessionKey,
        error: String,
    },

    // Agent proposals and operations
    AgentActivityChanged,

    // View navigation
    ViewChanged,

    // Dates are now drawn in the other zone; rows that cache their text must rebuild it.
    DateDisplayChanged,
    /// "Show system collections" was switched; the sidebar lists or hides `system.*` rows.
    SystemCollectionsVisibilityChanged,

    // Auto-update
    UpdateAvailable {
        version: String,
    },
}
