use gpui::*;
use std::sync::Arc;

const SIZE: (u32, u32) = (128, 72);

pub(crate) fn preview(image: &image_codec::DynamicImage) -> Arc<RenderImage> {
    render_image(color_mesh(image))
}

fn color_mesh(image: &image_codec::DynamicImage) -> image_codec::RgbaImage {
    let image = image
        .resize_to_fill(SIZE.0, SIZE.1, image_codec::imageops::FilterType::Triangle)
        .into_rgb32f();
    let mut image = image_codec::imageops::fast_blur(&image, 18.);
    for pixel in image.pixels_mut() {
        let [red, green, blue] = pixel.0;
        let mut color = rgb_to_hsla(Rgba::new(red, green, blue, 1.));
        // Lifting nearly black pixels must not amplify their barely visible hue noise.
        color.saturation = (color.saturation * 1.2 * (color.lightness / 0.16).min(1.)).min(0.92);
        color.lightness = color.lightness.clamp(0.16, 0.52);
        let color = hsla_to_rgba(color);
        pixel.0 = [color.red, color.green, color.blue];
    }
    image_codec::DynamicImage::ImageRgb32F(image).into_rgba8()
}

fn render_image(mut image: image_codec::RgbaImage) -> Arc<RenderImage> {
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image_codec::Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use super::{SIZE, color_mesh};

    #[test]
    fn mesh_removes_fine_detail_and_has_bounded_size() {
        let image = image_codec::RgbImage::from_fn(1024, 576, |x, y| {
            image_codec::Rgb(if (x + y) % 2 == 0 {
                [255, 255, 255]
            } else {
                [0, 0, 0]
            })
        });
        let mesh = color_mesh(&image.into());
        assert_eq!(mesh.dimensions(), SIZE);
        let values = mesh.pixels().map(|p| p[0]).collect::<Vec<_>>();
        assert!(values.iter().max().unwrap() - values.iter().min().unwrap() < 3);
        let tiny = color_mesh(&image_codec::DynamicImage::new_rgb8(1, 1));
        assert_eq!(tiny.dimensions(), SIZE);
    }

    #[test]
    fn shadow_lift_does_not_turn_near_black_noise_into_colored_ridges() {
        let image = image_codec::RgbImage::from_fn(512, 288, |x, _| {
            image_codec::Rgb(if x < 256 { [1, 0, 0] } else { [0, 0, 1] })
        });
        let mesh = color_mesh(&image.into());
        for pixel in mesh.pixels() {
            let channels = &pixel.0[..3];
            assert!(channels.iter().max().unwrap() - channels.iter().min().unwrap() <= 2);
        }
    }
}
