/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIColor`.

use super::ui_graphics::UIGraphicsGetCurrentContext;
use crate::frameworks::core_graphics::cg_color::{CGColorRef, CGColorRelease, CGColorRetain};
use crate::frameworks::core_graphics::cg_context::CGContextSetRGBFillColor;
use crate::frameworks::core_graphics::{cg_color, CGFloat};
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::frameworks::foundation::NSInteger;
use crate::mem::MutPtr;
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, ClassExports, HostObject, NSZonePtr, ObjC,
    SEL,
};
use crate::Environment;
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    standard_colors: HashMap<SEL, id>,
}

fn get_standard_color(
    env: &mut Environment,
    sel: SEL,
    r: CGFloat,
    g: CGFloat,
    b: CGFloat,
    a: CGFloat,
) -> id {
    if let Some(&existing) = env.framework_state.uikit.ui_color.standard_colors.get(&sel) {
        existing
    } else {
        let new: id = msg_class![env; _touchHLE_UIColor_Static alloc];
        let new: id = msg![env; new initWithRed:r green:g blue:b alpha:a];
        env.framework_state
            .uikit
            .ui_color
            .standard_colors
            .insert(sel, new);
        new
    }
}

struct UIColorHostObject {
    cg_color: CGColorRef,
}
impl HostObject for UIColorHostObject {}

/// Hue/saturation/value in 0..=1 to RGB (hue wraps).
fn hsv_to_rgb(h: CGFloat, s: CGFloat, v: CGFloat) -> (CGFloat, CGFloat, CGFloat) {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (r + m, g + m, b + m)
}

#[test]
fn test_hsv_to_rgb() {
    assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), (1.0, 0.0, 0.0));
    assert_eq!(hsv_to_rgb(1.0 / 3.0, 1.0, 1.0).1, 1.0);
    assert_eq!(hsv_to_rgb(0.5, 0.0, 0.5), (0.5, 0.5, 0.5));
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIColor: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(UIColorHostObject {
        cg_color: nil,
    });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)colorWithCGColor:(CGColorRef)cg_color {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithCGColor:cg_color];
    autorelease(env, new)
}

+ (id)colorWithRed:(CGFloat)r
             green:(CGFloat)g
              blue:(CGFloat)b
             alpha:(CGFloat)a {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithRed:r green:g blue:b alpha:a];
    autorelease(env, new)
}

// The compositor tiles the image; the average colour is what getRed: etc.
// report, and what's used where patterns aren't drawn (rounded corners).
+ (id)colorWithPatternImage:(id)image { // UIImage*
    let cg_image: crate::frameworks::core_graphics::cg_image::CGImageRef = msg![env; image CGImage];
    let (mut sum, mut n) = ([0f64; 4], 0f64);
    if cg_image != nil {
        let img = crate::frameworks::core_graphics::cg_image::borrow_image(&env.objc, cg_image);
        for px in img.pixels().chunks_exact(4) {
            for (acc, &c) in sum.iter_mut().zip(px) {
                *acc += c as f64 / 255.0;
            }
            n += 1.0;
        }
    }
    let a = if n > 0.0 { sum[3] / n } else { 0.0 };
    // Un-premultiply the averaged colour.
    let ch = |c: f64| if a > 0.0 { (c / n / a) as CGFloat } else { 0.0 };
    let average = (ch(sum[0]), ch(sum[1]), ch(sum[2]), a as CGFloat);
    if cg_image == nil {
        return msg![env; this colorWithRed:(average.0) green:(average.1) blue:(average.2) alpha:(average.3)];
    }
    let size: crate::frameworks::core_graphics::CGSize = msg![env; image size];
    let cg_color = cg_color::from_pattern(env, cg_image, (size.width, size.height), average);
    let new: id = msg![env; this colorWithCGColor:cg_color];
    CGColorRelease(env, cg_color);
    new
}

+ (id)colorWithWhite:(CGFloat)w alpha:(CGFloat)a {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithWhite:w alpha:a];
    autorelease(env, new)
}

+ (id)colorWithHue:(CGFloat)h saturation:(CGFloat)s brightness:(CGFloat)v alpha:(CGFloat)a {
    let (r, g, b) = hsv_to_rgb(h, s, v);
    msg![env; this colorWithRed:r green:g blue:b alpha:a]
}
+ (id)clearColor    { get_standard_color(env, _cmd, 0.0, 0.0, 0.0, 0.0) }
+ (id)blackColor    { get_standard_color(env, _cmd, 0.0, 0.0, 0.0, 1.0) }
+ (id)whiteColor    { get_standard_color(env, _cmd, 1.0, 1.0, 1.0, 1.0) }
+ (id)darkGrayColor {
    get_standard_color(env, _cmd, 1.0/3.0, 1.0/3.0, 1.0/3.0, 1.0)
}
+ (id)grayColor {
    get_standard_color(env, _cmd, 1.0/2.0, 1.0/2.0, 1.0/2.0, 1.0)
}
+ (id)lightGrayColor {
    get_standard_color(env, _cmd, 2.0/3.0, 2.0/3.0, 2.0/3.0, 1.0)
}
+ (id)blueColor     { get_standard_color(env, _cmd, 0.0, 0.0, 1.0, 1.0) }
+ (id)brownColor    { get_standard_color(env, _cmd, 0.6, 0.4, 0.2, 1.0) }
+ (id)cyanColor     { get_standard_color(env, _cmd, 0.0, 1.0, 1.0, 1.0) }
+ (id)greenColor    { get_standard_color(env, _cmd, 0.0, 1.0, 0.0, 1.0) }
+ (id)magentaColor  { get_standard_color(env, _cmd, 1.0, 0.0, 1.0, 1.0) }
+ (id)orangeColor   { get_standard_color(env, _cmd, 1.0, 0.5, 0.0, 1.0) }
+ (id)purpleColor   { get_standard_color(env, _cmd, 0.5, 0.0, 1.5, 1.0) }
+ (id)redColor      { get_standard_color(env, _cmd, 1.0, 0.0, 0.0, 1.0) }
+ (id)yellowColor   { get_standard_color(env, _cmd, 1.0, 1.0, 0.0, 1.0) }

// TODO: more initializers, set methods, more accessors

// Immutable, so a copy is the same object.
- (id)copyWithZone:(NSZonePtr)_zone {
    crate::objc::retain(env, this)
}

- (id)initWithCGColor:(CGColorRef)cg_color {
    CGColorRetain(env, cg_color);
    env.objc.borrow_mut::<UIColorHostObject>(this).cg_color = cg_color;
    this
}

- (id)initWithWhite:(CGFloat)w alpha:(CGFloat)a {
    let w = w.clamp(0.0, 1.0);
    let a = a.clamp(0.0, 1.0);

    env.objc.borrow_mut::<UIColorHostObject>(this).cg_color = cg_color::from_rgba(env, (w, w, w, a));

    this
}

- (id)initWithRed:(CGFloat)r
            green:(CGFloat)g
             blue:(CGFloat)b
            alpha:(CGFloat)a {
    env.objc.borrow_mut::<UIColorHostObject>(this).cg_color = cg_color::from_rgba(env, (r, g, b, a));
    this
}

// NSCoding implementation
- (id)initWithCoder:(id)coder {
    let key_ns_string = get_static_str(env, "UIAlpha");
    let a: CGFloat = msg![env; coder decodeFloatForKey:key_ns_string];

    let key_ns_string = get_static_str(env, "UIColorComponentCount");
    let count: NSInteger = msg![env; coder decodeIntegerForKey:key_ns_string];

    match count {
        4 => {
            let key_ns_string = get_static_str(env, "UIRed");

            // Both RGBA and HSBA colors have 4 components.
            // We assume presence of the red component as the indication of RGBA
            // TODO: support HSBA decoding too
            assert!(msg![env; coder containsValueForKey:key_ns_string]);

            let r: CGFloat = msg![env; coder decodeFloatForKey:key_ns_string];

            let key_ns_string = get_static_str(env, "UIGreen");
            let g: CGFloat = msg![env; coder decodeFloatForKey:key_ns_string];

            let key_ns_string = get_static_str(env, "UIBlue");
            let b: CGFloat = msg![env; coder decodeFloatForKey:key_ns_string];

            log_dbg!(
                "[(UIColor*){:?} initWithCoder:{:?}] => count {}, r {}, g {}, b {}, a {}",
                this, coder, count, r, g, b, a
            );

            msg![env; this initWithRed:r green:g blue:b alpha:a]
        }
        2 => {
            let key_ns_string = get_static_str(env, "UIWhite");
            let w: CGFloat = msg![env; coder decodeFloatForKey:key_ns_string];

            log_dbg!(
                "[(UIColor*){:?} initWithCoder:{:?}] => count {}, w {}, a {}",
                this, coder, count, w, a
            );

            msg![env; this initWithWhite:w alpha:a]
        }
        _ => {
            let key_ns_string = get_static_str(env, "UIPatternImage");
            let image: id = msg![env; coder decodeObjectForKey:key_ns_string];
            if image != nil {
                let class: id = msg![env; this class];
                let pattern: id = msg![env; class colorWithPatternImage:image];
                let cg_color = env.objc.borrow::<UIColorHostObject>(pattern).cg_color;
                CGColorRetain(env, cg_color);
                env.objc.borrow_mut::<UIColorHostObject>(this).cg_color = cg_color;
                return this;
            }
            // ponytail: system/catalog colours aren't decoded; clear is the
            // least visible wrong answer. Decode UISystemColorName if needed.
            log!("TODO: [(UIColor*){:?} initWithCoder:] with {} components, using clear", this, count);
            msg![env; this initWithRed:(0.0 as CGFloat) green:(0.0 as CGFloat) blue:(0.0 as CGFloat) alpha:(0.0 as CGFloat)]
        }
    }
}

- (bool)getRed:(MutPtr<CGFloat>)r
         green:(MutPtr<CGFloat>)g
          blue:(MutPtr<CGFloat>)b
         alpha:(MutPtr<CGFloat>)a {
    let color = env.objc.borrow::<UIColorHostObject>(this).cg_color;
    let (r_, g_, b_, a_) = cg_color::to_rgba(&env.objc, color);
    env.mem.write(r, r_);
    env.mem.write(g, g_);
    env.mem.write(b, b_);
    env.mem.write(a, a_);
    true
}

- (())set {
    msg![env; this setFill]
    // TODO: set stroke color as well
}

- (())setFill {
    let context = UIGraphicsGetCurrentContext(env);
    assert_ne!(context, nil);
    let (r, g, b, a) = get_rgba(&env.objc, this);
    CGContextSetRGBFillColor(env, context, r, g, b, a);
}

- (CGColorRef)CGColor {
    env.objc.borrow::<UIColorHostObject>(this).cg_color
}

- (())dealloc {
    let color = env.objc.borrow_mut::<UIColorHostObject>(this).cg_color;
    CGColorRelease(env, color);

    crate::objc::dispose(env, this)
}

- (id)colorWithAlphaComponent:(CGFloat)a {
    let a = a.clamp(0.0, 1.0);
    let (r, g, b, _) = get_rgba(&env.objc, this);
    msg_class![env; UIColor colorWithRed:r green:g blue:b alpha:a]
}

@end

// Undocumented classes used in NIBs
@implementation UICGColor: UIColor
@end
@implementation UIDeviceRGBColor: UIColor
@end

// Special subclass for standard colors with a static lifetime.
// See `get_standard_color`.
@implementation _touchHLE_UIColor_Static: UIColor

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(UIColorHostObject {
        cg_color: nil,
    });
    env.objc.alloc_static_object(this, host_object, &mut env.mem)
}

- (id) retain { this }
- (()) release {}
- (id) autorelease { this }

@end

};

/// Shortcut for use in Core Animation's compositor: get the RGBA triple for a
/// `UIColor*`.
pub fn get_rgba(objc: &ObjC, ui_color: id) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
    let color = objc.borrow::<UIColorHostObject>(ui_color).cg_color;
    cg_color::to_rgba(objc, color)
}
