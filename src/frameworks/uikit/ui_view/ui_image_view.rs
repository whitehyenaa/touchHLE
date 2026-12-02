/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIImageView`.

use crate::frameworks::core_graphics::cg_image::CGImageRef;
use crate::frameworks::core_graphics::{CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::frameworks::foundation::NSTimeInterval;
use crate::frameworks::foundation::ns_run_loop::add_perform_request;
use crate::frameworks::foundation::{NSInteger, NSUInteger};
use crate::objc::{
    id, impl_HostObject_with_superclass, msg, msg_class, msg_super, nil, objc_classes, release,
    retain, ClassExports, NSZonePtr, SEL,
};
use crate::Environment;

#[derive(Default)]
struct UIImageViewHostObject {
    superclass: super::UIViewHostObject,
    /// `UIImage*`
    image: id,
    /// `NSArray<UIImage*>*`
    animation_images: id,
    animation_duration: NSTimeInterval,
    /// 0 means repeat forever.
    animation_repeat_count: NSInteger,
    animating: bool,
    /// Frames shown so far in the current animation.
    frame: NSUInteger,
    /// Bumped on every start/stop so stale ticks can be ignored.
    generation: i64,
}

fn show_image(env: &mut Environment, this: id, image: id) {
    let layer: id = msg![env; this layer];
    let cg_image: CGImageRef = msg![env; image CGImage];
    () = msg![env; layer setContents:cg_image];
}

/// Schedule the next animation frame via the main run loop.
fn schedule_tick(env: &mut Environment, this: id, delay: f64) {
    let generation = env.objc.borrow::<UIImageViewHostObject>(this).generation;
    let arg: id = msg_class![env; NSNumber numberWithLongLong:generation];
    let run_loop: id = msg_class![env; NSRunLoop mainRunLoop];
    let sel: SEL = env
        .objc
        .register_host_selector("_touchHLE_animationTick:".to_string(), &mut env.mem);
    add_perform_request(env, run_loop, this, sel, arg, Some(delay), false);
}
impl_HostObject_with_superclass!(UIImageViewHostObject);

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIImageView: UIView

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UIImageViewHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)initWithFrame:(CGRect)frame {
    let this: id = msg_super![env; this initWithFrame:frame];
    // Not sure if UIImageView does this unconditionally, or only for images
    // with alpha channels.
    () = msg![env; this setOpaque:false];
    this
}

- (())dealloc {
    let host = env.objc.borrow::<UIImageViewHostObject>(this);
    let (image, animation_images) = (host.image, host.animation_images);
    release(env, image);
    release(env, animation_images);
    msg_super![env; this dealloc]
}

// NSCoding implementation
- (id)initWithCoder:(id)coder {
    let this: id = msg_super![env; this initWithCoder:coder];

    let key_ns_string = get_static_str(env, "UIImage");
    let image: id = msg![env; coder decodeObjectForKey:key_ns_string];

    () = msg![env; this setImage:image];

    this
}

- (id)initWithImage:(id)image { // UIImage*
    let size: CGSize = msg![env; image size];
    let frame = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size
    };
    let this = msg_super![env; this initWithFrame:frame];
    () = msg![env; this setImage:image];
    // Not sure if UIImageView does this unconditionally, or only for images
    // with alpha channels.
    () = msg![env; this setOpaque:false];
    this
}

- (id)image {
    env.objc.borrow::<UIImageViewHostObject>(this).image
}

- (())setImage:(id)new_image { // UIImage*
    let host_obj = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    let old_image = std::mem::replace(&mut host_obj.image, new_image);
    retain(env, new_image);
    release(env, old_image);

    // While animating, the frames own the layer; `image` shows afterwards.
    if !env.objc.borrow::<UIImageViewHostObject>(this).animating {
        show_image(env, this, new_image);
    }
}

- (id)animationImages {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_images
}
- (())setAnimationImages:(id)images { // NSArray<UIImage *>*
    retain(env, images);
    let host = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    let old = std::mem::replace(&mut host.animation_images, images);
    release(env, old);
}

- (NSTimeInterval)animationDuration {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_duration
}
- (())setAnimationDuration:(NSTimeInterval)duration {
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_duration = duration;
}

- (NSInteger)animationRepeatCount {
    env.objc.borrow::<UIImageViewHostObject>(this).animation_repeat_count
}
- (())setAnimationRepeatCount:(NSInteger)count {
    env.objc.borrow_mut::<UIImageViewHostObject>(this).animation_repeat_count = count;
}

- (bool)isAnimating {
    env.objc.borrow::<UIImageViewHostObject>(this).animating
}

- (())startAnimating {
    let images = env.objc.borrow::<UIImageViewHostObject>(this).animation_images;
    let count: NSUInteger = if images == nil { 0 } else { msg![env; images count] };
    if count == 0 {
        return;
    }
    let host = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    host.animating = true;
    host.frame = 0;
    host.generation += 1;
    schedule_tick(env, this, 0.0);
}

- (())stopAnimating {
    let host = env.objc.borrow_mut::<UIImageViewHostObject>(this);
    if !host.animating {
        return;
    }
    host.animating = false;
    host.generation += 1;
    let image = host.image;
    show_image(env, this, image);
}

- (())_touchHLE_animationTick:(id)generation { // NSNumber*
    let generation: i64 = msg![env; generation longLongValue];
    let host = env.objc.borrow::<UIImageViewHostObject>(this);
    if !host.animating || host.generation != generation {
        return; // stopped or restarted since this tick was scheduled
    }
    let (images, frame, repeats, duration) = (
        host.animation_images,
        host.frame,
        host.animation_repeat_count,
        host.animation_duration,
    );
    let count: NSUInteger = msg![env; images count];
    if repeats > 0 && frame >= count * repeats as NSUInteger {
        () = msg![env; this stopAnimating];
        return;
    }
    let image: id = msg![env; images objectAtIndex:(frame % count)];
    show_image(env, this, image);
    env.objc.borrow_mut::<UIImageViewHostObject>(this).frame = frame + 1;
    // UIKit's default duration is 1/30 s per frame.
    let per_frame = if duration > 0.0 { duration / count as f64 } else { 1.0 / 30.0 };
    schedule_tick(env, this, per_frame);
}

@end

};
