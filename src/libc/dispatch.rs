/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Grand Central Dispatch (libdispatch), iOS 4+.
//!
//! ponytail: every queue is the main queue. `dispatch_async` and friends post
//! the block to the main run loop; `dispatch_sync` runs it inline. Apps that
//! block the main thread waiting on background work will deadlock; give
//! queues real guest threads if one does.

use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::frameworks::foundation::ns_run_loop::add_perform_request;
use crate::mem::{ConstPtr, ConstVoidPtr, MutPtr, MutVoidPtr};
use crate::objc::blocks::{_Block_copy, invoke_void_block};
use crate::objc::{id, msg_class, release};
use crate::Environment;
use std::time::Instant;

type dispatch_queue_t = MutPtr<ConstPtr<u8>>;
const DISPATCH_TIME_NOW: u64 = 0;
const DISPATCH_TIME_FOREVER: u64 = !0;

fn new_queue(env: &mut Environment, label: &[u8]) -> dispatch_queue_t {
    let label = env.mem.alloc_and_write_cstr(label).cast_const();
    env.mem.alloc_and_write(label)
}

fn main_queue(env: &mut Environment) -> ConstVoidPtr {
    new_queue(env, b"com.apple.main-thread").cast().cast_const()
}

fn now_ns(env: &Environment) -> u64 {
    Instant::now()
        .duration_since(env.startup_time)
        .as_nanos()
        .try_into()
        .unwrap()
}

/// Post a block to the main run loop, optionally after a delay in seconds.
pub(crate) fn post_block(env: &mut Environment, block: id, delay: Option<f64>) {
    let block = _Block_copy(env, block);
    let run_loop: id = msg_class![env; NSRunLoop mainRunLoop];
    let sel = env.objc.lookup_selector("invoke").unwrap();
    add_perform_request(env, run_loop, block, sel, crate::objc::nil, delay, false);
    release(env, block); // the request holds its own reference
}

/// Post `block(arg)` to the main run loop, optionally after a delay.
pub(crate) fn post_block_with_arg(env: &mut Environment, block: id, arg: u32, delay: Option<f64>) {
    let call = crate::objc::blocks::new_deferred_block_call(env, block, arg);
    let run_loop: id = msg_class![env; NSRunLoop mainRunLoop];
    let sel = env.objc.lookup_selector("invoke").unwrap();
    add_perform_request(env, run_loop, call, sel, crate::objc::nil, delay, false);
    release(env, call);
}

fn dispatch_get_global_queue(
    env: &mut Environment,
    _identifier: i32,
    _flags: u32,
) -> dispatch_queue_t {
    // ponytail: a fresh 8-byte handle per call; cache it if an app calls this
    // in a hot loop.
    new_queue(env, b"com.apple.root.default-priority")
}

fn dispatch_queue_create(
    env: &mut Environment,
    label: ConstPtr<u8>,
    _attr: MutVoidPtr,
) -> dispatch_queue_t {
    let label = if label.is_null() {
        Vec::new()
    } else {
        env.mem.cstr_at(label).to_vec()
    };
    new_queue(env, &label)
}

fn dispatch_queue_get_label(env: &mut Environment, queue: dispatch_queue_t) -> ConstPtr<u8> {
    if queue.is_null() {
        // DISPATCH_CURRENT_QUEUE_LABEL: everything runs on the main queue.
        return env
            .mem
            .alloc_and_write_cstr(b"com.apple.main-thread")
            .cast_const();
    }
    env.mem.read(queue)
}

fn dispatch_retain(_env: &mut Environment, _object: MutVoidPtr) {}
fn dispatch_release(_env: &mut Environment, _object: MutVoidPtr) {}

fn dispatch_async(env: &mut Environment, _queue: dispatch_queue_t, block: id) {
    post_block(env, block, None);
}

fn dispatch_sync(env: &mut Environment, _queue: dispatch_queue_t, block: id) {
    invoke_void_block(env, block);
}

fn dispatch_async_f(
    env: &mut Environment,
    queue: dispatch_queue_t,
    context: MutVoidPtr,
    work: GuestFunction,
) {
    // No block to post, so run it now. ponytail: ordering differs from async.
    let _ = queue;
    let () = work.call_from_host(env, (context,));
}

fn dispatch_sync_f(
    env: &mut Environment,
    _queue: dispatch_queue_t,
    context: MutVoidPtr,
    work: GuestFunction,
) {
    let () = work.call_from_host(env, (context,));
}

fn dispatch_time(env: &mut Environment, when: u64, delta: i64) -> u64 {
    if when == DISPATCH_TIME_FOREVER {
        return when;
    }
    let base = if when == DISPATCH_TIME_NOW {
        now_ns(env)
    } else {
        when
    };
    base.saturating_add_signed(delta)
}

fn dispatch_after(env: &mut Environment, when: u64, _queue: dispatch_queue_t, block: id) {
    let delay_ns = when.saturating_sub(now_ns(env));
    post_block(env, block, Some(delay_ns as f64 / 1e9));
}

fn dispatch_once(env: &mut Environment, predicate: MutPtr<i32>, block: id) {
    if env.mem.read(predicate) == 0 {
        env.mem.write(predicate, 1); // in progress
        invoke_void_block(env, block);
        env.mem.write(predicate, !0);
    }
}

fn dispatch_once_f(
    env: &mut Environment,
    predicate: MutPtr<i32>,
    context: MutVoidPtr,
    work: GuestFunction,
) {
    if env.mem.read(predicate) == 0 {
        env.mem.write(predicate, 1);
        let () = work.call_from_host(env, (context,));
        env.mem.write(predicate, !0);
    }
}

fn dispatch_set_target_queue(
    _env: &mut Environment,
    _object: MutVoidPtr,
    _queue: dispatch_queue_t,
) {
}

// Groups: blocks run inline (see module note), so a group is never pending.
// ponytail: work that the group block itself dispatch_async()s is not tracked.
fn dispatch_group_create(env: &mut Environment) -> MutPtr<i32> {
    env.mem.alloc_and_write(0i32)
}
fn dispatch_group_async(
    env: &mut Environment,
    _group: MutPtr<i32>,
    _queue: dispatch_queue_t,
    block: id,
) {
    invoke_void_block(env, block);
}
fn dispatch_group_enter(env: &mut Environment, group: MutPtr<i32>) {
    let n = env.mem.read(group);
    env.mem.write(group, n + 1);
}
fn dispatch_group_leave(env: &mut Environment, group: MutPtr<i32>) {
    let n = env.mem.read(group);
    env.mem.write(group, n - 1);
}
fn dispatch_group_notify(
    env: &mut Environment,
    _group: MutPtr<i32>,
    _queue: dispatch_queue_t,
    block: id,
) {
    post_block(env, block, None);
}
fn dispatch_group_wait(env: &mut Environment, group: MutPtr<i32>, _timeout: u64) -> i32 {
    // Non-zero means "timed out"; only possible with unbalanced enter/leave.
    (env.mem.read(group) > 0) as i32
}

// Semaphores: a counter. Waiting can't block (one thread), so an empty wait
// fails immediately, or for DISPATCH_TIME_FOREVER proceeds with a warning.
fn dispatch_semaphore_create(env: &mut Environment, value: i32) -> MutPtr<i32> {
    env.mem.alloc_and_write(value)
}
fn dispatch_semaphore_signal(env: &mut Environment, sema: MutPtr<i32>) -> i32 {
    let n = env.mem.read(sema);
    env.mem.write(sema, n + 1);
    0
}
fn dispatch_semaphore_wait(env: &mut Environment, sema: MutPtr<i32>, timeout: u64) -> i32 {
    let n = env.mem.read(sema);
    if n > 0 {
        env.mem.write(sema, n - 1);
        0
    } else if timeout == DISPATCH_TIME_FOREVER {
        log!("Warning: dispatch_semaphore_wait(FOREVER) on empty semaphore; not blocking");
        0
    } else {
        1
    }
}

pub const CONSTANTS: ConstantExports = &[("__dispatch_main_q", HostConstant::Custom(main_queue))];

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(dispatch_get_global_queue(_, _)),
    export_c_func!(dispatch_queue_create(_, _)),
    export_c_func!(dispatch_queue_get_label(_)),
    export_c_func!(dispatch_retain(_)),
    export_c_func!(dispatch_release(_)),
    export_c_func!(dispatch_async(_, _)),
    export_c_func!(dispatch_sync(_, _)),
    export_c_func!(dispatch_async_f(_, _, _)),
    export_c_func!(dispatch_sync_f(_, _, _)),
    export_c_func!(dispatch_time(_, _)),
    export_c_func!(dispatch_after(_, _, _)),
    export_c_func!(dispatch_once(_, _)),
    export_c_func!(dispatch_once_f(_, _, _)),
    export_c_func!(dispatch_set_target_queue(_, _)),
    export_c_func!(dispatch_group_create()),
    export_c_func!(dispatch_group_async(_, _, _)),
    export_c_func!(dispatch_group_enter(_)),
    export_c_func!(dispatch_group_leave(_)),
    export_c_func!(dispatch_group_notify(_, _, _)),
    export_c_func!(dispatch_group_wait(_, _)),
    export_c_func!(dispatch_semaphore_create(_)),
    export_c_func!(dispatch_semaphore_signal(_)),
    export_c_func!(dispatch_semaphore_wait(_, _)),
];
