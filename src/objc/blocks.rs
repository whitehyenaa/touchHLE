/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Block runtime (`_Block_copy` and friends) and the block classes.
//!
//! Resources:
//! - [Block ABI](https://clang.llvm.org/docs/Block-ABI-Apple.html)
//! - libclosure's `runtime.cpp` for the semantics of the helper flags.
//!
//! Stack and global blocks are not registered with the object table: their
//! classes make retain/release no-ops. Heap copies are registered objects, so
//! the normal NSObject refcounting applies to them, and their `dealloc` runs
//! the block's dispose helper.

use super::{
    id, msg, nil, objc_classes, release, retain, ClassExports, HostObject, TrivialHostObject,
};
use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{ConstantExports, HostConstant};
use crate::mem::{ConstVoidPtr, GuestUSize, MutPtr, MutVoidPtr, Ptr, SafeRead};
use crate::Environment;

pub const BLOCK_NEEDS_FREE: u32 = 1 << 24;
pub const BLOCK_HAS_COPY_DISPOSE: u32 = 1 << 25;
const BLOCK_REFCOUNT_MASK: u32 = 0xfffe;

const BLOCK_FIELD_IS_OBJECT: i32 = 3;
const BLOCK_FIELD_IS_BLOCK: i32 = 7;
const BLOCK_FIELD_IS_BYREF: i32 = 8;
const BLOCK_FIELD_IS_WEAK: i32 = 16;
const BLOCK_BYREF_CALLER: i32 = 128;

#[repr(C, packed)]
struct BlockLiteral {
    isa: id,
    flags: u32,
    reserved: u32,
    invoke: GuestFunction,
    descriptor: ConstVoidPtr,
}
unsafe impl SafeRead for BlockLiteral {}

#[repr(C, packed)]
struct BlockDescriptor {
    reserved: GuestUSize,
    size: GuestUSize,
    // only present with BLOCK_HAS_COPY_DISPOSE
    copy_helper: GuestFunction,
    dispose_helper: GuestFunction,
}
unsafe impl SafeRead for BlockDescriptor {}

#[repr(C, packed)]
struct ByrefHeader {
    isa: id,
    forwarding: MutVoidPtr,
    flags: u32,
    size: GuestUSize,
    // only present with BLOCK_HAS_COPY_DISPOSE
    keep: GuestFunction,
    destroy: GuestFunction,
}
unsafe impl SafeRead for ByrefHeader {}

fn read_literal(env: &Environment, block: id) -> BlockLiteral {
    env.mem.read(block.cast())
}

fn read_descriptor(env: &Environment, block: id) -> BlockDescriptor {
    env.mem.read(read_literal(env, block).descriptor.cast())
}

fn class_named(env: &mut Environment, name: &str) -> id {
    env.objc.get_known_class(name, &mut env.mem)
}

/// The guest function a block runs when invoked; the block itself is the
/// first argument.
pub fn block_invoke_fn(env: &Environment, block: id) -> GuestFunction {
    read_literal(env, block).invoke
}

/// Invoke a `void (^)(void)` block.
pub fn invoke_void_block(env: &mut Environment, block: id) {
    let f = block_invoke_fn(env, block);
    let () = f.call_from_host(env, (block,));
}

pub fn _Block_copy(env: &mut Environment, block: id) -> id {
    if block == nil {
        return nil;
    }
    let lit = read_literal(env, block);
    let malloc_class = class_named(env, "__NSMallocBlock__");
    let global_class = class_named(env, "__NSGlobalBlock__");
    if { lit.isa } == malloc_class {
        return retain(env, block);
    }
    if { lit.isa } == global_class {
        return block;
    }
    // Stack block: move it to the heap.
    let desc = read_descriptor(env, block);
    let size = desc.size;
    let copy: MutVoidPtr = env.mem.alloc(size);
    env.mem.memmove(copy, block.cast().cast_const(), size);
    let copy_id: id = copy.cast();
    let header: MutPtr<BlockLiteral> = copy.cast();
    env.mem.write(
        header,
        BlockLiteral {
            isa: malloc_class,
            flags: lit.flags | BLOCK_NEEDS_FREE,
            ..lit
        },
    );
    env.objc
        .register_object(copy_id, Box::new(TrivialHostObject));
    if lit.flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        let helper = desc.copy_helper;
        let () = helper.call_from_host(env, (copy_id, block));
    }
    copy_id
}

pub fn _Block_release(env: &mut Environment, block: id) {
    if block == nil {
        return;
    }
    let malloc_class = class_named(env, "__NSMallocBlock__");
    if { read_literal(env, block).isa } == malloc_class {
        release(env, block);
    }
}

fn byref_copy(env: &mut Environment, src: MutVoidPtr) -> MutVoidPtr {
    let src_hdr: ByrefHeader = env.mem.read(src.cast());
    let fwd = src_hdr.forwarding;
    let fwd_hdr: ByrefHeader = env.mem.read(fwd.cast());
    if fwd_hdr.flags & BLOCK_NEEDS_FREE != 0 {
        // Already on the heap: bump its refcount.
        let flags_ptr: MutPtr<u32> = fwd.cast::<u32>() + 2;
        env.mem.write(flags_ptr, fwd_hdr.flags + 2);
        return fwd;
    }
    let size = src_hdr.size;
    let copy = env.mem.alloc(size);
    env.mem.memmove(copy, src.cast_const(), size);
    // One reference for the stack, one for the new owner.
    let new_flags = (src_hdr.flags & !BLOCK_REFCOUNT_MASK) | BLOCK_NEEDS_FREE | 4;
    let copy_hdr: MutPtr<u32> = copy.cast();
    env.mem.write(copy_hdr + 1, copy.to_bits());
    env.mem.write(copy_hdr + 2, new_flags);
    env.mem.write(src.cast::<u32>() + 1, copy.to_bits());
    if src_hdr.flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        let keep = src_hdr.keep;
        let () = keep.call_from_host(env, (copy, src));
    }
    copy
}

fn byref_release(env: &mut Environment, byref: MutVoidPtr) {
    let hdr: ByrefHeader = env.mem.read(byref.cast());
    let fwd = hdr.forwarding;
    let fwd_hdr: ByrefHeader = env.mem.read(fwd.cast());
    if fwd_hdr.flags & BLOCK_NEEDS_FREE == 0 {
        return; // still on the stack
    }
    let count = fwd_hdr.flags & BLOCK_REFCOUNT_MASK;
    if count > 2 {
        env.mem.write(fwd.cast::<u32>() + 2, fwd_hdr.flags - 2);
        return;
    }
    if fwd_hdr.flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        let destroy = fwd_hdr.destroy;
        let () = destroy.call_from_host(env, (fwd,));
    }
    env.mem.free(fwd);
}

pub fn _Block_object_assign(env: &mut Environment, dest: MutPtr<id>, src: id, flags: i32) {
    let value = if flags & BLOCK_BYREF_CALLER != 0 || flags & BLOCK_FIELD_IS_WEAK != 0 {
        src
    } else if flags & BLOCK_FIELD_IS_BYREF == BLOCK_FIELD_IS_BYREF {
        byref_copy(env, src.cast()).cast()
    } else if flags & BLOCK_FIELD_IS_BLOCK == BLOCK_FIELD_IS_BLOCK {
        _Block_copy(env, src)
    } else if flags & BLOCK_FIELD_IS_OBJECT == BLOCK_FIELD_IS_OBJECT {
        retain(env, src)
    } else {
        src
    };
    env.mem.write(dest, value);
}

pub fn _Block_object_dispose(env: &mut Environment, object: id, flags: i32) {
    if flags & BLOCK_BYREF_CALLER != 0 || flags & BLOCK_FIELD_IS_WEAK != 0 {
        return;
    }
    if flags & BLOCK_FIELD_IS_BYREF == BLOCK_FIELD_IS_BYREF {
        byref_release(env, object.cast());
    } else if flags & BLOCK_FIELD_IS_BLOCK == BLOCK_FIELD_IS_BLOCK {
        _Block_release(env, object);
    } else if flags & BLOCK_FIELD_IS_OBJECT == BLOCK_FIELD_IS_OBJECT {
        release(env, object);
    }
}

fn stack_block_class(env: &mut Environment) -> ConstVoidPtr {
    class_named(env, "__NSStackBlock__").cast().cast_const()
}
fn global_block_class(env: &mut Environment) -> ConstVoidPtr {
    class_named(env, "__NSGlobalBlock__").cast().cast_const()
}
fn malloc_block_class(env: &mut Environment) -> ConstVoidPtr {
    class_named(env, "__NSMallocBlock__").cast().cast_const()
}

/// Look up the class a block-isa data symbol refers to, for relocations.
pub fn block_isa_for_symbol(env_objc_name: &str) -> Option<&'static str> {
    match env_objc_name {
        "__NSConcreteStackBlock" => Some("__NSStackBlock__"),
        "__NSConcreteGlobalBlock" => Some("__NSGlobalBlock__"),
        "__NSConcreteMallocBlock" => Some("__NSMallocBlock__"),
        "__NSConcreteAutoBlock"
        | "__NSConcreteFinalizingBlock"
        | "__NSConcreteWeakBlockVariable" => Some("__NSMallocBlock__"),
        _ => None,
    }
}

/// A block plus one word-sized argument, invoked later via `-invoke`. Used to
/// call e.g. `void (^)(BOOL finished)` completion blocks from the run loop.
struct DeferredBlockCall {
    block: id,
    args: Vec<u32>,
    /// Object arguments kept alive until the call object is deallocated.
    retained: Vec<id>,
}
impl HostObject for DeferredBlockCall {}

/// Returns a +1 object whose `-invoke` calls `block(arg)`.
pub fn new_deferred_block_call(env: &mut Environment, block: id, arg: u32) -> id {
    new_deferred_block_call_n(env, block, &[arg], &[])
}

/// Like [new_deferred_block_call] with 1-3 arguments; `retained` objects are
/// held until the call is done.
pub fn new_deferred_block_call_n(
    env: &mut Environment,
    block: id,
    args: &[u32],
    retained: &[id],
) -> id {
    assert!((1..=3).contains(&args.len()));
    let block = _Block_copy(env, block);
    for &obj in retained {
        retain(env, obj);
    }
    let class = class_named(env, "_touchHLE_DeferredBlockCall");
    let host = DeferredBlockCall {
        block,
        args: args.to_vec(),
        retained: retained.to_vec(),
    };
    env.objc.alloc_object(class, Box::new(host), &mut env.mem)
}

pub const CONSTANTS: ConstantExports = &[
    (
        "__NSConcreteStackBlock",
        HostConstant::Custom(stack_block_class),
    ),
    (
        "__NSConcreteGlobalBlock",
        HostConstant::Custom(global_block_class),
    ),
    (
        "__NSConcreteMallocBlock",
        HostConstant::Custom(malloc_block_class),
    ),
];

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSBlock: NSObject
- (id)copyWithZone:(MutVoidPtr)_zone {
    _Block_copy(env, this)
}
- (id)copy {
    _Block_copy(env, this)
}
- (())invoke {
    invoke_void_block(env, this)
}
@end

@implementation __NSGlobalBlock__: NSBlock
- (id)retain { this }
- (())release {}
- (id)autorelease { this }
- (u32)retainCount { u32::MAX }
@end

@implementation __NSStackBlock__: NSBlock
- (id)retain { this }
- (())release {}
- (id)autorelease { this }
- (u32)retainCount { 1 }
@end

@implementation _touchHLE_DeferredBlockCall: NSObject
- (())invoke {
    let DeferredBlockCall { block, args, .. } = env.objc.borrow(this);
    let (block, args) = (*block, args.clone());
    let f = block_invoke_fn(env, block);
    let () = match args[..] {
        [a] => f.call_from_host(env, (block, a)),
        [a, b] => f.call_from_host(env, (block, a, b)),
        [a, b, c] => f.call_from_host(env, (block, a, b, c)),
        _ => unreachable!(),
    };
}
- (())dealloc {
    let host = env.objc.borrow::<DeferredBlockCall>(this);
    let (block, retained) = (host.block, host.retained.clone());
    release(env, block);
    for obj in retained {
        release(env, obj);
    }
    crate::objc::dispose(env, this)
}
@end

@implementation __NSMallocBlock__: NSBlock
- (())dealloc {
    let lit = read_literal(env, this);
    if lit.flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        let helper = read_descriptor(env, this).dispose_helper;
        let () = helper.call_from_host(env, (this,));
    }
    crate::objc::dispose(env, this)
}
@end

};

// Keep the unused-import lint quiet for `msg` and `Ptr`, which the
// objc_classes! macro expansion may or may not use.
#[allow(dead_code)]
fn _unused(env: &mut Environment, b: id) -> ConstVoidPtr {
    let _: id = msg![env; b self];
    Ptr::null()
}
