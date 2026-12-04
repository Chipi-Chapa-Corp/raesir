use super::*;
use crate::mods::ModAction;
use raesir_backend::details::{
    ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind, ModMetadata, ModPost,
    comments::CommentLink,
};

const COMPAT_PREVIEW_LIMIT: usize = 6;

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
        let poster = self.header_image();
        let ratio = poster.as_ref().map(|(image, _)| {
            let size = image.size(0);
            size.width.0 as f32 / size.height.0.max(1) as f32
        });
        let horizontal = ratio.map_or(source == "Nexus Mods", |ratio| ratio > 1.15);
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
        let mut controls = mod_row();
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
        }
        let id = context.id.clone();
        let (fallback, button_id) = if installed {
            (ModAction::Uninstall, "mod-uninstall")
        } else {
            (ModAction::Install, "mod-install")
        };
        let available = action.is_ok();
        controls = controls.child(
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
            metadata = metadata.child(HeaderArt {
                poster: poster.clone(),
                metadata: (!facts.is_empty()).then(|| {
                    facts_panel()
                        .children(facts.into_iter().map(paragraph))
                        .into_any_element()
                }),
                format: ArtFormat::Landscape(ratio.unwrap_or(16. / 9.)),
                fixed_cover: self.loading,
            });
        } else if !facts.is_empty() {
            metadata = metadata
                .child(mod_row().children(facts.into_iter().map(|fact| bubble().child(fact))));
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
            HeaderArt {
                poster,
                metadata: Some(metadata.into_any_element()),
                format: ArtFormat::Portrait(ratio.unwrap_or(2. / 3.).clamp(2. / 3., 1.)),
                fixed_cover: self.loading,
            }
            .into_any_element()
        }
    }

    pub(super) fn mod_compatibility(
        &self,
        metadata: &ModMetadata,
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
        panel()
            .child(heading("Compatibility"))
            .children(groups.iter().enumerate().map(|(group_idx, group)| {
                let (glyph, accent, border_rgba) = match group.kind {
                    ModCompatibilityKind::Required => ("mods", 0x9ff4bc_u32, 0x9ff4bc28_u32),
                    ModCompatibilityKind::Optional => ("thumb-up", 0x9fd8ff_u32, 0x9fd8ff28_u32),
                    ModCompatibilityKind::Conflict => ("warning", 0xffcf70_u32, 0xffcf7038_u32),
                    ModCompatibilityKind::Other => ("mods", 0xd8d8d8_u32, 0xffffff18_u32),
                };
                let expanded = self.compat_expanded.contains(&group_idx);
                let visible_count = if expanded {
                    group.items.len()
                } else {
                    group.items.len().min(COMPAT_PREVIEW_LIMIT)
                };
                let header = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.55))
                    .child(icon(glyph).size(rems(1.15)).text_color(rgb(accent)))
                    .child(
                        div()
                            .text_size(rems(1.15))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(accent))
                            .child(group.title.clone()),
                    )
                    .child(
                        div()
                            .px(rems(0.5))
                            .py(rems(0.1))
                            .rounded(rems(99.))
                            .bg(rgba(0xffffff14))
                            .text_size(rems(0.85))
                            .text_color(rgb(0xd8d8d8))
                            .child(group.items.len().to_string()),
                    )
                    .when(!group.note.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(rems(0.95))
                                .text_color(rgb(0xb5c9bf))
                                .whitespace_normal()
                                .child(group.note.clone()),
                        )
                    });
                let rows =
                    div().flex().flex_wrap().gap(rems(0.6)).children(
                        group.items.iter().take(visible_count).enumerate().map(
                            |(item_idx, item)| {
                                let resolved = item.mod_id.as_deref().and_then(|id| {
                                    browser
                                        .as_ref()
                                        .and_then(|b| b.read(cx).resolve_related_mod(id))
                                });
                                let open_id = resolved
                                    .as_ref()
                                    .map(|(id, _)| id.clone())
                                    .or_else(|| item.mod_id.clone());
                                let open_id = open_id.filter(|_| browser.is_some());
                                let installed =
                                    resolved.as_ref().is_some_and(|(_, installed)| *installed);
                                let cover = browser
                                    .as_ref()
                                    .zip(open_id.as_deref())
                                    .and_then(|(browser, id)| browser.read(cx).mod_poster(id));
                                let source =
                                    item.mod_id.as_deref().map(crate::mods::related_mod_source);
                                let url = item.url.clone();
                                let is_conflict =
                                    installed && group.kind == ModCompatibilityKind::Conflict;
                                let card = compatibility_card(
                                    item,
                                    cover,
                                    source,
                                    installed,
                                    is_conflict,
                                    border_rgba,
                                )
                                .id(("mod-compat", group_idx * 10_000 + item_idx));
                                if let Some((id, browser)) = open_id.zip(browser.clone()) {
                                    let name = item.name.clone();
                                    linked_card(card, "next", Role::Button).on_click(
                                        move |_, window, cx| {
                                            browser.update(cx, |browser, cx| {
                                                browser.open_related_mod(
                                                    &id,
                                                    &name,
                                                    url.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    )
                                } else if let Some(url) = url {
                                    linked_card(card, "external", Role::Link).on_click(
                                        move |_, _, cx| {
                                            open_comment_link(&url, cx);
                                        },
                                    )
                                } else {
                                    card
                                }
                            },
                        ),
                    );
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.65))
                    .when(group_idx > 0, |d| {
                        d.pt(rems(0.85)).border_t_1().border_color(rgba(0xffffff14))
                    })
                    .child(header)
                    .child(rows)
                    .when(group.items.len() > COMPAT_PREVIEW_LIMIT, |d| {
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
                    })
            }))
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

fn compatibility_card(
    item: &ModCompatibilityItem,
    cover: Option<Arc<RenderImage>>,
    source: Option<&str>,
    installed: bool,
    conflict: bool,
    border: u32,
) -> Div {
    let byline = [&item.author, &item.version]
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
    let tile = div()
        .size(rems(3.2))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(rems(0.55))
        .overflow_hidden()
        .bg(rgba(0xffffff0e))
        .child(if let Some(cover) = cover {
            img(cover)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else if let Some(source) = source {
            crate::icons::mod_source_icon(source)
        } else {
            icon(if item.url.is_some() {
                "document-open-symbolic"
            } else {
                "mods"
            })
            .into_any_element()
        });
    div()
        .w(rems(23.))
        .max_w(relative(1.))
        .flex()
        .items_center()
        .gap(rems(0.7))
        .p(rems(0.7))
        .rounded(rems(0.9))
        .bg(rgba(if conflict { 0xffcf7018 } else { 0xffffff0a }))
        .border_1()
        .border_color(rgba(if conflict { 0xffcf7070 } else { border }))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(0.2))
                .whitespace_normal()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(wrap_review_text(&item.name)),
                )
                .when(!byline.is_empty(), |d| d.child(muted(byline)))
                .when(!item.notes.is_empty(), |d| {
                    d.child(muted(wrap_review_text(&item.notes)))
                })
                .when(installed, |d| {
                    let (glyph, color) = if conflict {
                        ("warning", 0xffcf70)
                    } else {
                        ("check", 0x9ff4bc)
                    };
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.25))
                            .text_size(rems(0.85))
                            .text_color(rgb(color))
                            .child(icon(glyph).size(rems(0.85)).text_color(rgb(color)))
                            .child("Installed"),
                    )
                }),
        )
}

fn linked_card(card: Stateful<Div>, glyph: &'static str, role: Role) -> Stateful<Div> {
    card.role(role)
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffffff16)))
        .child(icon(glyph).size(rems(1.)).text_color(rgb(0xb5c9bf)))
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
