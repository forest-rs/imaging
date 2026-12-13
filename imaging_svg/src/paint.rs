// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{Error, Exporter};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::ImageEncoder as _;
use imaging::{
    Brush, Image, ImageBrush,
    kurbo::{Affine, Rect},
    peniko::{
        Color, Extend, Gradient, GradientKind, ImageAlphaType, ImageData, ImageFormat,
        ImageQuality, InterpolationAlphaSpace, color::ColorSpaceTag,
    },
    render::ImageDataKey,
};

pub(super) enum Paint {
    Solid(Color),
    Server(usize, f32),
}

impl<'a> Exporter<'a> {
    pub(super) fn color(&mut self, attr: &str, color: Color) {
        let c = color.to_rgba8();
        self.xml
            .write_attribute(attr, &format_args!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b));
        let alpha = color.components[3];
        if alpha != 1. {
            self.xml.write_attribute(
                match attr {
                    "stop-color" => "stop-opacity",
                    "flood-color" => "flood-opacity",
                    _ => "fill-opacity",
                },
                &alpha,
            );
        }
    }

    pub(super) fn paint(
        &mut self,
        brush: &'a Brush,
        xf: Affine,
        bounds: Rect,
    ) -> Result<Paint, Error> {
        match brush {
            Brush::Solid(c) => Ok(Paint::Solid(*c)),
            Brush::Gradient(g) => self.gradient(g, xf),
            Brush::Image(brush) => self.image(brush, xf, bounds),
            Brush::Pattern(pattern) => {
                let tile = pattern.tile();
                let id = self.definition("pattern");
                self.xml.write_attribute("patternUnits", "userSpaceOnUse");
                self.rect(tile);
                self.transform("patternTransform", xf);
                self.xml.write_attribute(
                    "viewBox",
                    &format_args!("{} {} {} {}", tile.x0, tile.y0, tile.width(), tile.height()),
                );
                let viewport = std::mem::replace(&mut self.viewport, tile);
                self.scene(pattern.scene())?;
                self.viewport = viewport;
                self.end_definition();
                Ok(Paint::Server(id, 1.))
            }
        }
    }

    fn gradient(&mut self, g: &Gradient, xf: Affine) -> Result<Paint, Error> {
        let id = match g.kind {
            GradientKind::Linear(p) => {
                let id = self.definition("linearGradient");
                self.xml.write_attribute("x1", &p.start.x);
                self.xml.write_attribute("y1", &p.start.y);
                self.xml.write_attribute("x2", &p.end.x);
                self.xml.write_attribute("y2", &p.end.y);
                id
            }
            GradientKind::Radial(p) => {
                // SVG constrains the focal circle to the outer circle.
                // Exterior foci and shrinking cones would change the gradient.
                if p.start_center.distance(p.end_center) + f64::from(p.start_radius)
                    > f64::from(p.end_radius)
                {
                    return Err(Error::Unsupported("non-nested radial gradient circles"));
                }
                let id = self.definition("radialGradient");
                self.xml.write_attribute("cx", &p.end_center.x);
                self.xml.write_attribute("cy", &p.end_center.y);
                self.xml.write_attribute("r", &p.end_radius);
                self.xml.write_attribute("fx", &p.start_center.x);
                self.xml.write_attribute("fy", &p.start_center.y);
                if p.start_radius != 0. {
                    self.xml.write_attribute("fr", &p.start_radius);
                }
                id
            }
            GradientKind::Sweep(_) => return Err(Error::Unsupported("sweep gradients")),
        };
        self.xml.write_attribute("gradientUnits", "userSpaceOnUse");
        self.transform("gradientTransform", xf);
        self.xml.write_attribute(
            "spreadMethod",
            match g.extend {
                Extend::Pad => "pad",
                Extend::Reflect => "reflect",
                Extend::Repeat => "repeat",
            },
        );
        match g.interpolation_cs {
            ColorSpaceTag::Srgb => (),
            ColorSpaceTag::LinearSrgb => {
                self.xml.write_attribute("color-interpolation", "linearRGB");
            }
            _ => return Err(Error::Unsupported("this gradient interpolation space")),
        }
        // SVG interpolates straight color channels. Changing alpha between
        // differently colored stops would change a premultiplied gradient.
        if g.interpolation_alpha_space == InterpolationAlphaSpace::Premultiplied
            && g.stops.windows(2).any(|pair| {
                let a: Color = pair[0].color.to_alpha_color();
                let b: Color = pair[1].color.to_alpha_color();
                pair[0].offset != pair[1].offset
                    && a.components[3] != b.components[3]
                    && a.components[..3] != b.components[..3]
            })
        {
            return Err(Error::Unsupported(
                "premultiplied gradients with varying color and opacity",
            ));
        }
        for stop in g.stops.iter() {
            self.xml.start_element("stop");
            self.xml.write_attribute("offset", &stop.offset);
            self.color("stop-color", stop.color.to_alpha_color());
            self.xml.end_element();
        }
        self.end_definition();
        Ok(Paint::Server(id, 1.))
    }

    fn image(&mut self, brush: &ImageBrush, xf: Affine, bounds: Rect) -> Result<Paint, Error> {
        let Image::Raster(data) = &brush.image else {
            return Err(Error::Unsupported("unresolved external images"));
        };
        let s = brush.sampler;
        if !xf.inverse().is_finite() {
            return Err(Error::Unsupported("singular image transform"));
        }
        let local = xf.inverse().transform_rect_bbox(bounds);
        let tile = Tile::new(data, local, s.x_extend, s.y_extend)?;
        let key = (ImageDataKey::from(data), tile);
        let image = if let Some(&id) = self.images.get(&key) {
            id
        } else {
            let id = self.definition("image");
            self.xml.write_attribute("width", &tile.width);
            self.xml.write_attribute("height", &tile.height);
            self.xml.write_attribute("preserveAspectRatio", "none");
            self.xml.write_attribute(
                "xlink:href",
                &format_args!("data:image/png;base64,{}", png(data, tile)?),
            );
            self.end_definition();
            self.images.insert(key, id);
            id
        };
        let id = self.definition("pattern");
        self.xml.write_attribute("patternUnits", "userSpaceOnUse");
        self.xml.write_attribute("width", &tile.width);
        self.xml.write_attribute("height", &tile.height);
        self.transform(
            "patternTransform",
            xf * Affine::translate((-f64::from(tile.left), -f64::from(tile.top))),
        );
        self.xml.start_element("use");
        self.xml
            .write_attribute("xlink:href", &format_args!("#i{image}"));
        if s.quality == ImageQuality::Low {
            self.xml.write_attribute("image-rendering", "optimizeSpeed");
        }
        self.xml.end_element();
        self.end_definition();
        Ok(Paint::Server(id, s.alpha))
    }
}

// SVG patterns repeat. Extend edge pixels far enough to cover the shape
// in brush space, including a border for bilinear filtering at the seam.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) struct Tile {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
}

impl Tile {
    fn new(data: &ImageData, bounds: Rect, x: Extend, y: Extend) -> Result<Self, Error> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "rounded up before saturating conversion"
        )]
        fn axis(mode: Extend, min: f64, max: f64, size: u32) -> Result<(u32, u32), Error> {
            match mode {
                Extend::Repeat => Ok((0, size)),
                Extend::Reflect => Err(Error::Unsupported("reflected image sampling")),
                Extend::Pad => {
                    // Rust saturates out-of-range casts. Checked addition below rejects them.
                    let start = (1. - min).ceil() as u32;
                    let end = (1. + max - f64::from(size)).ceil() as u32;
                    let extent = size
                        .checked_add(start)
                        .and_then(|v| v.checked_add(end))
                        .ok_or(Error::Unsupported("oversized image padding"))?;
                    Ok((start, extent))
                }
            }
        }
        let (left, width) = axis(x, bounds.x0, bounds.x1, data.width)?;
        let (top, height) = axis(y, bounds.y0, bounds.y1, data.height)?;
        // A tiny transform could otherwise expand one texel into an
        // arbitrarily large PNG. Bound extra storage to 16 MiB per image.
        let extra =
            u64::from(width) * u64::from(height) - u64::from(data.width) * u64::from(data.height);
        if extra > 4 * 1024 * 1024 || ImageFormat::Rgba8.size_in_bytes(width, height).is_none() {
            return Err(Error::Unsupported("oversized image padding"));
        }
        Ok(Self {
            left,
            top,
            width,
            height,
        })
    }
}

fn png(data: &ImageData, tile: Tile) -> Result<String, Error> {
    let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        data.width,
        data.height,
        data.data.data(),
    )
    .expect("validated image dimensions");
    let mut pixels = image::RgbaImage::from_fn(tile.width, tile.height, |x, y| {
        *src.get_pixel(
            x.saturating_sub(tile.left).min(data.width - 1),
            y.saturating_sub(tile.top).min(data.height - 1),
        )
    })
    .into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        if data.format == ImageFormat::Bgra8 {
            pixel.swap(0, 2);
        }
        if data.alpha_type == ImageAlphaType::AlphaPremultiplied {
            let alpha = u16::from(pixel[3]);
            for c in &mut pixel[..3] {
                let straight = (u16::from(*c) * 255 + alpha / 2)
                    .checked_div(alpha)
                    .unwrap_or(0);
                *c = u8::try_from(straight).unwrap_or(255);
            }
        }
    }
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            &pixels,
            tile.width,
            tile.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(Error::Image)?;
    Ok(STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::peniko::Blob;

    #[test]
    fn padded_bgra_is_encoded_as_straight_rgba() {
        let data = ImageData {
            data: Blob::from(vec![0, 32, 64, 128, 0, 0, 0, 0]),
            width: 2,
            height: 1,
            format: ImageFormat::Bgra8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
        };
        let tile = Tile::new(
            &data,
            Rect::new(-2., 0., 4., 1.),
            Extend::Pad,
            Extend::Repeat,
        )
        .unwrap();
        let bytes = STANDARD.decode(png(&data, tile).unwrap()).unwrap();
        let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [128, 64, 0, 128]);
        assert_eq!(image.get_pixel(tile.width - 1, 0).0, [0; 4]);
        assert!(Tile::new(&data, Rect::new(0., 0., 1e30, 4.), Extend::Pad, Extend::Pad).is_err());
    }
}
