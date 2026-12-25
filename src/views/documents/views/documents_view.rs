use gpui_kit::base::{ScrollBounce, Tree};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::bson::DocumentKey;
use crate::components::Button;
use crate::state::{DocumentViewMode, SessionKey};
use crate::theme::spacing;

use super::super::CollectionView;
use super::super::tree::lazy_tree::collect_all_expandable_nodes;
use super::super::tree::tree_content::{SearchOptions, render_tree_row};

impl CollectionView {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::views::documents) fn render_documents_subview(
        &mut self,
        document_count: usize,
        total: Option<u64>,
        display_page: u64,
        total_pages: Option<u64>,
        per_page: i64,
        range_start: u64,
        range_end: u64,
        is_loading: bool,
        session_key: Option<SessionKey>,
        selected_docs: std::collections::HashSet<DocumentKey>,
        drag_enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view_mode = session_key
            .as_ref()
            .map(|sk| self.state.read(cx).session_view_mode(sk))
            .unwrap_or_default();
        if view_mode == DocumentViewMode::Json
            && let Some(key) = session_key.as_ref()
        {
            let content = self.render_json_document(key, window, cx);
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .child(content)
                .child(Self::render_pagination(
                    display_page,
                    total_pages,
                    per_page,
                    range_start,
                    range_end,
                    total,
                    is_loading,
                    session_key,
                    self.state.clone(),
                    cx.entity(),
                    cx,
                ))
                .into_any_element();
        }
        if view_mode == DocumentViewMode::Table {
            return self.render_table_subview(
                total,
                display_page,
                total_pages,
                per_page,
                range_start,
                range_end,
                is_loading,
                session_key,
                selected_docs,
                window,
                cx,
            );
        }

        let show_search = self.search_visible || self.current_search_query(cx).is_some();
        let match_total = self.search_matches.len();
        let match_position = self.search_index.map(|ix| ix + 1).unwrap_or(0);
        let match_label = if match_total == 0 {
            "0/0".to_string()
        } else {
            format!("{}/{}", match_position, match_total)
        };

        let current_match_id =
            self.search_index.and_then(|index| self.search_matches.get(index)).cloned();

        let view = cx.entity();
        let node_meta = self.view_model.node_meta();
        let editing_node_id = self.view_model.editing_node_id();
        let tree_state = self.view_model.tree_state();
        let inline_state = self.view_model.inline_state();
        let inline_error = self.view_model.inline_edit_error(cx);
        let tree_scroll = tree_state.read(cx).scroll_handle().clone();
        let deselect_state = self.state.clone();
        let deselect_session = session_key.clone();
        let deselect_tree = self.view_model.tree_state();
        let deselect_view = view.clone();
        let documents_view = div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .track_focus(&self.documents_focus)
            .on_mouse_down(MouseButton::Left, move |_event, _window, cx| {
                if !deselect_view.update(cx, |this, cx| this.finish_document_edit(cx)) { return; }
                let Some(sk) = deselect_session.clone() else {
                    return;
                };
                deselect_state.update(cx, |state, cx| {
                    state.clear_all_selection(&sk);
                    cx.notify();
                });
                deselect_tree.update(cx, |tree, cx| {
                    tree.set_selected_index(None, cx);
                });
            })
            .on_key_down({
                let view = view.clone();
                move |event, _window, cx| {
                    view.update(cx, |this, cx| {
                        if this.handle_tree_key(event, cx) {
                            cx.stop_propagation();
                        }
                    });
                }
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .px(spacing::lg())
                            .py(px(7.0))
                            .bg(cx.theme().tab_bar.opacity(0.55))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Key"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Value"),
                            )
                            .child({
                                let state = self.state.clone();
                                let view = view.clone();
                                let session_key_for_expand = session_key.clone();
                                div()
                                    .w(px(120.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Type"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .child(
                                                Button::new("expand-all")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Icon::new(IconName::ChevronDown).xsmall())
                                                    .tooltip("Expand all")
                                                    .on_click({
                                                        let state = state.clone();
                                                        let view = view.clone();
                                                        let session_key =
                                                            session_key_for_expand.clone();
                                                        move |_: &ClickEvent,
                                                              _window: &mut Window,
                                                              cx: &mut App| {
                                                            let Some(session_key) =
                                                                session_key.clone()
                                                            else {
                                                                return;
                                                            };
                                                            let Some(nodes) = ({
                                                                let state_ref = state.read(cx);
                                                                state_ref
                                                                    .session_data(&session_key)
                                                                    .map(|data| {
                                                                        collect_all_expandable_nodes(
                                                                            &data.items,
                                                                        )
                                                                    })
                                                            }) else {
                                                                return;
                                                            };
                                                            state.update(
                                                                cx,
                                                                |state, cx| {
                                                                    state
                                                                        .set_expanded_nodes(
                                                                            &session_key,
                                                                            nodes,
                                                                        );
                                                                    cx.notify();
                                                                },
                                                            );
                                                            view.update(cx, |this, cx| {
                                                                this.view_model
                                                                    .rebuild_tree(
                                                                        &this.state,
                                                                        cx,
                                                                    );
                                                                cx.notify();
                                                            });
                                                        }
                                                    }),
                                            )
                                            .child(
                                                Button::new("collapse-all")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Icon::new(IconName::ChevronUp).xsmall())
                                                    .tooltip("Collapse all")
                                                    .on_click({
                                                        let state = state.clone();
                                                        let view = view.clone();
                                                        let session_key =
                                                            session_key_for_expand.clone();
                                                        move |_: &ClickEvent,
                                                              _window: &mut Window,
                                                              cx: &mut App| {
                                                            let Some(session_key) =
                                                                session_key.clone()
                                                            else {
                                                                return;
                                                            };
                                                            state.update(
                                                                cx,
                                                                |state, cx| {
                                                                    state
                                                                        .clear_expanded_nodes(
                                                                            &session_key,
                                                                        );
                                                                    cx.notify();
                                                                },
                                                            );
                                                            view.update(cx, |this, cx| {
                                                                this.view_model
                                                                    .rebuild_tree(
                                                                        &this.state,
                                                                        cx,
                                                                    );
                                                                cx.notify();
                                                            });
                                                        }
                                                    }),
                                            ),
                                    )
                            }),
                    )
                    .children(show_search.then(|| {
                        let search_state = self.search_state.clone();
                        let view = view.clone();
                        let case_active = self.search_case_sensitive;
                        let word_active = self.search_whole_word;
                        let regex_active = self.search_regex;
                        let values_active = self.search_values_only;
                        let active_bg = cx.theme().secondary.opacity(0.5);
                        let active_fg = cx.theme().foreground;
                        let inactive_fg = cx.theme().muted_foreground;

                        div()
                            .flex()
                            .items_center()
                            .gap(spacing::xs())
                            .px(spacing::lg())
                            .py(px(3.0))
                            .child(if let Some(search_state) = search_state {
                                Input::new(&search_state)
                                    .w(px(220.0))
                                    .appearance(false)
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(search_toggle_button(
                                "search-case",
                                Icon::new(IconName::CaseSensitive).xsmall(),
                                case_active,
                                "Case Sensitive",
                                active_bg,
                                active_fg,
                                inactive_fg,
                                {
                                    let view = view.clone();
                                    move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                        view.update(cx, |this, cx| {
                                            this.toggle_search_case_sensitive(cx);
                                            cx.notify();
                                        });
                                    }
                                },
                            ))
                            .child(search_toggle_button(
                                "search-word",
                                Icon::new(crate::assets::AppIcon::WholeWord).xsmall(),
                                word_active,
                                "Whole Word",
                                active_bg,
                                active_fg,
                                inactive_fg,
                                {
                                    let view = view.clone();
                                    move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                        view.update(cx, |this, cx| {
                                            this.toggle_search_whole_word(cx);
                                            cx.notify();
                                        });
                                    }
                                },
                            ))
                            .child(search_toggle_button(
                                "search-regex",
                                Icon::new(crate::assets::AppIcon::Regex).xsmall(),
                                regex_active,
                                "Regex",
                                active_bg,
                                active_fg,
                                inactive_fg,
                                {
                                    let view = view.clone();
                                    move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                        view.update(cx, |this, cx| {
                                            this.toggle_search_regex(cx);
                                            cx.notify();
                                        });
                                    }
                                },
                            ))
                            .child(search_toggle_button(
                                "search-values",
                                Icon::new(crate::assets::AppIcon::Braces).xsmall(),
                                values_active,
                                "Values Only",
                                active_bg,
                                active_fg,
                                inactive_fg,
                                {
                                    let view = view.clone();
                                    move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                        view.update(cx, |this, cx| {
                                            this.toggle_search_values_only(cx);
                                            cx.notify();
                                        });
                                    }
                                },
                            ))
                            .child(
                                Button::new("search-prev")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::ChevronLeft).xsmall())
                                    .tooltip("Previous match")
                                    .disabled(match_total == 0)
                                    .on_click({
                                        let view = view.clone();
                                        move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                            view.update(cx, |this, cx| {
                                                this.prev_match(cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("search-next")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::ChevronRight).xsmall())
                                    .tooltip("Next match")
                                    .disabled(match_total == 0)
                                    .on_click({
                                        let view = view.clone();
                                        move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                                            view.update(cx, |this, cx| {
                                                this.next_match(cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(match_label.clone()),
                            )
                            .child(
                                Button::new("search-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Close).xsmall())
                                    .tooltip("Close search")
                                    .on_click({
                                        let view = view.clone();
                                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                            view.update(cx, |this, cx| {
                                                this.close_search(window, cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .overflow_hidden()
                            .child(if is_loading && document_count == 0 {
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .gap(spacing::sm())
                                    .child(Spinner::new().small())
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Loading documents…"),
                                    )
                                    .into_any_element()
                            } else if document_count == 0 {
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(session_key.as_ref().and_then(|key| self.state.read(cx).session_data(key))
                                                .map(|data| super::super::query::document_empty_message(data.loaded, data.query_error.is_some(), data.filter.is_some()))
                                                .unwrap_or("No results yet")),
                                    )
                                    .into_any_element()
                            } else {
                                // Kit's styled Tree always reapplies selection. Compose its base
                                // tree with Kit ListItems so editing can use just the input frame. The styled Tree also
                                // adds the macOS scroll bounce, so it is added here too.
                                div().id("document-tree").relative().size_full().child(ScrollBounce::new("document-tree-bounce", &tree_scroll, Tree::new(&tree_state).item({
                                    let view = view.clone();
                                    let node_meta = node_meta.clone();
                                    let editing_node_id = editing_node_id.clone();
                                    let inline_state = inline_state.clone();
                                    let inline_error = inline_error.clone();
                                    let tree_state = tree_state.clone();
                                    let state_clone = self.state.clone();
                                    let session_key = session_key.clone();
                                    let selected_docs = selected_docs.clone();
                                    let tree_order = self.view_model.tree_order_snapshot();
                                    let search_opts = SearchOptions {
                                        // Use the matcher cached on query/flag change instead of
                                        // recompiling the regex every frame.
                                        matcher: self.search_matcher.clone(),
                                        values_only: self.search_values_only,
                                    };
                                    let current_match_id = current_match_id.clone();
                                    let documents_focus = self.documents_focus.clone();

                                    move |ix, entry, entry_state, _window, cx| {
                                        render_tree_row(
                                            ix,
                                            entry,
                                            entry_state.is_selected(),
                                            &node_meta,
                                            &editing_node_id,
                                            &inline_state,
                                            inline_error.as_deref(),
                                            view.clone(),
                                            tree_state.clone(),
                                            state_clone.clone(),
                                            session_key.clone(),
                                            &selected_docs,
                                            tree_order.clone(),
                                            &search_opts,
                                            current_match_id.as_deref(),
                                            drag_enabled,
                                            documents_focus.clone(),
                                            cx,
                                        ).into_any_element()
                                    }
                                }).list_style(StyleRefinement::default().flex_grow_1().size_full()).size_full()))
                                .vertical_scrollbar(&tree_scroll)
                                .into_any_element()
                            }),
                    ),
            );

        let view = cx.entity();
        let main_panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(documents_view)
            .when(editing_node_id.is_some(), |panel| panel.child(
                div().px(spacing::lg()).py(spacing::xs()).text_xs()
                    .text_color(if inline_error.is_some() { cx.theme().danger } else { cx.theme().muted_foreground })
                    .child(inline_error.map(|error| format!("Invalid value: {error}. Escape cancels this edit."))
                        .unwrap_or_else(|| "Enter to keep change · Escape to cancel · Save the document to write".into()))
            ))
            .child(Self::render_pagination(
                display_page,
                total_pages,
                per_page,
                range_start,
                range_end,
                total,
                is_loading,
                session_key.clone(),
                self.state.clone(),
                view,
                cx,
            ));

        main_panel.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn search_toggle_button(
    id: impl Into<ElementId>,
    icon: Icon,
    active: bool,
    tooltip_text: impl Into<SharedString>,
    active_bg: Hsla,
    active_fg: Hsla,
    inactive_fg: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let icon = if active { icon.text_color(active_fg) } else { icon.text_color(inactive_fg) };
    let mut btn =
        Button::new(id).xsmall().icon(icon).tooltip(tooltip_text).on_click(on_click).ghost();
    if active {
        btn = btn.bg(active_bg);
    }
    btn
}
