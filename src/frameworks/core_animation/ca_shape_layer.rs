/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `CAShapeLayer`: fills its path (a `UIBezierPath`, see ui_bezier_path.rs)
//! in software and shows the result through the layer's presented pixels.
//!
//! ponytail: fill only (no stroke, no anti-aliasing), re-rasterized when the
//! path/fill change; path animations jump to the final value.

use super::ca_layer::CALayerHostObject;
use crate::frameworks::core_graphics::cg_color::{CGColorHostObject, CGColorRef};
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string::to_rust_string;
use crate::frameworks::uikit::ui_bezier_path::{polygons, Polygon};
use crate::objc::{id, msg_super, nil, objc_classes, release, retain, ClassExports};
use crate::Environment;
use std::cell::RefCell;
use std::collections::HashMap;

struct Shape {
    path: id,
    fill: Option<CGColorHostObject>,
    fill_color: CGColorRef,
    even_odd: bool,
}

thread_local! {
    static SHAPES: RefCell<HashMap<id, Shape>> = RefCell::new(HashMap::new());
}

const BLACK: CGColorHostObject = CGColorHostObject {
    color_space_name: "kCGColorSpaceGenericRGB",
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
    pattern: None,
};

fn with_shape<R>(layer: id, f: impl FnOnce(&mut Shape) -> R) -> R {
    SHAPES.with(|s| {
        let mut s = s.borrow_mut();
        let shape = s.entry(layer).or_insert(Shape {
            path: nil,
            fill: Some(BLACK),
            fill_color: nil,
            even_odd: false,
        });
        f(shape)
    })
}

/// Pixels per point. ponytail: fixed 2x, matches retina output.
const SCALE: f32 = 2.0;

/// Fill polygons into premultiplied RGBA, rows bottom-to-top. Returns the
/// pixels, their size and the covered rect in path coordinates.
pub fn rasterize(
    polys: &[Polygon],
    even_odd: bool,
    color: [f32; 4],
) -> Option<(Vec<u8>, u32, u32, CGRect)> {
    let pts = polys.iter().flatten();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let w = ((x1 - x0) * SCALE).ceil().clamp(1.0, 4096.0) as u32;
    let h = ((y1 - y0) * SCALE).ceil().clamp(1.0, 4096.0) as u32;
    let [r, g, b, a] = color;
    let px = [r * a, g * a, b * a, a].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..h {
        let y = y0 + (row as f32 + 0.5) / SCALE;
        crossings.clear();
        for poly in polys.iter().filter(|p| p.len() >= 3) {
            for (i, &(ax, ay)) in poly.iter().enumerate() {
                let (bx, by) = poly[(i + 1) % poly.len()];
                if (ay <= y) != (by <= y) {
                    let x = ax + (y - ay) * (bx - ax) / (by - ay);
                    crossings.push((x, if by > ay { 1 } else { -1 }));
                }
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        // Bottom-to-top rows: path y grows downwards.
        let out_row = (h - 1 - row) as usize;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            let inside = if even_odd {
                winding % 2 != 0
            } else {
                winding != 0
            };
            if !inside {
                continue;
            }
            let from = (((pair[0].0 - x0) * SCALE - 0.5).ceil().max(0.0) as u32).min(w);
            let to = (((pair[1].0 - x0) * SCALE - 0.5).ceil().max(0.0) as u32).min(w);
            for col in from..to {
                let i = (out_row * w as usize + col as usize) * 4;
                pixels[i..i + 4].copy_from_slice(&px);
            }
        }
    }
    let rect = CGRect {
        origin: CGPoint { x: x0, y: y0 },
        size: CGSize {
            width: w as f32 / SCALE,
            height: h as f32 / SCALE,
        },
    };
    Some((pixels, w, h, rect))
}

fn redraw(env: &mut Environment, layer: id) {
    let (path, fill, even_odd) = with_shape(layer, |s| (s.path, s.fill, s.even_odd));
    let result = match (path, fill) {
        (p, Some(c)) if p != nil => rasterize(&polygons(env, p), even_odd, [c.r, c.g, c.b, c.a]),
        _ => None,
    };
    let host = env.objc.borrow_mut::<CALayerHostObject>(layer);
    match result {
        Some((pixels, w, h, rect)) => {
            host.presented_pixels = Some((pixels, w, h));
            host.presented_rect = Some(rect);
        }
        None => {
            host.presented_pixels = None;
            host.presented_rect = None;
        }
    }
    host.gles_texture_is_up_to_date = false;
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation CAShapeLayer: CALayer
- (())dealloc {
    if let Some(shape) = SHAPES.with(|s| s.borrow_mut().remove(&this)) {
        release(env, shape.path);
        release(env, shape.fill_color);
    }
    msg_super![env; this dealloc]
}
- (())setPath:(id)path {
    retain(env, path);
    let old = with_shape(this, |s| std::mem::replace(&mut s.path, path));
    release(env, old);
    redraw(env, this);
}
- (id)path {
    with_shape(this, |s| s.path)
}
- (())setFillColor:(CGColorRef)color {
    retain(env, color);
    let fill = (color != nil).then(|| *env.objc.borrow::<CGColorHostObject>(color));
    let old = with_shape(this, |s| {
        s.fill = fill;
        std::mem::replace(&mut s.fill_color, color)
    });
    release(env, old);
    redraw(env, this);
}
- (CGColorRef)fillColor {
    with_shape(this, |s| s.fill_color)
}
- (())setFillRule:(id)rule {
    let even_odd = rule != nil && to_rust_string(env, rule) == "even-odd";
    with_shape(this, |s| s.even_odd = even_odd);
    redraw(env, this);
}
- (())setStrokeColor:(CGColorRef)_color {}
- (CGColorRef)strokeColor {
    nil
}
- (())setLineWidth:(CGFloat)_width {}
- (CGFloat)lineWidth {
    1.0
}
- (())setLineCap:(id)_cap {}
- (())setLineJoin:(id)_join {}
- (())setLineDashPattern:(id)_pattern {}
- (())setLineDashPhase:(CGFloat)_phase {}
- (())setMiterLimit:(CGFloat)_limit {}
- (())setStrokeStart:(CGFloat)_v {}
- (())setStrokeEnd:(CGFloat)_v {}
- (CGFloat)strokeStart {
    0.0
}
- (CGFloat)strokeEnd {
    1.0
}
@end

};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_even_odd_cutout() {
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let inner = vec![(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)];
        let polys = [outer, inner];
        let alpha_at = |pixels: &[u8], w: u32, h: u32, x: f32, y: f32| {
            let (col, row) = ((x * SCALE) as u32, h - 1 - (y * SCALE) as u32);
            pixels[((row * w + col) * 4 + 3) as usize]
        };
        let (px, w, h, rect) = rasterize(&polys, true, [0.0, 0.0, 0.0, 0.5]).unwrap();
        assert_eq!((w, h), (20, 20));
        let width = { rect.size.width };
        assert_eq!(width, 10.0);
        assert_eq!(alpha_at(&px, w, h, 1.0, 1.0), 128); // filled ring
        assert_eq!(alpha_at(&px, w, h, 5.0, 5.0), 0); // even-odd hole
        let (px, w, h, _) = rasterize(&polys, false, [0.0, 0.0, 0.0, 1.0]).unwrap();
        assert_eq!(alpha_at(&px, w, h, 5.0, 5.0), 255); // nonzero: same winding fills
    }
}
