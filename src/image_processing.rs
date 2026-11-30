use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, ImageFormat, ImageReader, Limits};
use std::{fmt, io::Cursor};

#[derive(Debug, PartialEq, Eq)]
pub enum InvalidImage {
    Empty,
    TooLarge(usize),
    UnsupportedFormat,
    Malformed,
}

impl fmt::Display for InvalidImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("The uploaded image is empty."),
            Self::TooLarge(max_bytes) => {
                write!(
                    f,
                    "Image exceeds the {} MB limit.",
                    max_bytes / (1024 * 1024)
                )
            }
            Self::UnsupportedFormat => {
                f.write_str("Only JPEG, PNG, and WebP images are supported.")
            }
            Self::Malformed => f.write_str("The uploaded file is not a valid image."),
        }
    }
}

impl std::error::Error for InvalidImage {}

#[derive(Debug)]
pub struct PreparedImage {
    pub jpeg_bytes: Vec<u8>,
    pub original_width: u32,
    pub original_height: u32,
    pub processed_width: u32,
    pub processed_height: u32,
}

pub fn prepare_image(
    data: &[u8],
    max_upload_bytes: usize,
    max_dimension: u32,
) -> Result<PreparedImage, InvalidImage> {
    if data.is_empty() {
        return Err(InvalidImage::Empty);
    }
    if data.len() > max_upload_bytes {
        return Err(InvalidImage::TooLarge(max_upload_bytes));
    }
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| InvalidImage::Malformed)?;
    match reader.format() {
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP) => {}
        Some(_) => return Err(InvalidImage::UnsupportedFormat),
        None => return Err(InvalidImage::Malformed),
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| InvalidImage::Malformed)?;
    if image::ImageDecoder::total_bytes(&decoder) > 128 * 1024 * 1024 {
        return Err(InvalidImage::Malformed);
    }
    let orientation =
        image::ImageDecoder::orientation(&mut decoder).map_err(|_| InvalidImage::Malformed)?;
    let mut decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|_| InvalidImage::Malformed)?;
    decoded.apply_orientation(orientation);
    let (original_width, original_height) = (decoded.width(), decoded.height());
    let max_dimension = max_dimension.max(1);
    let mut rgb = decoded.into_rgb8();
    if original_width.max(original_height) > max_dimension {
        rgb = image::DynamicImage::ImageRgb8(rgb)
            .resize(max_dimension, max_dimension, FilterType::Lanczos3)
            .into_rgb8();
    }

    let mut jpeg_bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg_bytes, 85)
        .encode_image(&rgb)
        .map_err(|_| InvalidImage::Malformed)?;
    Ok(PreparedImage {
        jpeg_bytes,
        original_width,
        original_height,
        processed_width: rgb.width(),
        processed_height: rgb.height(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_and_returns_decodable_jpeg() {
        let input = image::RgbImage::from_pixel(64, 32, image::Rgb([13, 72, 200]));
        let mut buffer = Cursor::new(Vec::new());
        input.write_to(&mut buffer, ImageFormat::Png).unwrap();
        let prepared = prepare_image(buffer.get_ref(), 10_000, 32).unwrap();
        assert_eq!(
            (prepared.original_width, prepared.original_height),
            (64, 32)
        );
        assert_eq!(
            (prepared.processed_width, prepared.processed_height),
            (32, 16)
        );
        let decoded =
            image::load_from_memory_with_format(&prepared.jpeg_bytes, ImageFormat::Jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (32, 16));
    }

    #[test]
    fn rejects_empty_oversized_and_malformed_images() {
        assert_eq!(prepare_image(&[], 4, 32).unwrap_err(), InvalidImage::Empty);
        assert_eq!(
            prepare_image(&[0; 5], 4, 32).unwrap_err(),
            InvalidImage::TooLarge(4)
        );
        assert_eq!(
            prepare_image(b"test", 4, 32).unwrap_err(),
            InvalidImage::Malformed
        );
    }
}
