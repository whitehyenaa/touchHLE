/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Miscellaneous symbols that iOS 5/6-era binaries import and that have no
//! better home yet. Symbol lookup is by name across all host dylibs, so the
//! dylib these live in doesn't matter.

use super::common_crypto::CCCrypt;
use super::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::abi::GuestFunction;
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant, HostDylib};
use crate::mem::MutPtr;
use crate::mem::{ConstPtr, ConstVoidPtr, MutVoidPtr};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr,
};
use crate::Environment;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// (object, key) -> (value, value is owned/retained).
    /// ponytail: entries aren't dropped when the object deallocates, so a
    /// reused address could see a stale value; hook dealloc if that bites.
    static ASSOCIATED: RefCell<HashMap<(id, u32), (id, bool)>> = RefCell::new(HashMap::new());
}

fn objc_setAssociatedObject(
    env: &mut Environment,
    object: id,
    key: ConstVoidPtr,
    value: id,
    policy: u32,
) {
    let owned = policy != 0; // OBJC_ASSOCIATION_ASSIGN = 0
    let value = match policy & 0xff {
        3 if value != nil => msg![env; value copy], // COPY(_NONATOMIC)
        1 if value != nil => retain(env, value),    // RETAIN(_NONATOMIC)
        _ => value,
    };
    let old = ASSOCIATED.with(|a| {
        let mut a = a.borrow_mut();
        if value == nil {
            a.remove(&(object, key.to_bits()))
        } else {
            a.insert((object, key.to_bits()), (value, owned))
        }
    });
    if let Some((old, true)) = old {
        release(env, old);
    }
}

fn objc_getAssociatedObject(_env: &mut Environment, object: id, key: ConstVoidPtr) -> id {
    ASSOCIATED.with(|a| {
        a.borrow()
            .get(&(object, key.to_bits()))
            .map_or(nil, |&(v, _)| v)
    })
}

fn objc_removeAssociatedObjects(env: &mut Environment, object: id) {
    let owned: Vec<id> = ASSOCIATED.with(|a| {
        let mut a = a.borrow_mut();
        let keys: Vec<_> = a.keys().filter(|k| k.0 == object).copied().collect();
        keys.into_iter()
            .filter_map(|k| a.remove(&k))
            .filter(|v| v.1)
            .map(|v| v.0)
            .collect()
    });
    for v in owned {
        release(env, v);
    }
}

fn stack_chk_guard(env: &mut Environment) -> ConstVoidPtr {
    env.mem.alloc_and_write(0x2f5c_7a19u32).cast().cast_const()
}
fn zero_u32(env: &mut Environment) -> ConstVoidPtr {
    env.mem.alloc_and_write(0u32).cast().cast_const()
}
fn alloc_words(env: &mut Environment, words: &[u32]) -> ConstVoidPtr {
    let ptr: MutPtr<u32> = env.mem.alloc((words.len() * 4) as u32).cast();
    for (i, &w) in words.iter().enumerate() {
        env.mem.write(ptr + i as u32, w);
    }
    ptr.cast().cast_const()
}
fn zero_16_bytes(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[0; 4]) // UIEdgeInsetsZero, zeroed callback structs
}
fn zero_32_bytes(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[0; 8])
}
fn transform3d_identity(env: &mut Environment) -> ConstVoidPtr {
    let one = 1.0f32.to_bits();
    #[rustfmt::skip]
    let m = [one, 0, 0, 0,  0, one, 0, 0,  0, 0, one, 0,  0, 0, 0, one];
    alloc_words(env, &m)
}
fn window_level_status_bar(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[1000.0f32.to_bits()])
}
fn location_accuracy_best_for_navigation(env: &mut Environment) -> ConstVoidPtr {
    let bits = (-2.0f64).to_bits();
    alloc_words(env, &[bits as u32, (bits >> 32) as u32])
}
fn cf_null(env: &mut Environment) -> ConstVoidPtr {
    let null: id = msg_class![env; NSNull null];
    env.mem.alloc_and_write(null).cast().cast_const()
}
// AddressBook property IDs (ABPropertyID values from the iOS SDK).
fn ab_first_name(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[0])
}
fn ab_last_name(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[1])
}
fn ab_organization(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[10])
}
fn ab_phone(env: &mut Environment) -> ConstVoidPtr {
    alloc_words(env, &[13])
}

fn __stack_chk_fail(_env: &mut Environment) {
    panic!("Guest stack smashing detected (__stack_chk_fail)");
}

// ponytail: SjLj exception frames are registered by every function with a
// @try/@catch or C++ cleanup, even if nothing throws. We don't support
// throwing, so registration is a no-op and an actual unwind panics.
fn _Unwind_SjLj_Register(_env: &mut Environment, _fc: MutVoidPtr) {}
fn _Unwind_SjLj_Unregister(_env: &mut Environment, _fc: MutVoidPtr) {}
fn _Unwind_SjLj_Resume(_env: &mut Environment, _exc: MutVoidPtr) {
    panic!("Guest exception unwinding (_Unwind_SjLj_Resume) is unsupported");
}
fn objc_begin_catch(_env: &mut Environment, exc: MutVoidPtr) -> MutVoidPtr {
    exc
}
fn objc_end_catch(_env: &mut Environment) {}

/// compiler-rt: double -> int64 (saturating, like the ARM conversion).
fn __fixdfdi(_env: &mut Environment, a: f64) -> i64 {
    a as i64
}
/// No network interfaces: always "not found".
fn if_nametoindex(_env: &mut Environment, _name: ConstVoidPtr) -> u32 {
    0
}

// Compiler runtime integer division helpers. Division by zero is undefined
// behaviour in C; return 0 rather than crash.
fn __divsi3(_env: &mut Environment, a: i32, b: i32) -> i32 {
    a.checked_div(b).unwrap_or(0)
}
fn __modsi3(_env: &mut Environment, a: i32, b: i32) -> i32 {
    a.checked_rem(b).unwrap_or(0)
}
fn __udivsi3(_env: &mut Environment, a: u32, b: u32) -> u32 {
    a.checked_div(b).unwrap_or(0)
}
fn __umodsi3(_env: &mut Environment, a: u32, b: u32) -> u32 {
    a.checked_rem(b).unwrap_or(0)
}
fn __divdi3(_env: &mut Environment, a: i64, b: i64) -> i64 {
    a.checked_div(b).unwrap_or(0)
}
fn __moddi3(_env: &mut Environment, a: i64, b: i64) -> i64 {
    a.checked_rem(b).unwrap_or(0)
}
fn __udivdi3(_env: &mut Environment, a: u64, b: u64) -> u64 {
    a.checked_div(b).unwrap_or(0)
}
fn __umoddi3(_env: &mut Environment, a: u64, b: u64) -> u64 {
    a.checked_rem(b).unwrap_or(0)
}

fn __fixunsdfdi(_env: &mut Environment, a: f64) -> u64 {
    a as u64
}
fn __floatdidf(_env: &mut Environment, a: i64) -> f64 {
    a as f64
}
fn __floatundidf(_env: &mut Environment, a: u64) -> f64 {
    a as f64
}

// Extended attributes: apps set "do not back up" flags. Accept and forget.
fn setxattr(
    _env: &mut Environment,
    _path: ConstPtr<u8>,
    _name: ConstPtr<u8>,
    _value: ConstVoidPtr,
    _size: u32,
    _position: u32,
    _options: i32,
) -> i32 {
    0
}
fn getxattr(
    env: &mut Environment,
    _path: ConstPtr<u8>,
    _name: ConstPtr<u8>,
    _value: MutVoidPtr,
    _size: u32,
    _position: u32,
    _options: i32,
) -> i32 {
    crate::libc::errno::set_errno(env, 93); // ENOATTR
    -1
}
fn utimes(_env: &mut Environment, _path: ConstPtr<u8>, _times: ConstVoidPtr) -> i32 {
    0
}

fn reallocf(env: &mut Environment, ptr: MutVoidPtr, size: u32) -> MutVoidPtr {
    if ptr.is_null() {
        env.mem.alloc(size)
    } else {
        env.mem.realloc(ptr, size)
    }
}

fn bcopy(env: &mut Environment, src: ConstVoidPtr, dst: MutVoidPtr, len: u32) {
    if len == 0 {
        return;
    }
    let bytes = env.mem.bytes_at(src.cast(), len).to_vec();
    env.mem
        .bytes_at_mut(dst.cast(), len)
        .copy_from_slice(&bytes);
}

fn __assert_rtn(
    env: &mut Environment,
    func: ConstPtr<u8>,
    file: ConstPtr<u8>,
    line: i32,
    expr: ConstPtr<u8>,
) {
    let s = |p: ConstPtr<u8>| {
        if p.is_null() {
            String::new()
        } else {
            String::from_utf8_lossy(env.mem.cstr_at(p)).into_owned()
        }
    };
    panic!(
        "Guest assertion failed: ({}) in {} at {}:{}",
        s(expr),
        s(func),
        s(file),
        line
    );
}

fn abort(_env: &mut Environment) {
    panic!("Guest called abort()");
}

fn kill(_env: &mut Environment, pid: i32, sig: i32) -> i32 {
    // sig 0 only probes for existence; anything else from an app is either a
    // crash reporter or self-termination, which we don't emulate.
    if sig != 0 {
        log!("Warning: kill({pid}, {sig}) ignored");
    }
    0
}

// One guest thread runs at a time, so a spinlock is just a flag.
fn OSSpinLockLock(env: &mut Environment, lock: MutPtr<i32>) {
    env.mem.write(lock, 1);
}
fn OSSpinLockTry(env: &mut Environment, lock: MutPtr<i32>) -> bool {
    let free = env.mem.read(lock) == 0;
    if free {
        env.mem.write(lock, 1);
    }
    free
}
fn OSSpinLockUnlock(env: &mut Environment, lock: MutPtr<i32>) {
    env.mem.write(lock, 0);
}

// ponytail: crash reporters/SDKs register to hear about loaded images; we
// don't call back for the images already loaded.
fn _dyld_register_func_for_add_image(_env: &mut Environment, _func: GuestFunction) {}
fn _dyld_register_func_for_remove_image(_env: &mut Environment, _func: GuestFunction) {}

// --- Stubs for system queries that have no meaningful answer here. ---
// CaptiveNetwork: no Wi-Fi info.
fn CNCopySupportedInterfaces(_env: &mut Environment) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn CNCopyCurrentNetworkInfo(_env: &mut Environment, _iface: ConstVoidPtr) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
// Reachability callbacks never fire (network is always "offline").
fn SCNetworkReachabilityScheduleWithRunLoop(
    _env: &mut Environment,
    _t: ConstVoidPtr,
    _rl: ConstVoidPtr,
    _m: ConstVoidPtr,
) -> bool {
    true
}
fn SCNetworkReachabilityUnscheduleFromRunLoop(
    _env: &mut Environment,
    _t: ConstVoidPtr,
    _rl: ConstVoidPtr,
    _m: ConstVoidPtr,
) -> bool {
    true
}
fn SCNetworkReachabilitySetDispatchQueue(
    _env: &mut Environment,
    _t: ConstVoidPtr,
    _q: ConstVoidPtr,
) -> bool {
    true
}
fn SCError(_env: &mut Environment) -> i32 {
    0
}
fn SCErrorString(env: &mut Environment, _status: i32) -> ConstPtr<u8> {
    env.mem.alloc_and_write_cstr(b"Success").cast_const()
}
// Image introspection (crash reporters, anti-tamper): pretend only the app is
// loaded, with no header to inspect.
fn _dyld_image_count(_env: &mut Environment) -> u32 {
    1
}
fn _dyld_get_image_name(env: &mut Environment, _i: u32) -> ConstPtr<u8> {
    let path = env.bundle.executable_path().as_str().to_string();
    env.mem.alloc_and_write_cstr(path.as_bytes()).cast_const()
}
fn _dyld_get_image_header(_env: &mut Environment, _i: u32) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn dladdr(_env: &mut Environment, _addr: ConstVoidPtr, _info: MutVoidPtr) -> i32 {
    0 // not found
}
fn backtrace(_env: &mut Environment, _buf: MutVoidPtr, _size: i32) -> i32 {
    0
}
fn backtrace_symbols(env: &mut Environment, _buf: ConstVoidPtr, _size: i32) -> MutVoidPtr {
    // Caller free()s it; a 0-frame trace is just an empty array.
    env.mem.alloc(4)
}
fn NSVersionOfLinkTimeLibrary(_env: &mut Environment, _name: ConstPtr<u8>) -> i32 {
    -1 // "not linked", the documented failure value
}
fn inet_ntoa(env: &mut Environment, addr: u32) -> ConstPtr<u8> {
    let b = addr.to_le_bytes(); // in_addr is network order in memory
    let s = format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]);
    env.mem.alloc_and_write_cstr(s.as_bytes()).cast_const()
}
// CFNotificationCenter: local center is never posted to by the system here.
fn CFNotificationCenterGetLocalCenter(env: &mut Environment) -> id {
    msg_class![env; NSNotificationCenter defaultCenter]
}
fn CFNotificationCenterAddObserver(
    _env: &mut Environment,
    _c: id,
    _observer: ConstVoidPtr,
    _cb: GuestFunction,
    _name: id,
    _object: ConstVoidPtr,
    _behavior: i32,
) {
    log!("TODO: CFNotificationCenterAddObserver ignored");
}
// Certificates/RSA (SDK payload encryption, TLS pinning): every call fails as
// if the input were invalid, so callers fall back or skip.
const errSecParam: i32 = -50;
fn SecCertificateCreateWithData(
    _env: &mut Environment,
    _a: ConstVoidPtr,
    _data: id,
) -> ConstVoidPtr {
    log!("TODO: SecCertificateCreateWithData -> NULL");
    ConstVoidPtr::null()
}
fn SecCertificateCopyData(_env: &mut Environment, _cert: ConstVoidPtr) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn SecPolicyCreateBasicX509(_env: &mut Environment) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn SecTrustCreateWithCertificates(
    env: &mut Environment,
    _certs: ConstVoidPtr,
    _policies: ConstVoidPtr,
    trust: MutPtr<u32>,
) -> i32 {
    if !trust.is_null() {
        env.mem.write(trust, 0);
    }
    errSecParam
}
fn SecTrustEvaluate(env: &mut Environment, _trust: ConstVoidPtr, result: MutPtr<u32>) -> i32 {
    if !result.is_null() {
        env.mem.write(result, 0); // kSecTrustResultInvalid
    }
    errSecParam
}
fn SecTrustCopyPublicKey(_env: &mut Environment, _trust: ConstVoidPtr) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn SecTrustGetCertificateCount(_env: &mut Environment, _trust: ConstVoidPtr) -> i32 {
    0
}
fn SecTrustGetCertificateAtIndex(
    _env: &mut Environment,
    _trust: ConstVoidPtr,
    _i: i32,
) -> ConstVoidPtr {
    ConstVoidPtr::null()
}
fn SecKeyGetBlockSize(_env: &mut Environment, _key: ConstVoidPtr) -> u32 {
    0
}
fn SecKeyEncrypt(
    _env: &mut Environment,
    _key: ConstVoidPtr,
    _pad: u32,
    _p: ConstVoidPtr,
    _pl: u32,
    _c: MutVoidPtr,
    _cl: MutPtr<u32>,
) -> i32 {
    errSecParam
}
fn SecKeyDecrypt(
    _env: &mut Environment,
    _key: ConstVoidPtr,
    _pad: u32,
    _c: ConstVoidPtr,
    _cl: u32,
    _p: MutVoidPtr,
    _pl: MutPtr<u32>,
) -> i32 {
    errSecParam
}

fn objc_exception_throw(env: &mut Environment, exception: id) {
    let desc: id = msg![env; exception description];
    panic!(
        "Objective-C exception thrown: {}",
        to_rust_string(env, desc)
    );
}
fn objc_exception_rethrow(_env: &mut Environment) {
    panic!("Objective-C exception rethrown");
}
fn objc_terminate(_env: &mut Environment) {
    panic!("objc_terminate()");
}

const CONSTANTS: ConstantExports = &[
    ("___stack_chk_guard", HostConstant::Custom(stack_chk_guard)),
    ("___objc_personality_v0", HostConstant::NullPtr),
    ("_OBJC_EHTYPE_$_NSException", HostConstant::NullPtr),
    ("dyld_stub_binder", HostConstant::NullPtr),
    ("_UIBackgroundTaskInvalid", HostConstant::Custom(zero_u32)),
    // Non-string constants (their storage is the value itself).
    ("___gxx_personality_sj0", HostConstant::NullPtr),
    ("__dispatch_queue_attr_concurrent", HostConstant::NullPtr),
    ("__dispatch_source_type_timer", HostConstant::NullPtr),
    (
        "_CATransform3DIdentity",
        HostConstant::Custom(transform3d_identity),
    ),
    ("_UIEdgeInsetsZero", HostConstant::Custom(zero_16_bytes)),
    ("_UIWindowLevelNormal", HostConstant::Custom(zero_u32)),
    (
        "_UIWindowLevelStatusBar",
        HostConstant::Custom(window_level_status_bar),
    ),
    (
        "_kCFTypeArrayCallBacks",
        HostConstant::Custom(zero_32_bytes),
    ),
    ("_kCFNull", HostConstant::Custom(cf_null)),
    (
        "_kCLLocationAccuracyBestForNavigation",
        HostConstant::Custom(location_accuracy_best_for_navigation),
    ),
    (
        "_kABPersonFirstNameProperty",
        HostConstant::Custom(ab_first_name),
    ),
    (
        "_kABPersonLastNameProperty",
        HostConstant::Custom(ab_last_name),
    ),
    (
        "_kABPersonOrganizationProperty",
        HostConstant::Custom(ab_organization),
    ),
    ("_kABPersonPhoneProperty", HostConstant::Custom(ab_phone)),
    // Keychain (Security.framework), with Apple's actual string values.
    ("_kSecClass", HostConstant::NSString("class")),
    ("_kSecClassGenericPassword", HostConstant::NSString("genp")),
    ("_kSecAttrAccessGroup", HostConstant::NSString("agrp")),
    ("_kSecAttrAccessible", HostConstant::NSString("pdmn")),
    (
        "_kSecAttrAccessibleAfterFirstUnlock",
        HostConstant::NSString("ck"),
    ),
    ("_kSecAttrAccount", HostConstant::NSString("acct")),
    ("_kSecAttrDescription", HostConstant::NSString("desc")),
    ("_kSecAttrGeneric", HostConstant::NSString("gena")),
    ("_kSecAttrLabel", HostConstant::NSString("labl")),
    ("_kSecAttrService", HostConstant::NSString("svce")),
    ("_kSecMatchLimit", HostConstant::NSString("m_Limit")),
    ("_kSecMatchLimitAll", HostConstant::NSString("m_LimitAll")),
    ("_kSecMatchLimitOne", HostConstant::NSString("m_LimitOne")),
    (
        "_kSecReturnAttributes",
        HostConstant::NSString("r_Attributes"),
    ),
    ("_kSecReturnData", HostConstant::NSString("r_Data")),
    ("_kSecValueData", HostConstant::NSString("v_Data")),
    // String constants whose exact value only matters as a dictionary key.
    (
        "_ALAssetPropertyDate",
        HostConstant::NSString("ALAssetPropertyDate"),
    ),
    (
        "_ALAssetPropertyType",
        HostConstant::NSString("ALAssetPropertyType"),
    ),
    (
        "_ALAssetsGroupPropertyName",
        HostConstant::NSString("ALAssetsGroupPropertyName"),
    ),
    (
        "_ALAssetTypePhoto",
        HostConstant::NSString("ALAssetTypePhoto"),
    ),
    (
        "_AVLayerVideoGravityResizeAspect",
        HostConstant::NSString("AVLayerVideoGravityResizeAspect"),
    ),
    ("_AVMediaTypeVideo", HostConstant::NSString("vide")),
    (
        "_AVPlayerItemDidPlayToEndTimeNotification",
        HostConstant::NSString("AVPlayerItemDidPlayToEndTimeNotification"),
    ),
    (
        "_CTRadioAccessTechnologyGPRS",
        HostConstant::NSString("CTRadioAccessTechnologyGPRS"),
    ),
    ("_kCAFillRuleEvenOdd", HostConstant::NSString("even-odd")),
    (
        "_kCAGravityResizeAspect",
        HostConstant::NSString("resizeAspect"),
    ),
    ("_kCALineCapRound", HostConstant::NSString("round")),
    ("_kCALineJoinRound", HostConstant::NSString("round")),
    (
        "_kCFStringTransformToLatin",
        HostConstant::NSString("Any-Latin"),
    ),
    (
        "_kCGImagePropertyPixelHeight",
        HostConstant::NSString("PixelHeight"),
    ),
    (
        "_kCGImagePropertyPixelWidth",
        HostConstant::NSString("PixelWidth"),
    ),
    (
        "_kCGImageSourceCreateThumbnailFromImageAlways",
        HostConstant::NSString("kCGImageSourceCreateThumbnailFromImageAlways"),
    ),
    (
        "_kCGImageSourceCreateThumbnailWithTransform",
        HostConstant::NSString("kCGImageSourceCreateThumbnailWithTransform"),
    ),
    (
        "_kCGImageSourceThumbnailMaxPixelSize",
        HostConstant::NSString("kCGImageSourceThumbnailMaxPixelSize"),
    ),
    ("_kCNNetworkInfoKeyBSSID", HostConstant::NSString("BSSID")),
    ("_kCTFontAttributeName", HostConstant::NSString("NSFont")),
    (
        "_kCTForegroundColorAttributeName",
        HostConstant::NSString("CTForegroundColor"),
    ),
    ("_kCTKernAttributeName", HostConstant::NSString("NSKern")),
    (
        "_kCTParagraphStyleAttributeName",
        HostConstant::NSString("NSParagraphStyle"),
    ),
    (
        "_kCTStrokeWidthAttributeName",
        HostConstant::NSString("NSStrokeWidth"),
    ),
    (
        "_kCTUnderlineColorAttributeName",
        HostConstant::NSString("CTUnderlineColor"),
    ),
    (
        "_kCTUnderlineStyleAttributeName",
        HostConstant::NSString("NSUnderline"),
    ),
    (
        "_NSFileCreationDate",
        HostConstant::NSString("NSFileCreationDate"),
    ),
    (
        "_NSFileExtensionHidden",
        HostConstant::NSString("NSFileExtensionHidden"),
    ),
    (
        "_NSFileSystemSize",
        HostConstant::NSString("NSFileSystemSize"),
    ),
    ("_NSHTTPCookieDomain", HostConstant::NSString("Domain")),
    ("_NSHTTPCookieName", HostConstant::NSString("Name")),
    ("_NSHTTPCookiePath", HostConstant::NSString("Path")),
    ("_NSHTTPCookieValue", HostConstant::NSString("Value")),
    ("_NSHTTPCookieVersion", HostConstant::NSString("Version")),
    (
        "_NSKeyValueChangeNotificationIsPriorKey",
        HostConstant::NSString("notificationIsPrior"),
    ),
    (
        "_NSUnderlineStyleAttributeName",
        HostConstant::NSString("NSUnderline"),
    ),
    ("_NSURLNameKey", HostConstant::NSString("NSURLNameKey")),
    (
        "_UIApplicationDidChangeStatusBarOrientationNotification",
        HostConstant::NSString("UIApplicationDidChangeStatusBarOrientationNotification"),
    ),
    (
        "_UIApplicationLaunchOptionsSourceApplicationKey",
        HostConstant::NSString("UIApplicationLaunchOptionsSourceApplicationKey"),
    ),
    (
        "_UIApplicationLaunchOptionsURLKey",
        HostConstant::NSString("UIApplicationLaunchOptionsURLKey"),
    ),
    (
        "_UIApplicationStatusBarFrameUserInfoKey",
        HostConstant::NSString("UIApplicationStatusBarFrameUserInfoKey"),
    ),
    (
        "_UIApplicationWillChangeStatusBarFrameNotification",
        HostConstant::NSString("UIApplicationWillChangeStatusBarFrameNotification"),
    ),
    (
        "_UIApplicationWillChangeStatusBarOrientationNotification",
        HostConstant::NSString("UIApplicationWillChangeStatusBarOrientationNotification"),
    ),
    (
        "_UIImagePickerControllerOriginalImage",
        HostConstant::NSString("UIImagePickerControllerOriginalImage"),
    ),
    (
        "_UIKeyboardFrameBeginUserInfoKey",
        HostConstant::NSString("UIKeyboardFrameBeginUserInfoKey"),
    ),
    (
        "_UITableViewIndexSearch",
        HostConstant::NSString("{search}"),
    ),
    (
        "_UITextAttributeTextColor",
        HostConstant::NSString("UITextAttributeTextColor"),
    ),
    (
        "_UITextAttributeTextShadowOffset",
        HostConstant::NSString("UITextAttributeTextShadowOffset"),
    ),
    (
        "_UITextViewTextDidChangeNotification",
        HostConstant::NSString("UITextViewTextDidChangeNotification"),
    ),
    (
        "_NSUnderlyingErrorKey",
        HostConstant::NSString("NSUnderlyingError"),
    ),
    ("_NSURLErrorKey", HostConstant::NSString("NSURL")),
    ("_NSGregorianCalendar", HostConstant::NSString("gregorian")),
    (
        "_AVAudioSessionPortBuiltInSpeaker",
        HostConstant::NSString("Speaker"),
    ),
    (
        "_AVAudioSessionPortHeadphones",
        HostConstant::NSString("Headphones"),
    ),
    (
        "_CTRadioAccessTechnologyDidChangeNotification",
        HostConstant::NSString("kCTRadioAccessTechnologyDidChangeNotification"),
    ),
    (
        "_UIApplicationDidChangeStatusBarFrameNotification",
        HostConstant::NSString("UIApplicationDidChangeStatusBarFrameNotification"),
    ),
    (
        "_SKStoreProductParameterITunesItemIdentifier",
        HostConstant::NSString("id"),
    ),
    (
        "_UITransitionContextFromViewControllerKey",
        HostConstant::NSString("UITransitionContextFromViewControllerKey"),
    ),
    (
        "_UITransitionContextToViewControllerKey",
        HostConstant::NSString("UITransitionContextToViewControllerKey"),
    ),
    // String constants CE1n4 links against; unbound ones read as NULL and
    // crash when used (e.g. the share button reads SLServiceTypeFacebook).
    (
        "_SLServiceTypeFacebook",
        HostConstant::NSString("com.apple.social.facebook"),
    ),
    (
        "_SLServiceTypeTwitter",
        HostConstant::NSString("com.apple.social.twitter"),
    ),
    (
        "_SLServiceTypeSinaWeibo",
        HostConstant::NSString("com.apple.social.sinaweibo"),
    ),
    (
        "_NSURLErrorDomain",
        HostConstant::NSString("NSURLErrorDomain"),
    ),
    (
        "_NSURLErrorFailingURLErrorKey",
        HostConstant::NSString("NSErrorFailingURLKey"),
    ),
    (
        "_NSLocalizedRecoverySuggestionErrorKey",
        HostConstant::NSString("NSLocalizedRecoverySuggestion"),
    ),
    (
        "_NSStreamDataWrittenToMemoryStreamKey",
        HostConstant::NSString("kCFStreamPropertyDataWritten"),
    ),
    (
        "_NSStreamFileCurrentOffsetKey",
        HostConstant::NSString("kCFStreamPropertyFileCurrentOffset"),
    ),
    (
        "_kCFStreamPropertyShouldCloseNativeSocket",
        HostConstant::NSString("kCFStreamPropertyShouldCloseNativeSocket"),
    ),
    (
        "_NSURLAuthenticationMethodClientCertificate",
        HostConstant::NSString("NSURLAuthenticationMethodClientCertificate"),
    ),
    (
        "_NSURLAuthenticationMethodServerTrust",
        HostConstant::NSString("NSURLAuthenticationMethodServerTrust"),
    ),
    (
        "_UIKeyboardFrameEndUserInfoKey",
        HostConstant::NSString("UIKeyboardFrameEndUserInfoKey"),
    ),
    (
        "_kCFBundleIdentifierKey",
        HostConstant::NSString("CFBundleIdentifier"),
    ),
    (
        "_kUTTagClassFilenameExtension",
        HostConstant::NSString("public.filename-extension"),
    ),
    (
        "_kUTTagClassMIMEType",
        HostConstant::NSString("public.mime-type"),
    ),
    ("_NSLocaleCurrencyCode", HostConstant::NSString("currency")),
    (
        "_kSecTrustInfoExtendedValidationKey",
        HostConstant::NSString("TrustExtendedValidation"),
    ),
    ("_NSKeyValueChangeNewKey", HostConstant::NSString("new")),
    ("_NSFontAttributeName", HostConstant::NSString("NSFont")),
    (
        "_NSForegroundColorAttributeName",
        HostConstant::NSString("NSColor"),
    ),
    (
        "_NSParagraphStyleAttributeName",
        HostConstant::NSString("NSParagraphStyle"),
    ),
    ("_NSShadowAttributeName", HostConstant::NSString("NSShadow")),
    ("_AVFormatIDKey", HostConstant::NSString("AVFormatIDKey")),
    (
        "_AVSampleRateKey",
        HostConstant::NSString("AVSampleRateKey"),
    ),
    (
        "_AVNumberOfChannelsKey",
        HostConstant::NSString("AVNumberOfChannelsKey"),
    ),
    (
        "_AVLinearPCMBitDepthKey",
        HostConstant::NSString("AVLinearPCMBitDepthKey"),
    ),
    (
        "_AVLinearPCMIsBigEndianKey",
        HostConstant::NSString("AVLinearPCMIsBigEndianKey"),
    ),
    (
        "_AVLinearPCMIsFloatKey",
        HostConstant::NSString("AVLinearPCMIsFloatKey"),
    ),
];

const FUNCTIONS: FunctionExports = &[
    export_c_func!(__stack_chk_fail()),
    export_c_func!(_Unwind_SjLj_Register(_)),
    export_c_func!(_Unwind_SjLj_Unregister(_)),
    export_c_func!(_Unwind_SjLj_Resume(_)),
    export_c_func!(objc_begin_catch(_)),
    export_c_func!(objc_end_catch()),
    export_c_func!(__fixdfdi(_)),
    export_c_func!(__fixunsdfdi(_)),
    export_c_func!(if_nametoindex(_)),
    export_c_func!(CCCrypt()),
    export_c_func!(__divsi3(_, _)),
    export_c_func!(__modsi3(_, _)),
    export_c_func!(__udivsi3(_, _)),
    export_c_func!(__umodsi3(_, _)),
    export_c_func!(__divdi3(_, _)),
    export_c_func!(__moddi3(_, _)),
    export_c_func!(__udivdi3(_, _)),
    export_c_func!(__umoddi3(_, _)),
    export_c_func!(objc_setAssociatedObject(_, _, _, _)),
    export_c_func!(objc_getAssociatedObject(_, _)),
    export_c_func!(objc_removeAssociatedObjects(_)),
    export_c_func!(SecItemAdd(_, _)),
    export_c_func!(SecItemCopyMatching(_, _)),
    export_c_func!(SecItemUpdate(_, _)),
    export_c_func!(SecItemDelete(_)),
    export_c_func!(__floatdidf(_)),
    export_c_func!(__floatundidf(_)),
    export_c_func!(setxattr(_, _, _, _, _, _)),
    export_c_func!(getxattr(_, _, _, _, _, _)),
    export_c_func!(utimes(_, _)),
    export_c_func!(reallocf(_, _)),
    export_c_func!(bcopy(_, _, _)),
    export_c_func!(__assert_rtn(_, _, _, _)),
    export_c_func!(abort()),
    export_c_func!(kill(_, _)),
    export_c_func!(OSSpinLockLock(_)),
    export_c_func!(OSSpinLockTry(_)),
    export_c_func!(OSSpinLockUnlock(_)),
    export_c_func!(_dyld_register_func_for_add_image(_)),
    export_c_func!(_dyld_register_func_for_remove_image(_)),
    export_c_func!(CNCopySupportedInterfaces()),
    export_c_func!(CNCopyCurrentNetworkInfo(_)),
    export_c_func!(SCNetworkReachabilityScheduleWithRunLoop(_, _, _)),
    export_c_func!(SCNetworkReachabilityUnscheduleFromRunLoop(_, _, _)),
    export_c_func!(SCNetworkReachabilitySetDispatchQueue(_, _)),
    export_c_func!(SCError()),
    export_c_func!(SCErrorString(_)),
    export_c_func!(_dyld_image_count()),
    export_c_func!(_dyld_get_image_name(_)),
    export_c_func!(_dyld_get_image_header(_)),
    export_c_func!(dladdr(_, _)),
    export_c_func!(backtrace(_, _)),
    export_c_func!(backtrace_symbols(_, _)),
    export_c_func!(NSVersionOfLinkTimeLibrary(_)),
    export_c_func!(inet_ntoa(_)),
    export_c_func!(CFNotificationCenterGetLocalCenter()),
    export_c_func!(CFNotificationCenterAddObserver(_, _, _, _, _, _)),
    export_c_func!(SecCertificateCreateWithData(_, _)),
    export_c_func!(SecCertificateCopyData(_)),
    export_c_func!(SecPolicyCreateBasicX509()),
    export_c_func!(SecTrustCreateWithCertificates(_, _, _)),
    export_c_func!(SecTrustEvaluate(_, _)),
    export_c_func!(SecTrustCopyPublicKey(_)),
    export_c_func!(SecTrustGetCertificateCount(_)),
    export_c_func!(SecTrustGetCertificateAtIndex(_, _)),
    export_c_func!(SecKeyGetBlockSize(_)),
    export_c_func!(SecKeyEncrypt(_, _, _, _, _, _)),
    export_c_func!(SecKeyDecrypt(_, _, _, _, _, _)),
    export_c_func!(objc_exception_throw(_)),
    export_c_func!(objc_exception_rethrow()),
    export_c_func!(objc_terminate()),
];

// --- Keychain (Security.framework SecItem*), in memory only. ---
// ponytail: items live for the session; persist to the sandbox if a game
// needs keychain data to survive restarts.
const ERR_SEC_SUCCESS: i32 = 0;
const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
const KEYCHAIN_MATCH_KEYS: [&str; 5] = ["class", "svce", "acct", "agrp", "gena"];

thread_local! {
    static KEYCHAIN: RefCell<Vec<id>> = const { RefCell::new(Vec::new()) };
}

fn dict_get(env: &mut Environment, dict: id, key: &'static str) -> id {
    let key = get_static_str(env, key);
    msg![env; dict objectForKey:key]
}

fn keychain_find(env: &mut Environment, query: id) -> Option<usize> {
    let items = KEYCHAIN.with(|k| k.borrow().clone());
    'items: for (i, item) in items.into_iter().enumerate() {
        for key in KEYCHAIN_MATCH_KEYS {
            let wanted = dict_get(env, query, key);
            if wanted == nil {
                continue;
            }
            let have = dict_get(env, item, key);
            let equal: bool = have != nil && msg![env; wanted isEqual:have];
            if !equal {
                continue 'items;
            }
        }
        return Some(i);
    }
    None
}

fn SecItemAdd(env: &mut Environment, attributes: id, result: MutPtr<id>) -> i32 {
    if keychain_find(env, attributes).is_some() {
        return ERR_SEC_DUPLICATE_ITEM;
    }
    let item: id = msg![env; attributes mutableCopy];
    KEYCHAIN.with(|k| k.borrow_mut().push(item));
    if !result.is_null() {
        env.mem.write(result, nil);
    }
    ERR_SEC_SUCCESS
}

fn SecItemCopyMatching(env: &mut Environment, query: id, result: MutPtr<id>) -> i32 {
    let Some(i) = keychain_find(env, query) else {
        return ERR_SEC_ITEM_NOT_FOUND;
    };
    let item = KEYCHAIN.with(|k| k.borrow()[i]);
    if !result.is_null() {
        let wants_attrs = dict_get(env, query, "r_Attributes");
        let wants_attrs: bool = wants_attrs != nil && msg![env; wants_attrs boolValue];
        // "Copy" rule: the caller owns the result.
        let out: id = if wants_attrs {
            msg![env; item mutableCopy]
        } else {
            let data = dict_get(env, item, "v_Data");
            if data == nil {
                nil
            } else {
                retain(env, data)
            }
        };
        env.mem.write(result, out);
    }
    ERR_SEC_SUCCESS
}

fn SecItemUpdate(env: &mut Environment, query: id, attributes: id) -> i32 {
    let Some(i) = keychain_find(env, query) else {
        return ERR_SEC_ITEM_NOT_FOUND;
    };
    let item = KEYCHAIN.with(|k| k.borrow()[i]);
    () = msg![env; item addEntriesFromDictionary:attributes];
    ERR_SEC_SUCCESS
}

fn SecItemDelete(env: &mut Environment, query: id) -> i32 {
    let mut found = false;
    while let Some(i) = keychain_find(env, query) {
        let item = KEYCHAIN.with(|k| k.borrow_mut().remove(i));
        release(env, item);
        found = true;
    }
    if found {
        ERR_SEC_SUCCESS
    } else {
        ERR_SEC_ITEM_NOT_FOUND
    }
}

struct NSUUIDHostObject {
    bytes: [u8; 16],
}
impl HostObject for NSUUIDHostObject {}

thread_local! {
    static AD_MANAGER: std::cell::Cell<id> = const { std::cell::Cell::new(nil) };
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSUUID: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host = Box::new(NSUUIDHostObject { bytes: [0; 16] });
    env.objc.alloc_object(this, host, &mut env.mem)
}
+ (id)UUID {
    let new: id = msg![env; this new];
    autorelease(env, new)
}
- (id)init {
    env.objc.borrow_mut::<NSUUIDHostObject>(this).bytes = uuid::Uuid::new_v4().into_bytes();
    this
}
- (id)initWithUUIDString:(id)string {
    let s = to_rust_string(env, string);
    match uuid::Uuid::try_parse(&s) {
        Ok(u) => {
            env.objc.borrow_mut::<NSUUIDHostObject>(this).bytes = u.into_bytes();
            this
        }
        Err(_) => {
            release(env, this);
            nil
        }
    }
}
- (id)UUIDString {
    let bytes = env.objc.borrow::<NSUUIDHostObject>(this).bytes;
    let s = uuid::Uuid::from_bytes(bytes).hyphenated().encode_upper(&mut uuid::Uuid::encode_buffer()).to_string();
    let s = from_rust_string(env, s);
    autorelease(env, s)
}
- (())getUUIDBytes:(MutPtr<u8>)out {
    let bytes = env.objc.borrow::<NSUUIDHostObject>(this).bytes;
    env.mem.bytes_at_mut(out, 16).copy_from_slice(&bytes);
}
- (id)copyWithZone:(NSZonePtr)_zone {
    retain(env, this)
}

@end

// AdSupport. Tracking is reported off, with the all-zero identifier iOS
// returns in that case.
@implementation ASIdentifierManager: NSObject

+ (id)sharedManager {
    let existing = AD_MANAGER.with(|m| m.get());
    if existing != nil {
        return existing;
    }
    let new: id = msg![env; this new];
    AD_MANAGER.with(|m| m.set(new));
    new
}
- (bool)isAdvertisingTrackingEnabled {
    false
}
- (id)advertisingIdentifier {
    let zero = get_static_str(env, "00000000-0000-0000-0000-000000000000");
    let uuid: id = msg_class![env; NSUUID alloc];
    let uuid: id = msg![env; uuid initWithUUIDString:zero];
    autorelease(env, uuid)
}

@end

};

pub const DYLIB: HostDylib = HostDylib {
    path: "/usr/lib/touchHLE_ios6_compat.dylib",
    aliases: &[],
    class_exports: &[CLASSES],
    constant_exports: &[CONSTANTS],
    function_exports: &[FUNCTIONS],
};
