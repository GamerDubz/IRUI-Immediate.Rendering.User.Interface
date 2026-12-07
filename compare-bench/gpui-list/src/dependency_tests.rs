use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage, metadata::Cicp};

#[test]
fn tiff_round_trip_keeps_rgb_pixels() {
    let pixels = RgbImage::from_pixel(2, 2, Rgb([31, 98, 167]));
    let mut encoded = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(pixels.clone())
        .write_to(&mut encoded, ImageFormat::Tiff)
        .unwrap();
    let decoded =
        image::load_from_memory_with_format(encoded.get_ref(), ImageFormat::Tiff).unwrap();
    assert_eq!(decoded.to_rgb8(), pixels);
}

#[test]
fn srgb_to_linear_conversion_uses_the_color_management_library() {
    let pixels = RgbImage::from_pixel(1, 1, Rgb([128, 128, 128]));
    let mut image = DynamicImage::ImageRgb8(pixels);
    image
        .apply_color_space(Cicp::SRGB_LINEAR, Default::default())
        .unwrap();
    assert_eq!(image.to_rgb8().get_pixel(0, 0), &Rgb([55, 55, 55]));
}

#[test]
fn markup_resolves_static_entities_and_keeps_cloned_dynamic_names() {
    assert_eq!(markup5ever::data::NAMED_ENTITIES.get("gt;"), Some(&(62, 0)));
    assert_eq!(
        markup5ever::local_name!("div"),
        markup5ever::LocalName::from("div")
    );
    let source = markup5ever::LocalName::from("a-custom-element-name");
    let clone = source.clone();
    drop(source);
    assert_eq!(&*clone, "a-custom-element-name");
}
