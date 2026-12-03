use super::*;
use raesir_backend::details::{
    ModCompatibilityGroup, ModCompatibilityKind, ModPost, comments::CommentLink,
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
            .and_then(|browser| browser.read(cx).mod_action(&context.id, installed, cx));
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
        if let Some(action) = action.or_else(|| busy.then_some(crate::mods::ModAction::Install)) {
            let id = context.id.clone();
            controls = controls.child(
                action
                    .button(
                        if installed {
                            "mod-uninstall"
                        } else {
                            "mod-install"
                        },
                        busy,
                        false,
                    )
                    .h(rems(3.3))
                    .on_click(move |_, window, cx| {
                        if !busy && let Some(browser) = &browser {
                            browser.update(cx, |browser, cx| {
                                browser.request_mod_change(id.clone(), installed, window, cx)
                            });
                        }
                    }),
            );
        } else {
            let unavailable = if context.id.starts_with("workshop:") {
                "Install this game in Steam on Linux to subscribe to Workshop items in-app."
            } else {
                "In-app installation is unavailable for this game."
            };
            controls = controls.child(header::button_tooltip(
                header::item_action("mod-install-disabled", false)
                    .h(rems(3.3))
                    .w_auto()
                    .px(rems(0.7))
                    .gap(rems(0.35))
                    .child(icon("install"))
                    .child("Install")
                    .aria_disabled(true)
                    .opacity(0.55)
                    .cursor_default(),
                format!("{unavailable} Follow the mod's manual installation instructions."),
            ));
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
        groups: &[ModCompatibilityGroup],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                let rows = div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(0.6))
                    .children(group.items.iter().take(visible_count).enumerate().map(
                        |(item_idx, item)| {
                            let resolved = item
                                .mod_id
                                .as_deref()
                                .and_then(|id| {
                                    browser
                                        .as_ref()
                                        .and_then(|b| b.read(cx).resolve_related_mod(id))
                                });
                            let open_id = resolved
                                .as_ref()
                                .map(|(id, _)| id.clone())
                                .or_else(|| item.mod_id.clone());
                            let installed = resolved.as_ref().is_some_and(|(_, inst)| *inst);
                            let external_url = item.url.clone();
                            let clickable = open_id.is_some() || external_url.is_some();
                            let external_only = open_id.is_none() && external_url.is_some();
                            let meta = [&item.author, &item.version, &item.notes]
                                .into_iter()
                                .filter(|value| !value.is_empty())
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" · ");
                            let is_conflict = group.kind == ModCompatibilityKind::Conflict;
                            let card_bg = if is_conflict && installed {
                                rgba(0xffcf7018)
                            } else {
                                rgba(0xffffff0a)
                            };
                            let card_border = if is_conflict && installed {
                                rgba(0xffcf7070)
                            } else {
                                rgba(border_rgba)
                            };
                            let name_color = if is_conflict && clickable {
                                rgb(0xffcf70)
                            } else if clickable {
                                rgb(0xf0f0f0)
                            } else {
                                rgb(0xd0d8d4)
                            };
                            let mut card = div()
                                .id(("mod-compat", group_idx * 10_000 + item_idx))
                                .flex()
                                .flex_col()
                                .gap(rems(0.2))
                                .px(rems(0.95))
                                .py(rems(0.65))
                                .rounded(rems(0.9))
                                .bg(card_bg)
                                .border_1()
                                .border_color(card_border)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.45))
                                        .child(
                                            div()
                                                .text_size(rems(1.05))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(name_color)
                                                .child(item.name.clone()),
                                        )
                                        .when(external_only, |d| {
                                            d.child(
                                                icon("external")
                                                    .size(rems(0.9))
                                                    .text_color(rgb(0xb5c9bf)),
                                            )
                                        })
                                        .when(installed, |d| {
                                            let (badge_icon, badge_color, badge_bg) = if is_conflict
                                            {
                                                ("warning", 0xffcf70_u32, 0xffcf7024_u32)
                                            } else {
                                                ("check", 0x9ff4bc_u32, 0x9ff4bc1f_u32)
                                            };
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(rems(0.25))
                                                    .px(rems(0.45))
                                                    .py(rems(0.1))
                                                    .rounded(rems(99.))
                                                    .bg(rgba(badge_bg))
                                                    .text_size(rems(0.8))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(badge_color))
                                                    .child(
                                                        icon(badge_icon)
                                                            .size(rems(0.8))
                                                            .text_color(rgb(badge_color)),
                                                    )
                                                    .child("Installed"),
                                            )
                                        }),
                                )
                                .when(!meta.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(rems(0.92))
                                            .text_color(rgb(0xb5c9bf))
                                            .child(meta),
                                    )
                                });
                            if clickable {
                                let browser = browser.clone();
                                let item_name = item.name.clone();
                                card = card
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff16)))
                                    .on_click(move |_, window, cx| {
                                        if let (Some(target), Some(browser)) = (&open_id, &browser)
                                        {
                                            let url = external_url.clone();
                                            browser.update(cx, |browser, cx| {
                                                browser.open_related_mod(
                                                    target,
                                                    &item_name,
                                                    url,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        } else if let Some(url) = &external_url {
                                            open_comment_link(url, cx);
                                        }
                                    });
                            }
                            card
                        },
                    ));
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.65))
                    .when(group_idx > 0, |d| {
                        d.pt(rems(0.85))
                            .border_t_1()
                            .border_color(rgba(0xffffff14))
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
