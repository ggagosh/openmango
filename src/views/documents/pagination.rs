//! Native page navigation shared by Tree, Table, and JSON.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button as MenuButton, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::pagination::Pagination;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::CollectionView;
use crate::components::Button;
use crate::state::{AppState, SessionKey};
use crate::theme::spacing;

const PER_PAGE_OPTIONS: &[i64] = &[10, 25, 50, 100];

/// The page on screen, with the numbers of its first and last document. Without a total the last
/// one comes from what was read.
pub(super) fn page_range(
    total: Option<u64>,
    page: u64,
    per_page: u64,
    shown: usize,
) -> (u64, u64, u64) {
    let page = total.map_or(page, |total| page.min(total.div_ceil(per_page).max(1) - 1));
    let start = page * per_page + 1;
    let end = match total {
        Some(total) => (start + per_page - 1).min(total),
        None => start + shown as u64 - 1,
    };
    if end < start { (page, 0, 0) } else { (page, start, end) }
}

/// Previous and Next, for results whose total is unknown.
pub(in crate::views::documents) fn page_steps(
    id: &'static str,
    page: u64,
    disabled: bool,
    has_next: bool,
    go_to_page: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let previous = go_to_page.clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(spacing::xs())
        .child(
            Button::new("previous-page")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::ChevronLeft))
                .accessibility_label("Previous page")
                .disabled(disabled || page == 0)
                .on_click(move |_, window, cx| previous(page.saturating_sub(1), window, cx)),
        )
        .child(
            Button::new("next-page")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::ChevronRight))
                .accessibility_label("Next page")
                .disabled(disabled || !has_next)
                .on_click(move |_, window, cx| go_to_page(page + 1, window, cx)),
        )
        .into_any_element()
}

impl CollectionView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_pagination(
        page: u64,
        total_pages: Option<u64>,
        per_page: i64,
        range_start: u64,
        range_end: u64,
        total: Option<u64>,
        is_loading: bool,
        session_key: Option<SessionKey>,
        state: Entity<AppState>,
        view: Entity<CollectionView>,
        cx: &App,
    ) -> impl IntoElement {
        let disabled = is_loading || session_key.is_none();
        let page_state = state.clone();
        let page_view = view.clone();
        let page_key = session_key.clone();
        let edge_state = state.clone();
        let edge_view = view.clone();
        let edge_key = session_key.clone();
        let page_size = MenuButton::new("per-page-selector")
            .ghost()
            .xsmall()
            .label(format!("{per_page} / page"))
            .dropdown_caret(true)
            .disabled(disabled)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu: PopupMenu, _, _| {
                for &size in PER_PAGE_OPTIONS {
                    let state = state.clone();
                    let view = view.clone();
                    let key = session_key.clone();
                    menu = menu.item(
                        PopupMenuItem::new(size.to_string()).checked(size == per_page).on_click(
                            move |_, window, cx| {
                                let Some(key) = key.clone() else { return };
                                CollectionView::reload_document_page(
                                    view.clone(),
                                    state.clone(),
                                    key,
                                    window,
                                    cx,
                                    move |state, key| state.set_per_page(key, size),
                                );
                            },
                        ),
                    );
                }
                menu
            });
        let go_to_page = move |page: u64, window: &mut Window, cx: &mut App| {
            let Some(key) = page_key.clone() else { return };
            CollectionView::reload_document_page(
                page_view.clone(),
                page_state.clone(),
                key,
                window,
                cx,
                move |state, key| state.set_document_page(key, page),
            );
        };
        let navigation = match total_pages {
            Some(total_pages) => {
                let page_edges = MenuButton::new("document-page-edges")
                    .ghost()
                    .xsmall()
                    .label(format!("Page {} of {}", page + 1, total_pages))
                    .disabled(disabled)
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        move |mut menu: PopupMenu, _, _| {
                            for (label, target) in
                                [("First page", 0), ("Last page", total_pages.saturating_sub(1))]
                            {
                                let state = edge_state.clone();
                                let view = edge_view.clone();
                                let key = edge_key.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(label).disabled(target == page).on_click(
                                        move |_, window, cx| {
                                            if let Some(key) = key.clone() {
                                                CollectionView::reload_document_page(
                                                    view.clone(),
                                                    state.clone(),
                                                    key,
                                                    window,
                                                    cx,
                                                    move |state, key| {
                                                        state.set_document_page(key, target)
                                                    },
                                                );
                                            }
                                        },
                                    ),
                                );
                            }
                            menu
                        },
                    );
                let pagination = Pagination::new("document-pages")
                    .xsmall()
                    .visible_pages(5)
                    // ponytail: Kit 0.6 builds every hidden page in its ellipsis menu; use compact controls for large result sets until that menu is virtualized.
                    .when(total_pages > 100, |pagination| pagination.compact())
                    .current_page(page.saturating_add(1) as usize)
                    .total_pages(total_pages as usize)
                    .disabled(disabled)
                    .on_click(move |page, window, cx| {
                        go_to_page(page.saturating_sub(1) as u64, window, cx)
                    });
                div()
                    .flex()
                    .items_center()
                    .when(total_pages > 100, |row| row.child(page_edges))
                    .child(pagination)
                    .into_any_element()
            }
            None => {
                let full = range_start > 0 && range_end - range_start + 1 >= per_page.max(1) as u64;
                page_steps("document-page-steps", page, disabled, full, go_to_page)
            }
        };
        let range = match total {
            Some(total) => format!("{range_start}–{range_end} of {total} documents"),
            None if range_start > 0 => format!("{range_start}–{range_end}"),
            None if is_loading => String::new(),
            None => "No documents on this page".to_string(),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(spacing::sm())
            .px(spacing::lg())
            .py(px(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(spacing::sm())
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(range))
                    .child(page_size),
            )
            .child(navigation)
    }
}

#[cfg(test)]
mod tests {
    use super::page_range;

    #[test]
    fn page_range_with_and_without_a_total() {
        assert_eq!(page_range(Some(101), 0, 50, 50), (0, 1, 50));
        assert_eq!(page_range(Some(101), 9, 50, 1), (2, 101, 101));
        assert_eq!(page_range(Some(0), 0, 50, 0), (0, 0, 0));
        assert_eq!(page_range(None, 9, 50, 50), (9, 451, 500));
        assert_eq!(page_range(None, 9, 50, 0), (9, 0, 0));
    }
}
