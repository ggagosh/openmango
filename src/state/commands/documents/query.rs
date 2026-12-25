use gpui_kit::{App, AppContext as _, Entity};
use mongodb::bson::{Bson, Document, doc};

use crate::bson::{DocumentKey, doc_root_id, format_relaxed_json_compact};
use crate::connection::FindDocumentsOptions;
use crate::connection::ops::documents::{DocumentPage, find_documents_page_async};
use crate::state::{
    AppEvent, AppState, DocumentQuery, QueryContent, QueryDefinition, SessionData, SessionDocument,
    SessionKey, StatusMessage,
};

use crate::state::AppCommands;

fn begin_document_query(
    data: &mut SessionData,
    request_id: u64,
    cancellation: crate::connection::types::CancellationToken,
) {
    if let Some(previous) = data.query_cancellation.take() {
        previous.cancel();
    }
    data.is_loading = true;
    data.query_error = None;
    data.query_cancellation = Some(cancellation);
    data.request_id = request_id;
}

fn record_document_query_success(
    data: &mut SessionData,
    request_id: u64,
    documents: Vec<Document>,
    filter: Option<Document>,
    total: Option<u64>,
    counting: bool,
) -> bool {
    if data.request_id != request_id {
        return false;
    }
    let items: Vec<SessionDocument> = documents
        .into_iter()
        .enumerate()
        .map(|(index, document)| SessionDocument {
            key: DocumentKey::from_document(&document, index),
            doc: document,
        })
        .collect();
    data.index_by_key =
        items.iter().enumerate().map(|(index, item)| (item.key.clone(), index)).collect();
    data.items = items;
    data.loaded = true;
    data.is_loading = false;
    data.query_error = None;
    if !counting {
        return record_document_total(data, request_id, filter, total);
    }
    // The token stays, so the next query or closing the tab stops the count. Paging through the
    // same query keeps its last total on screen meanwhile.
    if data.total_filter != filter {
        data.total = None;
    }
    true
}

fn record_document_total(
    data: &mut SessionData,
    request_id: u64,
    filter: Option<Document>,
    total: Option<u64>,
) -> bool {
    if data.request_id != request_id {
        return false;
    }
    data.total = total;
    data.total_filter = filter;
    data.query_cancellation = None;
    true
}

/// A filter that names one `_id` and returns one document is someone reading that document —
/// a followed reference, or an id typed into the filter bar. Expanding it saves the click the
/// user was always going to make.
fn expand_single_document_lookup(session: &mut crate::state::SessionState) {
    if session.data.items.len() != 1 {
        return;
    }
    let is_id_lookup = session
        .data
        .filter
        .as_ref()
        .is_some_and(|filter| filter.len() == 1 && filter.contains_key("_id"));
    if !is_id_lookup {
        return;
    }
    if let Some(item) = session.data.items.first() {
        session.view.expanded_nodes.insert(doc_root_id(&item.key));
    }
}

fn record_document_query_failure(
    data: &mut SessionData,
    request_id: u64,
    report: crate::error::ErrorReport,
) -> bool {
    if data.request_id != request_id {
        return false;
    }
    data.is_loading = false;
    data.query_error = Some(report);
    data.query_cancellation = None;
    true
}

/// The query as run, for Copy and Ask AI.
fn query_context(definition: &QueryDefinition) -> String {
    let QueryContent::Documents(query) = &definition.content else {
        return String::new();
    };
    let mut context = format!(
        "Collection: {}.{}\nFilter: {}",
        definition.database,
        definition.collection.clone().unwrap_or_default(),
        query.filter_raw
    );
    for (label, raw) in [("Sort", &query.sort_raw), ("Projection", &query.projection_raw)] {
        if !raw.is_empty() && raw != "{}" {
            context.push_str(&format!("\n{label}: {raw}"));
        }
    }
    context
}

fn format_query_document(document: &Option<Document>) -> String {
    document
        .as_ref()
        .map(|document| {
            let value = Bson::Document(document.clone()).into_relaxed_extjson();
            format_relaxed_json_compact(&value)
        })
        .unwrap_or_default()
}

impl AppCommands {
    /// Load documents for a collection session with pagination.
    pub fn load_documents_for_session(
        state: Entity<AppState>,
        session_key: SessionKey,
        cx: &mut App,
    ) {
        if state.read(cx).session_has_invalid_edit(&session_key) {
            state.update(cx, |state, cx| {
                state.set_status_message(Some(StatusMessage::error(
                    "Finish or cancel the invalid field edit before loading documents.",
                )));
                cx.notify();
            });
            return;
        }
        let Some(client) = Self::client_for_session(&state, &session_key, cx) else {
            return;
        };

        // Get selected db/collection + session data
        let (
            database,
            collection,
            skip,
            limit,
            request_id,
            filter,
            sort,
            sort_raw,
            projection,
            max_time,
        ) = {
            let state = state.read(cx);
            let (page, per_page, request_id, filter, sort, sort_raw, projection) =
                match state.session(&session_key) {
                    Some(session) => (
                        session.data.page,
                        session.data.per_page,
                        session.data.request_id + 1,
                        session.data.filter.clone(),
                        session.data.sort.clone(),
                        session.data.sort_raw.clone(),
                        session.data.projection.clone(),
                    ),
                    None => (0, 50, 1, None, None, String::new(), None),
                };
            (
                session_key.database.clone(),
                session_key.collection.clone(),
                page * per_page as u64,
                per_page,
                request_id,
                filter,
                sort,
                sort_raw,
                projection,
                std::time::Duration::from_millis(
                    state.settings.interactive_query_timeout_ms.max(100),
                ),
            )
        };

        let query_definition = QueryDefinition {
            connection_id: session_key.connection_id,
            database: session_key.database.clone(),
            collection: Some(session_key.collection.clone()),
            content: QueryContent::Documents(Box::new(DocumentQuery {
                filter_raw: format_query_document(&filter),
                filter: filter.clone(),
                sort_raw: format_query_document(&sort),
                sort: sort.clone(),
                projection_raw: format_query_document(&projection),
                projection: projection.clone(),
            })),
        };
        let effective_sort = if sort.is_none() && sort_raw.trim().is_empty() {
            Some(doc! { "$natural": 1 })
        } else {
            sort
        };

        // Cancel actual driver/server work before replacing it with a newer request.
        let runtime = state.read(cx).connection_manager().runtime_handle();
        let cancellation = crate::connection::types::CancellationToken::new();
        state.update(cx, |state, cx| {
            let session = state.ensure_session(session_key.clone());
            begin_document_query(&mut session.data, request_id, cancellation.clone());
            cx.notify();
        });

        let task = runtime.spawn({
            let database_for_task = database.clone();
            let collection_for_task = collection.clone();
            let filter = filter.clone();
            async move {
                let started = std::time::Instant::now();
                let result = find_documents_page_async(
                    &client,
                    &database_for_task,
                    &collection_for_task,
                    FindDocumentsOptions {
                        filter,
                        sort: effective_sort,
                        projection,
                        skip,
                        limit,
                        max_time,
                        cancellation,
                    },
                )
                .await;
                (result, started.elapsed())
            }
        });

        // Handle result on main thread
        cx.spawn({
            let state = state.clone();
            let session_key = session_key.clone();
            async move |cx: &mut gpui_kit::AsyncApp| {
                let (mut result, elapsed): (Result<DocumentPage, crate::error::Error>, _) =
                    match task.await {
                        Ok(outcome) => outcome,
                        Err(error) => (
                            Err(crate::error::Error::Parse(format!(
                                "Document query task failed: {error}"
                            ))),
                            std::time::Duration::ZERO,
                        ),
                    };

                let counting = result.as_mut().ok().and_then(|page| page.counting.take());
                let is_counting = counting.is_some();

                cx.update(|cx| match result {
                    Ok(DocumentPage { documents, total, .. }) => {
                        let shown = documents.len();
                        state.update(cx, |state, cx| {
                            let Some(session) = state.session_mut(&session_key) else {
                                return;
                            };
                            if !record_document_query_success(
                                &mut session.data,
                                request_id,
                                documents,
                                filter.clone(),
                                total,
                                is_counting,
                            ) {
                                return;
                            }

                            session.view.selected_docs.clear();
                            session.view.selected_doc = None;
                            session.view.selected_node_id = None;
                            expand_single_document_lookup(session);

                            session.generation = session.generation.wrapping_add(1);
                            let event = AppEvent::DocumentsLoaded {
                                session: session_key.clone(),
                                shown,
                                total,
                                elapsed,
                            };
                            state.update_status_from_event(&event);
                            if let Err(error) = state.record_query(query_definition.clone()) {
                                state.set_status_message(Some(StatusMessage::error(format!(
                                    "Documents loaded, but {error}"
                                ))));
                            }
                            cx.emit(event);
                            cx.notify();
                        });
                    }
                    Err(error) => {
                        state.update(cx, |state, cx| {
                            let Some(session) = state.session_mut(&session_key) else {
                                return;
                            };
                            let report = crate::error::ErrorReport::from_error(
                                "Couldn't run the query",
                                &error,
                            )
                            .context(query_context(&query_definition));
                            if !record_document_query_failure(
                                &mut session.data,
                                request_id,
                                report.clone(),
                            ) {
                                return;
                            }
                            // The documents panel shows this error, so it's only recorded.
                            state.record_error(report.clone());
                            cx.emit(AppEvent::DocumentsLoadFailed {
                                session: session_key.clone(),
                                error: report.one_line(),
                            });
                            cx.notify();
                        });
                        log::error!("Failed to load documents: {}", error);
                    }
                });

                if let Some(counting) = counting {
                    let total = counting.await;
                    cx.update(|cx| {
                        state.update(cx, |state, cx| {
                            if let Some(session) = state.session_mut(&session_key)
                                && record_document_total(
                                    &mut session.data,
                                    request_id,
                                    filter,
                                    total,
                                )
                            {
                                cx.notify();
                            }
                        })
                    });
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use mongodb::bson::doc;

    use super::*;

    #[test]
    fn refresh_cancels_the_previous_query_token() {
        let previous = crate::connection::types::CancellationToken::new();
        let current = crate::connection::types::CancellationToken::new();
        let mut data = SessionData::default();
        data.query_cancellation = Some(previous.clone());
        data.query_error = Some(crate::error::ErrorReport::new("", "old failure"));

        begin_document_query(&mut data, 2, current.clone());

        assert!(previous.is_cancelled());
        assert!(!current.is_cancelled());
        assert_eq!(data.request_id, 2);
        assert!(data.is_loading);
        assert!(data.query_error.is_none());
    }

    #[test]
    fn current_query_failure_preserves_stale_documents() {
        let document = doc! { "_id": 1, "value": "stale but visible" };
        let mut data = SessionData::default();
        data.items = vec![SessionDocument {
            key: DocumentKey::from_document(&document, 0),
            doc: document.clone(),
        }];
        data.total = Some(1);
        data.loaded = true;
        data.is_loading = true;
        data.request_id = 7;
        data.query_cancellation = Some(crate::connection::types::CancellationToken::new());

        let report =
            crate::error::ErrorReport::new("Couldn't run the query", "Server rejected it.");
        assert!(record_document_query_failure(&mut data, 7, report.clone()));

        assert_eq!(data.items.len(), 1);
        assert_eq!(data.items[0].doc, document);
        assert_eq!(data.total, Some(1));
        assert!(data.loaded);
        assert!(!data.is_loading);
        assert_eq!(data.query_error, Some(report));
        assert!(data.query_cancellation.is_none());
    }

    #[test]
    fn stale_query_success_cannot_replace_current_documents() {
        let current_document = doc! { "_id": 9, "value": "current" };
        let stale_document = doc! { "_id": 8, "value": "stale" };
        let current = crate::connection::types::CancellationToken::new();
        let mut data = SessionData::default();
        data.items = vec![SessionDocument {
            key: DocumentKey::from_document(&current_document, 0),
            doc: current_document.clone(),
        }];
        data.total = Some(1);
        data.is_loading = true;
        data.request_id = 9;
        data.query_cancellation = Some(current.clone());

        assert!(!record_document_query_success(
            &mut data,
            8,
            vec![stale_document],
            None,
            Some(99),
            false
        ));

        assert_eq!(data.items.len(), 1);
        assert_eq!(data.items[0].doc, current_document);
        assert_eq!(data.total, Some(1));
        assert!(data.is_loading);
        assert!(!current.is_cancelled());
        assert!(data.query_cancellation.is_some());
    }

    #[test]
    fn stale_query_failure_cannot_replace_current_state() {
        let current = crate::connection::types::CancellationToken::new();
        let mut data = SessionData::default();
        data.total = Some(3);
        data.is_loading = true;
        data.request_id = 9;
        data.query_cancellation = Some(current.clone());

        assert!(!record_document_query_failure(
            &mut data,
            8,
            crate::error::ErrorReport::new("", "stale failure"),
        ));

        assert_eq!(data.total, Some(3));
        assert!(data.is_loading);
        assert!(data.query_error.is_none());
        assert!(!current.is_cancelled());
        assert!(data.query_cancellation.is_some());
    }

    #[test]
    fn a_slow_count_keeps_the_total_only_for_the_same_filter() {
        let paid = Some(doc! { "status": "paid" });
        let token = crate::connection::types::CancellationToken::new();
        let mut data = SessionData::default();
        data.request_id = 1;
        assert!(record_document_query_success(&mut data, 1, vec![], None, Some(500), false));

        // The next page of the same query, still counting: the old total stays, and so does the
        // token that can stop the count.
        begin_document_query(&mut data, 2, token.clone());
        assert!(record_document_query_success(&mut data, 2, vec![], None, None, true));
        assert_eq!(data.total, Some(500));
        assert!(!data.is_loading);
        assert!(data.query_cancellation.is_some());

        // Another filter stops that count, and its own total is unknown until it is counted.
        begin_document_query(&mut data, 3, crate::connection::types::CancellationToken::new());
        assert!(token.is_cancelled());
        assert!(record_document_query_success(&mut data, 3, vec![], paid.clone(), None, true));
        assert_eq!(data.total, None);
        assert!(!record_document_total(&mut data, 2, None, Some(501)), "a stale count is ignored");
        assert!(record_document_total(&mut data, 3, paid, Some(42)));
        assert_eq!(data.total, Some(42));
        assert!(data.query_cancellation.is_none());
    }
}
