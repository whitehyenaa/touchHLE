/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSDateFormatter`.
//!
//! Resources:
//! - Apple's [Introduction to Data Formatting Programming Guide For Cocoa](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/DataFormatting/DataFormatting.html)
//! - [Unicode Technical Standard #35](https://unicode.org/reports/tr35/tr35-10.html#Date_Format_Patterns)

use crate::frameworks::core_foundation::time::CFAbsoluteTimeGetGregorianDate;
use crate::frameworks::foundation::{ns_string, NSTimeInterval, NSUInteger};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, ClassExports, HostObject,
    NSZonePtr,
};

struct NSDateFormatterHostObject {
    date_format: Option<id>,
}
impl HostObject for NSDateFormatterHostObject {}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

enum Token {
    Field(char, usize),
    Literal(String),
}

/// Split a UTS #35 pattern into fields (runs of one letter) and literals
/// ('quoted' text, '' for a quote, and non-letters).
fn tokenize(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            let mut lit = String::new();
            i += 1;
            if chars.get(i) == Some(&'\'') {
                out.push(Token::Literal("'".into()));
                i += 1;
                continue;
            }
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        lit.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                lit.push(chars[i]);
                i += 1;
            }
            out.push(Token::Literal(lit));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i] == c {
                i += 1;
            }
            out.push(Token::Field(c, i - start));
        } else {
            out.push(Token::Literal(c.to_string()));
            i += 1;
        }
    }
    out
}

/// (year, month 1-12, day, hour, minute, second, fraction, weekday 0=Sunday)
type Parts = (i64, i64, i64, i64, i64, i64, f64, i64);

fn format_parts(pattern: &str, p: Parts) -> String {
    let (y, mo, d, h, mi, s, frac, wd) = p;
    let mut out = String::new();
    for tok in tokenize(pattern) {
        let (c, n) = match tok {
            Token::Literal(l) => {
                out.push_str(&l);
                continue;
            }
            Token::Field(c, n) => (c, n),
        };
        let num = |v: i64| format!("{v:0n$}");
        out += &match c {
            'y' | 'Y' | 'u' if n == 2 => format!("{:02}", y.rem_euclid(100)),
            'y' | 'Y' | 'u' => num(y),
            'M' | 'L' if n == 3 => MONTHS[(mo - 1) as usize][..3].to_string(),
            'M' | 'L' if n >= 4 => MONTHS[(mo - 1) as usize].to_string(),
            'M' | 'L' => num(mo),
            'd' => num(d),
            'H' => num(h),
            'k' => num(if h == 0 { 24 } else { h }),
            'h' => num(if h % 12 == 0 { 12 } else { h % 12 }),
            'K' => num(h % 12),
            'm' => num(mi),
            's' => num(s),
            'S' => format!("{:0n$}", (frac * 10f64.powi(n as i32)) as i64),
            'a' => (if h < 12 { "AM" } else { "PM" }).to_string(),
            'E' | 'e' | 'c' if n >= 4 => WEEKDAYS[wd as usize].to_string(),
            'E' | 'e' | 'c' => WEEKDAYS[wd as usize][..3].to_string(),
            'Z' | 'X' | 'x' if n >= 4 => "GMT".to_string(),
            'Z' | 'X' | 'x' => "+0000".to_string(),
            'z' | 'v' | 'V' => "GMT".to_string(),
            'G' => "AD".to_string(),
            _ => {
                log!("TODO: NSDateFormatter pattern letter {c:?} x{n}");
                String::new()
            }
        };
    }
    out
}

/// Inverse of `format_parts` for numeric/name fields. None if the string
/// doesn't match the pattern.
fn parse_parts(pattern: &str, text: &str) -> Option<(i64, i64, i64, i64, i64, i64)> {
    let (mut y, mut mo, mut d, mut h, mut mi, mut s) = (2000, 1, 1, 0, 0, 0);
    let mut pm = None;
    let mut rest = text;
    for tok in tokenize(pattern) {
        match tok {
            Token::Literal(l) => rest = rest.strip_prefix(l.as_str())?,
            Token::Field(c, n) => {
                if c == 'a' {
                    pm = Some(rest.get(..2)?.eq_ignore_ascii_case("PM"));
                    rest = &rest[2..];
                    continue;
                }
                if matches!(c, 'M' | 'L' | 'E') && n >= 3 {
                    let names: Vec<&str> = if c == 'E' {
                        WEEKDAYS.to_vec()
                    } else {
                        MONTHS.to_vec()
                    };
                    let idx = names.iter().position(|full| {
                        let name = if n == 3 { &full[..3] } else { full };
                        rest.get(..name.len())
                            .is_some_and(|r| r.eq_ignore_ascii_case(name))
                    })?;
                    rest = &rest[if n == 3 { 3 } else { names[idx].len() }..];
                    if c != 'E' {
                        mo = idx as i64 + 1;
                    }
                    continue;
                }
                if matches!(c, 'Z' | 'z' | 'X' | 'x') {
                    // ponytail: zones are accepted but ignored (all UTC).
                    let len = rest
                        .find(|ch: char| ch.is_whitespace())
                        .unwrap_or(rest.len());
                    rest = &rest[len..];
                    continue;
                }
                // Fixed-width when the pattern says so, greedy digits otherwise.
                let max = if n >= 2 { n } else { usize::MAX };
                let len = rest
                    .chars()
                    .take(max)
                    .take_while(|ch| ch.is_ascii_digit())
                    .count();
                let v: i64 = rest[..len].parse().ok()?;
                rest = &rest[len..];
                match c {
                    'y' | 'Y' | 'u' => y = if n == 2 { 2000 + v } else { v },
                    'M' | 'L' => mo = v,
                    'd' => d = v,
                    'H' | 'k' | 'h' | 'K' => h = v,
                    'm' => mi = v,
                    's' => s = v,
                    _ => (),
                }
            }
        }
    }
    if let Some(pm) = pm {
        h = h % 12 + if pm { 12 } else { 0 };
    }
    rest.is_empty().then_some((y, mo, d, h, mi, s))
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSDateFormatter: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::new(NSDateFormatterHostObject {
        date_format: None,
    });
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (())dealloc {
    if let Some(f) = env.objc.borrow::<NSDateFormatterHostObject>(this).date_format {
        release(env, f);
    }
    env.objc.dealloc_object(this, &mut env.mem)
}

- (())setDateFormat:(id)format { // NSString *
    let date_format: id = msg![env; format copy];
    let old = std::mem::replace(&mut env.objc.borrow_mut::<NSDateFormatterHostObject>(this).date_format, Some(date_format));
    if let Some(old) = old {
        release(env, old);
    }
}
- (id)dateFormat {
    env.objc.borrow::<NSDateFormatterHostObject>(this).date_format.unwrap_or(nil)
}

// ponytail: zones, locales and styles are accepted and ignored (UTC, en_US,
// and a fixed default pattern when no dateFormat is set).
- (())setTimeZone:(id)_time_zone {}
- (())setLocale:(id)_locale {}
- (())setCalendar:(id)_calendar {}
- (())setDateStyle:(NSUInteger)_style {}
- (())setTimeStyle:(NSUInteger)_style {}
- (())setFormatterBehavior:(NSUInteger)_b {}
- (())setLenient:(bool)_lenient {}
- (id)timeZone {
    msg_class![env; NSTimeZone systemTimeZone]
}

- (id)stringFromDate:(id)date {
    if date == nil {
        return nil;
    }
    let pattern = pattern_of(env, this);
    let ti: NSTimeInterval = msg![env; date timeIntervalSinceReferenceDate];
    let g = CFAbsoluteTimeGetGregorianDate(env, ti, nil);
    let days = (ti / 86400.0).floor() as i64;
    let weekday = (days + 1).rem_euclid(7); // 2001-01-01 was a Monday
    let parts = (
        g.year as i64, g.month as i64, g.day as i64, g.hours as i64, g.minutes as i64,
        g.seconds.floor() as i64, g.seconds.fract(), weekday,
    );
    let res = ns_string::from_rust_string(env, format_parts(&pattern, parts));
    autorelease(env, res)
}

- (id)dateFromString:(id)string {
    if string == nil {
        return nil;
    }
    let pattern = pattern_of(env, this);
    let text = ns_string::to_rust_string(env, string).to_string();
    let Some((y, mo, d, h, mi, s)) = parse_parts(&pattern, &text) else {
        log!("NSDateFormatter: {:?} doesn't match {:?}, returning nil", text, pattern);
        return nil;
    };
    let cal: id = msg_class![env; NSCalendar currentCalendar];
    let comps: id = msg_class![env; NSDateComponents new];
    () = msg![env; comps setYear:(y as i32)];
    () = msg![env; comps setMonth:(mo as i32)];
    () = msg![env; comps setDay:(d as i32)];
    () = msg![env; comps setHour:(h as i32)];
    () = msg![env; comps setMinute:(mi as i32)];
    () = msg![env; comps setSecond:(s as i32)];
    let date: id = msg![env; cal dateFromComponents:comps];
    release(env, comps);
    date
}

@end

};

fn pattern_of(env: &mut crate::Environment, this: id) -> String {
    match env
        .objc
        .borrow::<NSDateFormatterHostObject>(this)
        .date_format
    {
        Some(f) => ns_string::to_rust_string(env, f).to_string(),
        None => "yyyy-MM-dd HH:mm:ss".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{format_parts, parse_parts};

    #[test]
    fn formats_and_parses_common_patterns() {
        let p = (2013, 3, 5, 14, 7, 9, 0.25, 2);
        assert_eq!(
            format_parts("yyyy-MM-dd HH:mm:ss", p),
            "2013-03-05 14:07:09"
        );
        assert_eq!(format_parts("y/M/d", p), "2013/3/5");
        assert_eq!(
            format_parts("EEE, dd MMM yyyy hh:mm a 'GMT'", p),
            "Tue, 05 Mar 2013 02:07 PM GMT"
        );
        assert_eq!(
            format_parts("yyyyMMdd'T'HHmmss.SSS", p),
            "20130305T140709.250"
        );
        assert_eq!(format_parts("'it''s' yy", p), "it's 13");
        assert_eq!(
            parse_parts("yyyy-MM-dd HH:mm:ss", "2013-03-05 14:07:09"),
            Some((2013, 3, 5, 14, 7, 9))
        );
        assert_eq!(
            parse_parts("yyyyMMdd", "20130305"),
            Some((2013, 3, 5, 0, 0, 0))
        );
        assert_eq!(
            parse_parts("EEE, dd MMM yyyy hh:mm a", "Tue, 05 Mar 2013 02:07 PM"),
            Some((2013, 3, 5, 14, 7, 0))
        );
        assert_eq!(parse_parts("yyyy-MM-dd", "nonsense"), None);
    }
}
