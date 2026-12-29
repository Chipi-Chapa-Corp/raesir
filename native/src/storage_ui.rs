use crate::{
    Launcher,
    header::button_tooltip,
    icons::icon,
    views::{modal, text_button},
};
use gpui::{prelude::*, *};
use raesir_backend::{
    disk_storage::{StorageInventory, StorageItem},
    downloads::format_bytes,
};

pub(crate) struct StorageModalState {
    pub inventory: Option<StorageInventory>,
    pub loading: bool,
    pub cleaning: bool,
    pub status: Option<String>,
    pub scroll: ScrollHandle,
}

impl Launcher {
    pub(crate) fn open_storage_modal(&mut self, cx: &mut Context<Self>) {
        self.menu = false;
        self.storage_modal = Some(StorageModalState {
            inventory: None,
            loading: true,
            cleaning: false,
            status: None,
            scroll: ScrollHandle::new(),
        });
        self.refresh_storage_inventory(cx);
        cx.notify();
    }

    pub(crate) fn close_storage_modal(&mut self, cx: &mut Context<Self>) {
        self.storage_modal = None;
        cx.notify();
    }

    fn refresh_storage_inventory(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.storage_modal.as_mut() {
            state.loading = true;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let inventory = cx
                .background_executor()
                .spawn(async move { backend.scan_storage() })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.storage_modal.as_mut() {
                    state.inventory = Some(inventory);
                    state.loading = false;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn clean_storage_leftovers(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.storage_modal.as_mut() else {
            return;
        };
        if state.cleaning || state.loading {
            return;
        }
        let Some(inv) = state.inventory.clone() else {
            return;
        };
        state.cleaning = true;
        state.status = Some("Cleaning leftovers…".into());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (result, refreshed) = cx
                .background_executor()
                .spawn(async move {
                    let res = backend.clean_storage_leftovers(&inv);
                    let next = backend.scan_storage();
                    (res, next)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.storage_modal.as_mut() {
                    state.cleaning = false;
                    state.inventory = Some(refreshed);
                    if let Some(err) = result.errors.first() {
                        state.status = Some(err.clone());
                    } else {
                        state.status = Some(format!(
                            "Freed {} ({} items)",
                            format_bytes(result.total_freed()),
                            result.removed_count
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn remove_single_storage_item(&mut self, item: StorageItem, cx: &mut Context<Self>) {
        let Some(state) = self.storage_modal.as_mut() else {
            return;
        };
        if state.cleaning || state.loading {
            return;
        }
        state.cleaning = true;
        state.status = Some(format!("Removing {}…", item.title));
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (result, refreshed) = cx
                .background_executor()
                .spawn(async move {
                    let res = backend.remove_storage_item(&item);
                    let next = backend.scan_storage();
                    (res, next)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.storage_modal.as_mut() {
                    state.cleaning = false;
                    state.inventory = Some(refreshed);
                    state.status = Some(match result {
                        Ok(res) => format!("Freed {}", format_bytes(res.total_freed())),
                        Err(err) => err,
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn storage_modal_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.storage_modal else {
            return div().into_any_element();
        };
        let busy = state.loading || state.cleaning;
        let reclaimable = state
            .inventory
            .as_ref()
            .map(|i| i.total_reclaimable)
            .unwrap_or(0);
        let leftover_count = state
            .inventory
            .as_ref()
            .map(|i| i.leftover_count)
            .unwrap_or(0);

        let console_active = self.console_mode;
        modal(42., |panel| {
            panel
                .when(console_active, |p| {
                    p.w(relative(0.96))
                        .h(relative(0.94))
                        .max_h(relative(0.94))
                })
                .when(!console_active, |p| p.max_h(relative(0.86)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(rems(1.25))
                                .child("Storage"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.35))
                                .child(
                                    crate::header::button("refresh-storage", "sync", false)
                                        .when(!busy, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_storage_inventory(cx);
                                                cx.notify();
                                            }))
                                        }),
                                )
                                .child(
                                    crate::console::glyphs::modal_close_button(
                                        "close-storage-modal",
                                        console_active,
                                        self.gamepad_family,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_storage_modal(cx);
                                    })),
                                ),
                        ),
                )
                .when_some(state.inventory.as_ref(), |d, inv| {
                    d.when(!inv.disks.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(rems(0.55))
                                .children(inv.disks.iter().map(|disk| {
                                    let ratio = disk.used_fraction();
                                    let fill_color = if ratio >= 0.90 {
                                        rgb(0xff8f8f)
                                    } else if ratio >= 0.75 {
                                        rgb(0xffcf70)
                                    } else {
                                        rgb(0xdce6e1)
                                    };
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(rems(0.4))
                                        .px(rems(0.85))
                                        .py(rems(0.7))
                                        .rounded(rems(0.9))
                                        .bg(rgba(0xffffff0f))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(rems(0.6))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(disk.display_name()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_color(rgb(0xb4c0ba))
                                                        .child(format!(
                                                            "{} / {} · {} free",
                                                            format_bytes(disk.used()),
                                                            format_bytes(disk.total),
                                                            format_bytes(disk.free),
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .h(rems(0.4))
                                                .rounded_full()
                                                .bg(rgba(0xffffff1a))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .rounded_full()
                                                        .bg(fill_color)
                                                        .w(relative(ratio)),
                                                ),
                                        )
                                })),
                        )
                    })
                })
                .child(
                    div()
                        .id("storage-items-list")
                        .w_full()
                        .max_h(rems(22.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .flex()
                        .flex_col()
                        .gap(rems(0.35))
                        .when(state.loading, |d| {
                            d.child(
                                div()
                                    .py(rems(1.))
                                    .text_color(rgb(0xaabbb2))
                                    .child("Scanning installed games, prefixes, and caches…"),
                            )
                        })
                        .when_some(
                            state.inventory.as_ref().filter(|_| !state.loading),
                            |d, inv| {
                                d.when(inv.items.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .py(rems(1.))
                                            .text_color(rgb(0xaabbb2))
                                            .child("No local game storage items found."),
                                    )
                                })
                                .children(inv.items.iter().enumerate().map(|(idx, item)| {
                                    let badge = item.kind.badge();
                                    let removable = item.removable;
                                    let item_clone = item.clone();
                                    div()
                                        .w_full()
                                        .px(rems(0.85))
                                        .py(rems(0.65))
                                        .rounded(rems(0.85))
                                        .bg(rgba(0xffffff0f))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.75))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(rems(0.2))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(rems(0.5))
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .child(item.title.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .px(rems(0.5))
                                                                .py(rems(0.15))
                                                                .rounded_full()
                                                                .bg(if removable {
                                                                    rgba(0xffcf7024)
                                                                } else {
                                                                    rgba(0xffffff16)
                                                                })
                                                                .text_color(if removable {
                                                                    rgb(0xffcf70)
                                                                } else {
                                                                    rgb(0xc8d2cd)
                                                                })
                                                                .child(badge),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_color(rgb(0xb4c0ba))
                                                        .child(item.subtitle.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .gap(rems(0.55))
                                                .when(removable, |d| {
                                                    d.child(button_tooltip(
                                                        div()
                                                            .id(("clean-item", idx))
                                                            .size(rems(2.15))
                                                            .rounded_full()
                                                            .bg(rgba(0xffffff14))
                                                            .hover(|s| s.bg(rgba(0xffffff24)))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon("trash").size(rems(1.05)))
                                                            .when(!busy, |d| {
                                                                d.on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.remove_single_storage_item(
                                                                            item_clone.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                            }),
                                                        "Clean",
                                                    ))
                                                })
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(0xe8f0ec))
                                                        .child(format_bytes(item.size)),
                                                ),
                                        )
                                }))
                            },
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.75))
                        .pt(rems(0.35))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(rgb(0xb4c0ba))
                                .child(state.status.clone().unwrap_or_else(|| {
                                    if leftover_count > 0 {
                                        format!(
                                            "{} reclaimable across {leftover_count} items",
                                            format_bytes(reclaimable)
                                        )
                                    } else {
                                        "No leftovers detected".into()
                                    }
                                })),
                        )
                        .child(
                            text_button(
                                "clean-storage-leftovers",
                                if state.cleaning {
                                    "Cleaning…"
                                } else {
                                    "Clean leftovers"
                                },
                            )
                            .bg(if leftover_count > 0 {
                                rgba(0xffffff24)
                            } else {
                                rgba(0xffffff10)
                            })
                            .when(leftover_count == 0 || busy, |d| d.opacity(0.55))
                            .when(leftover_count > 0 && !busy, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.clean_storage_leftovers(cx);
                                }))
                            }),
                        ),
                )
        })
        .into_any_element()
    }
}
