/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `CFType` (type-generic functions etc).

use super::{CFHashCode, CFIndex};
use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::foundation::NSUInteger;
use crate::objc::Class;
use crate::{msg, objc};
use crate::{msg_class, Environment};

pub type CFTypeRef = objc::id;

pub fn CFRetain(env: &mut Environment, object: CFTypeRef) -> CFTypeRef {
    assert!(!object.is_null()); // not allowed, unlike for normal objc objects
    objc::retain(env, object)
}
pub fn CFRelease(env: &mut Environment, object: CFTypeRef) {
    objc::release(env, object);
}

pub fn CFGetRetainCount(env: &mut Environment, object: CFTypeRef) -> CFIndex {
    let count: NSUInteger = msg![env; object retainCount];
    count as CFIndex
}

pub fn CFEqual(env: &mut Environment, object1: CFTypeRef, object2: CFTypeRef) -> bool {
    if object1 == object2 {
        return true;
    }
    // TODO: other classes
    let str_class: Class = msg_class![env; NSString class];
    let object1_class: Class = msg![env; object1 class];
    assert!(msg![env; object1_class isKindOfClass:str_class]);
    let object2_class: Class = msg![env; object2 class];
    assert!(msg![env; object2_class isKindOfClass:str_class]);
    // TODO: use isEqual: once it is fixed
    msg![env; object1 isEqualToString:object2]
}

pub fn CFHash(env: &mut Environment, object: CFTypeRef) -> CFHashCode {
    msg![env; object hash]
}

/// Garbage collection never existed on iOS: identity.
fn CFMakeCollectable(_env: &mut Environment, object: CFTypeRef) -> CFTypeRef {
    object
}

pub type CFTypeID = NSUInteger;
// Arbitrary but distinct IDs; only comparisons between them matter.
const TYPE_IDS: &[(&str, CFTypeID)] = &[
    ("NSString", 7),
    ("NSDictionary", 18),
    ("NSArray", 19),
    ("NSData", 20),
    ("NSNumber", 22),
    ("NSNull", 16),
    ("NSDate", 42),
];

fn CFGetTypeID(env: &mut Environment, object: CFTypeRef) -> CFTypeID {
    let class: Class = msg![env; object class];
    for &(name, id) in TYPE_IDS {
        let other = env.objc.get_known_class(name, &mut env.mem);
        if env.objc.class_is_subclass_of(class, other) {
            return id;
        }
    }
    1
}
fn CFStringGetTypeID(_env: &mut Environment) -> CFTypeID {
    7
}
fn CFDictionaryGetTypeID(_env: &mut Environment) -> CFTypeID {
    18
}
fn CFArrayGetTypeID(_env: &mut Environment) -> CFTypeID {
    19
}
fn CFDataGetTypeID(_env: &mut Environment) -> CFTypeID {
    20
}
fn CFNumberGetTypeID(_env: &mut Environment) -> CFTypeID {
    22
}
fn CFNullGetTypeID(_env: &mut Environment) -> CFTypeID {
    16
}
fn CFDateGetTypeID(_env: &mut Environment) -> CFTypeID {
    42
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CFMakeCollectable(_)),
    export_c_func!(CFGetTypeID(_)),
    export_c_func!(CFStringGetTypeID()),
    export_c_func!(CFDictionaryGetTypeID()),
    export_c_func!(CFArrayGetTypeID()),
    export_c_func!(CFDataGetTypeID()),
    export_c_func!(CFNumberGetTypeID()),
    export_c_func!(CFNullGetTypeID()),
    export_c_func!(CFDateGetTypeID()),
    export_c_func!(CFRetain(_)),
    export_c_func!(CFRelease(_)),
    export_c_func!(CFGetRetainCount(_)),
    export_c_func!(CFEqual(_, _)),
    export_c_func!(CFHash(_)),
];
