/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UILabel`.

use crate::frameworks::core_graphics::cg_context::CGContextSetRGBFillColor;
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::frameworks::foundation::NSInteger;
use crate::frameworks::uikit::ui_color;
use crate::frameworks::uikit::ui_font::{
    UILineBreakMode, UILineBreakModeTailTruncation, UITextAlignment, UITextAlignmentCenter,
    UITextAlignmentLeft, UITextAlignmentRight,
};
use crate::frameworks::uikit::ui_graphics::UIGraphicsGetCurrentContext;
use crate::objc::{
    autorelease, id, impl_HostObject_with_superclass, msg, msg_class, msg_super, nil, objc_classes,
    release, retain, todo_objc_setter, ClassExports, NSZonePtr,
};
use crate::Environment;

type UIBaselineAdjustment = NSInteger;

pub struct UILabelHostObject {
    superclass: super::UIViewHostObject,
    /// `NSString*`
    text: id,
    /// `UIFont*`
    font: id,
    /// `UIColor*`
    text_color: id,
    text_alignment: UITextAlignment,
    line_break_mode: UILineBreakMode,
    number_of_lines: NSInteger,
    adjusts_font_size: bool,
    minimum_font_size: CGFloat,
}
impl_HostObject_with_superclass!(UILabelHostObject);

/// Fit single-line text into `width` like UIKit: shrink the font (if
/// adjustsFontSizeToFitWidth) down to `min_size`, then tail-truncate with
/// an ellipsis (or just cut, for clip/wrap modes). Returns (text, font).
fn fit_single_line(
    env: &mut Environment,
    text: id,
    font: id,
    width: CGFloat,
    adjusts: bool,
    min_size: CGFloat,
    mode: UILineBreakMode,
) -> (id, id) {
    fn measure(env: &mut Environment, t: id, f: id) -> CGFloat {
        let size: CGSize = msg![env; t sizeWithFont:f];
        size.width
    }
    let full = measure(env, text, font);
    if full <= width || width <= 0.0 {
        return (text, font);
    }
    let mut font = font;
    if adjusts {
        let size: CGFloat = msg![env; font pointSize];
        // iOS treats minimumFontSize 0 as "no limit"; keep text legible.
        let floor = if min_size > 0.0 {
            min_size
        } else {
            (size * 0.5).max(6.0)
        };
        let target = (size * width / full).max(floor).floor();
        font = msg![env; font fontWithSize:target];
        if measure(env, text, font) <= width {
            return (text, font);
        }
    }
    let chars: Vec<char> = to_rust_string(env, text).chars().collect();
    let ellipsis = if matches!(mode, 3..=5) { "…" } else { "" };
    let make = |n: usize| chars[..n].iter().collect::<String>().trim_end().to_string() + ellipsis;
    // Binary search the longest prefix that fits with the ellipsis.
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = from_rust_string(env, make(mid));
        let w = measure(env, cand, font);
        release(env, cand);
        if w <= width {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    let fitted = from_rust_string(env, make(lo));
    (autorelease(env, fitted), font)
}
impl Default for UILabelHostObject {
    fn default() -> Self {
        UILabelHostObject {
            superclass: Default::default(),
            text: nil,
            font: nil,
            text_color: nil,
            text_alignment: UITextAlignmentLeft,
            line_break_mode: UILineBreakModeTailTruncation,
            number_of_lines: 1,
            adjusts_font_size: false,
            minimum_font_size: 0.0,
        }
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UILabel: UIView

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UILabelHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)initWithCoder:(id)coder {
    let this: id = msg_super![env; this initWithCoder:coder];

    let key = get_static_str(env, "UIFont");
    let font: id = msg![env; coder decodeObjectForKey:key];
    () = msg![env; this setFont:font];

    let key = get_static_str(env, "UITextAlignment");
    let alignment: NSInteger = msg![env; coder decodeIntegerForKey:key];
    env.objc.borrow_mut::<UILabelHostObject>(this).text_alignment = alignment as _;

    let key = get_static_str(env, "UINumberOfLines");
    let has_lines: bool = msg![env; coder containsValueForKey:key];
    if has_lines {
        let lines: NSInteger = msg![env; coder decodeIntegerForKey:key];
        env.objc.borrow_mut::<UILabelHostObject>(this).number_of_lines = lines;
    }

    let key = get_static_str(env, "UILineBreakMode");
    let has_mode: bool = msg![env; coder containsValueForKey:key];
    if has_mode {
        let mode: NSInteger = msg![env; coder decodeIntegerForKey:key];
        env.objc.borrow_mut::<UILabelHostObject>(this).line_break_mode = mode as _;
    }

    let key = get_static_str(env, "UIAdjustsFontSizeToFit");
    let adjusts: bool = msg![env; coder decodeBoolForKey:key];
    let key = get_static_str(env, "UIMinimumFontSize");
    let min_size: CGFloat = msg![env; coder decodeFloatForKey:key];
    let host = env.objc.borrow_mut::<UILabelHostObject>(this);
    host.adjusts_font_size = adjusts;
    host.minimum_font_size = min_size;

    let key_ns_string = get_static_str(env, "UIText");
    let text: id = msg![env; coder decodeObjectForKey:key_ns_string];
    () = msg![env; this setText:text];

    let key_ns_string = get_static_str(env, "UITextColor");
    let text_color: id = msg![env; coder decodeObjectForKey:key_ns_string];
    () = msg![env; this setTextColor:text_color];

    let key_ns_string = get_static_str(env, "UIBackgroundColor");
    let bg_color: id = msg![env; coder decodeObjectForKey:key_ns_string];
    let bg_color = if bg_color == nil {
        // Setting nil to the background color will fall back
        // to a white color, but testing with BoD screens,
        // it seems to use the transparent one
        msg_class![env; UIColor clearColor]
    } else {
        bg_color
    };
    () = msg![env; this setBackgroundColor:bg_color];

    // Built-in views don't have user-controlled opaqueness.
    () = msg_super![env; this setOpaque:false];
    this
}

- (id)initWithFrame:(CGRect)frame {
    let this: id = msg_super![env; this initWithFrame:frame];
    // These aren't redundant, the setters fetch the real defaults.
    () = msg![env; this setFont:nil];
    () = msg![env; this setTextColor:nil];
    () = msg![env; this setBackgroundColor:nil];
    // Built-in views don't have user-controlled opaqueness.
    () = msg_super![env; this setOpaque:false];
    this
}

- (())dealloc {
    let &UILabelHostObject {
        superclass: _,
        text,
        font,
        text_color,
        text_alignment: _,
        line_break_mode: _,
        number_of_lines: _,
        adjusts_font_size: _,
        minimum_font_size: _,
    } = env.objc.borrow(this);
    release(env, text);
    release(env, font);
    release(env, text_color);
    msg_super![env; this dealloc]
}

// TODO: initWithCoder:

- (id)text {
    env.objc.borrow::<UILabelHostObject>(this).text
}
- (())setText:(id)new_text { // NSString*
    let new_text: id = msg![env; new_text copy];
    let old_text = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).text,
        new_text
    );
    release(env, old_text);

    () = msg![env; this setNeedsDisplay];
}

- (id)font {
    env.objc.borrow::<UILabelHostObject>(this).font
}
- (())setFont:(id)new_font { // UIFont*
    let new_font: id = if new_font == nil {
        // reset to default
        let size: CGFloat = 17.0;
        msg_class![env; UIFont systemFontOfSize:size]
    } else {
        new_font
    };

    let old_font = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).font,
        new_font
    );
    retain(env, new_font);
    release(env, old_font);

    () = msg![env; this setNeedsDisplay];
}

- (bool)adjustsFontSizeToFitWidth {
    env.objc.borrow::<UILabelHostObject>(this).adjusts_font_size
}
- (())setAdjustsFontSizeToFitWidth:(bool)adjusts {
    env.objc.borrow_mut::<UILabelHostObject>(this).adjusts_font_size = adjusts;
    () = msg![env; this setNeedsDisplay];
}
- (())setMinimumFontSize:(CGFloat)size {
    env.objc.borrow_mut::<UILabelHostObject>(this).minimum_font_size = size;
}
- (CGFloat)minimumFontSize {
    env.objc.borrow::<UILabelHostObject>(this).minimum_font_size
}
// iOS 6; ponytail: letter spacing is never tightened, only font size.
- (())setAdjustsLetterSpacingToFitWidth:(bool)_adjusts {}
- (bool)adjustsLetterSpacingToFitWidth { false }
- (CGFloat)minimumScaleFactor { 0.0 }
- (())setMinimumScaleFactor:(CGFloat)factor {
    if factor > 0.0 {
        let font = env.objc.borrow::<UILabelHostObject>(this).font;
        let size: CGFloat = if font == nil { 17.0 } else { msg![env; font pointSize] };
        env.objc.borrow_mut::<UILabelHostObject>(this).minimum_font_size = size * factor;
    }
}

- (id)textColor {
    env.objc.borrow::<UILabelHostObject>(this).text_color
}
- (())setTextColor:(id)new_text_color { // UIFont*
    let new_text_color: id = if new_text_color == nil {
        msg_class![env; UIColor blackColor]
    } else {
        new_text_color
    };

    let old_text_color = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).text_color,
        new_text_color
    );
    retain(env, new_text_color);
    release(env, old_text_color);

    () = msg![env; this setNeedsDisplay];
}

- (())setBackgroundColor:(id)color { // UIColor*
    // This overrides the standard setBackgroundColor: accessor on UIView.
    // UILabel seems to default to white, and setting the background color to
    // nil also just gives white, rather than the normal transparency. I don't
    // know how or why it does that, but overriding this setter seems like a
    // reasonable way to match that behavior.
    let color: id = if color == nil {
        msg_class![env; UIColor whiteColor]
    } else {
        color
    };
    msg_super![env; this setBackgroundColor:color]
}

- (())setShadowColor:(id)color { // UIColor*
    todo_objc_setter!(this, color);
}
- (())setShadowOffset:(CGSize)value {
    todo_objc_setter!(this, value);
}

- (())setOpaque:(bool)_opaque {
    // Built-in views don't have user-controlled opaqueness.
}

- (UITextAlignment)textAlignment {
    env.objc.borrow::<UILabelHostObject>(this).text_alignment
}
- (())setTextAlignment:(UITextAlignment)text_alignment { // UIFont*
    env.objc.borrow_mut::<UILabelHostObject>(this).text_alignment = text_alignment;
    () = msg![env; this setNeedsDisplay];
}

- (UILineBreakMode)lineBreakMode {
    env.objc.borrow::<UILabelHostObject>(this).line_break_mode
}
- (())setLineBreakMode:(UILineBreakMode)line_break_mode { // UIFont*
    env.objc.borrow_mut::<UILabelHostObject>(this).line_break_mode = line_break_mode;
    () = msg![env; this setNeedsDisplay];
}

- (NSInteger)numberOfLines {
    env.objc.borrow::<UILabelHostObject>(this).number_of_lines
}
- (())setNumberOfLines:(NSInteger)number {
    env.objc.borrow_mut::<UILabelHostObject>(this).number_of_lines = number;
    if number != 0 && number != 1 {
        log!("TODO: UILabel numberOfLines > 1 (label {:?})", this);
    }
    () = msg![env; this setNeedsDisplay];
}

- (())setBaselineAdjustment:(UIBaselineAdjustment)value {
    todo_objc_setter!(this, value);
}

- (())drawRect:(CGRect)_rect {
    let bounds: CGRect = msg![env; this bounds];
    let context = UIGraphicsGetCurrentContext(env);

    let &mut UILabelHostObject {
        superclass: _,
        text,
        font,
        text_color,
        text_alignment,
        line_break_mode,
        number_of_lines,
        adjusts_font_size,
        minimum_font_size,
    } = env.objc.borrow_mut(this);

    let (r, g, b, a) = ui_color::get_rgba(&env.objc, text_color);
    CGContextSetRGBFillColor(env, context, r, g, b, a);

    // TODO: handle line counts other than 0 and 1 properly. 0 = unlimited
    // (note the log message in setNumberOfLines:)
    let single_line = number_of_lines == 1;
    let (text, font) = if single_line && text != nil {
        fit_single_line(env, text, font, bounds.size.width, adjusts_font_size, minimum_font_size, line_break_mode)
    } else {
        (text, font)
    };

    let calculated_size: CGSize = if single_line {
        msg![env; text sizeWithFont:font]
    } else {
        msg![env; text sizeWithFont:font
                  constrainedToSize:(bounds.size)
                      lineBreakMode:line_break_mode]
    };

    // UILabel always vertically centers text
    // (TODO: check whether this is actually a UILabel thing, or a property of
    // UIStringDrawing?)
    let rect = CGRect {
        origin: CGPoint {
            x: bounds.origin.x,
            y: bounds.origin.y + (bounds.size.height - calculated_size.height) / 2.0,
        },
        size: CGSize {
            width: bounds.size.width,
            // This is necessary for when the calculated size is actually larger
            // than the bounds.
            height: calculated_size.height,
        },
    };

    let _size: CGSize = if single_line {
        let x_offset = match text_alignment {
            UITextAlignmentLeft => 0.0,
            UITextAlignmentCenter => 0.5,
            UITextAlignmentRight => 1.0,
            _ => unimplemented!(),
        };
        let point = CGPoint {
            x: rect.origin.x + x_offset * (bounds.size.width - calculated_size.width),
            y: rect.origin.y
        };
        msg![env; text drawAtPoint:point
                          withFont:font]
    } else {
        msg![env; text drawInRect:rect
                         withFont:font
                    lineBreakMode:line_break_mode
                        alignment:text_alignment]
    };
}

@end

};
