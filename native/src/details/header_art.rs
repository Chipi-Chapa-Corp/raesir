use super::{cover_contents, header_frame};
use gpui::{prelude::*, *};
use std::sync::Arc;

pub(super) type Poster = (Arc<RenderImage>, Option<Arc<RenderImage>>);

#[derive(Clone, Copy)]
pub(super) enum Format {
    Game(f32),
    Portrait(f32),
    Landscape(f32),
}

/// Measure the artwork and its adjacent content before either is painted.
pub(super) struct HeaderArt {
    pub poster: Option<Poster>,
    pub metadata: Option<AnyElement>,
    pub format: Format,
}

pub(super) struct HeaderArtLayout {
    cover: AnyElement,
    metadata_offset: Pixels,
}

impl IntoElement for HeaderArt {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

fn cover_size(
    content_width: Pixels,
    rem: Pixels,
    height_rems: f32,
    ratio: f32,
    max_share: f32,
) -> Size<Pixels> {
    let art_width = (rem * height_rems * ratio).min(content_width * max_share);
    size(art_width, art_width / ratio)
}

impl Format {
    fn cover_size(self, content_width: Pixels, rem: Pixels) -> Size<Pixels> {
        let (height_rems, ratio, max_share) = match self {
            Self::Game(ratio) => (24., ratio, 0.30),
            Self::Portrait(ratio) => (12., ratio, 0.35),
            Self::Landscape(ratio) => (12., ratio, 0.55),
        };
        cover_size(content_width, rem, height_rems, ratio, max_share)
    }

    fn gap(self) -> f32 {
        match self {
            Self::Game(_) => 1.5,
            Self::Portrait(_) | Self::Landscape(_) => 0.65,
        }
    }
}

impl Element for HeaderArt {
    type RequestLayoutState = HeaderArtLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, HeaderArtLayout) {
        let rem = window.rem_size();
        let width = (window.viewport_size().width.min(rem * 83.) - rem * 7.).max(px(1.));
        let gap = if self.metadata.is_some() {
            rem * self.format.gap()
        } else {
            px(0.)
        };
        let art = self.format.cover_size(width, rem);
        let mut metadata_height = px(0.);
        if let Some(metadata) = &mut self.metadata {
            let available = (width - art.width - gap).max(px(1.));
            metadata_height = metadata
                .layout_as_root(
                    size(
                        AvailableSpace::Definite(available),
                        AvailableSpace::MaxContent,
                    ),
                    window,
                    cx,
                )
                .height;
        }
        let mut cover = cover_contents(
            header_frame().w(art.width).h(art.height),
            self.poster.take(),
            matches!(self.format, Format::Game(_)),
        )
        .into_any_element();
        cover.layout_as_root(
            size(
                AvailableSpace::Definite(art.width),
                AvailableSpace::Definite(art.height),
            ),
            window,
            cx,
        );
        let style = Style {
            size: size(width.into(), art.height.max(metadata_height).into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (
            window.request_layout(style, [], cx),
            HeaderArtLayout {
                cover,
                metadata_offset: art.width + gap,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut HeaderArtLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        layout.cover.prepaint_at(bounds.origin, window, cx);
        if let Some(metadata) = &mut self.metadata {
            let origin = bounds.origin + point(layout.metadata_offset, px(0.));
            metadata.prepaint_at(origin, window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        layout: &mut HeaderArtLayout,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        layout.cover.paint(window, cx);
        if let Some(metadata) = &mut self.metadata {
            metadata.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Format;
    use gpui::px;

    #[test]
    fn game_cover_size_is_fixed_on_desktop_and_capped_on_narrow_viewports() {
        let rem = px(16.);
        let desktop = Format::Game(2. / 3.).cover_size(px(1216.), rem);
        assert!((f32::from(desktop.width) - 256.).abs() < 0.01);
        assert!((f32::from(desktop.height) - 384.).abs() < 0.01);

        let narrow = Format::Game(2. / 3.).cover_size(px(600.), rem);
        assert!((f32::from(narrow.width) - 180.).abs() < 0.01);
        assert!((f32::from(narrow.height) - 270.).abs() < 0.01);
    }

    #[test]
    fn mod_cover_sizes_stay_fixed_across_portrait_and_landscape_layouts() {
        let rem = px(16.);
        let square = Format::Portrait(1.).cover_size(px(1216.), rem);
        assert!((f32::from(square.width) - 192.).abs() < 0.01);
        assert!((f32::from(square.height) - 192.).abs() < 0.01);

        let landscape = Format::Landscape(16. / 9.).cover_size(px(1216.), rem);
        assert!((f32::from(landscape.height) - 192.).abs() < 0.01);
        assert!((f32::from(landscape.width) - 341.33).abs() < 0.1);

        let narrow = Format::Landscape(16. / 9.).cover_size(px(500.), rem);
        assert!((f32::from(narrow.width) - 275.).abs() < 0.01);
        assert!((f32::from(narrow.height) - 275. * 9. / 16.).abs() < 0.1);
    }
}
