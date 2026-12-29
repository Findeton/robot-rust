// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Native conversions shared by assignments, declarations and assertions.
use crate::value::Value;

pub(crate) fn typed_name(raw: &str) -> (&str, Option<&str>) {
    raw.split_once(": ")
        .map_or((raw, None), |(n, t)| (n, Some(t.trim())))
}

pub(crate) fn variable(
    value: Value,
    decoration: char,
    ty: Option<&str>,
    label: &str,
) -> Result<Value, String> {
    let Some(ty) = ty else { return Ok(value) };
    let ty = match decoration {
        '@' => format!("list[{ty}]"),
        '&' if !ty.contains('=') => format!("dict[{ty}]"),
        _ => ty.to_string(),
    };
    convert(value, &ty, label)
}

fn from_json(v: serde_json::Value) -> Value {
    match v {
        serde_json::Value::String(v) => Value::Str(v),
        serde_json::Value::Null => Value::None,
        serde_json::Value::Bool(v) => Value::Bool(v),
        serde_json::Value::Number(v) => v
            .as_i64()
            .map_or_else(|| Value::Float(v.as_f64().unwrap_or_default()), Value::Int),
        serde_json::Value::Array(v) => Value::List(v.into_iter().map(from_json).collect()),
        serde_json::Value::Object(v) => {
            Value::Dict(v.into_iter().map(|(k, v)| (k, from_json(v))).collect())
        }
    }
}

pub(crate) fn convert(value: Value, ty: &str, label: &str) -> Result<Value, String> {
    let raw = value.to_robot_string();
    let text = raw.trim();
    let kind = ty.to_ascii_lowercase();
    let error = |target: &str| {
        let info = match value {
            Value::List(_) => " (list)",
            Value::Dict(_) => " (dictionary)",
            _ => "",
        };
        format!("ValueError: {label} '{raw}'{info} cannot be converted to {target}.")
    };
    match kind.as_str() {
        "str" | "string" => Ok(Value::Str(raw)),
        "int" | "integer" => text
            .replace(['_', ' '], "")
            .parse()
            .map(Value::Int)
            .map_err(|_| error("integer")),
        "float" | "number" => text.parse().map(Value::Float).map_err(|_| error("float")),
        "bool" | "boolean" => match text.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" | "" => Ok(Value::Bool(false)),
            _ => Err(error("boolean")),
        },
        "none" if text.eq_ignore_ascii_case("none") => Ok(Value::None),
        "list" | "dict" => {
            let parsed = if matches!(value, Value::Str(_)) {
                serde_json::from_str(text)
                    .map(from_json)
                    .or_else(|_| crate::expr::evaluate(text, &crate::vars::Variables::default()))
                    .map_err(|_| {
                        format!("{}: Invalid expression.", error(ty).trim_end_matches('.'))
                    })?
            } else {
                value.clone()
            };
            if matches!(
                (&parsed, kind.as_str()),
                (Value::List(_), "list") | (Value::Dict(_), "dict")
            ) {
                Ok(parsed)
            } else {
                Err(error(ty))
            }
        }
        _ if (kind.starts_with("list[") || kind.starts_with("dict["))
            && kind.ends_with(']')
            && kind.len() < 512 =>
        {
            let item = &ty[5..ty.len() - 1];
            let container = convert(value, &kind[..4], label).map_err(|e| {
                e.replace(
                    &format!("converted to {}", &kind[..4]),
                    &format!("converted to {ty}"),
                )
            })?;
            match container {
                Value::List(items) => items
                    .into_iter()
                    .map(|v| convert(v, item, "Item"))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::List),
                Value::Dict(items) => items
                    .into_iter()
                    .map(|(k, v)| Ok((k, convert(v, item, "Item")?)))
                    .collect::<Result<_, _>>()
                    .map(Value::Dict),
                _ => unreachable!(),
            }
        }
        _ => Err(format!("Unrecognized type '{ty}'.")),
    }
}
