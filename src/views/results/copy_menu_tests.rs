use std::sync::Arc;

use gpui_kit::component::Root;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, IntoElement, Modifiers, MouseButton,
    ParentElement as _, Render, Styled as _, TestAppContext, UniformListScrollHandle,
    VisualTestContext, Window, div,
};
use mongodb::bson::doc;

use super::{ResultEmptyState, ResultViewMode, ResultViewProps, render_results_view};
use crate::bson::{DocumentKey, PathSegment, doc_root_id, path_to_id};
use crate::state::SessionDocument;
use crate::views::documents::tree::lazy_tree::collect_all_expandable_nodes;

struct Results(Arc<Vec<SessionDocument>>);

impl Render for Results {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let props = ResultViewProps {
            documents: self.0.clone(),
            expanded_nodes: Arc::new(collect_all_expandable_nodes(&self.0)),
            search_query: String::new(),
            scroll_handle: UniformListScrollHandle::new(),
            empty_state: ResultEmptyState::NoDocuments,
            view_mode: ResultViewMode::Tree,
        };
        div().flex().size_full().child(render_results_view(props, Arc::new(|_, _| {}), cx))
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Right-clicks a row, chooses the nth menu item from the keyboard and returns the clipboard.
fn copy_from(cx: &mut VisualTestContext, node_id: &str, nth: usize) -> Option<String> {
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
    let selector: &'static str = format!("result-row-{node_id}").leak();
    let position = cx.debug_bounds(selector).expect("row").center();
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    draw(cx);
    for _ in 0..nth {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    draw(cx);
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui_kit::test]
fn right_click_copies_a_result_field_and_its_document(cx: &mut TestAppContext) {
    let doc = doc! { "_id": "order-1", "customer": { "name": "Nino" } };
    let key = DocumentKey::from_document(&doc, 0);
    let root = doc_root_id(&key);
    let name =
        path_to_id(&key, &[PathSegment::Key("customer".into()), PathSegment::Key("name".into())]);
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::apply_design_tokens(cx);
    });
    let documents = Arc::new(vec![SessionDocument { key, doc: doc.clone() }]);
    let (_, cx) =
        cx.add_window_view(|window, cx| Root::new(cx.new(|_| Results(documents)), window, cx));
    cx.update(|window, _| window.activate_window());
    draw(cx);

    // Copy value, Copy key, Copy field path, Copy field and value as JSON.
    assert_eq!(copy_from(cx, &name, 1).as_deref(), Some("Nino"));
    assert_eq!(copy_from(cx, &name, 3).as_deref(), Some("customer.name"));
    // Copy Document JSON, Copy ID.
    assert_eq!(
        copy_from(cx, &root, 1).as_deref(),
        Some(crate::bson::document_to_json_string(&doc).as_str())
    );
    assert_eq!(copy_from(cx, &root, 2).as_deref(), Some("order-1"));
}
