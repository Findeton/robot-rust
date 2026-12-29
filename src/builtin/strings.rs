// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! String operations use Unicode character indices.
use super::*;
use crate::library::KeywordDef as K;

pub(super) fn integer(a: &Args, key: &str, default: i64) -> Result<i64, Failure> {
    let Some(raw) = a.optional(key).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };
    raw.trim().parse().map_err(|_| {
        Failure::fail(format!(
            "ValueError: Argument '{key}' got value '{raw}' that cannot be converted to integer."
        ))
    })
}

pub(super) fn range(a: &Args, len: usize) -> Result<std::ops::Range<usize>, Failure> {
    let index = |n: i64| {
        if n < 0 {
            len.saturating_sub(n.unsigned_abs() as usize)
        } else {
            (n as usize).min(len)
        }
    };
    let start = index(integer(a, "start", 0)?);
    let end = index(integer(a, "end", len as i64)?);
    Ok(start..end.max(start))
}

fn replace(a: &Args, regexp: bool) -> KwResult {
    let text = a.string("string")?;
    let search = a.string("search_for")?;
    let replacement = a.string("replace_with")?;
    let count = usize::try_from(integer(a, "count", -1)?).unwrap_or(usize::MAX);
    if count == 0 {
        return Ok(Value::Str(text));
    }
    if regexp {
        let re = regex::Regex::new(&search).map_err(|e| Failure::fail(e.to_string()))?;
        // Python-style numbered capture references. A literal dollar isn't
        // a capture marker in a Robot replacement.
        let mut replacement_text = String::new();
        let mut chars = replacement.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '$' => replacement_text.push_str("$$"),
                '\\' if chars.peek().is_some_and(char::is_ascii_digit) => {
                    replacement_text.push_str("${");
                    while chars.peek().is_some_and(char::is_ascii_digit) {
                        replacement_text.push(chars.next().unwrap_or_default())
                    }
                    replacement_text.push('}');
                }
                _ => replacement_text.push(c),
            }
        }
        Ok(Value::Str(
            re.replacen(&text, count, replacement_text).into_owned(),
        ))
    } else {
        Ok(Value::Str(text.replacen(&search, &replacement, count)))
    }
}

fn strip(_: &mut Ctx<'_>, a: &Args) -> KwResult {
    let s = a.string("string")?;
    let chars = a.optional("characters");
    let matches = |c: char| {
        chars
            .as_ref()
            .map_or_else(|| c.is_whitespace(), |chars| chars.contains(c))
    };
    let mode = a.string("mode")?;
    Ok(Value::str(match mode.to_ascii_lowercase().as_str(){
        "left"=>s.trim_start_matches(matches),"right"=>s.trim_end_matches(matches),"both"=>s.trim_matches(matches),"none"=>&s,
        _=>return Err(Failure::fail(format!("ValueError: Argument 'mode' got value '{mode}' that cannot be converted to 'left', 'right', 'both' or 'none'.")))
    }))
}

fn check_string(a: &Args, positive: bool) -> KwResult {
    let item = a.get("item")?;
    if matches!(item, Value::Str(_)) == positive {
        return Ok(Value::None);
    }
    Err(Failure::fail(a.optional("msg").unwrap_or_else(|| {
        if positive {
            format!("{} is {}, not a string.", item.repr(), type_name(item))
        } else {
            format!("{} is a string.", item.repr())
        }
    })))
}

fn check_case(a: &Args, upper: bool) -> KwResult {
    let s = a.string("string")?;
    if s.chars()
        .any(|c| c.is_uppercase() == upper && c.is_lowercase() != upper)
        && !s.chars().any(|c| {
            if upper {
                c.is_lowercase()
            } else {
                c.is_uppercase()
            }
        })
    {
        return Ok(Value::None);
    }
    Err(Failure::fail(a.optional("msg").unwrap_or_else(|| {
        format!(
            "{} is not {} case.",
            crate::value::python_repr(&s),
            if upper { "upper" } else { "lower" }
        )
    })))
}

pub(super) fn keywords() -> Vec<K> {
    let split = &["string", "separator=None", "max_split=-1"];
    let replace_spec = &["string", "search_for", "replace_with", "count=-1"];
    let slice = &["string", "start=0", "end=None"];
    vec![
        K::native("Split String", split, |c, a| split_string(c, a, false)),
        K::native("Split String From Right", split, |c, a| {
            split_string(c, a, true)
        }),
        K::native("Split String To Characters", &["string"], |_, a| {
            Ok(Value::List(
                a.string("string")?
                    .chars()
                    .map(|c| Value::str(c.to_string()))
                    .collect(),
            ))
        }),
        K::native("Replace String", replace_spec, |_, a| replace(a, false)),
        K::native("Replace String Using Regexp", replace_spec, |_, a| {
            replace(a, true)
        }),
        K::native("Remove String", &["string", "*removables"], |_, a| {
            let mut text = a.string("string")?;
            for part in &a.varargs {
                text = text.replace(&part.to_robot_string(), "")
            }
            Ok(Value::Str(text))
        }),
        K::native(
            "Remove String Using Regexp",
            &["string", "*patterns"],
            |_, a| {
                let mut text = a.string("string")?;
                for pattern in &a.varargs {
                    let re = regex::Regex::new(&pattern.to_robot_string())
                        .map_err(|e| Failure::fail(e.to_string()))?;
                    text = re.replace_all(&text, "").into_owned();
                }
                Ok(Value::Str(text))
            },
        ),
        K::native("Convert To Lower Case", &["string"], |_, a| {
            Ok(Value::Str(a.string("string")?.to_lowercase()))
        }),
        K::native("Convert To Upper Case", &["string"], |_, a| {
            Ok(Value::Str(a.string("string")?.to_uppercase()))
        }),
        K::native("Fetch From Left", &["string", "marker"], |_, a| {
            let text = a.string("string")?;
            Ok(Value::str(
                text.split(&a.string("marker")?).next().unwrap_or_default(),
            ))
        }),
        K::native("Fetch From Right", &["string", "marker"], |_, a| {
            let text = a.string("string")?;
            Ok(Value::str(
                text.rsplit(&a.string("marker")?).next().unwrap_or_default(),
            ))
        }),
        K::native("Get Substring", slice, |_, a| {
            let text: Vec<_> = a.string("string")?.chars().collect();
            Ok(Value::Str(text[range(a, text.len())?].iter().collect()))
        }),
        K::native("Get Line Count", &["string"], |_, a| {
            Ok(Value::Int(a.string("string")?.lines().count() as i64))
        }),
        K::native("Get Line", &["string", "line_number"], |_, a| {
            let s = a.string("string")?;
            let lines = s.lines().collect::<Vec<_>>();
            let i = integer(a, "line_number", 0)?;
            let index = if i < 0 { lines.len() as i64 + i } else { i };
            lines
                .get(index as usize)
                .map(|s| Value::str(*s))
                .ok_or_else(|| Failure::fail("IndexError: list index out of range"))
        }),
        K::native("Split To Lines", slice, |_, a| {
            let text = a.string("string")?;
            let lines = text.lines().collect::<Vec<_>>();
            Ok(Value::List(
                lines[range(a, lines.len())?]
                    .iter()
                    .map(|s| Value::str(*s))
                    .collect(),
            ))
        }),
        K::native(
            "Strip String",
            &["string", "mode=both", "characters=None"],
            strip,
        ),
        K::native("Should Be String", &["item", "msg=None"], |_, a| {
            check_string(a, true)
        }),
        K::native("Should Not Be String", &["item", "msg=None"], |_, a| {
            check_string(a, false)
        }),
        K::native("Should Be Unicode String", &["item", "msg=None"], |_, a| {
            check_string(a, true)
        }),
        K::native("Should Be Lower Case", &["string", "msg=None"], |_, a| {
            check_case(a, false)
        }),
        K::native("Should Be Upper Case", &["string", "msg=None"], |_, a| {
            check_case(a, true)
        }),
    ]
}
