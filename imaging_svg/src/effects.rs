// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{Error, Exporter};
use imaging::{Filter, filter::EdgeMode, kurbo::Affine};

impl Exporter<'_> {
    pub(super) fn filter(&mut self, chain: &[Filter], xf: Affine) -> Result<usize, Error> {
        if !xf.inverse().is_finite() {
            return Err(Error::Unsupported("singular filter transform"));
        }
        let id = self.definition("filter");
        self.xml.write_attribute("filterUnits", "userSpaceOnUse");
        self.rect(xf.inverse().transform_rect_bbox(self.viewport));
        self.xml
            .write_attribute("color-interpolation-filters", "sRGB");
        // SVG uses the preceding primitive's result as the implicit input.
        for effect in chain {
            match *effect {
                Filter::Flood { color } => {
                    self.xml.start_element("feFlood");
                    self.color("flood-color", color);
                }
                Filter::Offset { dx, dy } => {
                    self.xml.start_element("feOffset");
                    self.xml.write_attribute("dx", &dx);
                    self.xml.write_attribute("dy", &dy);
                }
                Filter::DropShadow {
                    dx,
                    dy,
                    std_deviation_x: x,
                    std_deviation_y: y,
                    color,
                } => {
                    self.xml.start_element("feDropShadow");
                    self.xml.write_attribute("dx", &dx);
                    self.xml.write_attribute("dy", &dy);
                    self.xml
                        .write_attribute("stdDeviation", &format_args!("{x} {y}"));
                    self.color("flood-color", color);
                }
                Filter::Blur {
                    std_deviation_x: x,
                    std_deviation_y: y,
                    edge_mode,
                } => {
                    self.xml.start_element("feGaussianBlur");
                    self.xml
                        .write_attribute("stdDeviation", &format_args!("{x} {y}"));
                    self.xml.write_attribute(
                        "edgeMode",
                        match edge_mode {
                            EdgeMode::None => "none",
                            EdgeMode::Wrap => "wrap",
                            EdgeMode::Mirror => {
                                return Err(Error::Unsupported("mirrored blur edges"));
                            }
                            EdgeMode::Duplicate => "duplicate",
                        },
                    );
                }
                Filter::ColorMatrix { coefficients } => {
                    self.xml.start_element("feColorMatrix");
                    self.xml.write_attribute("type", "matrix");
                    self.xml
                        .write_attribute("values", &coefficients.map(|v| v.to_string()).join(" "));
                }
            }
            self.xml.end_element();
        }
        self.end_definition();
        Ok(id)
    }
}
