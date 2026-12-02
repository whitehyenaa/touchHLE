/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSOperationQueue`.
//!
//! ponytail: like our GCD, every queue runs its blocks on the main run loop.

use crate::frameworks::foundation::ns_run_loop::add_perform_request;
use crate::libc::dispatch::post_block;
use crate::objc::{
    id, msg, msg_class, msg_send, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr, TrivialHostObject, SEL,
};

#[derive(Default)]
struct NSOperationHostObject {
    cancelled: bool,
    executing: bool,
    finished: bool,
    /// NSInvocationOperation: retained target, selector, retained argument.
    invocation: Option<(id, SEL, id)>,
}
impl HostObject for NSOperationHostObject {}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSOperationQueue: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    env.objc.alloc_object(this, Box::new(TrivialHostObject), &mut env.mem)
}

+ (id)mainQueue {
    // ponytail: a new autoreleased queue each call; queues are stateless here.
    let q: id = msg_class![env; NSOperationQueue new];
    crate::objc::autorelease(env, q)
}

+ (id)currentQueue {
    msg_class![env; NSOperationQueue mainQueue]
}

- (())addOperationWithBlock:(id)block {
    post_block(env, block, None);
}

- (())addOperation:(id)operation { // NSOperation*
    // Run `start` on the main run loop (which also retains the operation).
    let run_loop: id = msg_class![env; NSRunLoop mainRunLoop];
    let sel = env.objc.lookup_selector("start").unwrap();
    add_perform_request(env, run_loop, operation, sel, nil, None, false);
}

- (())setMaxConcurrentOperationCount:(i32)_count {}
- (())setName:(id)_name {}
- (())cancelAllOperations {}
- (())waitUntilAllOperationsAreFinished {}
- (u32)operationCount { 0 }
- (())setSuspended:(bool)_suspended {}

@end

@implementation NSOperation: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<NSOperationHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())start {
    if env.objc.borrow::<NSOperationHostObject>(this).cancelled {
        env.objc.borrow_mut::<NSOperationHostObject>(this).finished = true;
        return;
    }
    env.objc.borrow_mut::<NSOperationHostObject>(this).executing = true;
    () = msg![env; this main];
    let host = env.objc.borrow_mut::<NSOperationHostObject>(this);
    host.executing = false;
    host.finished = true;
}
- (())main {}
- (())cancel {
    env.objc.borrow_mut::<NSOperationHostObject>(this).cancelled = true;
}
- (bool)isCancelled {
    env.objc.borrow::<NSOperationHostObject>(this).cancelled
}
- (bool)isExecuting {
    env.objc.borrow::<NSOperationHostObject>(this).executing
}
- (bool)isFinished {
    env.objc.borrow::<NSOperationHostObject>(this).finished
}
- (bool)isConcurrent { false }
- (bool)isReady { true }
- (())setQueuePriority:(i32)_priority {}
- (())setThreadPriority:(f64)_priority {}

@end

@implementation NSInvocationOperation: NSOperation

- (id)initWithTarget:(id)target selector:(SEL)sel object:(id)arg {
    retain(env, target);
    retain(env, arg);
    env.objc.borrow_mut::<NSOperationHostObject>(this).invocation = Some((target, sel, arg));
    this
}

- (())main {
    if let Some((target, sel, arg)) = env.objc.borrow::<NSOperationHostObject>(this).invocation {
        let _: id = msg_send(env, (target, sel, arg));
    }
}

- (())dealloc {
    if let Some((target, _, arg)) = env.objc.borrow_mut::<NSOperationHostObject>(this).invocation.take() {
        release(env, target);
        release(env, arg);
    }
    crate::objc::dispose(env, this)
}

@end

};
