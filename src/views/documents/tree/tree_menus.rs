use std::sync::Arc;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::*;
use mongodb::bson::{Bson, Document};

use crate::bson::{
    DocumentKey, PathSegment, bson_copy_forms, document_to_json_string, format_bson_for_clipboard,
    format_relaxed_json_value, get_bson_at_path, parse_document_from_json,
    parse_documents_from_json,
};
use crate::components::request_connection_write;
use crate::keyboard::{
    AddElement, AddField, CopyAsCsv, CopyAsJson, CopyAsJsonLines, CopyAsMarkdown, CopyAsPlainJson,
    CopyAsTsv, CopyDocumentJson, CopyKey, CopyValue, DeleteDocument, DuplicateDocument,
    EditDocumentJson, EditValueType, FindReferences, GoToReference, PasteDocuments, PeekReference,
    RemoveMatchingValues, RemoveSelectedField, RenameField,
};
use crate::state::relations::lookup::Intent;
use crate::state::relations::path_from_segments;
use crate::state::relations::resolve::{Reference, references_in};
use crate::state::{
    AppCommands, AppState, DocumentViewMode, SessionDocument, SessionKey, StatusMessage,
};
use crate::views::documents::dialogs::property_dialog::PropertyActionDialog;
use crate::views::documents::export::CopyFormat;
use crate::views::documents::node_meta::NodeMeta;
use crate::views::documents::reference::ReferenceLink;

use super::super::CollectionView;

#[allow(clippy::too_many_arguments)]
pub(in crate::views::documents) fn build_document_menu(
    mut menu: PopupMenu,
    state: Entity<AppState>,
    view: Entity<CollectionView>,
    session_key: SessionKey,
    doc_key: DocumentKey,
    is_dirty: bool,
    selected_count: usize,
    view_mode: DocumentViewMode,
    window: &mut Window,
    cx: &mut App,
) -> PopupMenu {
    let delete_label = if selected_count > 1 {
        format!("Delete {} Documents", selected_count)
    } else {
        "Delete Document".to_string()
    };
    let copy_label = if selected_count > 1 {
        format!("Copy {} Documents JSON", selected_count)
    } else {
        "Copy Document JSON".to_string()
    };
    let multi = selected_count > 1;
    let document_id = resolve_document(&state, &session_key, &doc_key, cx)
        .and_then(|doc| doc.get("_id").map(format_bson_for_clipboard));
    menu = menu
        .item(
            PopupMenuItem::new("Edit JSON")
                .icon(Icon::new(crate::assets::AppIcon::Pencil))
                .disabled(multi)
                .action(Box::new(EditDocumentJson)),
        )
        .item(
            PopupMenuItem::new(delete_label)
                .icon(Icon::new(IconName::Delete))
                .action(Box::new(DeleteDocument)),
        )
        .item(
            PopupMenuItem::new(copy_label)
                .icon(Icon::new(IconName::Copy))
                .action(Box::new(CopyDocumentJson)),
        )
        .item(
            PopupMenuItem::new("Copy ID")
                .icon(Icon::new(IconName::Copy))
                .disabled(multi || document_id.is_none())
                .on_click(move |_, _window, cx| {
                    if let Some(id) = &document_id {
                        cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                    }
                }),
        );

    let formats = match view_mode {
        DocumentViewMode::Tree | DocumentViewMode::Json => CopyFormat::tree_formats(),
        DocumentViewMode::Table => CopyFormat::table_formats(),
    };
    let copy_as_submenu = PopupMenu::build(window, cx, |mut menu, _window, _cx| {
        for &fmt in formats {
            let action: Box<dyn Action> = match fmt {
                CopyFormat::Json => Box::new(CopyAsJson),
                CopyFormat::PlainJson => Box::new(CopyAsPlainJson),
                CopyFormat::JsonLines => Box::new(CopyAsJsonLines),
                CopyFormat::Csv => Box::new(CopyAsCsv),
                CopyFormat::Markdown => Box::new(CopyAsMarkdown),
                CopyFormat::Tsv => Box::new(CopyAsTsv),
            };
            menu = menu.item(PopupMenuItem::new(fmt.label()).icon(fmt.icon()).action(action));
        }
        menu
    });
    menu = menu
        .item(PopupMenuItem::submenu("Copy as", copy_as_submenu).icon(Icon::new(IconName::Copy)));

    menu = menu.item(
        PopupMenuItem::new("Find references")
            .icon(Icon::new(crate::assets::AppIcon::Workflow))
            .action(Box::new(FindReferences))
            .disabled(multi)
            .on_click({
                let state = state.clone();
                let session_key = session_key.clone();
                let doc_key = doc_key.clone();
                move |_, _window, cx| {
                    find_references_for(&state, &session_key, &doc_key, cx);
                }
            }),
    );
    menu = menu.item(
        PopupMenuItem::new("Compare 2 Documents")
            .icon(crate::views::compare::app_icon("git-compare-arrows"))
            .disabled(selected_count != 2)
            .on_click({
                let state = state.clone();
                let session_key = session_key.clone();
                move |_, window, cx| compare_selected(&state, &session_key, window, cx)
            }),
    );

    menu = menu
        .item(
            PopupMenuItem::new("Duplicate as new document…")
                .icon(Icon::new(IconName::Copy))
                .disabled(multi)
                .action(Box::new(DuplicateDocument)),
        )
        .item(PopupMenuItem::new("Paste as new documents…").action(Box::new(PasteDocuments)))
        .item(
            // The shortcut discards the whole tab; this item only touches the selection.
            PopupMenuItem::new("Discard selected changes…")
                .icon(Icon::new(IconName::Undo))
                .disabled(!is_dirty)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.discard_documents(true, window, cx));
                }),
        );

    menu
}

pub(super) fn build_property_menu(
    mut menu: PopupMenu,
    state: Entity<AppState>,
    session_key: SessionKey,
    meta: NodeMeta,
    window: &mut Window,
    cx: &mut App,
) -> PopupMenu {
    let key_label = meta.key_label.clone();
    let doc_key = meta.doc_key.clone();
    let path = meta.path.clone();
    let is_array_element = matches!(meta.path.last(), Some(PathSegment::Index(_)));
    let has_index = meta.path.iter().any(|segment| matches!(segment, PathSegment::Index(_)));
    let allow_bulk = !has_index;
    let is_id = matches!(meta.path.first(), Some(PathSegment::Key(key)) if key == "_id");
    let is_array = matches!(meta.value, Some(Bson::Array(_)));
    let can_edit_value = !is_id;
    menu = menu.item(
        PopupMenuItem::new("Paste value")
            .disabled(!can_edit_value)
            .action(Box::new(PasteDocuments)),
    );
    let can_rename_field = !is_id && !is_array_element;
    let can_remove_field = !is_id && !is_array_element;
    let can_remove_element = is_array_element && meta.value.is_some();
    let can_add_field = !is_array_element;

    // A field's right-click selects its document, which is what this action edits.
    menu = menu.item(
        PopupMenuItem::new("Edit document JSON")
            .icon(Icon::new(crate::assets::AppIcon::Pencil))
            .action(Box::new(EditDocumentJson)),
    );
    menu = menu.item(
        PopupMenuItem::new("Edit value / type…")
            .icon(Icon::new(IconName::Settings2))
            .action(Box::new(EditValueType))
            .disabled(!can_edit_value)
            .on_click({
                let state = state.clone();
                let session_key = session_key.clone();
                let meta = meta.clone();
                move |_, window, cx| {
                    if !can_edit_value {
                        return;
                    }
                    PropertyActionDialog::open_edit_value(
                        state.clone(),
                        session_key.clone(),
                        meta.clone(),
                        allow_bulk,
                        window,
                        cx,
                    );
                }
            }),
    );

    if can_rename_field {
        menu = menu.item(
            PopupMenuItem::new("Rename field…")
                .icon(Icon::new(IconName::Settings2))
                .action(Box::new(RenameField))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_rename_field(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            allow_bulk,
                            window,
                            cx,
                        );
                    }
                }),
        );
    }

    if can_remove_field {
        menu = menu.item(
            PopupMenuItem::new("Remove field…")
                .icon(Icon::new(IconName::Minus))
                .action(Box::new(RemoveSelectedField))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_remove_field(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            allow_bulk,
                            window,
                            cx,
                        );
                    }
                }),
        );
    }

    if can_remove_element {
        menu = menu.item(
            PopupMenuItem::new("Remove element…")
                .icon(Icon::new(IconName::Minus))
                .action(Box::new(RemoveSelectedField))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_remove_matching(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            false,
                            window,
                            cx,
                        );
                    }
                }),
        );
    }

    if can_add_field {
        menu = menu.item(
            PopupMenuItem::new("Add field/value…")
                .icon(Icon::new(IconName::Plus))
                .action(Box::new(AddField))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_add_field(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            allow_bulk,
                            window,
                            cx,
                        );
                    }
                }),
        );
    }

    if is_array && !is_array_element {
        menu = menu.item(
            PopupMenuItem::new("Add element…")
                .icon(Icon::new(IconName::Plus))
                .action(Box::new(AddElement))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_add_element(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            allow_bulk,
                            window,
                            cx,
                        );
                    }
                }),
        );
        menu = menu.item(
            PopupMenuItem::new("Remove matching values…")
                .icon(Icon::new(IconName::Delete))
                .action(Box::new(RemoveMatchingValues))
                .on_click({
                    let state = state.clone();
                    let session_key = session_key.clone();
                    let meta = meta.clone();
                    move |_, window, cx| {
                        PropertyActionDialog::open_remove_matching(
                            state.clone(),
                            session_key.clone(),
                            meta.clone(),
                            allow_bulk,
                            window,
                            cx,
                        );
                    }
                }),
        );
    }

    // ── Copy group ───────────────────────────────────────────────
    menu = menu.separator();
    let value = resolve_document(&state, &session_key, &doc_key, cx)
        .and_then(|doc| get_bson_at_path(&doc, &path).cloned());
    menu = add_copy_items(menu, key_label, &path, value, window, cx);

    // ── Filter group ──────────────────────────────────────────────
    let has_value = meta.value.is_some();
    let is_filterable = has_value && !meta.is_folder;
    menu = menu.separator();
    menu = menu.item(
        PopupMenuItem::new("Filter by this value")
            .icon(Icon::new(crate::assets::AppIcon::Filter))
            .disabled(!is_filterable)
            .on_click({
                let state = state.clone();
                let session_key = session_key.clone();
                let doc_key = doc_key.clone();
                let path = path.clone();
                move |_, _window, cx| {
                    apply_value_filter(&state, &session_key, &doc_key, &path, false, cx);
                }
            }),
    );
    menu = menu.item(
        PopupMenuItem::new("Exclude this value")
            .icon(Icon::new(crate::assets::AppIcon::FilterX))
            .disabled(!is_filterable)
            .on_click({
                let state = state.clone();
                let session_key = session_key.clone();
                let doc_key = doc_key.clone();
                let path = path.clone();
                move |_, _window, cx| {
                    apply_value_filter(&state, &session_key, &doc_key, &path, true, cx);
                }
            }),
    );

    // On the `_id` row, the useful direction is inward.
    if is_id {
        let state = state.clone();
        let session_key = session_key.clone();
        let doc_key = doc_key.clone();
        menu = menu.separator().item(
            PopupMenuItem::new("Find references")
                .icon(Icon::new(crate::assets::AppIcon::Workflow))
                .action(Box::new(FindReferences))
                .on_click(move |_, _window, cx| {
                    find_references_for(&state, &session_key, &doc_key, cx);
                }),
        );
    }

    // Only offered on a value that can actually be followed, so the menu never promises a jump
    // it cannot make.
    if let Some(link) = ReferenceLink::for_node(&state, Some(&session_key), &meta) {
        let peek = link.clone();
        menu = menu.separator().item(
            PopupMenuItem::new("Go to referenced document")
                .icon(Icon::new(IconName::ArrowRight))
                .action(Box::new(GoToReference))
                .on_click(move |_, _window, cx| link.follow(Intent::Open, cx)),
        );
        menu = menu.item(
            PopupMenuItem::new("Peek at referenced document")
                .icon(Icon::new(IconName::Eye))
                .action(Box::new(PeekReference))
                .on_click(move |_, _window, cx| peek.follow(Intent::Peek, cx)),
        );
    }

    // An array of ids is one question, not one per element: "show me these". Read from the
    // document when the menu opens, since a row only carries values that can be edited and an
    // array is not one.
    let array = resolve_document(&state, &session_key, &meta.doc_key, cx)
        .and_then(|document| crate::bson::get_bson_at_path(&document, &meta.path).cloned())
        .and_then(|value| references_in(&value));
    if let Some(Reference::Ids(ids)) = &array {
        let link = ReferenceLink {
            state: state.clone(),
            session: session_key.clone(),
            document: meta.doc_key.clone(),
            // The relation is held by the array's elements, which is how inference names it.
            path: format!("{}[]", path_from_segments(&meta.path)),
            reference: Reference::Ids(ids.clone()),
            derived: false,
        };
        let in_new_tab = link.clone();
        let label = format!("Open all {} referenced documents", ids.len());
        menu = menu
            .separator()
            .item(
                PopupMenuItem::new(label)
                    .icon(Icon::new(IconName::ArrowRight))
                    .on_click(move |_, _window, cx| link.follow(Intent::Open, cx)),
            )
            .item(
                PopupMenuItem::new("Open them in a new tab")
                    .on_click(move |_, _window, cx| in_new_tab.follow(Intent::OpenInNewTab, cx)),
            );
    }

    menu
}

/// Ask what points at this document. The `_id` is read from the document itself, so the
/// question is about the row the user actually right-clicked.
pub(in crate::views::documents) fn find_references_for(
    state: &Entity<AppState>,
    session_key: &SessionKey,
    doc_key: &DocumentKey,
    cx: &mut App,
) {
    let Some(id) = resolve_document(state, session_key, doc_key, cx)
        .and_then(|document| document.get("_id").cloned())
    else {
        return;
    };
    let target =
        crate::state::relations::FieldRef::id_of(&session_key.database, &session_key.collection);
    AppCommands::find_references(state.clone(), target, id, cx);
}

/// Left and right follow the order on screen, and edits not yet saved are compared as shown.
fn compare_selected(
    state: &Entity<AppState>,
    session_key: &SessionKey,
    window: &mut Window,
    cx: &mut App,
) {
    let documents: Vec<Document> = {
        let app = state.read(cx);
        let Some(session) = app.session(session_key) else {
            return;
        };
        session
            .data
            .items
            .iter()
            .filter(|item| session.view.selected_docs.contains(&item.key))
            .filter_map(|item| app.session_draft_or_document(session_key, &item.key))
            .collect()
    };
    if let Ok(documents) = <[Document; 2]>::try_from(documents) {
        crate::views::compare::open_document_compare(
            state.clone(),
            session_key.namespace(),
            documents,
            window,
            cx,
        );
    }
}

fn resolve_document(
    state: &Entity<AppState>,
    session_key: &SessionKey,
    doc_key: &DocumentKey,
    cx: &App,
) -> Option<Document> {
    state.read(cx).session_draft_or_document(session_key, doc_key)
}

pub(crate) fn paste_documents_from_clipboard(
    state: Entity<AppState>,
    session_key: SessionKey,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        state.update(cx, |state, cx| {
            state.set_status_message(Some(StatusMessage::error(
                "Clipboard is empty or does not contain text",
            )));
            cx.notify();
        });
        return;
    };

    let docs = match parse_documents_from_json(&text) {
        Ok(docs) => docs,
        Err(err) => {
            state.update(cx, |state, cx| {
                state
                    .set_status_message(Some(StatusMessage::error(format!("Invalid JSON: {err}"))));
                cx.notify();
            });
            return;
        }
    };

    if docs.is_empty() {
        state.update(cx, |state, cx| {
            state.set_status_message(Some(StatusMessage::error("No documents found")));
            cx.notify();
        });
        return;
    }

    let docs = docs
        .into_iter()
        .map(|mut doc| {
            doc.remove("_id");
            doc
        })
        .collect::<Vec<_>>();

    let state_for_write = state.clone();
    let target = session_key.namespace();
    let preview = crate::components::WritePreview::new(&session_key.database).statement(
        &session_key.collection,
        "insertMany",
        [Bson::Array(docs.iter().cloned().map(Bson::Document).collect())],
    );
    request_connection_write(
        state,
        crate::components::WriteRequest::new(
            session_key.connection_id,
            target,
            format!("Insert {} documents from the clipboard", docs.len()),
            Some(crate::components::WriteConfirmation {
                title: "Paste as new documents".into(),
                message: format!(
                    "Insert {} document(s) into {} with new _id values?",
                    docs.len(),
                    session_key.namespace()
                ),
                confirm_label: "Insert documents".into(),
                destructive: false,
            }),
        )
        .with_preview(preview),
        window,
        cx,
        move |_window, cx| {
            AppCommands::insert_documents(state_for_write, session_key, docs, cx);
        },
    );
}

/// What a row of Forge or aggregation results can copy: the whole document on its root row, the field anywhere else.
pub fn build_result_menu(
    menu: PopupMenu,
    documents: &Arc<Vec<SessionDocument>>,
    doc_index: usize,
    path: &[PathSegment],
    key_label: &str,
    window: &mut Window,
    cx: &mut App,
) -> PopupMenu {
    let Some(document) = documents.get(doc_index).map(|item| &item.doc) else {
        return menu;
    };
    if !path.is_empty() {
        let value = get_bson_at_path(document, path).cloned();
        return add_copy_items(menu, key_label.to_string(), path, value, window, cx);
    }
    let id = document.get("_id").map(format_bson_for_clipboard);
    let documents = documents.clone();
    menu.item(PopupMenuItem::new("Copy Document JSON").icon(Icon::new(IconName::Copy)).on_click(
        move |_, _window, cx| {
            let text = document_to_json_string(&documents[doc_index].doc);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        },
    ))
    .item(
        PopupMenuItem::new("Copy ID")
            .icon(Icon::new(IconName::Copy))
            .disabled(id.is_none())
            .on_click(move |_, _window, cx| {
                if let Some(id) = &id {
                    cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                }
            }),
    )
}

/// The copy items of one field, shared by the documents tree and read-only results.
fn add_copy_items(
    mut menu: PopupMenu,
    key_label: String,
    path: &[PathSegment],
    value: Option<Bson>,
    window: &mut Window,
    cx: &mut App,
) -> PopupMenu {
    // A date or binary value has other readings worth copying. "Copy value" stays the raw one;
    // each of these is named for exactly what it puts on the clipboard.
    let copy_forms = value.as_ref().map(bson_copy_forms).unwrap_or_default();
    menu = menu.item(
        PopupMenuItem::new("Copy value")
            .icon(Icon::new(IconName::Copy))
            .action(Box::new(CopyValue))
            .on_click({
                let value = value.clone();
                move |_, _window, cx| {
                    if let Some(value) = &value {
                        let text = format_bson_for_clipboard(value);
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
            }),
    );
    if !copy_forms.is_empty() {
        let submenu = PopupMenu::build(window, cx, move |mut menu, _window, _cx| {
            for (label, text) in copy_forms.clone() {
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }));
            }
            menu
        });
        menu = menu
            .item(PopupMenuItem::submenu("Copy value as", submenu).icon(Icon::new(IconName::Copy)));
    }
    let dot_path = path_to_dot_notation(path);
    menu.item(
        PopupMenuItem::new("Copy key")
            .icon(Icon::new(IconName::Copy))
            .action(Box::new(CopyKey))
            .on_click({
                let key_label = key_label.clone();
                move |_, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(key_label.clone()));
                }
            }),
    )
    .item(PopupMenuItem::new("Copy field path").icon(Icon::new(IconName::Copy)).on_click(
        move |_, _window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(dot_path.clone()));
        },
    ))
    .item(
        PopupMenuItem::new("Copy field and value as JSON")
            .icon(Icon::new(crate::assets::AppIcon::Braces))
            .on_click(move |_, _window, cx| {
                if let Some(value) = &value {
                    let mut field = Document::new();
                    field.insert(key_label.clone(), value.clone());
                    let text = document_to_json_string(&field);
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }),
    )
}

fn path_to_dot_notation(path: &[PathSegment]) -> String {
    let mut result = String::new();
    for (i, seg) in path.iter().enumerate() {
        match seg {
            PathSegment::Key(k) => {
                if i > 0 {
                    result.push('.');
                }
                result.push_str(k);
            }
            PathSegment::Index(idx) => {
                result.push_str(&format!("[{}]", idx));
            }
        }
    }
    result
}

fn bson_value_to_filter_json(value: &Bson) -> String {
    let ext = value.clone().into_relaxed_extjson();
    format_relaxed_json_value(&ext)
}

fn apply_value_filter(
    state: &Entity<AppState>,
    session_key: &SessionKey,
    doc_key: &DocumentKey,
    path: &[PathSegment],
    exclude: bool,
    cx: &mut App,
) {
    let Some(doc) = resolve_document(state, session_key, doc_key, cx) else {
        return;
    };
    let Some(value) = get_bson_at_path(&doc, path) else {
        return;
    };

    let field = path_to_dot_notation(path);
    let value_json = bson_value_to_filter_json(value);
    let filter_raw = if exclude {
        format!("{{\"{}\": {{\"$ne\": {}}}}}", field, value_json)
    } else {
        format!("{{\"{}\": {}}}", field, value_json)
    };

    let filter_doc = parse_document_from_json(&filter_raw).ok();

    let sk = session_key.clone();
    state.update(cx, |state, cx| {
        state.set_filter(&sk, filter_raw, filter_doc);
        cx.notify();
    });
    AppCommands::load_documents_for_session(state.clone(), sk, cx);
}
