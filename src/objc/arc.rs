/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Automatic Reference Counting (ARC) runtime entry points (iOS 5+).
//!
//! Resources:
//! - [Clang ARC spec, runtime support section](https://clang.llvm.org/docs/AutomaticReferenceCounting.html#runtime-support)

use super::blocks::_Block_copy;
use super::{autorelease, id, msg_class, nil, release, retain};
use crate::mem::MutPtr;
use crate::Environment;

pub(super) fn objc_retain(env: &mut Environment, obj: id) -> id {
    if obj != nil && std::env::var_os("TOUCHHLE_TRACE_RETAIN").is_some() {
        let isa = super::ObjC::read_isa(obj, &env.mem);
        let lr = env.cpu.regs()[crate::cpu::Cpu::LR];
        log!(
            "objc_retain({obj:?}) isa={isa:?} known={} lr={lr:#x}",
            env.objc.get_host_object(isa).is_some()
        );
    }
    retain(env, obj)
}
pub(super) fn objc_release(env: &mut Environment, obj: id) {
    release(env, obj)
}
pub(super) fn objc_autorelease(env: &mut Environment, obj: id) -> id {
    autorelease(env, obj)
}
pub(super) fn objc_retainAutorelease(env: &mut Environment, obj: id) -> id {
    let obj = retain(env, obj);
    autorelease(env, obj)
}
pub(super) fn objc_autoreleaseReturnValue(env: &mut Environment, obj: id) -> id {
    autorelease(env, obj)
}
pub(super) fn objc_retainAutoreleaseReturnValue(env: &mut Environment, obj: id) -> id {
    objc_retainAutorelease(env, obj)
}
pub(super) fn objc_retainAutoreleasedReturnValue(env: &mut Environment, obj: id) -> id {
    // ponytail: no return-value handoff optimisation; the callee always
    // autoreleases, so a plain retain balances it.
    retain(env, obj)
}
pub(super) fn objc_storeStrong(env: &mut Environment, location: MutPtr<id>, obj: id) {
    let new = retain(env, obj);
    let old = env.mem.read(location);
    env.mem.write(location, new);
    release(env, old);
}
pub(super) fn objc_retainBlock(env: &mut Environment, block: id) -> id {
    _Block_copy(env, block)
}

pub(super) fn objc_autoreleasePoolPush(env: &mut Environment) -> id {
    msg_class![env; NSAutoreleasePool new]
}
pub(super) fn objc_autoreleasePoolPop(env: &mut Environment, pool: id) {
    release(env, pool)
}

// Zeroing weak references: locations are tracked in ObjC::weak_refs and
// cleared in dealloc_object.
fn store_weak(env: &mut Environment, location: MutPtr<id>, old: id, obj: id) -> id {
    env.objc.set_weak_ref(location, old, obj);
    env.mem.write(location, obj);
    obj
}
pub(super) fn objc_initWeak(env: &mut Environment, location: MutPtr<id>, obj: id) -> id {
    store_weak(env, location, nil, obj)
}
pub(super) fn objc_storeWeak(env: &mut Environment, location: MutPtr<id>, obj: id) -> id {
    let old = env.mem.read(location);
    store_weak(env, location, old, obj)
}
pub(super) fn objc_loadWeakRetained(env: &mut Environment, location: MutPtr<id>) -> id {
    let obj = env.mem.read(location);
    retain(env, obj)
}
pub(super) fn objc_loadWeak(env: &mut Environment, location: MutPtr<id>) -> id {
    let obj = objc_loadWeakRetained(env, location);
    autorelease(env, obj)
}
pub(super) fn objc_copyWeak(env: &mut Environment, to: MutPtr<id>, from: MutPtr<id>) {
    let obj = env.mem.read(from);
    store_weak(env, to, nil, obj);
}
pub(super) fn objc_moveWeak(env: &mut Environment, to: MutPtr<id>, from: MutPtr<id>) {
    let obj = env.mem.read(from);
    store_weak(env, to, nil, obj);
    store_weak(env, from, obj, nil);
}
pub(super) fn objc_destroyWeak(env: &mut Environment, location: MutPtr<id>) {
    let old = env.mem.read(location);
    store_weak(env, location, old, nil);
}

pub(super) fn objc_enumerationMutation(_env: &mut Environment, obj: id) {
    panic!("Collection {obj:?} was mutated while being fast-enumerated");
}
