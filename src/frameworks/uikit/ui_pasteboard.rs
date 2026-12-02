/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIPasteboard`.
//!
//! ponytail: in-memory only (not shared with the host clipboard, not
//! persisted). Enough for SDKs that stash a device ID in a named pasteboard.

use crate::frameworks::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::frameworks::foundation::NSUInteger;
use crate::objc::{
    id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
};
use crate::Environment;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
struct UIPasteboardHostObject {
    /// Pasteboard type (UTI) -> retained `NSData*`/`NSString*`.
    items: HashMap<String, id>,
}
impl HostObject for UIPasteboardHostObject {}

thread_local! {
    /// Name -> pasteboard (kept alive for the process lifetime).
    static PASTEBOARDS: RefCell<HashMap<String, id>> = RefCell::new(HashMap::new());
}

const GENERAL: &str = "com.apple.UIKit.pboard.general";
const PLAIN_TEXT: &str = "public.utf8-plain-text";

fn named(env: &mut Environment, class: id, name: &str, create: bool) -> id {
    if let Some(pb) = PASTEBOARDS.with(|p| p.borrow().get(name).copied()) {
        return pb;
    }
    if !create {
        return nil;
    }
    let pb = env.objc.alloc_object(
        class,
        Box::<UIPasteboardHostObject>::default(),
        &mut env.mem,
    );
    PASTEBOARDS.with(|p| p.borrow_mut().insert(name.to_string(), pb));
    pb
}

fn set_item(env: &mut Environment, this: id, ty: String, value: id) {
    retain(env, value);
    let old = env
        .objc
        .borrow_mut::<UIPasteboardHostObject>(this)
        .items
        .insert(ty, value);
    if let Some(old) = old {
        release(env, old);
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIPasteboard: NSObject

+ (id)generalPasteboard {
    named(env, this, GENERAL, true)
}

+ (id)pasteboardWithName:(id)name // NSString*
                  create:(bool)create {
    let name = to_rust_string(env, name).to_string();
    named(env, this, &name, create)
}

+ (id)pasteboardWithUniqueName {
    let n = PASTEBOARDS.with(|p| p.borrow().len());
    named(env, this, &format!("touchHLE.unique.{n}"), true)
}

+ (())removePasteboardWithName:(id)name { // NSString*
    let name = to_rust_string(env, name).to_string();
    PASTEBOARDS.with(|p| p.borrow_mut().remove(&name));
}

- (())setPersistent:(bool)_persistent {}
- (bool)isPersistent { false }

- (id)dataForPasteboardType:(id)ty { // NSString*
    let ty = to_rust_string(env, ty).to_string();
    env.objc.borrow::<UIPasteboardHostObject>(this).items.get(&ty).copied().unwrap_or(nil)
}
- (id)valueForPasteboardType:(id)ty { // NSString*
    msg![env; this dataForPasteboardType:ty]
}
- (())setData:(id)data forPasteboardType:(id)ty {
    let ty = to_rust_string(env, ty).to_string();
    set_item(env, this, ty, data);
}
- (())setValue:(id)value forPasteboardType:(id)ty {
    let ty = to_rust_string(env, ty).to_string();
    set_item(env, this, ty, value);
}

- (id)string {
    let ty = get_static_str(env, PLAIN_TEXT);
    msg![env; this dataForPasteboardType:ty]
}
- (())setString:(id)string { // NSString*
    let copy: id = msg![env; string copy];
    set_item(env, this, PLAIN_TEXT.to_string(), copy);
    release(env, copy);
}

// ponytail: all items are merged into one (type -> value) item.
- (id)items {
    let entries: Vec<(String, id)> = env.objc.borrow::<UIPasteboardHostObject>(this)
        .items.iter().map(|(k, &v)| (k.clone(), v)).collect();
    if entries.is_empty() {
        return msg_class![env; NSArray array];
    }
    let dict: id = msg_class![env; NSMutableDictionary dictionary];
    for (k, v) in entries {
        let k = from_rust_string(env, k);
        () = msg![env; dict setObject:v forKey:k];
        release(env, k);
    }
    msg_class![env; NSArray arrayWithObject:dict]
}
- (())setItems:(id)items { // NSArray<NSDictionary *> *
    let old: Vec<id> = env.objc.borrow_mut::<UIPasteboardHostObject>(this).items.drain().map(|(_, v)| v).collect();
    for v in old {
        release(env, v);
    }
    () = msg![env; this addItems:items];
}
- (())addItems:(id)items {
    let count: NSUInteger = msg![env; items count];
    for i in 0..count {
        let item: id = msg![env; items objectAtIndex:i];
        let keys: id = msg![env; item allKeys];
        let n: NSUInteger = msg![env; keys count];
        for j in 0..n {
            let key: id = msg![env; keys objectAtIndex:j];
            let value: id = msg![env; item objectForKey:key];
            let ty = to_rust_string(env, key).to_string();
            set_item(env, this, ty, value);
        }
    }
}

@end

};
