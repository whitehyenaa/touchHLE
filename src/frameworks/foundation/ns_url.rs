/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSURL`.

use super::ns_string::{from_rust_string, get_static_str, to_rust_string};
use super::NSUInteger;
use crate::fs::{GuestPath, GuestPathBuf};
use crate::mem::MutPtr;
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr,
};
use crate::Environment;
use std::borrow::Cow;

/// It seems like there's two kinds of NSURLs: ones for file paths, and others.
/// So far only the former is implemented (TODO).
enum NSURLHostObject {
    /// This is a file URL. The NSString is a system path (no `file:///`).
    ///
    /// This is a wrapper around NSString so that conversions between NSURL
    /// and NSString, which happen often, can be simple and efficient.
    FileURL {
        ns_string: id,
        // Relative file URL save the working directory at the time of creation
        // At the moment, used in the description selector.
        working_directory: GuestPathBuf,
    },
    /// Non-file URL.
    OtherURL { ns_string: id },
}
impl HostObject for NSURLHostObject {}
impl NSURLHostObject {
    fn is_file(&self) -> bool {
        matches!(self, NSURLHostObject::FileURL { .. })
    }
}

#[derive(Default, Debug, PartialEq)]
struct UrlParts<'a> {
    scheme: Option<&'a str>,
    user: Option<&'a str>,
    password: Option<&'a str>,
    host: Option<&'a str>,
    port: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

/// RFC 3986-style split (no validation, no unescaping).
fn parse_url(s: &str) -> UrlParts<'_> {
    let mut p = UrlParts::default();
    let (rest, fragment) = s.split_once('#').map_or((s, None), |(a, f)| (a, Some(f)));
    p.fragment = fragment;
    let (rest, query) = rest
        .split_once('?')
        .map_or((rest, None), |(a, q)| (a, Some(q)));
    p.query = query;
    let mut rest = rest;
    if let Some((scheme, r)) = rest.split_once(':') {
        if !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            p.scheme = Some(scheme);
            rest = r;
        }
    }
    if let Some(r) = rest.strip_prefix("//") {
        let (auth, path) = r.find('/').map_or((r, ""), |i| (&r[..i], &r[i..]));
        rest = path;
        let host_port = match auth.rsplit_once('@') {
            Some((userinfo, hp)) => {
                let (u, pw) = userinfo
                    .split_once(':')
                    .map_or((userinfo, None), |(u, pw)| (u, Some(pw)));
                p.user = Some(u);
                p.password = pw;
                hp
            }
            None => auth,
        };
        let (host, port) = host_port
            .rsplit_once(':')
            .map_or((host_port, None), |(h, pt)| (h, Some(pt)));
        p.host = Some(host);
        p.port = port;
    }
    p.path = rest;
    p
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSURL: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = NSURLHostObject::FileURL { ns_string: nil, working_directory: env.fs.working_directory().into() };
    env.objc.alloc_object(this, Box::new(host_object), &mut env.mem)
}

+ (id)URLWithString:(id)url { // NSString*
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithString:url];
    autorelease(env, new)
}

+ (id)fileURLWithPath:(id)path { // NSString*
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initFileURLWithPath:path];
    autorelease(env, new)
}

+ (id)fileURLWithPath:(id)path // NSString*
          isDirectory:(bool)is_dir {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initFileURLWithPath:path isDirectory:is_dir];
    autorelease(env, new)
}

- (())dealloc {
    match *env.objc.borrow(this) {
        NSURLHostObject::FileURL { ns_string, .. } => release(env, ns_string),
        NSURLHostObject::OtherURL { ns_string } => release(env, ns_string),
    }
    crate::objc::dispose(env, this)
}

// NSCopying implementation
- (id)copyWithZone:(NSZonePtr)_zone {
    retain(env, this)
}

- (id)initFileURLWithPath:(id)path { // NSString*
    // FIXME: this should guess whether the path is a directory
    msg![env; this initFileURLWithPath:path isDirectory:false]
}

- (id)initFileURLWithPath:(id)path // NSString*
              isDirectory:(bool)_is_dir {
    // FIXME: this does not resolve relative paths to be absolute!
    // TODO: this does not strip the file:/// prefix!
    assert!(!to_rust_string(env, path).starts_with("file:"));
    let path = msg![env; path stringByExpandingTildeInPath];
    let path: id = msg![env; path copy];
    *env.objc.borrow_mut(this) = NSURLHostObject::FileURL { ns_string: path, working_directory: env.fs.working_directory().into() };
    this
}

- (id)initWithString:(id)url { // NSString*
    if url == nil {
        return nil;
    }

    // FIXME: this should parse the URL
    assert!(!to_rust_string(env, url).starts_with("file:")); // TODO
    let url: id = msg![env; url copy];
    *env.objc.borrow_mut(this) = NSURLHostObject::OtherURL { ns_string: url };
    this
}

- (bool)isFileURL {
    match env.objc.borrow(this) {
        NSURLHostObject::FileURL { .. } => true,
        NSURLHostObject::OtherURL { .. } => false,
    }
}

- (id)description {
    match env.objc.borrow(this) {
        NSURLHostObject::FileURL { ns_string, working_directory } => {
            let working_directory = working_directory.as_str().to_string();
            let mut description = to_rust_string(env, *ns_string).to_string().clone();
            if !description.starts_with('/') {
                description = format!("{} -- file://localhost{}", description.trim_start_matches("./"), working_directory );
            }
            let desc = from_rust_string(env, description);
            autorelease(env, desc)
        },
        NSURLHostObject::OtherURL { ns_string } => *ns_string,
    }
}

- (id)path {
    match *env.objc.borrow(this) {
        NSURLHostObject::FileURL { ns_string, .. } => ns_string,
        NSURLHostObject::OtherURL { ns_string } => {
            let s = to_rust_string(env, ns_string).to_string();
            // FIXME: This should do unescaping.
            if s.starts_with('/') {
                return ns_string;
            }
            let path = parse_url(&s).path.to_string();
            let path = from_rust_string(env, path);
            autorelease(env, path)
        },
    }
}

- (id)absoluteString {
    match *env.objc.borrow(this) {
        // FIXME: don't assume URL is already absolute
        NSURLHostObject::FileURL { ns_string, .. } => ns_string,
        // ponytail: relative URLs (no base support) are returned as-is.
        NSURLHostObject::OtherURL { ns_string } => ns_string,
    }
}

// URL components: substrings of "scheme://user:pass@host:port/path?query#fragment".
- (id)scheme {
    if env.objc.borrow::<NSURLHostObject>(this).is_file() {
        return get_static_str(env, "file");
    }
    url_part(env, this, |s| parse_url(s).scheme)
}
- (id)host { url_part(env, this, |s| parse_url(s).host) }
- (id)user { url_part(env, this, |s| parse_url(s).user) }
- (id)password { url_part(env, this, |s| parse_url(s).password) }
- (id)query { url_part(env, this, |s| parse_url(s).query) }
- (id)fragment { url_part(env, this, |s| parse_url(s).fragment) }
- (id)port {
    let s: id = msg![env; this absoluteString];
    let s = to_rust_string(env, s).to_string();
    match parse_url(&s).port.and_then(|p| p.parse::<i32>().ok()) {
        Some(p) => msg_class![env; NSNumber numberWithInt:p],
        None => nil,
    }
}
- (id)relativeString {
    msg![env; this absoluteString]
}
- (id)baseURL {
    nil
}
- (id)lastPathComponent {
    let path: id = msg![env; this path];
    msg![env; path lastPathComponent]
}
- (id)pathExtension {
    let path: id = msg![env; this path];
    msg![env; path pathExtension]
}

- (id)absoluteURL {
    // FIXME: don't assume URL is already absolute
    let &NSURLHostObject::OtherURL { .. } = env.objc.borrow(this) else {
        unimplemented!(); // TODO
    };
    this
}

- (bool)getFileSystemRepresentation:(MutPtr<u8>)buffer
                          maxLength:(NSUInteger)buffer_size {
    let &NSURLHostObject::FileURL { ns_string, .. } = env.objc.borrow(this) else {
        unimplemented!(); // TODO
    };
    msg![env; ns_string getFileSystemRepresentation:buffer maxLength:buffer_size]
}

- (id)URLByAppendingPathComponent:(id)path_component // NSString *
                      isDirectory:(bool)is_directory {
    let &NSURLHostObject::FileURL { ns_string, .. } = env.objc.borrow(this) else {
        unimplemented!(); // TODO
    };
    let mut path: id = msg![env; ns_string stringByAppendingPathComponent:path_component];
    if is_directory {
        path = msg![env; path stringByAppendingString:(get_static_str(env, "/"))];
    }
    msg_class![env; NSURL fileURLWithPath:path]
}

- (id)URLByDeletingLastPathComponent {
    let &NSURLHostObject::FileURL { ns_string, .. } = env.objc.borrow(this) else {
        unimplemented!(); // TODO
    };
    let path: id = msg![env; ns_string stringByDeletingLastPathComponent];
    msg_class![env; NSURL fileURLWithPath:path]
}

// TODO: more constructors, more accessors

@end

// A caching layer a top of NSURL, it's OK to stub
// as we don't have yet a networking support
@implementation NSURLCache: NSObject
+ (id)sharedURLCache {
    // TODO
    nil
}
+ (())setSharedURLCache:(id)_cache {
    // No networking, so nothing would use it.
}
- (id)initWithMemoryCapacity:(NSUInteger)_memory_capacity
                diskCapacity:(NSUInteger)_disk_capacity
                    diskPath:(id)_path { // NSString*
    this
}
- (())removeAllCachedResponses {}
@end

};

/// Substring of the URL's absolute string as an autoreleased NSString, or nil.
fn url_part(env: &mut Environment, url: id, f: impl Fn(&str) -> Option<&str>) -> id {
    let s: id = msg![env; url absoluteString];
    let s = to_rust_string(env, s).to_string();
    match f(&s) {
        Some(part) => {
            let part = from_rust_string(env, part.to_string());
            autorelease(env, part)
        }
        None => nil,
    }
}

/// Shortcut for host code, provides a view of a URL as a path.
/// TODO: Try to avoid allocating a new GuestPathBuf in more cases.
pub fn to_rust_path(env: &mut Environment, url: id) -> Cow<'static, GuestPath> {
    let path_string: id = msg![env; url path];

    match to_rust_string(env, path_string) {
        Cow::Borrowed(path) => Cow::Borrowed(path.as_ref()),
        Cow::Owned(path_buf) => Cow::Owned(path_buf.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_url;

    #[test]
    fn splits_urls() {
        let p = parse_url("https://bob:pw@api.example.com:8080/v1/x.json?a=1&b=2#top");
        assert_eq!(
            (p.scheme, p.user, p.password, p.host, p.port, p.path, p.query, p.fragment),
            (
                Some("https"),
                Some("bob"),
                Some("pw"),
                Some("api.example.com"),
                Some("8080"),
                "/v1/x.json",
                Some("a=1&b=2"),
                Some("top")
            )
        );
        let p = parse_url("http://example.com");
        assert_eq!((p.host, p.port, p.path), (Some("example.com"), None, ""));
        let p = parse_url("weixin://app/wx123/");
        assert_eq!(
            (p.scheme, p.host, p.path),
            (Some("weixin"), Some("app"), "/wx123/")
        );
        assert_eq!(parse_url("/just/a/path").path, "/just/a/path");
    }
}
