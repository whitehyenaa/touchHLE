/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSJSONSerialization`, backed by serde_json.

use super::ns_data::NSDataHostObject;
use super::ns_string::{from_rust_string, to_rust_string};
use super::ns_value::NSNumberHostObject;
use super::NSUInteger;
use crate::mem::{MutPtr, MutVoidPtr};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, Class, ClassExports,
};
use crate::Environment;
use serde_json::{Map, Number, Value};

/// Apple's parser accepts a trailing comma before `]`/`}` and shipped apps'
/// bundled JSON relies on it; serde_json doesn't, so drop such commas first.
fn strip_trailing_commas(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let (mut in_string, mut escaped) = (false, false);
    for (i, &b) in src.iter().enumerate() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => (),
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b',' {
            let next = src[i + 1..].iter().find(|c| !c.is_ascii_whitespace());
            if matches!(next, Some(b']' | b'}')) {
                continue;
            }
        }
        out.push(b);
    }
    out
}

const NS_JSON_WRITING_PRETTY_PRINTED: NSUInteger = 1;
const NS_JSON_READING_ALLOW_FRAGMENTS: NSUInteger = 4;

/// JSON value -> autoreleased Foundation object. Containers are always the
/// mutable variants (a superset of what NSJSONReadingMutableContainers asks).
fn to_ns(env: &mut Environment, value: &Value) -> id {
    match value {
        Value::Null => msg_class![env; NSNull null],
        Value::Bool(b) => msg_class![env; NSNumber numberWithBool:(*b)],
        Value::Number(n) => match n.as_i64() {
            Some(i) => msg_class![env; NSNumber numberWithLongLong:i],
            None => msg_class![env; NSNumber numberWithDouble:(n.as_f64().unwrap_or(0.0))],
        },
        Value::String(s) => {
            let s = from_rust_string(env, s.clone());
            autorelease(env, s)
        }
        Value::Array(items) => {
            let array: id = msg_class![env; NSMutableArray new];
            for item in items {
                let item = to_ns(env, item);
                () = msg![env; array addObject:item];
            }
            autorelease(env, array)
        }
        Value::Object(map) => {
            let dict: id = msg_class![env; NSMutableDictionary new];
            for (k, v) in map {
                let v = to_ns(env, v);
                let k = from_rust_string(env, k.clone());
                () = msg![env; dict setObject:v forKey:k];
                release(env, k);
            }
            autorelease(env, dict)
        }
    }
}

fn is_kind(env: &mut Environment, obj: id, class: Class) -> bool {
    msg![env; obj isKindOfClass:class]
}

/// Foundation object -> JSON value, or None if it isn't JSON-representable.
fn from_ns(env: &mut Environment, obj: id) -> Option<Value> {
    if obj == nil {
        return None;
    }
    let (string, number, null, array, dict): (Class, Class, Class, Class, Class) = (
        msg_class![env; NSString class],
        msg_class![env; NSNumber class],
        msg_class![env; NSNull class],
        msg_class![env; NSArray class],
        msg_class![env; NSDictionary class],
    );
    if is_kind(env, obj, string) {
        return Some(Value::String(to_rust_string(env, obj).to_string()));
    }
    if is_kind(env, obj, null) {
        return Some(Value::Null);
    }
    if is_kind(env, obj, number) {
        return Some(match env.objc.borrow::<NSNumberHostObject>(obj) {
            NSNumberHostObject::Bool(b) => Value::Bool(*b),
            NSNumberHostObject::Float(f) => {
                Number::from_f64(*f as f64).map_or(Value::Null, Value::Number)
            }
            NSNumberHostObject::Double(f) => {
                Number::from_f64(*f).map_or(Value::Null, Value::Number)
            }
            NSNumberHostObject::UnsignedLongLong(u) => Value::Number((*u).into()),
            _ => {
                let i: i64 = msg![env; obj longLongValue];
                Value::Number(i.into())
            }
        });
    }
    if is_kind(env, obj, array) {
        let count: NSUInteger = msg![env; obj count];
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item: id = msg![env; obj objectAtIndex:i];
            out.push(from_ns(env, item)?);
        }
        return Some(Value::Array(out));
    }
    if is_kind(env, obj, dict) {
        let keys: id = msg![env; obj allKeys];
        let count: NSUInteger = msg![env; keys count];
        let mut out = Map::new();
        for i in 0..count {
            let key: id = msg![env; keys objectAtIndex:i];
            if !is_kind(env, key, string) {
                return None;
            }
            let value: id = msg![env; obj objectForKey:key];
            let key = to_rust_string(env, key).to_string();
            out.insert(key, from_ns(env, value)?);
        }
        return Some(Value::Object(out));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::strip_trailing_commas;

    #[test]
    fn trailing_commas_are_dropped_outside_strings() {
        let src = br#"{"a": [1, 2, ], "b": "x, ]", "c": {"d": 1,
        },}"#;
        let v: serde_json::Value = serde_json::from_slice(&strip_trailing_commas(src)).unwrap();
        assert_eq!(v["a"], serde_json::json!([1, 2]));
        assert_eq!(v["b"], "x, ]");
        assert_eq!(v["c"]["d"], 1);
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSJSONSerialization: NSObject

+ (id)JSONObjectWithData:(id)data
                 options:(NSUInteger)options
                   error:(MutPtr<id>)error {
    if !error.is_null() {
        env.mem.write(error, nil);
    }
    if data == nil {
        log!("Warning: [NSJSONSerialization JSONObjectWithData:nil ...] -> nil");
        return nil;
    }
    let &NSDataHostObject { bytes, length, .. } = env.objc.borrow(data);
    let bytes = if length == 0 { Vec::new() } else { env.mem.bytes_at(bytes.cast(), length).to_vec() };
    match serde_json::from_slice::<Value>(&strip_trailing_commas(&bytes)) {
        Ok(value) if value.is_array() || value.is_object()
            || options & NS_JSON_READING_ALLOW_FRAGMENTS != 0 => to_ns(env, &value),
        Ok(_) => nil,
        Err(e) => {
            log!("NSJSONSerialization: invalid JSON ({e}), returning nil");
            nil
        }
    }
}

+ (id)dataWithJSONObject:(id)object
                 options:(NSUInteger)options
                   error:(MutPtr<id>)error {
    if !error.is_null() {
        env.mem.write(error, nil);
    }
    let Some(value) = from_ns(env, object) else {
        log!("NSJSONSerialization: object {object:?} is not JSON-serializable, returning nil");
        return nil;
    };
    let bytes = if options & NS_JSON_WRITING_PRETTY_PRINTED != 0 {
        serde_json::to_vec_pretty(&value)
    } else {
        serde_json::to_vec(&value)
    }
    .unwrap();
    let len = bytes.len() as NSUInteger;
    let buf: MutVoidPtr = env.mem.alloc(len.max(1));
    env.mem.bytes_at_mut(buf.cast(), len).copy_from_slice(&bytes);
    msg_class![env; NSData dataWithBytesNoCopy:buf length:len]
}

+ (bool)isValidJSONObject:(id)object {
    matches!(from_ns(env, object), Some(Value::Array(_) | Value::Object(_)))
}

@end

};
