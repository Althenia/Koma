use crate::{Error, Rect, Result};
use image::{DynamicImage, ImageEncoder};
use serde::{Deserialize, Serialize};

/// How a page stores its samples. Restoration keeps the layout it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Layout {
    Gray,
    GrayAlpha,
    Rgb,
    Rgba,
}

impl Layout {
    pub fn channels(self) -> usize {
        match self {
            Self::Gray => 1,
            Self::GrayAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    /// Channels that carry colour or tone, without alpha.
    pub fn colors(self) -> usize {
        match self {
            Self::Gray | Self::GrayAlpha => 1,
            Self::Rgb | Self::Rgba => 3,
        }
    }

    pub fn has_alpha(self) -> bool {
        matches!(self, Self::GrayAlpha | Self::Rgba)
    }
}

/// An 8-bit page in source pixels, row-major and interleaved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub layout: Layout,
    pub data: Vec<u8>,
}

/// One channel of samples in `0.0..=1.0`.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            data: vec![0.0; width * height],
        }
    }

    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.width + x]
    }

    /// Reads with the nearest edge sample outside the plane.
    pub fn clamped(&self, x: isize, y: isize) -> f32 {
        let x = x.clamp(0, self.width as isize - 1) as usize;
        let y = y.clamp(0, self.height as isize - 1) as usize;
        self.data[y * self.width + x]
    }
}

impl Raster {
    pub fn new(width: u32, height: u32, layout: Layout) -> Self {
        let len = width as usize * height as usize * layout.channels();
        Self {
            width,
            height,
            layout,
            data: vec![0; len],
        }
    }

    /// A page filled with one sample value per channel.
    pub fn filled(width: u32, height: u32, layout: Layout, pixel: &[u8]) -> Self {
        assert_eq!(pixel.len(), layout.channels());
        let mut data = Vec::with_capacity(width as usize * height as usize * pixel.len());
        for _ in 0..width as usize * height as usize {
            data.extend_from_slice(pixel);
        }
        Self {
            width,
            height,
            layout,
            data,
        }
    }

    pub fn channels(&self) -> usize {
        self.layout.channels()
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    fn offset(&self, x: u32, y: u32) -> usize {
        (y as usize * self.width as usize + x as usize) * self.channels()
    }

    pub fn pixel(&self, x: u32, y: u32) -> &[u8] {
        let o = self.offset(x, y);
        &self.data[o..o + self.channels()]
    }

    pub fn pixel_mut(&mut self, x: u32, y: u32) -> &mut [u8] {
        let o = self.offset(x, y);
        let c = self.channels();
        &mut self.data[o..o + c]
    }

    /// Decodes PNG, JPEG or WebP bytes, keeping grey, alpha and colour as stored.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let image = image::load_from_memory(bytes)?;
        Ok(Self::from_image(image))
    }

    pub fn from_image(image: DynamicImage) -> Self {
        let (width, height) = (image.width(), image.height());
        let (layout, data) = match image {
            DynamicImage::ImageLuma8(i) => (Layout::Gray, i.into_raw()),
            DynamicImage::ImageLumaA8(i) => (Layout::GrayAlpha, i.into_raw()),
            DynamicImage::ImageRgb8(i) => (Layout::Rgb, i.into_raw()),
            DynamicImage::ImageRgba8(i) => (Layout::Rgba, i.into_raw()),
            DynamicImage::ImageLuma16(_) => (Layout::Gray, image.to_luma8().into_raw()),
            DynamicImage::ImageLumaA16(_) => (Layout::GrayAlpha, image.to_luma_alpha8().into_raw()),
            i if i.color().has_alpha() => (Layout::Rgba, i.to_rgba8().into_raw()),
            i => (Layout::Rgb, i.to_rgb8().into_raw()),
        };
        Self {
            width,
            height,
            layout,
            data,
        }
    }

    pub fn to_image(&self) -> DynamicImage {
        let (w, h, d) = (self.width, self.height, self.data.clone());
        match self.layout {
            Layout::Gray => {
                DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, d).expect("size"))
            }
            Layout::GrayAlpha => {
                DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(w, h, d).expect("size"))
            }
            Layout::Rgb => {
                DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, d).expect("size"))
            }
            Layout::Rgba => {
                DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, d).expect("size"))
            }
        }
    }

    /// Lossless PNG, so a result is encoded exactly once.
    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let color = match self.layout {
            Layout::Gray => image::ExtendedColorType::L8,
            Layout::GrayAlpha => image::ExtendedColorType::La8,
            Layout::Rgb => image::ExtendedColorType::Rgb8,
            Layout::Rgba => image::ExtendedColorType::Rgba8,
        };
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            &self.data,
            self.width,
            self.height,
            color,
        )?;
        Ok(out)
    }

    /// JPEG at `quality` (1–100); alpha is dropped. Used to make degraded test pages.
    pub fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let image = match self.layout {
            Layout::Gray | Layout::GrayAlpha => {
                DynamicImage::ImageLuma8(self.to_image().to_luma8())
            }
            Layout::Rgb | Layout::Rgba => DynamicImage::ImageRgb8(self.to_image().to_rgb8()),
        };
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
            .encode_image(&image)?;
        Ok(out)
    }

    pub fn crop(&self, rect: Rect) -> Result<Raster> {
        if rect.is_empty() || rect.right() > self.width || rect.bottom() > self.height {
            return Err(Error::Invalid(format!(
                "crop {rect:?} is outside a {}×{} page",
                self.width, self.height
            )));
        }
        let c = self.channels();
        let mut data = Vec::with_capacity(rect.area() as usize * c);
        for y in rect.y..rect.bottom() {
            let o = self.offset(rect.x, y);
            data.extend_from_slice(&self.data[o..o + rect.width as usize * c]);
        }
        Ok(Raster {
            width: rect.width,
            height: rect.height,
            layout: self.layout,
            data,
        })
    }

    /// Luminance in `0.0..=1.0` (Rec. 601 weights for colour).
    pub fn luma(&self) -> Plane {
        let c = self.channels();
        let colors = self.layout.colors();
        let data = self
            .data
            .chunks_exact(c)
            .map(|p| {
                if colors == 1 {
                    p[0] as f32 / 255.0
                } else {
                    (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0
                }
            })
            .collect();
        Plane {
            width: self.width as usize,
            height: self.height as usize,
            data,
        }
    }

    /// Splits the colour channels (without alpha) into planes.
    pub fn color_planes(&self) -> Vec<Plane> {
        let c = self.channels();
        (0..self.layout.colors())
            .map(|k| Plane {
                width: self.width as usize,
                height: self.height as usize,
                data: self
                    .data
                    .chunks_exact(c)
                    .map(|p| p[k] as f32 / 255.0)
                    .collect(),
            })
            .collect()
    }

    /// Writes colour planes back, leaving alpha exactly as it was.
    pub fn set_color_planes(&mut self, planes: &[Plane]) {
        assert_eq!(planes.len(), self.layout.colors());
        let c = self.channels();
        for (k, plane) in planes.iter().enumerate() {
            for (px, v) in self.data.chunks_exact_mut(c).zip(&plane.data) {
                px[k] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }

    /// Resamples to `width` × `height` with Lanczos-3, keeping the layout.
    pub fn resize(&self, width: u32, height: u32) -> Raster {
        if width == self.width && height == self.height {
            return self.clone();
        }
        let resized =
            self.to_image()
                .resize_exact(width, height, image::imageops::FilterType::Lanczos3);
        let mut out = Raster::from_image(resized);
        out.layout = self.layout;
        out
    }
}
