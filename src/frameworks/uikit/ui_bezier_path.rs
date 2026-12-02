/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIBezierPath`.
//!
//! Paths are stored as flattened polygons (curves/arcs become line segments)
//! so CAShapeLayer can fill them. `-CGPath` returns the path object itself.
//! ponytail: no CGPath* C API, no stroking, and fill/stroke/addClip into a
//! CGContext do nothing; add them if a game draws paths that way.

use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::objc::{autorelease, id, msg, nil, objc_classes, ClassExports, HostObject, NSZonePtr};
use crate::Environment;
use std::f32::consts::PI;

pub type Polygon = Vec<(f32, f32)>;

#[derive(Default)]
struct UIBezierPathHostObject {
    /// Closed or open subpaths; filling treats all of them as closed.
    subpaths: Vec<Polygon>,
}
impl HostObject for UIBezierPathHostObject {}

/// Flattened subpaths of a `UIBezierPath` (as returned by its `CGPath`).
pub fn polygons(env: &Environment, path: id) -> Vec<Polygon> {
    env.objc
        .borrow::<UIBezierPathHostObject>(path)
        .subpaths
        .clone()
}

fn subpaths(env: &mut Environment, path: id) -> &mut Vec<Polygon> {
    &mut env.objc.borrow_mut::<UIBezierPathHostObject>(path).subpaths
}

fn last_point(env: &mut Environment, path: id) -> (f32, f32) {
    subpaths(env, path)
        .last()
        .and_then(|s| s.last().copied())
        .unwrap_or((0.0, 0.0))
}

/// Append points to the current subpath (starting one if there is none).
fn extend(env: &mut Environment, path: id, points: Polygon) {
    let subs = subpaths(env, path);
    if subs.is_empty() {
        subs.push(Vec::new());
    }
    subs.last_mut().unwrap().extend(points);
}

/// UIKit's "clockwise" is in its y-down space, i.e. increasing angle.
fn arc_points(c: CGPoint, r: f32, start: f32, end: f32, clockwise: bool) -> Polygon {
    let tau = 2.0 * PI;
    let mut sweep = end - start;
    if clockwise && sweep < 0.0 {
        sweep = sweep.rem_euclid(tau);
    } else if !clockwise && sweep > 0.0 {
        sweep = sweep.rem_euclid(tau) - tau;
    }
    let n = ((sweep.abs() / (PI / 16.0)).ceil() as usize).max(1);
    (0..=n)
        .map(|i| {
            let a = start + sweep * i as f32 / n as f32;
            (c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

/// radii: top-left, top-right, bottom-right, bottom-left
fn rounded_rect(rect: CGRect, radii: [f32; 4]) -> Polygon {
    let (x0, y0) = (rect.origin.x, rect.origin.y);
    let (x1, y1) = (x0 + rect.size.width, y0 + rect.size.height);
    let max_r = (rect.size.width.min(rect.size.height) / 2.0).max(0.0);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max_r));
    let corner = |x: f32, y: f32, r: f32, start: f32| {
        if r == 0.0 {
            vec![(x, y)]
        } else {
            arc_points(CGPoint { x, y }, r, start, start + PI / 2.0, true)
        }
    };
    let mut p = corner(x0 + tl, y0 + tl, tl, PI);
    p.extend(corner(x1 - tr, y0 + tr, tr, 1.5 * PI));
    p.extend(corner(x1 - br, y1 - br, br, 0.0));
    p.extend(corner(x0 + bl, y1 - bl, bl, 0.5 * PI));
    p
}

fn new_path(env: &mut Environment, class: id, subpaths: Vec<Polygon>) -> id {
    let new: id = msg![env; class alloc];
    let new: id = msg![env; new init];
    env.objc.borrow_mut::<UIBezierPathHostObject>(new).subpaths = subpaths;
    autorelease(env, new)
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIBezierPath: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    env.objc.alloc_object(this, Box::<UIBezierPathHostObject>::default(), &mut env.mem)
}
+ (id)bezierPath {
    new_path(env, this, vec![])
}
+ (id)bezierPathWithRect:(CGRect)rect {
    new_path(env, this, vec![rounded_rect(rect, [0.0; 4])])
}
+ (id)bezierPathWithOvalInRect:(CGRect)rect {
    let (rx, ry) = (rect.size.width / 2.0, rect.size.height / 2.0);
    let (cx, cy) = (rect.origin.x + rx, rect.origin.y + ry);
    let oval = arc_points(CGPoint { x: 0.0, y: 0.0 }, 1.0, 0.0, 2.0 * PI, true)
        .into_iter()
        .map(|(x, y)| (cx + x * rx, cy + y * ry))
        .collect();
    new_path(env, this, vec![oval])
}
+ (id)bezierPathWithRoundedRect:(CGRect)rect cornerRadius:(CGFloat)r {
    new_path(env, this, vec![rounded_rect(rect, [r; 4])])
}
+ (id)bezierPathWithRoundedRect:(CGRect)rect
              byRoundingCorners:(u32)corners
                    cornerRadii:(CGSize)radii {
    // UIRectCorner bits: TL=1, TR=2, BL=4, BR=8
    let r = |bit: u32| if corners & bit != 0 { radii.width } else { 0.0 };
    new_path(env, this, vec![rounded_rect(rect, [r(1), r(2), r(8), r(4)])])
}
+ (id)bezierPathWithArcCenter:(CGPoint)center
                       radius:(CGFloat)radius
                   startAngle:(CGFloat)start
                     endAngle:(CGFloat)end
                    clockwise:(bool)cw {
    new_path(env, this, vec![arc_points(center, radius, start, end, cw)])
}

- (())moveToPoint:(CGPoint)p {
    subpaths(env, this).push(vec![(p.x, p.y)]);
}
- (())addLineToPoint:(CGPoint)p {
    extend(env, this, vec![(p.x, p.y)]);
}
- (())addCurveToPoint:(CGPoint)p controlPoint1:(CGPoint)c1 controlPoint2:(CGPoint)c2 {
    let (x0, y0) = last_point(env, this);
    let pts = (1..=16).map(|i| {
        let t = i as f32 / 16.0;
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        (a * x0 + b * c1.x + c * c2.x + d * p.x, a * y0 + b * c1.y + c * c2.y + d * p.y)
    });
    extend(env, this, pts.collect());
}
- (())addQuadCurveToPoint:(CGPoint)p controlPoint:(CGPoint)c {
    let (x0, y0) = last_point(env, this);
    let pts = (1..=16).map(|i| {
        let t = i as f32 / 16.0;
        let u = 1.0 - t;
        (u * u * x0 + 2.0 * u * t * c.x + t * t * p.x, u * u * y0 + 2.0 * u * t * c.y + t * t * p.y)
    });
    extend(env, this, pts.collect());
}
- (())addArcWithCenter:(CGPoint)center
                radius:(CGFloat)radius
            startAngle:(CGFloat)start
              endAngle:(CGFloat)end
             clockwise:(bool)cw {
    extend(env, this, arc_points(center, radius, start, end, cw));
}
- (())closePath {}
- (())removeAllPoints {
    subpaths(env, this).clear();
}
- (())appendPath:(id)other {
    if other != nil {
        let more = polygons(env, other);
        subpaths(env, this).extend(more);
    }
}
- (bool)isEmpty {
    subpaths(env, this).iter().all(|s| s.len() < 2)
}
- (())setUsesEvenOddFillRule:(bool)_v {}
- (())setLineWidth:(CGFloat)_w {}
- (())fill {}
- (())stroke {}
- (())addClip {}
- (id)CGPath {
    // ponytail: the path object doubles as its CGPathRef (see module docs).
    this
}

@end

};
