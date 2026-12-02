/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIPageControl`.
//!
//! The dots are plain subviews; page count and current page are read back
//! from them (count = number of dots, current = the opaque one), so the
//! class needs no host object of its own.

use super::ui_control::{send_actions, UIControlEventValueChanged};
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::{NSInteger, NSUInteger};
use crate::objc::{id, msg, msg_class, msg_super, objc_classes, release, ClassExports};
use crate::Environment;

const DOT: CGFloat = 7.0;
const SPACING: CGFloat = 16.0;
const DIM_ALPHA: CGFloat = 0.35;

fn dots(env: &mut Environment, this: id) -> Vec<id> {
    let subviews: id = msg![env; this subviews];
    let count: NSUInteger = msg![env; subviews count];
    (0..count)
        .map(|i| msg![env; subviews objectAtIndex:i])
        .collect()
}

fn current_page(env: &mut Environment, this: id) -> NSInteger {
    for (i, dot) in dots(env, this).into_iter().enumerate() {
        let alpha: CGFloat = msg![env; dot alpha];
        if alpha > DIM_ALPHA {
            return i as NSInteger;
        }
    }
    0
}

fn rebuild(env: &mut Environment, this: id, pages: NSInteger, current: NSInteger) {
    for dot in dots(env, this) {
        () = msg![env; dot removeFromSuperview];
    }
    let bounds: CGRect = msg![env; this bounds];
    let total = (pages.max(0) as CGFloat - 1.0) * SPACING + DOT;
    let x0 = bounds.origin.x + (bounds.size.width - total) / 2.0;
    let y = bounds.origin.y + (bounds.size.height - DOT) / 2.0;
    for i in 0..pages.max(0) {
        let frame = CGRect {
            origin: CGPoint {
                x: x0 + i as CGFloat * SPACING,
                y,
            },
            size: CGSize {
                width: DOT,
                height: DOT,
            },
        };
        let dot: id = msg_class![env; UIView alloc];
        let dot: id = msg![env; dot initWithFrame:frame];
        let white: id = msg_class![env; UIColor whiteColor];
        () = msg![env; dot setBackgroundColor:white];
        () = msg![env; dot setUserInteractionEnabled:false];
        let alpha: CGFloat = if i == current { 1.0 } else { DIM_ALPHA };
        () = msg![env; dot setAlpha:alpha];
        let layer: id = msg![env; dot layer];
        () = msg![env; layer setCornerRadius:(DOT / 2.0)];
        () = msg![env; this addSubview:dot];
        release(env, dot);
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIPageControl: UIControl

- (NSInteger)numberOfPages {
    dots(env, this).len() as NSInteger
}
- (())setNumberOfPages:(NSInteger)number_of_pages {
    let current = current_page(env, this).min((number_of_pages - 1).max(0));
    rebuild(env, this, number_of_pages, current);
}

- (NSInteger)currentPage {
    current_page(env, this)
}
- (())setCurrentPage:(NSInteger)current_page {
    for (i, dot) in dots(env, this).into_iter().enumerate() {
        let alpha: CGFloat = if i as NSInteger == current_page { 1.0 } else { DIM_ALPHA };
        () = msg![env; dot setAlpha:alpha];
    }
}

// Like iOS: tapping left/right of the current dot moves one page and sends
// UIControlEventValueChanged (the game then scrolls to currentPage).
- (())endTrackingWithTouch:(id)touch // UITouch*
                  withEvent:(id)event { // UIEvent*
    () = msg_super![env; this endTrackingWithTouch:touch withEvent:event];
    let location: CGPoint = msg![env; touch locationInView:this];
    let dots = dots(env, this);
    let current = current_page(env, this);
    let Some(&dot) = dots.get(current as usize) else {
        return;
    };
    let dot_frame: CGRect = msg![env; dot frame];
    let center = dot_frame.origin.x + dot_frame.size.width / 2.0;
    let new_page = if location.x < center { current - 1 } else { current + 1 };
    if new_page < 0 || new_page >= dots.len() as NSInteger {
        return;
    }
    () = msg![env; this setCurrentPage:new_page];
    send_actions(env, this, event, UIControlEventValueChanged);
}

- (())setHidesForSinglePage:(bool)_hides {}
- (())setPageIndicatorTintColor:(id)_color {}
- (())setCurrentPageIndicatorTintColor:(id)_color {}

@end

};
