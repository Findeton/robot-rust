// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The parts of Robot's standard `BuiltIn` and `String` libraries the test data uses.

mod collections;
mod strings;
use crate::exec::{Ctx, Frame, Runner};
use crate::library::{
    no_state, Args, Failure, FailureKind, KeywordDef, KwResult, LibraryDef, Scope,
};
use crate::names::normalize;
use crate::value::Value;
pub(crate) use collections::collections;

/// Whether a library is one of the standard ones searched after imported libraries.
pub fn is_standard(name: &str) -> bool {
    matches!(name, "BuiltIn" | "String" | "Collections")
}

fn evaluate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expression = args.string("expression")?;
    ctx.evaluate(&expression)
}

fn fatal_error(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args
        .optional("msg")
        .unwrap_or_else(|| "AssertionError".into());
    Err(Failure {
        message,
        kind: FailureKind::Fatal,
    })
}

fn fail(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    Err(Failure::fail(
        args.optional("msg")
            .unwrap_or_else(|| "AssertionError".into()),
    ))
}

fn skip(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args
        .optional("msg")
        .unwrap_or_else(|| "Skipped with Skip keyword.".into());
    Err(Failure {
        message,
        kind: FailureKind::Skip,
    })
}

fn no_operation(_ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    Ok(Value::None)
}

fn log(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let raw = args.get("message")?;
    let fmt = args.string("formatter")?;
    let message = match fmt.as_str() {
        "repr" => raw.repr(),
        "ascii" => raw
            .repr()
            .chars()
            .map(|c| match c as u32 {
                0..=127 => c.to_string(),
                i @ 128..=255 => format!("\\x{i:02x}"),
                i @ 256..=65535 => format!("\\u{i:04x}"),
                i => format!("\\U{i:08x}"),
            })
            .collect(),
        "type" => type_name(raw).into(),
        "len" => match raw {
            Value::List(v) => v.len(),
            Value::Dict(v) => v.len(),
            Value::Tuple(v) => v.len(),
            Value::TypedDict(v) => v.len(),
            Value::Str(v) => v.chars().count(),
            _ => return Err(Failure::fail("Message has no length.")),
        }
        .to_string(),
        "str"
            if args
                .optional("repr")
                .is_some_and(|r| r != "DEPRECATED" && robot_bool(&r)) =>
        {
            raw.repr()
        }
        "str" => raw.to_robot_string(),
        _ => return Err(Failure::fail(format!("Invalid log formatter '{fmt}'."))),
    };
    let level = args.string("level")?.to_uppercase();
    if args.optional("console").is_some_and(|v| robot_bool(&v)) || level == "CONSOLE" {
        ctx.console(&message)
    }
    match level.as_str() {
        "WARN" => ctx.warn(message),
        "DEBUG" => ctx.debug(message),
        "TRACE" => ctx.log_at("TRACE", message),
        "ERROR" => ctx.log_at("ERROR", message),
        "HTML" => ctx.info_html(message),
        "INFO" | "CONSOLE" if robot_bool(&args.string("html")?) => ctx.info_html(message),
        "INFO" | "CONSOLE" => ctx.info(message),
        _ => return Err(Failure::fail(format!("Invalid log level '{level}'."))),
    }
    Ok(Value::None)
}

fn log_to_console(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args.string("message")?;
    ctx.console(&message);
    Ok(Value::None)
}

fn set_variable(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    Ok(match args.varargs.len() {
        0 => Value::Str(String::new()),
        1 => args.varargs[0].clone(),
        _ => Value::List(args.varargs.clone()),
    })
}

/// Robot's `type_name`, as its inequality messages show it.
pub(crate) fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Str(_) => "string",
        Value::Int(_) => "integer",
        Value::Float(_) => "float",
        Value::Bool(_) => "boolean",
        Value::None => "None",
        Value::List(_) => "list",
        Value::Dict(_) | Value::TypedDict(_) => "dictionary",
        Value::Tuple(_) => "tuple",
        _ => "object",
    }
}

/// Robot's boolean argument conversion for `values`.
pub(crate) fn robot_bool(text: &str) -> bool {
    let text = text.trim().to_uppercase();
    !matches!(
        text.as_str(),
        "" | "FALSE" | "NO" | "OFF" | "0" | "NONE" | "NO VALUES"
    )
}

/// `Should Be Equal`: Python `==`, then Robot's `_report_inequality` message.
fn compare(args: &Args, negative: bool) -> KwResult {
    let mut first = args.get("first")?.clone();
    let mut second = args.get("second")?.clone();
    let formatter = args.string("formatter")?;
    if !matches!(formatter.as_str(), "str" | "repr" | "ascii") {
        return Err(Failure::fail(format!("ValueError: Argument 'formatter' got value '{formatter}' that cannot be converted to 'str', 'repr' or 'ascii'.")));
    }
    let one = args.optional("type");
    let both = args.optional("types");
    if one.is_some() && both.is_some() {
        return Err(Failure::fail(
            "TypeError: Cannot use both 'type' and 'types' arguments.",
        ));
    }
    if let Some(mut ty) = one.or_else(|| both.clone()) {
        if both.is_none() && ty.eq_ignore_ascii_case("auto") {
            ty = match first {
                Value::Dict(_) | Value::TypedDict(_) => "dict",
                _ => type_name(&first),
            }
            .to_string();
        }
        let convert = |value: Value, label: &str| {
            crate::convert::convert(value, &ty, &format!("Argument '{label}' got value")).map_err(
                |e| {
                    Failure::fail(if e.starts_with("Unrecognized") {
                        format!("TypeError: {e}")
                    } else {
                        e.replace(" cannot be converted", " that cannot be converted")
                    })
                },
            )
        };
        if both.is_some() {
            first = convert(first, "first")?;
        } else if !convert(first.clone(), "first")?.python_eq(&first) {
            return Err(Failure::fail(format!(
                "ValueError: Argument 'first' got value {} that does not match type '{ty}'.",
                first.repr()
            )));
        }
        second = convert(second, "second")?;
    }
    let option = |key| args.optional(key).is_some_and(|s| robot_bool(&s));
    for value in [&mut first, &mut second] {
        if let Value::Str(s) = value {
            if option("ignore_case") {
                *s = s.to_lowercase().replace('ß', "ss")
            }
            if option("strip_spaces") {
                *s = match args.string("strip_spaces")?.to_ascii_lowercase().as_str() {
                    "left" => s.trim_start(),
                    "right" => s.trim_end(),
                    _ => s.trim(),
                }
                .to_string();
            }
            if option("collapse_spaces") {
                *s = s.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        }
    }
    if first.python_eq(&second) != negative {
        return Ok(Value::None);
    }
    let render = |v: &Value| match formatter.as_str() {
        "repr" => v.repr(),
        "ascii" => v
            .repr()
            .chars()
            .map(|c| match c as u32 {
                0..=127 => c.to_string(),
                n @ 128..=255 => format!("\\x{n:02x}"),
                n @ 256..=65535 => format!("\\u{n:04x}"),
                n => format!("\\U{n:08x}"),
            })
            .collect(),
        _ => v.to_robot_string(),
    };
    let (a, b) = (render(&first), render(&second));
    let detail = if negative {
        format!("{a} == {b}")
    } else if a == b {
        format!(
            "{a} ({}) != {b} ({})",
            type_name(&first),
            type_name(&second)
        )
    } else {
        format!("{a} != {b}")
    };
    let message = match args.optional("msg").filter(|s| !s.is_empty()) {
        None => detail,
        Some(msg) if option("values") => format!("{msg}: {detail}"),
        Some(msg) => msg,
    };
    Err(Failure::fail(message))
}

fn assert_truth(ctx: &mut Ctx<'_>, args: &Args, expected: bool) -> KwResult {
    let condition = args.get("condition")?;
    let truthy = match condition {
        Value::Str(text) => ctx.evaluate(text)?.truthy(),
        other => other.truthy(),
    };
    if truthy == expected {
        Ok(Value::None)
    } else {
        Err(Failure::fail(args.optional("msg").unwrap_or_else(|| {
            format!(
                "'{}' should {}be true.",
                condition.to_robot_string(),
                if expected { "" } else { "not " }
            )
        })))
    }
}

fn assert_length(ctx: &mut Ctx<'_>, args: &Args, empty: Option<bool>) -> KwResult {
    let actual = get_length(ctx, args)?.to_robot_string();
    let item = args.string("item")?;
    let detail = if let Some(empty) = empty {
        if (actual == "0") == empty {
            return Ok(Value::None);
        }
        format!(
            "'{item}' should {}be empty.",
            if empty { "" } else { "not " }
        )
    } else {
        let raw = args.string("length")?;
        let expected = raw.trim().parse::<i64>().map_err(|_|Failure::fail(format!("ValueError: Argument 'length' got value '{raw}' that cannot be converted to integer.")))?;
        if expected.to_string() == actual {
            return Ok(Value::None);
        }
        format!("Length of '{item}' should be {expected} but is {actual}.")
    };
    Err(Failure::fail(args.optional("msg").unwrap_or(detail)))
}

fn catenate(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mut items: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    let mut separator = " ".to_string();
    if let Some(first) = items.first() {
        if let Some(custom) = first.strip_prefix("SEPARATOR=") {
            separator = custom.to_string();
            items.remove(0);
        }
    }
    Ok(Value::Str(items.join(&separator)))
}

fn sleep(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let duration = crate::select::parse_time(&args.string("time_")?).map_err(Failure::fail)?;
    let duration = match ctx.remaining() {
        Some(remaining) if remaining < duration => {
            std::thread::sleep(remaining);
            return ctx.check_timeout().map(|()| Value::None);
        }
        _ => duration,
    };
    std::thread::sleep(duration);
    Ok(Value::None)
}

fn get_length(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let length = match args.get("item")? {
        Value::Str(text) => text.chars().count(),
        Value::List(items) => items.len(),
        Value::Dict(items) => items.len(),
        Value::Tuple(items) => items.len(),
        Value::TypedDict(items) => items.len(),
        other => {
            return Err(Failure::fail(format!(
                "Could not get length of '{}'.",
                other.to_robot_string()
            )))
        }
    };
    ctx.info(format!("Length is {length}."));
    Ok(Value::Int(i64::try_from(length).unwrap_or(i64::MAX)))
}

/// The `BuiltIn` library.
pub fn builtin() -> LibraryDef {
    let equality = &[
        "first",
        "second",
        "msg=None",
        "values=True",
        "ignore_case=False",
        "formatter=str",
        "strip_spaces=False",
        "collapse_spaces=False",
        "type=None",
        "types=None",
    ];
    let mut keywords = vec![
        KeywordDef::native(
            "Should Be Equal As Integers",
            &["first", "second", "msg=None", "values=True", "base=None"],
            |_, a| {
                let base = a
                    .optional("base")
                    .map_or(Ok(10), |s| s.parse::<u32>())
                    .map_err(|_| Failure::fail("Invalid base."))?;
                if !(2..=36).contains(&base) {
                    return Err(Failure::fail("Invalid base."));
                }
                let mut converted = a.clone();
                for arg in ["first", "second"] {
                    let raw = a.string(arg)?;
                    let n =
                        i64::from_str_radix(&raw.replace([' ', '_'], ""), base).map_err(|_| {
                            Failure::fail(format!("'{raw}' cannot be converted to an integer."))
                        })?;
                    converted.values.insert(arg.into(), Value::Int(n));
                }
                converted
                    .values
                    .insert("formatter".into(), Value::str("str"));
                compare(&converted, false)
            },
        ),
        KeywordDef::native("Convert To String", &["item"], |_, a| {
            Ok(Value::str(a.string("item")?))
        }),
        KeywordDef::native("Convert To Integer", &["item", "base=None"], |_, a| {
            let base = a
                .optional("base")
                .map_or(Ok(10), |s| s.parse::<u32>())
                .map_err(|_| Failure::fail("Invalid base."))?;
            if !(2..=36).contains(&base) {
                return Err(Failure::fail("Invalid base."));
            }
            let raw = a.string("item")?;
            i64::from_str_radix(&raw.replace([' ', '_'], ""), base)
                .map(Value::Int)
                .map_err(|_| Failure::fail(format!("'{raw}' cannot be converted to an integer.")))
        }),
        KeywordDef::native("Set Log Level", &["level"], |ctx, a| {
            ctx.set_log_level(&a.string("level")?)
        }),
        KeywordDef::native("Set Tags", &["*tags"], |ctx, a| {
            ctx.change_tags(&a.varargs, false)?;
            Ok(Value::None)
        }),
        KeywordDef::native("Remove Tags", &["*tags"], |ctx, a| {
            ctx.change_tags(&a.varargs, true)?;
            Ok(Value::None)
        }),
        KeywordDef::native("Pass Execution", &["message", "*tags"], |ctx, a| {
            ctx.pass_execution(a.string("message")?, &a.varargs)
        }),
        KeywordDef::native("Create List", &["*items"], |_, a| {
            Ok(Value::List(a.varargs.clone()))
        }),
        KeywordDef::native("Log Many", &["*items"], |ctx, a| {
            for item in &a.varargs {
                ctx.info(item.to_robot_string())
            }
            Ok(Value::None)
        }),
        KeywordDef::native(
            "Length Should Be",
            &["item", "length", "msg=None"],
            |c, a| assert_length(c, a, None),
        ),
        KeywordDef::native("Should Be Empty", &["item", "msg=None"], |c, a| {
            assert_length(c, a, Some(true))
        }),
        KeywordDef::native("Should Not Be Empty", &["item", "msg=None"], |c, a| {
            assert_length(c, a, Some(false))
        }),
        KeywordDef::native("Should Be Equal", equality, |_, a| compare(a, false)),
        KeywordDef::native("Should Not Be Equal", equality, |_, a| compare(a, true)),
        KeywordDef::native("Should Be True", &["condition", "msg=None"], |c, a| {
            assert_truth(c, a, true)
        }),
        KeywordDef::native("Should Not Be True", &["condition", "msg=None"], |c, a| {
            assert_truth(c, a, false)
        }),
        KeywordDef::native(
            "Evaluate",
            &["expression", "modules=None", "namespace=None"],
            evaluate,
        ),
        KeywordDef::native("Fatal Error", &["msg=None"], fatal_error),
        KeywordDef::native("Fail", &["msg=None", "*tags"], fail),
        KeywordDef::native("Skip", &["msg=None"], skip),
        KeywordDef::native("No Operation", &[], no_operation),
        KeywordDef::native(
            "Log",
            &[
                "message",
                "level=INFO",
                "html=False",
                "console=None",
                "repr=DEPRECATED",
                "formatter=str",
            ],
            log,
        ),
        KeywordDef::native(
            "Log To Console",
            &["message", "stream=STDOUT", "no_newline=False", "format="],
            log_to_console,
        ),
        KeywordDef::native("Set Variable", &["*values"], set_variable),
        KeywordDef::native("Catenate", &["*items"], catenate),
        KeywordDef::native("Sleep", &["time_", "reason=None"], sleep),
        KeywordDef::native("Get Length", &["item"], get_length),
    ];
    keywords.extend(crate::exec::deferred::keywords());
    LibraryDef {
        name: "BuiltIn".into(),
        scope: Scope::Global,
        create: no_state,
        keywords,
    }
}

fn split_string(ctx: &mut Ctx<'_>, args: &Args, right: bool) -> KwResult {
    let text = args.string("string")?;
    let raw = args.string("max_split")?;
    let max_split: i64 = raw.trim().parse().map_err(|_| {
        Failure::fail(format!(
            "ValueError: Argument 'max_split' got value '{raw}' that cannot be converted to integer."
        ))
    })?;
    let mut separator = args.optional("separator");
    if separator.as_deref() == Some("") {
        ctx.warn("Using an empty string as a value with argument 'separator' is deprecated. Use 'None' instead.");
        separator = None;
    }
    let parts: Vec<Value> = match separator {
        None if right => {
            let mut parts = Vec::new();
            let mut rest = text.trim_end();
            while !rest.is_empty() {
                if max_split >= 0 && parts.len() as i64 >= max_split {
                    parts.push(Value::str(rest));
                    break;
                }
                let first = rest.rfind(char::is_whitespace).map_or(0, |idx| {
                    idx + rest[idx..].chars().next().unwrap_or_default().len_utf8()
                });
                parts.push(Value::str(&rest[first..]));
                rest = rest[..first].trim_end();
            }
            parts.reverse();
            parts
        }
        Some(separator) if right => {
            let n = usize::try_from(max_split)
                .unwrap_or(usize::MAX)
                .saturating_add(1);
            let mut parts: Vec<_> = text.rsplitn(n, &separator).map(Value::str).collect();
            parts.reverse();
            parts
        }
        None => {
            let mut parts: Vec<String> = Vec::new();
            let mut rest = text.trim_start();
            while !rest.is_empty() {
                if max_split >= 0 && i64::try_from(parts.len()).unwrap_or(i64::MAX) >= max_split {
                    parts.push(rest.to_string());
                    break;
                }
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                parts.push(rest[..end].to_string());
                rest = rest[end..].trim_start();
            }
            parts.into_iter().map(Value::Str).collect()
        }
        Some(separator) => match usize::try_from(max_split) {
            Ok(limit) => text
                .splitn(limit + 1, separator.as_str())
                .map(Value::str)
                .collect(),
            Err(_) => text.split(separator.as_str()).map(Value::str).collect(),
        },
    };
    Ok(Value::List(parts))
}

/// The `String` library.
pub fn string() -> LibraryDef {
    LibraryDef {
        name: "String".into(),
        scope: Scope::Global,
        create: no_state,
        keywords: strings::keywords(),
    }
}

/// Whether a keyword executes nested calls during a dry run.
pub fn runs_children(library: &str, keyword: &str) -> bool {
    library == "BuiltIn" && normalize(keyword).starts_with("runkeyword")
}

pub(crate) fn dry_run_children(
    runner: &mut Runner,
    library: &str,
    keyword: &str,
    cells: &[String],
    frame: &Frame,
) -> Result<(), Failure> {
    if runs_children(library, keyword) {
        runner.dry_children(keyword, cells, frame)?;
    }
    Ok(())
}
