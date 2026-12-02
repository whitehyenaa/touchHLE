/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSCalendar` and `NSDateComponents` (Gregorian only).
//!
//! ponytail: all calculations are in UTC; honour NSTimeZone offsets if a game
//! shows wrong local dates.

use super::{NSInteger, NSTimeInterval, NSUInteger};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, ClassExports, HostObject, NSZonePtr,
};
use crate::Environment;

const NSUndefinedDateComponent: NSInteger = NSInteger::MAX;

// NSCalendarUnit bits, and the component slot each one maps to.
const UNITS: [(NSUInteger, usize); 9] = [
    (1 << 1, ERA),
    (1 << 2, YEAR),
    (1 << 3, MONTH),
    (1 << 4, DAY),
    (1 << 5, HOUR),
    (1 << 6, MINUTE),
    (1 << 7, SECOND),
    (1 << 9, WEEKDAY),
    (1 << 13, WEEK_OF_YEAR),
];
const ERA: usize = 0;
const YEAR: usize = 1;
const MONTH: usize = 2;
const DAY: usize = 3;
const HOUR: usize = 4;
const MINUTE: usize = 5;
const SECOND: usize = 6;
const WEEKDAY: usize = 7;
const WEEK_OF_YEAR: usize = 8;

/// Seconds from 1970-01-01 to 2001-01-01 (the NSDate reference date).
const REFERENCE_UNIX: i64 = 978_307_200;

struct NSDateComponentsHostObject {
    fields: [NSInteger; 9],
}
impl HostObject for NSDateComponentsHostObject {}

struct NSCalendarHostObject;
impl HostObject for NSCalendarHostObject {}

/// Days since 1970-01-01 for a proleptic Gregorian date (Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if m <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        m,
        d,
    )
}

/// All fields of a reference-date interval, in UTC.
fn split(t: NSTimeInterval) -> [NSInteger; 9] {
    let unix = t.floor() as i64 + REFERENCE_UNIX;
    let (days, secs) = (unix.div_euclid(86400), unix.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    let weekday = (days + 4).rem_euclid(7) + 1; // 1970-01-01 was a Thursday; Sunday = 1
    let week = (days - days_from_civil(y, 1, 1)) / 7 + 1;
    [
        1,
        y,
        m,
        d,
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        weekday,
        week,
    ]
    .map(|v| v as NSInteger)
}

fn join(y: i64, m: i64, d: i64, secs: i64) -> NSTimeInterval {
    // Normalise out-of-range months (e.g. month 13) like Foundation does.
    let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1);
    ((days_from_civil(y, m, 1) + d - 1) * 86400 + secs - REFERENCE_UNIX) as NSTimeInterval
}

fn interval(env: &mut Environment, date: id) -> NSTimeInterval {
    msg![env; date timeIntervalSinceReferenceDate]
}

fn new_date(env: &mut Environment, t: NSTimeInterval) -> id {
    msg_class![env; NSDate dateWithTimeIntervalSinceReferenceDate:t]
}

fn new_components(env: &mut Environment, fields: [NSInteger; 9]) -> id {
    let comps: id = msg_class![env; NSDateComponents alloc];
    env.objc
        .borrow_mut::<NSDateComponentsHostObject>(comps)
        .fields = fields;
    autorelease(env, comps)
}

fn fields(env: &Environment, comps: id) -> [NSInteger; 9] {
    env.objc.borrow::<NSDateComponentsHostObject>(comps).fields
}

/// Value of a field, treating "undefined" as `default`.
fn get(f: &[NSInteger; 9], i: usize, default: i64) -> i64 {
    if f[i] == NSUndefinedDateComponent {
        default
    } else {
        f[i] as i64
    }
}

fn masked(all: [NSInteger; 9], units: NSUInteger) -> [NSInteger; 9] {
    let mut out = [NSUndefinedDateComponent; 9];
    for (bit, i) in UNITS {
        if units & bit != 0 {
            out[i] = all[i];
        }
    }
    out
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSCalendar: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    env.objc.alloc_object(this, Box::new(NSCalendarHostObject), &mut env.mem)
}
+ (id)currentCalendar {
    let cal: id = msg![env; this alloc];
    let cal: id = msg![env; cal init];
    autorelease(env, cal)
}
+ (id)autoupdatingCurrentCalendar {
    msg![env; this currentCalendar]
}

- (id)initWithCalendarIdentifier:(id)_identifier {
    // ponytail: every calendar is Gregorian.
    this
}
- (id)calendarIdentifier {
    super::ns_string::get_static_str(env, "gregorian")
}
- (NSUInteger)firstWeekday {
    1
}
- (())setFirstWeekday:(NSUInteger)_day {}
- (())setTimeZone:(id)_tz {}
- (())setLocale:(id)_locale {}
- (id)timeZone {
    msg_class![env; NSTimeZone systemTimeZone]
}

- (id)components:(NSUInteger)units fromDate:(id)date {
    let t = interval(env, date);
    new_components(env, masked(split(t), units))
}

- (id)components:(NSUInteger)units fromDate:(id)from toDate:(id)to options:(NSUInteger)_opts {
    let (a, b) = (interval(env, from), interval(env, to));
    let (sign, lo, hi) = if b >= a { (1, a, b) } else { (-1, b, a) };
    let (fa, fb) = (split(lo), split(hi));
    let mut out = [NSUndefinedDateComponent; 9];
    let mut start = lo;
    // Whole years/months first, then the rest as fixed-length units.
    let wants = |bit: NSUInteger| units & bit != 0;
    if wants(1 << 2) || wants(1 << 3) {
        let mut months = (fb[YEAR] as i64 - fa[YEAR] as i64) * 12 + (fb[MONTH] as i64 - fa[MONTH] as i64);
        let secs_a = fa[HOUR] as i64 * 3600 + fa[MINUTE] as i64 * 60 + fa[SECOND] as i64;
        if join(fa[YEAR] as i64, fa[MONTH] as i64 + months, fa[DAY] as i64, secs_a) > hi {
            months -= 1;
        }
        let (years, rem) = if wants(1 << 2) { (months / 12, months % 12) } else { (0, months) };
        if wants(1 << 2) {
            out[YEAR] = (sign * years) as NSInteger;
        }
        let months_used = if wants(1 << 3) { out[MONTH] = (sign * rem) as NSInteger; months } else { years * 12 };
        start = join(fa[YEAR] as i64, fa[MONTH] as i64 + months_used, fa[DAY] as i64, secs_a);
    }
    let mut rest = (hi - start).floor() as i64;
    for (bit, i, len) in [(1 << 4, DAY, 86400), (1 << 5, HOUR, 3600), (1 << 6, MINUTE, 60), (1 << 7, SECOND, 1)] {
        if wants(bit) {
            out[i] = (sign * (rest / len)) as NSInteger;
            rest %= len;
        }
    }
    new_components(env, out)
}

- (id)dateFromComponents:(id)comps {
    let f = fields(env, comps);
    let secs = get(&f, HOUR, 0) * 3600 + get(&f, MINUTE, 0) * 60 + get(&f, SECOND, 0);
    let t = join(get(&f, YEAR, 2001), get(&f, MONTH, 1), get(&f, DAY, 1), secs);
    new_date(env, t)
}

- (id)dateByAddingComponents:(id)comps toDate:(id)date options:(NSUInteger)_opts {
    let f = fields(env, comps);
    let base = split(interval(env, date));
    let secs = base[HOUR] as i64 * 3600 + base[MINUTE] as i64 * 60 + base[SECOND] as i64;
    let months = base[MONTH] as i64 + get(&f, YEAR, 0) * 12 + get(&f, MONTH, 0);
    let t = join(base[YEAR] as i64, months, base[DAY] as i64, secs)
        + (get(&f, DAY, 0) * 86400 + get(&f, HOUR, 0) * 3600 + get(&f, MINUTE, 0) * 60 + get(&f, SECOND, 0)) as f64
        + (interval(env, date).fract());
    new_date(env, t)
}

@end

@implementation NSDateComponents: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host = Box::new(NSDateComponentsHostObject { fields: [NSUndefinedDateComponent; 9] });
    env.objc.alloc_object(this, host, &mut env.mem)
}
- (id)copyWithZone:(NSZonePtr)_zone {
    let f = fields(env, this);
    let new: id = msg_class![env; NSDateComponents alloc];
    env.objc.borrow_mut::<NSDateComponentsHostObject>(new).fields = f;
    new
}

- (NSInteger)era { fields(env, this)[ERA] }
- (NSInteger)year { fields(env, this)[YEAR] }
- (NSInteger)month { fields(env, this)[MONTH] }
- (NSInteger)day { fields(env, this)[DAY] }
- (NSInteger)hour { fields(env, this)[HOUR] }
- (NSInteger)minute { fields(env, this)[MINUTE] }
- (NSInteger)second { fields(env, this)[SECOND] }
- (NSInteger)weekday { fields(env, this)[WEEKDAY] }
- (NSInteger)week { fields(env, this)[WEEK_OF_YEAR] }
- (NSInteger)weekOfYear { fields(env, this)[WEEK_OF_YEAR] }
- (())setEra:(NSInteger)v { set_field(env, this, ERA, v) }
- (())setYear:(NSInteger)v { set_field(env, this, YEAR, v) }
- (())setMonth:(NSInteger)v { set_field(env, this, MONTH, v) }
- (())setDay:(NSInteger)v { set_field(env, this, DAY, v) }
- (())setHour:(NSInteger)v { set_field(env, this, HOUR, v) }
- (())setMinute:(NSInteger)v { set_field(env, this, MINUTE, v) }
- (())setSecond:(NSInteger)v { set_field(env, this, SECOND, v) }
- (())setWeekday:(NSInteger)v { set_field(env, this, WEEKDAY, v) }
- (())setWeek:(NSInteger)v { set_field(env, this, WEEK_OF_YEAR, v) }
- (())setWeekOfYear:(NSInteger)v { set_field(env, this, WEEK_OF_YEAR, v) }
- (())setCalendar:(id)_cal {}
- (())setTimeZone:(id)_tz {}
- (id)calendar { nil }

@end

};

fn set_field(env: &mut Environment, comps: id, i: usize, v: NSInteger) {
    env.objc
        .borrow_mut::<NSDateComponentsHostObject>(comps)
        .fields[i] = v;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip_and_fields() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        // 2001-01-01 00:00:00 UTC was a Monday (weekday 2).
        assert_eq!(split(0.0), [1, 2001, 1, 1, 0, 0, 0, 2, 1]);
        // 2013-03-15 12:34:56 UTC = unix 1363350896.
        let t = (1_363_350_896 - REFERENCE_UNIX) as f64;
        assert_eq!(&split(t)[1..7], &[2013, 3, 15, 12, 34, 56]);
        assert_eq!(join(2013, 3, 15, 12 * 3600 + 34 * 60 + 56), t);
        // Month overflow normalises into the next year.
        assert_eq!(join(2012, 15, 15, 12 * 3600 + 34 * 60 + 56), t);
    }
}
