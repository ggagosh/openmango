//! Document CRUD operations for MongoDB collections.

use futures::future::BoxFuture;
use futures::{FutureExt as _, TryStreamExt};
use mongodb::Client;
use mongodb::bson::{Document, doc};
use mongodb::results::UpdateResult;

use crate::connection::ConnectionManager;
use crate::connection::types::{CancellationToken, FindDocumentsOptions};
use crate::error::Result;

pub struct AsyncFindOptions {
    pub filter: Document,
    pub sort: Option<Document>,
    pub projection: Option<Document>,
    pub skip: u64,
    pub limit: i64,
    pub max_time: std::time::Duration,
}

pub async fn find_documents_async(
    client: &Client,
    database: &str,
    collection: &str,
    options: AsyncFindOptions,
) -> Result<Vec<Document>> {
    let coll = client.database(database).collection::<Document>(collection);
    let find_options = mongodb::options::FindOptions::builder()
        .skip(options.skip)
        .limit(options.limit)
        .sort(options.sort)
        .projection(options.projection)
        .max_time(options.max_time)
        .build();
    Ok(coll.find(options.filter).with_options(find_options).await?.try_collect().await?)
}

pub async fn count_documents_async(
    client: &Client,
    database: &str,
    collection: &str,
    filter: Document,
    max_time: std::time::Duration,
) -> Result<u64> {
    let coll = client.database(database).collection::<Document>(collection);
    Ok(coll.count_documents(filter).max_time(max_time).await?)
}

/// How long a page that is ready waits for its total before it is shown without one.
const COUNT_GRACE: std::time::Duration = std::time::Duration::from_millis(200);

/// One page of a query.
pub struct DocumentPage {
    pub documents: Vec<Document>,
    /// How many documents match, when that is known.
    pub total: Option<u64>,
    /// The count, when it outlasts the page. Dropping it stops it; `None` means it failed.
    pub counting: Option<BoxFuture<'static, Option<u64>>>,
}

async fn cancelled(cancellation: &CancellationToken) {
    while !cancellation.is_cancelled() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Reads a page and counts the matches side by side. Counting can take far longer than reading
/// one page, or time out, so it never delays the documents or fails the query.
pub async fn find_documents_page_async(
    client: &Client,
    database: &str,
    collection: &str,
    opts: FindDocumentsOptions,
) -> Result<DocumentPage> {
    let FindDocumentsOptions { filter, sort, projection, skip, limit, max_time, cancellation } =
        opts;
    let filter = filter.unwrap_or_default();
    let coll = client.database(database).collection::<Document>(collection);

    // A set, because dropping it aborts the count: on an error below, or with `counting`.
    let mut count = tokio::task::JoinSet::new();
    count.spawn({
        let (coll, filter, cancellation) = (coll.clone(), filter.clone(), cancellation.clone());
        async move {
            let total = async {
                // An exact count of everything scans the whole collection; metadata is instant.
                if filter.is_empty() {
                    coll.estimated_document_count().max_time(max_time).await
                } else {
                    coll.count_documents(filter).max_time(max_time).await
                }
            };
            tokio::select! {
                _ = cancelled(&cancellation) => None,
                result = total => result
                    .inspect_err(|error| log::warn!("Couldn't count the documents: {error}"))
                    .ok(),
            }
        }
    });

    let options = mongodb::options::FindOptions::builder()
        .skip(skip)
        .limit(limit)
        .sort(sort)
        .projection(projection)
        .max_time(max_time)
        .build();
    let documents: Vec<Document> = tokio::select! {
        _ = cancelled(&cancellation) => {
            return Err(crate::error::Error::Cancelled("Query cancelled".to_string()));
        }
        result = async { coll.find(filter).with_options(options).await?.try_collect().await } => {
            result?
        }
    };

    let seen = if documents.is_empty() { 0 } else { skip + documents.len() as u64 };
    // A page that isn't full is the last one, so it already says how many there are.
    if (documents.len() as i64) < limit && (skip == 0 || seen > 0) {
        return Ok(DocumentPage { documents, total: Some(seen), counting: None });
    }
    // Metadata can lag after an unclean shutdown; never report fewer than were just read.
    let mut counting =
        async move { count.join_next().await?.ok()?.map(|total| total.max(seen)) }.boxed();
    let (total, counting) = match tokio::time::timeout(COUNT_GRACE, &mut counting).await {
        Ok(total) => (total, None),
        Err(_) => (None, Some(counting)),
    };
    Ok(DocumentPage { documents, total, counting })
}

pub async fn replace_document_async(
    client: &Client,
    database: &str,
    collection: &str,
    id: mongodb::bson::Bson,
    replacement: Document,
) -> Result<()> {
    client
        .database(database)
        .collection::<Document>(collection)
        .replace_one(doc! { "_id": id }, replacement)
        .await?;
    Ok(())
}

pub async fn replace_document_if_current_async(
    client: &Client,
    database: &str,
    collection: &str,
    id: mongodb::bson::Bson,
    expected: Document,
    replacement: Document,
) -> Result<()> {
    let result = client
        .database(database)
        .collection::<Document>(collection)
        .replace_one(
            doc! {
                "_id": id,
                "$expr": { "$eq": ["$$ROOT", { "$literal": expected }] },
            },
            replacement,
        )
        .await?;
    if result.matched_count == 1 {
        Ok(())
    } else {
        Err(crate::error::Error::Conflict(
            "The document changed on the server since you opened it. Reload it, then save again."
                .to_string(),
        ))
    }
}

/// Applies an edit's field update; when its guard matches nothing, reads the document again to
/// say whether it was deleted or which edited field someone else changed.
pub async fn update_document_if_unchanged_async(
    client: &Client,
    database: &str,
    collection: &str,
    id: mongodb::bson::Bson,
    update: crate::bson::FieldUpdate,
) -> Result<()> {
    let coll = client.database(database).collection::<Document>(collection);
    let result = coll.update_one(update.filter.clone(), update.update.clone()).await?;
    if result.matched_count == 1 {
        return Ok(());
    }
    let current = coll.find_one(doc! { "_id": id }).await?;
    Err(crate::error::Error::Conflict(crate::bson::field_update_conflict(
        &update,
        current.as_ref(),
    )))
}

impl ConnectionManager {
    /// Find documents in a collection with pagination, and wait for their total (runs in Tokio
    /// runtime)
    pub fn find_documents(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        opts: FindDocumentsOptions,
    ) -> Result<(Vec<Document>, Option<u64>)> {
        self.runtime.block_on(async {
            let page = find_documents_page_async(client, database, collection, opts).await?;
            let total = match page.counting {
                Some(counting) => counting.await,
                None => page.total,
            };
            Ok((page.documents, total))
        })
    }

    /// Count documents matching an exact filter (runs in Tokio runtime).
    pub fn count_documents(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        filter: Document,
    ) -> Result<u64> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async move {
            let coll = client.database(&database).collection::<Document>(&collection);
            Ok(coll.count_documents(filter).await?)
        })
    }

    /// Insert a document into a collection (runs in Tokio runtime)
    pub fn insert_document(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        document: Document,
    ) -> Result<()> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            coll.insert_one(document).await?;
            Ok(())
        })
    }

    /// Insert multiple documents into a collection (runs in Tokio runtime)
    pub fn insert_documents(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        documents: Vec<Document>,
    ) -> Result<usize> {
        let count = documents.len();
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            coll.insert_many(documents).await?;
            Ok(count)
        })
    }

    /// Delete multiple documents by filter (runs in Tokio runtime)
    pub fn delete_documents(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        filter: Document,
    ) -> Result<u64> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let result = coll.delete_many(filter).await?;
            Ok(result.deleted_count)
        })
    }

    /// Sample documents from a collection (runs in Tokio runtime)
    pub fn sample_documents(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        size: i64,
    ) -> Result<Vec<Document>> {
        use futures::TryStreamExt;

        if size <= 0 {
            return Ok(Vec::new());
        }

        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let pipeline = vec![doc! { "$sample": { "size": size } }];
            let cursor = coll.aggregate(pipeline).await?;
            let docs: Vec<Document> = cursor.try_collect().await?;
            Ok(docs)
        })
    }

    /// Get estimated document count for a collection (fast, uses metadata).
    /// This is much faster than count_documents() as it uses collection statistics.
    pub fn estimated_document_count(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
    ) -> Result<u64> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let count = coll.estimated_document_count().await?;
            Ok(count)
        })
    }

    /// Update a single document (runs in Tokio runtime)
    pub fn update_one(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        filter: Document,
        update: Document,
    ) -> Result<UpdateResult> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let result = coll.update_one(filter, update).await?;
            Ok(result)
        })
    }

    /// Update multiple documents (runs in Tokio runtime)
    pub fn update_many(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        filter: Document,
        update: Document,
    ) -> Result<UpdateResult> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let result = coll.update_many(filter, update).await?;
            Ok(result)
        })
    }

    /// Replace a document by _id in a collection (runs in Tokio runtime)
    pub fn replace_document(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        id: &mongodb::bson::Bson,
        replacement: Document,
    ) -> Result<()> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();
        let id = id.clone();

        self.runtime.block_on(replace_document_async(
            &client,
            &database,
            &collection,
            id,
            replacement,
        ))
    }

    /// Replace every document matching a frozen filter while preserving each `_id`.
    /// Replacements are ordered so duplicate-key failures report an exact partial count.
    pub fn replace_documents_by_filter(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        filter: Document,
        replacement: Document,
        cancellation: crate::connection::types::CancellationToken,
    ) -> Result<crate::connection::types::BulkReplaceResult> {
        use futures::TryStreamExt as _;

        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async move {
            let coll = client.database(&database).collection::<Document>(&collection);
            let mut cursor = coll
                .find(filter)
                .projection(doc! { "_id": 1 })
                .sort(doc! { "_id": 1 })
                .await?;
            let mut ids = Vec::new();
            while let Some(document) = cursor.try_next().await? {
                if cancellation.is_cancelled() {
                    return Err(crate::error::Error::Parse(
                        "Bulk replacement cancelled before any documents were replaced".to_string(),
                    ));
                }
                let Some(id) = document.get("_id").cloned() else {
                    return Err(crate::error::Error::Parse(
                        "Matched document is missing _id; no replacements were started".to_string(),
                    ));
                };
                ids.push(id);
            }

            let matched_count = ids.len() as u64;
            let mut modified_count = 0u64;
            for (replaced_count, id) in ids.into_iter().enumerate() {
                let replaced_count = replaced_count as u64;
                if cancellation.is_cancelled() {
                    return Err(crate::error::Error::Parse(format!(
                        "Bulk replacement cancelled after replacing {replaced_count} of {matched_count} matched documents"
                    )));
                }
                let mut document = replacement.clone();
                document.insert("_id", id.clone());
                let result = coll.replace_one(doc! { "_id": id }, document).await.map_err(|error| {
                    crate::error::Error::Parse(format!(
                        "Bulk replacement failed after replacing {replaced_count} of {matched_count} matched documents: {error}"
                    ))
                })?;
                if result.matched_count != 1 {
                    return Err(crate::error::Error::Parse(format!(
                        "Bulk replacement stopped after replacing {replaced_count} of {matched_count} matched documents because a document disappeared"
                    )));
                }
                modified_count += result.modified_count;
            }

            Ok(crate::connection::types::BulkReplaceResult {
                matched_count,
                modified_count,
            })
        })
    }

    /// Replace only when the server document still matches the expected baseline.
    pub fn replace_document_if_current(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        id: &mongodb::bson::Bson,
        expected: &Document,
        replacement: Document,
    ) -> Result<()> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();
        let id = id.clone();
        let expected = expected.clone();

        self.runtime.block_on(replace_document_if_current_async(
            &client,
            &database,
            &collection,
            id,
            expected,
            replacement,
        ))
    }

    /// Find a single document by _id (runs in Tokio runtime)
    pub fn find_document_by_id(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        id: &mongodb::bson::Bson,
    ) -> Result<Option<Document>> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();
        let id = id.clone();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let result = coll.find_one(doc! { "_id": id }).await?;
            Ok(result)
        })
    }

    /// Delete only when the server document still matches the expected image.
    pub fn delete_document_if_current_matches(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        id: &mongodb::bson::Bson,
        expected: &Document,
    ) -> Result<bool> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();
        let id = id.clone();
        let expected = expected.clone();
        let filter = doc! {
            "_id": id,
            "$expr": { "$eq": ["$$ROOT", { "$literal": expected }] },
        };

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            let result = coll.delete_one(filter).await?;
            Ok(result.deleted_count == 1)
        })
    }

    /// Insert a recovery image only while its `_id` remains absent.
    pub fn insert_document_if_absent_matches(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        document: Document,
    ) -> Result<bool> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            match coll.insert_one(document).await {
                Ok(_) => Ok(true),
                Err(error) if is_duplicate_key(&error) => Ok(false),
                Err(error) => Err(error.into()),
            }
        })
    }

    /// Delete a document by _id in a collection (runs in Tokio runtime)
    pub fn delete_document(
        &self,
        client: &Client,
        database: &str,
        collection: &str,
        id: &mongodb::bson::Bson,
    ) -> Result<()> {
        let client = client.clone();
        let database = database.to_string();
        let collection = collection.to_string();
        let id = id.clone();

        self.runtime.block_on(async {
            let coll = client.database(&database).collection::<Document>(&collection);
            coll.delete_one(doc! { "_id": id }).await?;
            Ok(())
        })
    }
}

fn is_duplicate_key(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}
