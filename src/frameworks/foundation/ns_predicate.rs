/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSPredicate`.
//!
//! ponytail: only string comparisons against `self`, OR-joined:
//! `self <BEGINSWITH|ENDSWITH|CONTAINS|MATCHES|==>[c] <%@|'literal'>`.
//! Add a real parser when an app needs key paths, AND, or numbers.

use super::ns_string::{from_rust_string, to_rust_string};
use crate::objc::{autorelease, id, nil, objc_classes, ClassExports, HostObject};
use crate::Environment;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    BeginsWith,
    EndsWith,
    Contains,
    Matches,
    Equal,
}

struct Clause {
    op: Op,
    case_insensitive: bool,
    operand: String,
    regex: Option<regex_lite::Regex>,
}

struct NSPredicateHostObject {
    clauses: Vec<Clause>,
}
impl HostObject for NSPredicateHostObject {}

/// Parse `format`, pulling `%@` operands from `next_arg`.
fn parse(format: &str, mut next_arg: impl FnMut() -> String) -> Result<Vec<Clause>, String> {
    let mut clauses = Vec::new();
    for clause in format.split(" OR ") {
        let rest = clause
            .trim()
            .strip_prefix("self ")
            .or_else(|| clause.trim().strip_prefix("SELF "))
            .ok_or("only `self` comparisons are supported")?
            .trim_start();
        let (op_str, rest) = rest.split_once(' ').ok_or("missing operand")?;
        let (op_name, case_insensitive) = match op_str.strip_suffix("[c]") {
            Some(name) => (name, true),
            None => (op_str, false),
        };
        let op = match op_name.to_uppercase().as_str() {
            "BEGINSWITH" => Op::BeginsWith,
            "ENDSWITH" => Op::EndsWith,
            "CONTAINS" => Op::Contains,
            "MATCHES" => Op::Matches,
            "==" | "=" => Op::Equal,
            other => return Err(format!("unsupported operator {other}")),
        };
        let rest = rest.trim();
        let operand = if rest == "%@" {
            next_arg()
        } else if let Some(lit) = rest
            .strip_prefix('\'')
            .and_then(|r| r.strip_suffix('\''))
            .or_else(|| rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')))
        {
            lit.replace("\\\\", "\\")
        } else {
            return Err(format!("unsupported operand {rest}"));
        };
        let regex = if op == Op::Matches {
            // MATCHES must match the whole string.
            let pattern = format!(
                "{}^(?:{operand})$",
                if case_insensitive { "(?i)" } else { "" }
            );
            Some(regex_lite::Regex::new(&pattern).map_err(|e| e.to_string())?)
        } else {
            None
        };
        clauses.push(Clause {
            op,
            case_insensitive,
            operand,
            regex,
        });
    }
    Ok(clauses)
}

fn evaluate(clauses: &[Clause], value: &str) -> bool {
    clauses.iter().any(|c| {
        if let Some(re) = &c.regex {
            return re.is_match(value);
        }
        let (value, operand) = if c.case_insensitive {
            (value.to_lowercase(), c.operand.to_lowercase())
        } else {
            (value.to_string(), c.operand.clone())
        };
        match c.op {
            Op::BeginsWith => value.starts_with(&operand),
            Op::EndsWith => value.ends_with(&operand),
            Op::Contains => value.contains(&operand),
            Op::Equal => value == operand,
            Op::Matches => unreachable!(),
        }
    })
}

/// Evaluate `predicate` against `object` (only strings are supported).
pub fn evaluate_with_object(env: &mut Environment, predicate: id, object: id) -> bool {
    if object == nil {
        return false;
    }
    let value = to_rust_string(env, object).to_string();
    evaluate(
        &env.objc.borrow::<NSPredicateHostObject>(predicate).clauses,
        &value,
    )
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSPredicate: NSObject

+ (id)predicateWithFormat:(id)format, // NSString*
                          ...args {
    let format_str = to_rust_string(env, format).to_string();
    let mut args = args.start();
    let clauses = parse(&format_str, || {
        let arg: id = args.next(env);
        to_rust_string(env, arg).to_string()
    })
    .unwrap_or_else(|e| panic!("Unsupported NSPredicate format {format_str:?}: {e}"));
    let new = env.objc.alloc_object(this, Box::new(NSPredicateHostObject { clauses }), &mut env.mem);
    autorelease(env, new)
}

- (bool)evaluateWithObject:(id)object {
    evaluate_with_object(env, this, object)
}

- (id)predicateFormat {
    let desc = format!("NSPredicate({} clauses)", env.objc.borrow::<NSPredicateHostObject>(this).clauses.len());
    let s = from_rust_string(env, desc);
    autorelease(env, s)
}

@end

};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_predicates() {
        let mut args = vec!["Car".to_string(), "bmw".to_string()].into_iter();
        let begins = parse("self BEGINSWITH[c] %@ OR self BEGINSWITH[c] %@", || {
            args.next().unwrap()
        })
        .unwrap();
        assert!(evaluate(&begins, "car_1.png"));
        assert!(evaluate(&begins, "BMW_x"));
        assert!(!evaluate(&begins, "xcar"));

        // As stored in the binary: backslashes are doubled inside the literal.
        let matches = parse(
            r"self MATCHES '^[^_]+_[^_]+_[^\\.]+\\.(jpg|png)$'",
            || unreachable!(),
        )
        .unwrap();
        assert!(evaluate(&matches, "scene_1_front.jpg"));
        assert!(!evaluate(&matches, "scene_1.jpg"));
        assert!(!evaluate(&matches, "scene_1_front.gif"));
    }
}
