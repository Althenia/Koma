use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageFormat, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use koma_domain::CoverPart;
use std::io::Cursor;

const PAGE: (u32, u32) = (4608, 6144);
const LONGEST: u32 = 3;
const QUALITY: u8 = 88;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Strip,
    Cover,
    Large,
    Page,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Strip, Self::Cover, Self::Large, Self::Page];

    pub fn of_width(pixels: f32) -> Self {
        [Self::Strip, Self::Cover]
            .into_iter()
            .find(|side| pixels <= side.room().0 as f32)
            .unwrap_or(Self::Large)
    }

    fn room(self) -> (u32, u32) {
        match self {
            Self::Strip => (240, 360),
            Self::Cover => (480, 720),
            Self::Large => (960, 1440),
            Self::Page => PAGE,
        }
    }

    fn fitted(self, (width, height): (u32, u32)) -> (u32, u32) {
        let (across, down) = self.room();
        let ratio = |across: u32, down: u32| {
            (
                f64::from(across) / f64::from(width),
                f64::from(down) / f64::from(height),
            )
        };
        let scale = if self == Self::Page {
            let (x, y) = ratio(across, down);
            x.min(y)
        } else {
            let (x, y) = ratio(across, down);
            let (most_x, most_y) = ratio(across * LONGEST, down * LONGEST);
            x.max(y).min(most_x).min(most_y)
        };
        if scale >= 1. {
            return (width, height);
        }
        let scaled = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
        (scaled(width), scaled(height))
    }
}

pub struct Displayed {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
    pub size: (u32, u32),
}

pub fn displayed(bytes: Vec<u8>, side: Side, part: CoverPart) -> Result<Displayed> {
    let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let format = reader.format().context("Missing image format")?;
    let size = reader.into_dimensions()?;
    let direct = match format {
        ImageFormat::Png | ImageFormat::Jpeg => true,
        ImageFormat::Gif | ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Tiff => false,
        _ => bail!("Unsupported image format"),
    };
    if direct && side.fitted(size) == size && part == CoverPart::Whole {
        return Ok(Displayed {
            bytes,
            format,
            size,
        });
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut picture = koma_provider::local::cut(reader.decode()?, part);
    drop(bytes);
    let size = (picture.width(), picture.height());
    let fitted = side.fitted(size);
    if fitted != size {
        picture = picture.thumbnail_exact(fitted.0, fitted.1);
    }
    let mut out = Cursor::new(Vec::new());
    let format = if side != Side::Page && !picture.color().has_alpha() {
        picture
            .into_rgb8()
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, QUALITY))?;
        ImageFormat::Jpeg
    } else {
        if format == ImageFormat::Tiff {
            picture = DynamicImage::ImageRgba8(picture.into_rgba8());
        }
        picture.write_to(&mut out, ImageFormat::Png)?;
        ImageFormat::Png
    };
    Ok(Displayed {
        bytes: out.into_inner(),
        format,
        size: fitted,
    })
}
