use super::*;
use crate::mods::ModAction;
use raesir_backend::details::{
    ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind, ModMetadata, ModPost,
    comments::CommentLink,
};

const COMPAT_CARD_GAP: f32 = 1.15;
const COMPAT_MAX_CONCURRENT_COVERS: usize = 6;

fn compat_card_grid(viewport: f32, zoom: f32) -> (usize, f32) {
    let content_width = (viewport.min(zoom * 83.) - zoom * 7.).max(zoom * 16.);
    let gap = zoom * COMPAT_CARD_GAP;
    let columns = (((content_width + gap) / (zoom * 13.5 + gap)).floor() as usize).max(2);
    let width = ((content_width - gap * (columns - 1) as f32) / columns as f32)
        .floor()
        .max(zoom * 10.);
    (columns, width)
}

impl DetailsPage {
    pub(super) fn mod_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let context = self.mod_context.as_ref().expect("mod details context");
        let info = self.data.as_deref();
        let meta = info.and_then(|data| data.mod_metadata.as_ref());
        let browser = context.browser.upgrade();
        let (installed, busy, error) = browser
            .as_ref()
            .map(|browser| browser.read(cx).mod_status(&context.id))
            .unwrap_or_default();
        let action = browser
            .as_ref()
            .map_or(Err("Mod browser is unavailable."), |browser| {
                browser.read(cx).mod_action(&context.id, installed, cx)
            });
        let version = if installed && !context.version.is_empty() {
            context.version.as_str()
        } else {
            meta.map(|metadata| metadata.version.as_str())
                .filter(|version| !version.is_empty())
                .unwrap_or(&context.version)
        };
        let source = self.game.client.clone();
        let square_source = matches!(source.as_str(), "Thunderstore" | "Hexium");
        let poster = self.header_image();
        let ratio = poster.as_ref().map(|(image, _)| {
            let size = image.size(0);
            size.width.0 as f32 / size.height.0.max(1) as f32
        });
        let horizontal = ratio.map_or(!square_source, |ratio| ratio > 1.15);
        let mod_loading = self.loading && meta.is_none();
        let title = info
            .map(|data| data.title.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.game.title)
            .to_owned();
        let heading = mod_row()
            .child(bubble().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                bubble()
                    .child(crate::icons::mod_source_icon(&source))
                    .child(source.clone()),
            )
            .when_some(info.and_then(|data| data.store_url.clone()), |d, url| {
                d.child(
                    action_button("mod-source-page", "store", "View on source site")
                        .size(rems(3.3))
                        .on_click(move |_, _, cx| {
                            if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_none() {
                                cx.open_url(&url);
                            }
                        }),
                )
            });
        let id = context.id.clone();
        let (fallback, button_id) = if installed {
            (ModAction::Uninstall, "mod-uninstall")
        } else {
            (ModAction::Install, "mod-install")
        };
        let available = action.is_ok();
        let mut controls = mod_row().child(
            action
                .unwrap_or(fallback)
                .button(button_id, busy, false, action.err())
                .h(rems(3.3))
                .when_some(browser.filter(|_| available && !busy), |d, browser| {
                    d.on_click(move |_, window, cx| {
                        browser.update(cx, |browser, cx| {
                            browser.request_mod_change(id.clone(), installed, window, cx)
                        });
                    })
                }),
        );
        if let Some(meta) = meta {
            let likes = match source.as_str() {
                "Nexus Mods" => "Endorsements",
                "Thunderstore" | "Hexium" => "Rating score",
                "Steam Workshop" => "Favorites",
                _ => "Likes",
            };
            let downloads = match source.as_str() {
                "Steam Workshop" => "Subscribers",
                _ => "Downloads",
            };
            for (glyph, label, count) in [
                ("thumb-up", likes, meta.likes),
                ("install", downloads, meta.downloads),
                ("eye", "Views", meta.views),
            ] {
                if let Some(count) = count {
                    let hint = format!("{count} {label}");
                    controls = controls.child(
                        bubble()
                            .id(format!("mod-metric-{glyph}"))
                            .child(icon(glyph))
                            .child(reviews::compact_count(count))
                            .aria_label(hint.clone())
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(hint.clone())).into()),
                    );
                }
            }
        } else if mod_loading {
            let metric_count = if square_source { 2 } else { 3 };
            controls = controls.children(
                (0..metric_count).map(|_| skeleton_block(5.5, 3.3).rounded_full()),
            );
        }
        let mut facts = Vec::new();
        if !version.is_empty() {
            facts.push(format!("Version {version}"));
        }
        if let Some(info) = info {
            if !info.developers.is_empty() {
                facts.push(format!("By {}", info.developers.join(", ")));
            }
            if !info.released.is_empty() {
                facts.push(format!("Released {}", info.released));
            }
            if let Some(meta) = meta.filter(|meta| !meta.last_updated.is_empty()) {
                facts.push(format!("Updated {}", meta.last_updated));
            }
        }
        let mut metadata = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(rems(0.8))
            .child(heading)
            .child(controls);
        if horizontal {
            let facts_el = if mod_loading {
                let skeleton_widths = [0.95, 0.86, 0.71];
                let extra = skeleton_widths.len().saturating_sub(facts.len());
                Some(
                    facts_panel()
                        .min_w(rems(15.))
                        .children(facts.into_iter().map(paragraph))
                        .children(
                            skeleton_widths
                                .into_iter()
                                .skip(skeleton_widths.len() - extra)
                                .map(skeleton_line),
                        )
                        .into_any_element(),
                )
            } else {
                (!facts.is_empty()).then(|| {
                    facts_panel()
                        .children(facts.into_iter().map(paragraph))
                        .into_any_element()
                })
            };
            metadata = metadata.child(HeaderArt {
                poster: poster.clone(),
                metadata: facts_el,
                format: ArtFormat::Landscape(ratio.unwrap_or(16. / 9.).clamp(4. / 3., 2.2)),
            });
        } else if mod_loading || !facts.is_empty() {
            let skeleton_widths: &[f32] = if square_source {
                &[8.5, 9., 12., 12.]
            } else {
                &[8.5, 10., 9.5]
            };
            let extra = if mod_loading {
                skeleton_widths.len().saturating_sub(facts.len())
            } else {
                0
            };
            metadata = metadata.child(
                mod_row()
                    .children(facts.into_iter().map(|fact| bubble().child(fact)))
                    .children(
                        skeleton_widths
                            .iter()
                            .skip(skeleton_widths.len() - extra)
                            .map(|&width| skeleton_block(width, 3.3).rounded_full()),
                    ),
            );
        }
        let metadata = metadata.when_some(error, |d, error| {
            d.child(
                div()
                    .text_color(rgb(0xe6c58d))
                    .whitespace_normal()
                    .child(error),
            )
        });
        if horizontal {
            metadata.into_any_element()
        } else {
            let default_ratio = if square_source { 1. } else { 2. / 3. };
            HeaderArt {
                poster,
                metadata: Some(metadata.into_any_element()),
                format: ArtFormat::Portrait(ratio.unwrap_or(default_ratio).clamp(2. / 3., 1.)),
            }
            .into_any_element()
        }
    }

    pub(super) fn mod_compatibility(
        &mut self,
        metadata: &ModMetadata,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let legacy_group;
        let groups = if metadata.compatibility.is_empty() {
            legacy_group = [ModCompatibilityGroup {
                title: "Required mods".into(),
                items: metadata
                    .requirements
                    .iter()
                    .map(|requirement| ModCompatibilityItem {
                        name: requirement.name.clone(),
                        url: requirement.url.clone(),
                        notes: requirement.notes.clone(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }];
            &legacy_group[..]
        } else {
            &metadata.compatibility
        };
        let browser = self
            .mod_context
            .as_ref()
            .and_then(|context| context.browser.upgrade());
        let zoom = f32::from(window.rem_size());
        let viewport = f32::from(window.viewport_size().width);
        let shape = crate::artwork::CardShape::Portrait;
        let ratio = crate::CARD_POSTER_RATIO;
        let (columns, width) = compat_card_grid(viewport, zoom);
        let preview_limit = columns * 2;
        let single_group = groups.len() == 1;
        let mut rendered_groups = Vec::with_capacity(groups.len());

        for (group_idx, group) in groups.iter().enumerate() {
            let expanded = self.compat_expanded.contains(&group_idx);
            let visible_count = if expanded {
                group.items.len()
            } else {
                group.items.len().min(preview_limit)
            };
            let is_conflict_group = group.kind == ModCompatibilityKind::Conflict;
            let header = div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .when(is_conflict_group, |d| {
                    d.child(
                        icon("warning")
                            .size(rems(if single_group { 1.35 } else { 1.15 }))
                            .text_color(rgb(0xffcf70)),
                    )
                })
                .child(
                    div()
                        .text_size(rems(if single_group { 1.4 } else { 1.15 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(is_conflict_group, |d| d.text_color(rgb(0xffcf70)))
                        .child(group.title.clone()),
                );

            let mut cards = Vec::with_capacity(visible_count);
            for (item_idx, item) in group.items.iter().take(visible_count).enumerate() {
                let card_id = group_idx * 10_000 + item_idx;
                let tilt_id = card_id as u64;
                let resolved = item
                    .mod_id
                    .as_deref()
                    .and_then(|id| browser.as_ref().and_then(|b| b.read(cx).resolve_related_mod(id)))
                    .or_else(|| {
                        item.url
                            .as_deref()
                            .and_then(raesir_backend::mods::thunderstore_package_from_url)
                            .and_then(|(owner, name)| {
                                let candidate = format!("{owner}-{name}");
                                browser
                                    .as_ref()
                                    .and_then(|b| b.read(cx).resolve_related_mod(&candidate))
                            })
                    });
                let open_id = resolved
                    .as_ref()
                    .map(|(id, _)| id.clone())
                    .or_else(|| item.mod_id.clone())
                    .filter(|_| browser.is_some());
                let installed = resolved.as_ref().is_some_and(|(_, installed)| *installed);
                let is_conflict = installed && is_conflict_group;
                let cover = self.compat_card_cover(
                    item,
                    open_id.as_deref(),
                    browser.as_ref(),
                    shape,
                    cx,
                );
                let url = item.url.clone();
                let interactive = open_id.is_some() || url.is_some();

                let actions = if let Some((id, browser_entity)) =
                    open_id.clone().zip(browser.clone())
                {
                    if is_conflict_group && !installed {
                        None
                    } else {
                        let (busy, action) = {
                            let read = browser_entity.read(cx);
                            let busy = read.mod_installing(&id);
                            let action =
                                read.mod_action(&id, installed, cx).map_err(str::to_owned);
                            (busy, action)
                        };
                        let available = action.is_ok();
                        let fallback = if installed {
                            ModAction::Uninstall
                        } else {
                            ModAction::Install
                        };
                        let action_id = id.clone();
                        let action_el = div().child(
                            action
                                .as_ref()
                                .copied()
                                .unwrap_or(fallback)
                                .button(
                                    ("mod-compat-action", card_id),
                                    busy,
                                    true,
                                    action.as_ref().err().map(String::as_str),
                                )
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if available && !busy {
                                        browser_entity.update(cx, |browser, cx| {
                                            browser.request_mod_change(
                                                action_id.clone(),
                                                installed,
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        );
                        Some(action_el)
                    }
                } else if let Some(link_url) = url.clone() {
                    let action_el = div().child(
                        header::button_tooltip(
                            header::item_action(("mod-compat-external", card_id), false)
                                .child(icon("external").text_color(rgb(0xf0f0f0))),
                            "Open mod page",
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            open_comment_link(&link_url, cx);
                        }),
                    );
                    Some(action_el)
                } else {
                    None
                };

                let badges = is_conflict.then(|| {
                    div()
                        .absolute()
                        .top(rems(0.5))
                        .left(rems(0.5))
                        .child(
                            div()
                                .id(("mod-compat-conflict", card_id))
                                .size(rems(1.9))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x101010b3))
                                .child(
                                    icon("warning")
                                        .size(rems(1.2))
                                        .text_color(rgb(0xffcf70)),
                                )
                                .tooltip(|_, cx| {
                                    cx.new(|_| {
                                        Tooltip("Installed · Incompatible with this mod".into())
                                    })
                                    .into()
                                }),
                        )
                });

                let total_height = ArtworkCard::height(width, ratio, zoom, true);
                let (tilt, warped) = if interactive {
                    let tilt = self.compat_tilt.sample(tilt_id);
                    let warped = match cover.as_deref() {
                        Some(poster) => self.compat_tilt.warped_titled_cover(
                            tilt_id,
                            poster,
                            width,
                            width * ratio,
                            total_height,
                            zoom * 0.8,
                            0x141414,
                            false,
                        ),
                        None => self.compat_tilt.warped_surface(
                            tilt_id,
                            width,
                            total_height,
                            zoom * 0.8,
                            0x181818,
                        ),
                    };
                    (tilt, warped)
                } else {
                    (None, None)
                };

                let mut card = ArtworkCard {
                    width,
                    ratio,
                    title: item.name.clone(),
                    cover,
                    dimmed: false,
                    show_title: true,
                    tilt,
                    warped,
                }
                .render(("mod-compat-poster", card_id), badges, actions, zoom)
                .id(("mod-compat", card_id));

                if interactive {
                    let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
                    let move_bounds = bounds.clone();
                    card = card
                        .on_prepaint(move |paint, _, _| bounds.set(paint.bounds))
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                            let rect = move_bounds.get();
                            let w = f32::from(rect.size.width);
                            let h = f32::from(rect.size.height);
                            if w > 0. && h > 0. {
                                let nx = ((f32::from(event.position.x - rect.origin.x) / w) * 2. - 1.)
                                    .clamp(-1., 1.);
                                let ny = ((f32::from(event.position.y - rect.origin.y) / h) * 2. - 1.)
                                    .clamp(-1., 1.);
                                this.compat_tilt.hover_at(
                                    tilt_id,
                                    nx,
                                    ny,
                                    window,
                                    cx,
                                    |this| &mut this.compat_tilt,
                                );
                            }
                        }))
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            if !*hovered {
                                this.compat_tilt.leave(
                                    tilt_id,
                                    window,
                                    cx,
                                    |this| &mut this.compat_tilt,
                                );
                            }
                        }));
                    if let Some((id, browser_entity)) = open_id.zip(browser.clone()) {
                        let name = item.name.clone();
                        card = card.role(Role::Button).on_click(move |_, window, cx| {
                            browser_entity.update(cx, |browser, cx| {
                                browser.open_related_mod(&id, &name, url.clone(), window, cx);
                            });
                        });
                    } else if let Some(url) = url {
                        card = card.role(Role::Link).on_click(move |_, _, cx| {
                            open_comment_link(&url, cx);
                        });
                    }
                } else {
                    card = card.cursor_default();
                }

                let tile = if item.notes.is_empty() {
                    card.into_any_element()
                } else {
                    let note_tip = item.notes.clone();
                    div()
                        .w(px(width))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(rems(0.4))
                        .child(card)
                        .child(
                            div()
                                .id(("mod-compat-note", card_id))
                                .w_full()
                                .px(rems(0.35))
                                .text_size(rems(0.9))
                                .line_height(rems(1.3))
                                .text_color(rgb(0xa9b5b0))
                                .whitespace_normal()
                                .line_clamp(2)
                                .text_ellipsis()
                                .child(wrap_review_text(&item.notes))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| Tooltip(note_tip.clone())).into()
                                }),
                        )
                        .into_any_element()
                };
                cards.push(tile);
            }

            let grid = div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(rems(COMPAT_CARD_GAP))
                .children(cards);

            rendered_groups.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.75))
                    .child(header)
                    .child(grid)
                    .when(group.items.len() > preview_limit, |d| {
                        let label = if expanded {
                            "Show fewer".to_owned()
                        } else {
                            format!("Show all {}", group.items.len())
                        };
                        d.child(
                            text_button(("mod-compat-toggle", group_idx), label)
                                .self_start()
                                .child(icon(if expanded { "collapse" } else { "expand" }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.compat_expanded.remove(&group_idx) {
                                        this.compat_expanded.insert(group_idx);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(rems(1.))
            .when(!single_group, |d| d.child(heading("Compatibility")))
            .children(rendered_groups)
    }

    fn compat_card_cover(
        &mut self,
        item: &ModCompatibilityItem,
        open_id: Option<&str>,
        browser: Option<&Entity<crate::mods::ModBrowser>>,
        shape: crate::artwork::CardShape,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        if let Some((browser, id)) = browser.zip(open_id)
            && let Some(card) = browser.read(cx).mod_card(id, shape)
        {
            return Some(card);
        }
        let cover_url = item.cover.clone().or_else(|| {
            browser
                .zip(open_id)
                .and_then(|(browser, id)| browser.read(cx).mod_icon_url(id))
        });
        let key = cover_url
            .clone()
            .or_else(|| open_id.map(|id| format!("mod:{id}")))?;
        if let Some(card) = self.compat_cards.get(&key) {
            return Some(card.clone());
        }
        if self.compat_pending.contains_key(&key)
            || self.compat_failed.contains(&key)
            || self.compat_pending.len() >= COMPAT_MAX_CONCURRENT_COVERS
        {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.compat_pending.insert(key.clone(), cancel.clone());
        let backend = self.backend.clone();
        let game = browser.map_or_else(|| self.game.clone(), |b| b.read(cx).game().clone());
        let domain = open_id
            .filter(|id| id.starts_with("nexus:"))
            .and_then(|_| browser.and_then(|b| b.read(cx).nexus_domain()));
        let open_id = open_id.map(str::to_owned);
        let worker_cancel = cancel.clone();
        let (send, receive) = futures::channel::oneshot::channel();
        if std::thread::Builder::new()
            .name("raesir-compat-cover".into())
            .spawn(move || {
                let mut result = match cover_url.as_deref() {
                    Some(url) if !url.is_empty() => {
                        crate::mods::thumbnails::load_card(&backend, url, shape, &worker_cancel)
                    }
                    _ => Err("No cover URL".into()),
                };
                if result.is_err()
                    && !worker_cancel.load(Ordering::Relaxed)
                    && let Some(id) = open_id.as_deref()
                    && let Ok(details) = backend.mod_details(&game, id, domain.as_deref())
                    && let Some(media) = details.first_screenshot()
                    && cover_url.as_deref() != Some(media.url.as_str())
                {
                    result = crate::mods::thumbnails::load_card(
                        &backend,
                        &media.url,
                        shape,
                        &worker_cancel,
                    );
                }
                let _ = send.send(result);
            })
            .is_err()
        {
            self.compat_pending.remove(&key);
            self.compat_failed.insert(key);
            return None;
        }
        cx.spawn(async move |this, cx| {
            let result = receive.await;
            this.update(cx, |this, cx| {
                this.compat_pending.remove(&key);
                if !cancel.load(Ordering::Relaxed) {
                    match result {
                        Ok(Ok(ready)) => {
                            this.compat_cards.insert(key, ready.card);
                        }
                        _ => {
                            this.compat_failed.insert(key);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }

    pub(super) fn mod_comments(&self, posts: &[ModPost], cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(rems(0.8))
            .child(heading("Comments"))
            .children(posts.iter().enumerate().map(|(i, post)| {
                self.review_card(
                    &raesir_backend::details::Review {
                        author: post.author.clone(),
                        date: post.date.clone(),
                        title: post.title.clone(),
                        text: post.text.clone(),
                        ..Default::default()
                    },
                    format!("mod-comment-{i}"),
                    false,
                    Some(&post.links),
                    cx,
                )
            }))
    }

    pub(super) fn mod_posts(&self, label: &'static str, posts: &[ModPost]) -> impl IntoElement {
        panel()
            .child(heading(label))
            .children(posts.iter().map(|post| {
                let byline = [&post.author, &post.date]
                    .into_iter()
                    .filter(|value| !value.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · ");
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.3))
                    .py(rems(0.55))
                    .when(!post.title.is_empty(), |d| {
                        d.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(post.title.clone()),
                        )
                    })
                    .when(!byline.is_empty(), |d| d.child(muted(byline)))
                    .when(!post.text.is_empty(), |d| {
                        d.child(
                            div()
                                .whitespace_normal()
                                .children(post.text.lines().map(|line| paragraph(line.to_owned()))),
                        )
                    })
            }))
    }
}

fn mod_row() -> Div {
    div().flex().flex_wrap().items_center().gap(rems(0.65))
}

pub(super) fn comment_paragraph(preview: &str, links: impl Iterator<Item = CommentLink>) -> Div {
    let mut text = String::with_capacity(preview.len());
    let mut wrapped_links = Vec::new();
    let mut offset = 0;
    for link in links {
        text.push_str(&wrap_review_text(&preview[offset..link.range.start]));
        let start = text.len();
        text.push_str(&wrap_review_text(&preview[link.range.clone()]));
        wrapped_links.push(CommentLink {
            range: start..text.len(),
            url: link.url,
        });
        offset = link.range.end;
    }
    text.push_str(&wrap_review_text(&preview[offset..]));
    if wrapped_links.is_empty() {
        return paragraph(text);
    }
    let style = HighlightStyle {
        color: Some(rgb_to_hsla(rgb(0x9fd8ff))),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        ..Default::default()
    };
    let highlights = wrapped_links.iter().map(|link| (link.range.clone(), style));
    let text = StyledText::new(text).with_highlights(highlights);
    let layout = text.layout().clone();
    let links = Rc::new(wrapped_links);
    div()
        .text_size(rems(1.125))
        .line_height(rems(1.75))
        .whitespace_normal()
        .child(
            div()
                .id("comment-text")
                // Keep an independent text layout for byte-range hit testing.
                .child(InteractiveText::new("comment-ranges", text))
                .cursor_with({
                    let layout = layout.clone();
                    let links = links.clone();
                    move |position, _| {
                        let index = layout.index_for_position(position).ok()?;
                        links
                            .iter()
                            .any(|link| link.range.contains(&index))
                            .then_some(CursorStyle::PointingHand)
                    }
                })
                .on_click(move |event, _, cx| {
                    let ClickEvent::Mouse(event) = event else {
                        return;
                    };
                    if let (Ok(start), Ok(end)) = (
                        layout.index_for_position(event.down.position),
                        layout.index_for_position(event.up.position),
                    ) && let Some(link) = links
                        .iter()
                        .find(|link| link.range.contains(&start) && link.range.contains(&end))
                    {
                        open_comment_link(&link.url, cx);
                    }
                }),
        )
}

fn open_comment_link(url: &str, cx: &mut App) {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return;
    }
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/.flatpak-info").is_file() {
        let url = url.to_owned();
        cx.spawn(async move |cx| {
            let Ok(uri) = ashpd::Uri::parse(&url) else {
                return;
            };
            let result = ashpd::desktop::open_uri::OpenFileRequest::default()
                .send_uri(&uri)
                .await;
            if matches!(result, Err(ashpd::Error::PortalNotFound(_))) {
                cx.update(|cx| cx.open_url(&url));
            }
        })
        .detach();
        return;
    }
    cx.open_url(url);
}

#[cfg(test)]
mod tests {
    use super::compat_card_grid;

    #[test]
    fn compat_card_grid_fits_five_portrait_cards_on_desktop() {
        let (cols, width) = compat_card_grid(1440., 16.);
        assert_eq!(cols, 5);
        assert!((width - 228.).abs() < 2.);

        let (narrow_cols, narrow_width) = compat_card_grid(760., 16.);
        assert_eq!(narrow_cols, 2);
        assert!(narrow_width >= 240.);
    }
}
