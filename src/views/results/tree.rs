use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::{Icon, IconName, Sizable};
use gpui_kit::*;

use crate::state::SessionDocument;
use crate::theme::{colors, spacing};
use crate::views::documents::tree::lazy_tree::VisibleRow;
use crate::views::documents::tree::tree_menus::build_result_menu;
use crate::views::results::types::ToggleNodeCallback;

pub fn render_result_row(
    row: &VisibleRow,
    meta: &crate::views::documents::tree::lazy_row::LazyRowMeta,
    documents: Arc<Vec<SessionDocument>>,
    on_toggle_node: ToggleNodeCallback,
    cx: &App,
) -> AnyElement {
    let node_id = row.node_id.clone();
    let depth = row.depth;
    let is_folder = row.is_folder;
    let is_expanded = row.is_expanded;

    let key_label = meta.key_label.clone();
    let value_label = meta.value_label.clone();
    let value_color = meta.value_color;
    let type_label = meta.type_label.clone();

    let leading = if is_folder {
        let toggle_node_id = node_id.clone();
        let on_toggle = on_toggle_node.clone();
        div()
            .id("result-row-chevron")
            .w(px(14.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                if event.click_count == 1 {
                    cx.stop_propagation();
                    on_toggle(toggle_node_id.clone(), cx);
                }
            })
            .child(
                Icon::new(if is_expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            )
            .into_any_element()
    } else {
        div().w(px(14.0)).into_any_element()
    };

    div()
        // Keyed by node, not position: expanding a folder inserts rows, and hover must not jump
        // to whichever row slides into this slot. The chevron inside is scoped by this id.
        .id((ElementId::from("result-row"), node_id.clone()))
        .debug_selector({
            let node_id = node_id.clone();
            move || format!("result-row-{node_id}")
        })
        .flex()
        .items_center()
        .w_full()
        .px(spacing::lg())
        .py(spacing::xs())
        .hover(|s| s.bg(cx.theme().list_hover))
        .on_mouse_down(MouseButton::Left, {
            let node_id = node_id.clone();
            let on_toggle = on_toggle_node.clone();
            move |event, _window, cx| {
                if event.click_count == 2 && is_folder {
                    on_toggle(node_id.clone(), cx);
                }
            }
        })
        .child(render_key_column(depth, leading, &key_label, cx))
        .child(render_value_column(&value_label, value_color))
        .child(
            div()
                .w(px(120.0))
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .overflow_hidden()
                .text_ellipsis()
                .child(type_label),
        )
        .context_menu({
            let doc_index = row.doc_index;
            let path = row.path.clone();
            move |menu, window, cx| {
                build_result_menu(menu, &documents, doc_index, &path, &key_label, window, cx)
            }
        })
        .into_any_element()
}

fn render_key_column(
    depth: usize,
    leading: AnyElement,
    key_label: &str,
    cx: &App,
) -> impl IntoElement {
    let key_color = colors::syntax_key(cx);
    let key_label = key_label.to_string();

    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .pl(px(14.0 * depth as f32))
        .child(leading)
        .child(
            div()
                .text_sm()
                .text_color(key_color)
                .overflow_hidden()
                .text_ellipsis()
                .child(key_label),
        )
}

fn render_value_column(value_label: &str, value_color: Hsla) -> impl IntoElement {
    div().flex_1().min_w(px(0.0)).overflow_hidden().child(
        div()
            .text_sm()
            .text_color(value_color)
            .overflow_hidden()
            .text_ellipsis()
            .child(value_label.to_string()),
    )
}
