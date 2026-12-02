/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSObject` key-value coding (`valueForKey:` / `setValue:forKey:`).
//!
//! Follows Apple's accessor search order. Scalar accessors are boxed/unboxed
//! as `NSNumber` using the guest method's type encoding.
//! https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/KeyValueCoding/SearchImplementation.html

use super::ns_string::to_rust_string;
use crate::mem::Mem;
use crate::objc::{id, msg, msg_class, msg_send, nil, release, retain, Class, ObjC, SEL};
use crate::Environment;

/// Index of `pos` past one type in an Objective-C type encoding.
fn skip_type(b: &[u8], mut i: usize) -> usize {
    if i >= b.len() {
        return i;
    }
    match b[i] {
        b'^' => skip_type(b, i + 1),
        b'{' | b'(' | b'[' => {
            let mut depth = 0;
            while i < b.len() {
                match b[i] {
                    b'{' | b'(' | b'[' => depth += 1,
                    b'}' | b')' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return i + 1;
                        }
                    }
                    _ => (),
                }
                i += 1;
            }
            i
        }
        b'@' => {
            i += 1;
            if b.get(i) == Some(&b'"') {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += 1;
                }
                i += 1;
            } else if b.get(i) == Some(&b'?') {
                i += 1;
            }
            i
        }
        _ => i + 1,
    }
}

/// Split a method type encoding ("v12@0:4c8") into its types
/// (["v", "@", ":", "c"]), dropping qualifiers and frame offsets.
pub fn split_types(enc: &str) -> Vec<String> {
    let b = enc.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        while i < b.len() && b"rnNoORV".contains(&b[i]) {
            i += 1;
        }
        let start = i;
        i = skip_type(b, i);
        out.push(enc[start..i].to_string());
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'-') {
            i += 1;
        }
    }
    out
}

/// First character of type `index` (0 = return, 3 = first argument) of the
/// method's encoding. Host methods have no encoding; they're treated as `@`.
fn method_type(env: &Environment, class: Class, sel: SEL, index: usize) -> u8 {
    let Some(&sig) = env.objc.class_get_method_signature(class, sel) else {
        return b'@';
    };
    let enc = env.mem.cstr_at_utf8(sig).unwrap_or("@");
    split_types(enc)
        .get(index)
        .and_then(|t| t.bytes().next())
        .unwrap_or(b'@')
}

fn find_method(env: &Environment, class: Class, names: &[String]) -> Option<SEL> {
    names.iter().find_map(|name| {
        let sel = env.objc.lookup_selector(name)?;
        env.objc.class_has_method(class, sel).then_some(sel)
    })
}

fn find_ivar(
    env: &Environment,
    mem: &Mem,
    this: id,
    key: &str,
    cap: &str,
) -> Option<crate::mem::MutVoidPtr> {
    [
        format!("_{key}"),
        format!("_is{cap}"),
        key.to_string(),
        format!("is{cap}"),
    ]
    .iter()
    .find_map(|n| env.objc.object_lookup_ivar(mem, this, n))
    .map(|p| p.cast())
}

fn capitalize(key: &str) -> String {
    let mut c = key.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_ascii_uppercase().to_string() + c.as_str()
    })
}

fn access_ivars_directly(env: &mut Environment, class: Class) -> bool {
    let sel = env
        .objc
        .lookup_selector("accessInstanceVariablesDirectly")
        .unwrap();
    msg_send(env, (class, sel))
}

pub fn value_for_key(env: &mut Environment, this: id, key: id) -> id {
    let key_string = to_rust_string(env, key).to_string();
    let cap = capitalize(&key_string);
    let class: Class = ObjC::read_isa(this, &env.mem);

    let getters = [
        format!("get{cap}"),
        key_string.clone(),
        format!("is{cap}"),
        format!("_{key_string}"),
    ];
    if let Some(sel) = find_method(env, class, &getters) {
        let t = method_type(env, class, sel, 0);
        return call_getter_boxed(env, this, sel, t);
    }
    if access_ivars_directly(env, class) {
        // ponytail: ivar type encodings aren't recorded, so ivars are
        // assumed to hold objects (synthesized properties hit the getter).
        if let Some(ivar) = find_ivar(env, &env.mem, this, &key_string, &cap) {
            return env.mem.read(ivar.cast());
        }
    }
    msg![env; this valueForUndefinedKey:key]
}

pub fn set_value_for_key(env: &mut Environment, this: id, value: id, key: id) {
    let key_string = to_rust_string(env, key).to_string();
    let cap = capitalize(&key_string);
    let class: Class = ObjC::read_isa(this, &env.mem);

    let setters = [format!("set{cap}:"), format!("_set{cap}:")];
    if let Some(sel) = find_method(env, class, &setters) {
        let t = method_type(env, class, sel, 3);
        call_setter_unboxed(env, this, sel, t, value);
        return;
    }
    if access_ivars_directly(env, class) {
        if let Some(ivar) = find_ivar(env, &env.mem, this, &key_string, &cap) {
            let old: id = env.mem.read(ivar.cast());
            if value != nil {
                retain(env, value);
            }
            env.mem.write(ivar.cast(), value);
            if old != nil {
                release(env, old);
            }
            return;
        }
    }
    () = msg![env; this setValue:value forUndefinedKey:key];
}

fn call_getter_boxed(env: &mut Environment, this: id, sel: SEL, t: u8) -> id {
    macro_rules! boxed {
        ($ty:ty, $ctor:ident) => {{
            let v: $ty = msg_send(env, (this, sel));
            msg_class![env; NSNumber $ctor:v]
        }};
    }
    match t {
        b'@' | b'#' => msg_send(env, (this, sel)),
        b'B' => {
            let v: bool = msg_send(env, (this, sel));
            msg_class![env; NSNumber numberWithBool:v]
        }
        b'c' => boxed!(i8, numberWithChar),
        b's' => boxed!(i16, numberWithShort),
        b'i' | b'l' => boxed!(i32, numberWithInt),
        b'C' => {
            let v: u8 = msg_send(env, (this, sel));
            msg_class![env; NSNumber numberWithUnsignedInt:(v as u32)]
        }
        b'S' => {
            let v: u16 = msg_send(env, (this, sel));
            msg_class![env; NSNumber numberWithUnsignedInt:(v as u32)]
        }
        b'I' | b'L' => boxed!(u32, numberWithUnsignedInt),
        b'q' => boxed!(i64, numberWithLongLong),
        b'Q' => boxed!(u64, numberWithUnsignedLongLong),
        b'f' => boxed!(f32, numberWithFloat),
        b'd' => boxed!(f64, numberWithDouble),
        _ => panic!(
            "valueForKey: unsupported accessor return type {:?}",
            t as char
        ),
    }
}

fn call_setter_unboxed(env: &mut Environment, this: id, sel: SEL, t: u8, value: id) {
    // Messaging nil yields 0, which matches setNilValueForKey: zeroing scalars.
    macro_rules! unboxed {
        ($ty:ty, $getter:ident) => {{
            let v: $ty = msg![env; value $getter];
            msg_send(env, (this, sel, v))
        }};
    }
    match t {
        b'@' | b'#' => msg_send(env, (this, sel, value)),
        b'B' => unboxed!(bool, boolValue),
        b'c' => unboxed!(i8, charValue),
        b'C' => {
            let v: u32 = msg![env; value unsignedIntValue];
            msg_send(env, (this, sel, v as u8))
        }
        b's' => {
            let v: i32 = msg![env; value intValue];
            msg_send(env, (this, sel, v as i16))
        }
        b'S' => {
            let v: u32 = msg![env; value unsignedIntValue];
            msg_send(env, (this, sel, v as u16))
        }
        b'i' | b'l' => unboxed!(i32, intValue),
        b'I' | b'L' => unboxed!(u32, unsignedIntValue),
        b'q' => unboxed!(i64, longLongValue),
        b'Q' => unboxed!(u64, unsignedLongLongValue),
        b'f' => unboxed!(f32, floatValue),
        b'd' => unboxed!(f64, doubleValue),
        _ => panic!(
            "setValue:forKey: unsupported accessor argument type {:?}",
            t as char
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::split_types;

    #[test]
    fn splits_method_encodings() {
        assert_eq!(split_types("v12@0:4c8"), ["v", "@", ":", "c"]);
        assert_eq!(
            split_types("@\"NSString\"8@0:4"),
            ["@\"NSString\"", "@", ":"]
        );
        assert_eq!(
            split_types("v24@0:4{CGRect={CGPoint=ff}{CGSize=ff}}8"),
            ["v", "@", ":", "{CGRect={CGPoint=ff}{CGSize=ff}}"]
        );
        assert_eq!(
            split_types("Vv16@0:4^{x=i}8r*12"),
            ["v", "@", ":", "^{x=i}", "*"]
        );
    }
}
