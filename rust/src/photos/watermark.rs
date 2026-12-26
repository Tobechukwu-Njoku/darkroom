//! One bounded, immutable watermark for all the background workers.
use std::io;

use image::{RgbaImage, imageops};
use serde::Serialize;

use super::manifest::digest;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum Position {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    Center,
}

impl Position {
    pub fn select(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "top-left" => Some(Self::TopLeft),
            "top-right" => Some(Self::TopRight),
            "bottom-left" => Some(Self::BottomLeft),
            "bottom-right" => Some(Self::BottomRight),
            "center" => Some(Self::Center),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Watermark {
    pub id: String,
    pub protect: bool,
    pixels: RgbaImage,
    position: Position,
    size: u8,
    opacity: u8,
}

impl Watermark {
    pub fn new(
        png: &[u8],
        position: Position,
        size: u8,
        opacity: u8,
        protect: bool,
    ) -> io::Result<Self> {
        crate::favicon::validate_png(png, false)
            .map_err(|_| io::Error::other("expected a static PNG within the logo limits"))?;
        let pixels = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .map_err(io::Error::other)?
            .into_rgba8();
        if !pixels
            .pixels()
            .any(|p| u16::from(p[3]) * u16::from(opacity) >= 50)
        {
            return Err(io::Error::other("watermark is fully transparent"));
        }
        let id = digest(&serde_json::to_vec(&(
            "mark-v1",
            digest(png),
            position,
            size,
            opacity,
            protect,
        ))?);
        Ok(Self {
            id,
            protect,
            pixels,
            position,
            size,
            opacity,
        })
    }

    pub(super) fn apply(&self, image: &mut RgbaImage) -> io::Result<()> {
        let (width, height) = image.dimensions();
        let limit = |n: u32| (n * u32::from(self.size) / 100).max(1);
        let (w, h) = self.pixels.dimensions();
        // Both sides of the input and output boxes are bounded to 4096.
        let (x, y) = (limit(width), limit(height));
        let (mw, mh) = if x * h <= y * w {
            (x, (x * h + w / 2) / w)
        } else {
            ((y * w + h / 2) / h, y)
        };
        let mut mark = super::encode::resample(&self.pixels, mw.max(1), mh.max(1))?;
        let mut visible = false;
        for pixel in mark.pixels_mut() {
            pixel[3] = u8::try_from((u16::from(pixel[3]) * u16::from(self.opacity) + 50) / 100)
                .expect("opacity at most 100%");
            visible |= pixel[3] != 0;
        }
        if !visible {
            return Err(io::Error::other("watermark vanished at this size"));
        }
        let margin = width.min(height) * 3 / 100;
        let right = width - mark.width();
        let bottom = height - mark.height();
        let (x, y) = match self.position {
            Position::TopLeft => (margin, margin),
            Position::TopRight => (right - margin, margin),
            Position::BottomLeft => (margin, bottom - margin),
            Position::BottomRight => (right - margin, bottom - margin),
            Position::Center => (right / 2, bottom / 2),
        };
        imageops::overlay(image, &mark, x.into(), y.into());
        Ok(())
    }
}
