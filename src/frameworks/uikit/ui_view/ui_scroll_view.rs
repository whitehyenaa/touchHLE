/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIScrollView`.

pub mod ui_text_view;
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::NSInteger;
use crate::objc::{
    id, impl_HostObject_with_superclass, msg, msg_send, nil, objc_classes, todo_objc_setter,
    ClassExports, NSZonePtr, SEL,
};

type UIScrollViewIndicatorStyle = NSInteger;

pub struct UIScrollViewHostObject {
    superclass: super::UIViewHostObject,
    /// UIScrollViewDelegate, weak reference
    delegate: id,
    scroll_enabled: bool,
    paging_enabled: bool,
    content_offset: CGPoint,
    content_size: CGSize,
}
impl_HostObject_with_superclass!(UIScrollViewHostObject);
impl Default for UIScrollViewHostObject {
    fn default() -> Self {
        UIScrollViewHostObject {
            superclass: Default::default(),
            delegate: nil,
            scroll_enabled: true,
            paging_enabled: false,
            content_offset: CGPoint { x: 0.0, y: 0.0 },
            content_size: CGSize {
                width: 0.0,
                height: 0.0,
            },
        }
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIScrollView: UIView

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UIScrollViewHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)delegate {
    env.objc.borrow::<UIScrollViewHostObject>(this).delegate
}
- (())setDelegate:(id)delegate {
    env.objc.borrow_mut::<UIScrollViewHostObject>(this).delegate = delegate;
}

- (())setDelaysContentTouches:(id)_delay_content_touches{
    // TODO
}
- (())setBounces:(id)_bounces {
    // TODO
}

// ponytail: accepted and ignored; our scroll view has no touch-delay,
// bounce or zoom behaviour to configure.
- (())setCanCancelContentTouches:(bool)_v {}
- (bool)canCancelContentTouches { true }
- (bool)delaysContentTouches { true }
- (bool)bounces { true }
- (())setAlwaysBounceVertical:(bool)_v {}
- (())setAlwaysBounceHorizontal:(bool)_v {}
- (())setMinimumZoomScale:(CGFloat)_v {}
- (())setMaximumZoomScale:(CGFloat)_v {}
- (())setZoomScale:(CGFloat)_v {}
- (CGFloat)zoomScale { 1.0 }
- (())setDecelerationRate:(CGFloat)_v {}
- (bool)isDragging { false }
- (bool)isDecelerating { false }
- (bool)isTracking { false }

- (bool)scrollEnabled {
    env.objc.borrow::<UIScrollViewHostObject>(this).scroll_enabled
}
- (())setScrollEnabled:(bool)scroll_enabled {
    env.objc.borrow_mut::<UIScrollViewHostObject>(this).scroll_enabled = scroll_enabled;
}

- (())setDirectionalLockEnabled:(bool)enabled {
    todo_objc_setter!(this, enabled);
}

- (())setPagingEnabled:(bool)enabled {
    env.objc.borrow_mut::<UIScrollViewHostObject>(this).paging_enabled = enabled;
}
- (bool)isPagingEnabled {
    env.objc.borrow::<UIScrollViewHostObject>(this).paging_enabled
}

- (())setShowsHorizontalScrollIndicator:(bool)value {
    todo_objc_setter!(this, value);
}

- (())setShowsVerticalScrollIndicator:(bool)value {
    todo_objc_setter!(this, value);
}

- (())setScrollsToTop:(bool)value {
    todo_objc_setter!(this, value);
}

- (CGPoint)contentOffset {
    env.objc.borrow::<UIScrollViewHostObject>(this).content_offset
}
- (())setContentOffset:(CGPoint)offset {
    let old = std::mem::replace(
        &mut env.objc.borrow_mut::<UIScrollViewHostObject>(this).content_offset,
        offset,
    );
    // Bounds origin should be equals to the content offset
    let mut bounds: CGRect = msg![env; this bounds];
    bounds.origin = offset;
    () = msg![env; this setBounds:bounds];
    () = msg![env; this setNeedsDisplay];
    // Like iOS, any offset change (including programmatic ones, e.g. a
    // level-select arrow button) reaches the delegate, which typically
    // updates a page control from it.
    if old != offset {
        notify_delegate(env, this, "scrollViewDidScroll:");
    }
}

// ponytail: "animated" scrolls jump instantly.
- (())setContentOffset:(CGPoint)offset animated:(bool)_animated {
    () = msg![env; this setContentOffset:offset];
}
- (())scrollRectToVisible:(CGRect)rect animated:(bool)_animated {
    let bounds: CGRect = msg![env; this bounds];
    let size: CGSize = msg![env; this contentSize];
    // Minimal scroll per axis so `rect` is inside the visible bounds.
    let axis = |off: f32, view: f32, start: f32, len: f32, content: f32| {
        let off = if start < off {
            start
        } else if start + len > off + view {
            start + len - view
        } else {
            off
        };
        off.min(content - view).max(0.0)
    };
    let offset = CGPoint {
        x: axis(bounds.origin.x, bounds.size.width, rect.origin.x, rect.size.width, size.width),
        y: axis(bounds.origin.y, bounds.size.height, rect.origin.y, rect.size.height, size.height),
    };
    () = msg![env; this setContentOffset:offset];
}

- (CGSize)contentSize {
    env.objc.borrow::<UIScrollViewHostObject>(this).content_size
}
- (())setContentSize:(CGSize)size {
    env.objc.borrow_mut::<UIScrollViewHostObject>(this).content_size = size;
}

- (())setIndicatorStyle:(UIScrollViewIndicatorStyle)style {
    todo_objc_setter!(this, style);
}

- (())touchesMoved:(id)touches // NSSet* of UITouch*
         withEvent:(id)_event { // UIEvent*
    let scroll_enabled: bool = msg![env; this scrollEnabled];
    if !scroll_enabled {
        return;
    }

    let touch_arr: id = msg![env; touches allObjects];
    // Assume single finger touches for now
    let touch: id = msg![env; touch_arr objectAtIndex:0u32];
    let bounds: CGRect = msg![env; this bounds];

    let prev_location: CGPoint = msg![env; touch previousLocationInView:this];
    let prev_x = prev_location.x;
    let prev_y = prev_location.y;

    let new_location: CGPoint = msg![env; touch locationInView:this];
    let y = new_location.y;
    let x = new_location.x;

    let delta_y = y - prev_y;
    let delta_x = x - prev_x;

    let offset: CGPoint = msg![env; this contentOffset];
    let content_size: CGSize = msg![env; this contentSize];

    // Very rudimentary scrolling.
    // We emulate sliding up to scroll down like on the real iPhone.
    let mut new_content_offset: CGPoint = CGPoint { x: offset.x - delta_x, y: offset.y - delta_y };

    // Update content offset within bounds
    new_content_offset.y = new_content_offset.y.min(content_size.height - bounds.size.height).max(0.0);
    new_content_offset.x = new_content_offset.x.min(content_size.width - bounds.size.width).max(0.0);

    // Trigger rerender only if required.
    log_dbg!("content offset: old {:?}, new {:?}", offset, new_content_offset);
    if new_content_offset != offset {
        () = msg![env; this setContentOffset:new_content_offset];
    }
}

// ponytail: paging snaps to the nearest page on release, no deceleration or
// fling velocity.
- (())touchesEnded:(id)_touches // NSSet* of UITouch*
         withEvent:(id)_event { // UIEvent*
    let host = env.objc.borrow::<UIScrollViewHostObject>(this);
    if !host.paging_enabled || !host.scroll_enabled {
        return;
    }
    let (offset, content_size) = (host.content_offset, host.content_size);
    let bounds: CGRect = msg![env; this bounds];
    let snap = |off: CGFloat, page: CGFloat, content: CGFloat| {
        if page <= 0.0 {
            return off;
        }
        ((off / page).round() * page).min(content - page).max(0.0)
    };
    let new_offset = CGPoint {
        x: snap(offset.x, bounds.size.width, content_size.width),
        y: snap(offset.y, bounds.size.height, content_size.height),
    };
    () = msg![env; this setContentOffset:new_offset];
    notify_delegate(env, this, "scrollViewDidEndDecelerating:");
}

@end

};

/// Sends `sel_name` (taking the scroll view) to the delegate if it implements it.
fn notify_delegate(env: &mut crate::Environment, this: id, sel_name: &str) {
    let delegate: id = msg![env; this delegate];
    if delegate == nil {
        return;
    }
    let sel: SEL = env
        .objc
        .register_host_selector(sel_name.to_string(), &mut env.mem);
    let responds: bool = msg![env; delegate respondsToSelector:sel];
    if responds {
        () = msg_send(env, (delegate, sel, this));
    }
}
