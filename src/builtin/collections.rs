// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Collections operations that read data or return a new collection. The
//! runner passes values by copy, so in-place mutators are deliberately absent.
use super::strings::{integer, range};
use super::*;
use crate::library::KeywordDef as K;
use indexmap::IndexMap;

fn list(v: &Value) -> Result<&[Value], Failure> {
    match v {
        Value::List(items) | Value::Tuple(items) => Ok(items),
        _ => Err(Failure::fail(format!(
            "Expected a list, got {}.",
            type_name(v)
        ))),
    }
}
fn dictionary(v: &Value) -> Result<&Value, Failure> {
    match v {
        Value::Dict(_) | Value::TypedDict(_) => Ok(v),
        _ => Err(Failure::fail(format!(
            "Expected a dictionary, got {}.",
            type_name(v)
        ))),
    }
}

fn entries(v: &Value) -> Result<Vec<(Value, Value)>, Failure> {
    dictionary(v)?
        .clone()
        .into_entries()
        .ok_or_else(|| Failure::fail("Expected a dictionary."))
}

fn failure(a: &Args, msg: String) -> Failure {
    Failure::fail(a.optional("msg").filter(|m| !m.is_empty()).unwrap_or(msg))
}

fn truth(a: &Args, key: &str) -> bool {
    a.optional(key).is_some_and(|s| robot_bool(&s))
}

fn folded(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

fn same(x: &Value, y: &Value, ignore: bool, unordered: bool) -> bool {
    match (x, y) {
        (Value::Str(x), Value::Str(y)) if ignore => folded(x) == folded(y),
        (Value::List(x), Value::List(y)) if x.len() == y.len() && unordered => {
            let mut remaining = y.iter().collect::<Vec<_>>();
            for item in x {
                let Some(i) = remaining.iter().position(|v| same(item, v, ignore, false)) else {
                    return false;
                };
                remaining.swap_remove(i);
            }
            true
        }
        (Value::List(x), Value::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y, ignore, unordered))
        }
        (Value::Dict(x), Value::Dict(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same(v, w, ignore, unordered)))
        }
        _ => x.python_eq(y),
    }
}

fn check_list(a: &Args, positive: bool) -> KwResult {
    let items = list(a.get("list_")?)?;
    let target = a.get("value")?;
    if items
        .iter()
        .any(|v| same(v, target, truth(a, "ignore_case"), false))
        == positive
    {
        return Ok(Value::None);
    }
    let values = items
        .iter()
        .map(Value::to_robot_string)
        .collect::<Vec<_>>()
        .join(" | ");
    Err(failure(
        a,
        format!(
            "[ {values} ] {} value '{}'.",
            if positive {
                "does not contain"
            } else {
                "contains"
            },
            target.to_robot_string()
        ),
    ))
}

fn check_dict(a: &Args, positive: bool) -> KwResult {
    let d = entries(a.get("dictionary")?)?;
    let ignore = truth(a, "ignore_case");
    let which = a.optional("ignore_case").unwrap_or_default().to_lowercase();
    let keys = ignore && which != "values";
    let values = ignore && which != "keys";
    let verb = if positive {
        "does not contain"
    } else {
        "contains"
    };
    if let Some(key) = a.values.get("key") {
        key.check_key().map_err(Failure::fail)?;
        let item = d.iter().find(|(k, _)| same(k, key, keys, false));
        let key = key.to_robot_string();
        if item.is_some() != positive {
            return Err(failure(a, format!("Dictionary {verb} key '{key}'.")));
        }
        if let (Some((_, v)), Some(w)) = (item, a.values.get("value")) {
            if !same(v, w, values, false) {
                return Err(failure(
                    a,
                    format!(
                        "Value of dictionary key '{key}' does not match: {} != {}",
                        v.to_robot_string(),
                        w.to_robot_string()
                    ),
                ));
            }
        }
    } else {
        let target = a.get("value")?;
        if d.iter().any(|(_, v)| same(v, target, values, false)) != positive {
            return Err(failure(
                a,
                format!("Dictionary {verb} value '{}'.", target.to_robot_string()),
            ));
        }
    }
    Ok(Value::None)
}

fn get_from_list(_: &mut Ctx<'_>, a: &Args) -> KwResult {
    let items = list(a.get("list_")?)?;
    let i = integer(a, "index", 0)?;
    let len = items.len() as i64;
    items
        .get((if i < 0 { len + i } else { i }) as usize)
        .cloned()
        .ok_or_else(|| {
            Failure::fail(format!(
                "IndexError: Given index {i} is out of the range 0-{}.",
                len - 1
            ))
        })
}

fn members(a: &Args, part: &str) -> KwResult {
    let mut entries = entries(a.get("dictionary")?)?;
    if truth(a, "sort_keys") {
        if entries.iter().all(|(k, _)| matches!(k, Value::Int(_))) {
            entries.sort_by_key(|(k, _)| if let Value::Int(n) = k { *n } else { 0 })
        } else if entries.iter().all(|(k, _)| matches!(k, Value::Str(_))) {
            entries.sort_by(|(x, _), (y, _)| x.as_str().cmp(&y.as_str()))
        }
    }
    let mut out = vec![];
    for (k, v) in entries {
        if part != "values" {
            out.push(k)
        }
        if part != "keys" {
            out.push(v)
        }
    }
    Ok(Value::List(out))
}

fn equal_dicts(_: &mut Ctx<'_>, a: &Args) -> KwResult {
    let x = dictionary(a.get("dict1")?)?;
    let y = dictionary(a.get("dict2")?)?;
    let ignore = a.optional("ignore_case").unwrap_or_default().to_lowercase();
    let case = truth(a, "ignore_case");
    let mut omitted = vec![];
    if let Value::List(keys) = a.get("ignore_keys")? {
        omitted.extend(keys.iter().cloned())
    } else if a.optional("ignore_keys").is_some() {
        return Err(Failure::fail("Expected a list of keys."));
    }
    let build = |d: &Value| -> Result<_, Failure> {
        let mut out = Value::Dict(IndexMap::new());
        for (key, value) in entries(d)? {
            if omitted.iter().any(|k| k.python_eq(&key)) {
                continue;
            }
            let key = match key {
                Value::Str(key) if case && ignore != "values" => Value::str(folded(&key)),
                other => other,
            };
            if out.lookup(&key).is_some() {
                return Err(Failure::fail("Duplicate keys after normalization."));
            }
            out.insert(key, value).map_err(Failure::fail)?;
        }
        Ok(out)
    };
    if same(
        &build(x)?,
        &build(y)?,
        case && ignore != "keys",
        truth(a, "ignore_value_order"),
    ) {
        return Ok(Value::None);
    }
    Err(failure(
        a,
        format!(
            "Dictionaries are different: {} != {}",
            a.string("dict1")?,
            a.string("dict2")?
        ),
    ))
}

pub(crate) fn collections() -> LibraryDef {
    let key = &["dictionary", "key", "msg=None", "ignore_case=False"];
    let value = &["dictionary", "value", "msg=None", "ignore_case=False"];
    let list_value = &["list_", "value", "msg=None", "ignore_case=False"];
    let entries = &["dictionary", "sort_keys=True"];
    LibraryDef {
        name: "Collections".into(),
        scope: Scope::Global,
        create: no_state,
        keywords: vec![
            K::native("Get From List", &["list_", "index"], get_from_list),
            K::native(
                "Get Slice From List",
                &["list_", "start=0", "end=None"],
                |_, a| {
                    let items = list(a.get("list_")?)?;
                    Ok(Value::List(items[range(a, items.len())?].to_vec()))
                },
            ),
            K::native("Combine Lists", &["*lists"], |_, a| {
                let mut out = vec![];
                for v in &a.varargs {
                    out.extend_from_slice(list(v)?)
                }
                Ok(Value::List(out))
            }),
            K::native("Convert To List", &["item"], |_, a| {
                match a.get("item")? {
                    v @ (Value::List(_)
                    | Value::Tuple(_)
                    | Value::Dict(_)
                    | Value::TypedDict(_)) => v
                        .clone()
                        .into_sequence()
                        .map(Value::List)
                        .map_err(|_| Failure::fail("Expected a sequence.")),
                    Value::Str(s) => Ok(Value::List(
                        s.chars().map(|c| Value::str(c.to_string())).collect(),
                    )),
                    v => Err(Failure::fail(format!(
                        "Cannot convert {} to list.",
                        type_name(v)
                    ))),
                }
            }),
            K::native("Copy List", &["list_", "deepcopy=False"], |_, a| {
                Ok(Value::List(list(a.get("list_")?)?.to_vec()))
            }),
            K::native("Remove Duplicates", &["list_"], |_, a| {
                let mut result: Vec<Value> = vec![];
                for v in list(a.get("list_")?)? {
                    if !result.iter().any(|x| x.python_eq(v)) {
                        result.push(v.clone())
                    }
                }
                Ok(Value::List(result))
            }),
            K::native("List Should Contain Value", list_value, |_, a| {
                check_list(a, true)
            }),
            K::native("List Should Not Contain Value", list_value, |_, a| {
                check_list(a, false)
            }),
            K::native(
                "Lists Should Be Equal",
                &[
                    "list1",
                    "list2",
                    "msg=None",
                    "values=True",
                    "names=None",
                    "ignore_order=False",
                    "ignore_case=False",
                ],
                |_, a| {
                    let (x, y) = (a.get("list1")?, a.get("list2")?);
                    list(x)?;
                    list(y)?;
                    if same(x, y, truth(a, "ignore_case"), truth(a, "ignore_order")) {
                        return Ok(Value::None);
                    }
                    Err(failure(
                        a,
                        format!(
                            "Lists are different: {} != {}",
                            x.to_robot_string(),
                            y.to_robot_string()
                        ),
                    ))
                },
            ),
            K::native("Dictionary Should Contain Key", key, |_, a| {
                check_dict(a, true)
            }),
            K::native("Dictionary Should Not Contain Key", key, |_, a| {
                check_dict(a, false)
            }),
            K::native("Dictionary Should Contain Value", value, |_, a| {
                check_dict(a, true)
            }),
            K::native("Dictionary Should Not Contain Value", value, |_, a| {
                check_dict(a, false)
            }),
            K::native(
                "Dictionary Should Contain Item",
                &[
                    "dictionary",
                    "key",
                    "value",
                    "msg=None",
                    "ignore_case=False",
                ],
                |_, a| check_dict(a, true),
            ),
            K::native(
                "Dictionaries Should Be Equal",
                &[
                    "dict1",
                    "dict2",
                    "msg=None",
                    "values=True",
                    "ignore_keys=None",
                    "ignore_case=False",
                    "ignore_value_order=False",
                ],
                equal_dicts,
            ),
            K::native("Get Dictionary Keys", entries, |_, a| members(a, "keys")),
            K::native("Get Dictionary Values", entries, |_, a| {
                members(a, "values")
            }),
            K::native("Get Dictionary Items", entries, |_, a| members(a, "items")),
            K::native(
                "Copy Dictionary",
                &["dictionary", "deepcopy=False"],
                |_, a| Ok(dictionary(a.get("dictionary")?)?.clone()),
            ),
            K::native(
                "Get From Dictionary",
                &["dictionary", "key", "default=NOT_SET"],
                |_, a| {
                    let key = a.get("key")?;
                    key.check_key().map_err(Failure::fail)?;
                    if let Some(v) = dictionary(a.get("dictionary")?)?.lookup(key) {
                        return Ok(v.clone());
                    }
                    let def = a.get("default")?;
                    if !matches!(def, Value::Opaque(value) if value.is::<crate::library::NotSet>())
                    {
                        return Ok(def.clone());
                    }
                    let key = key.to_robot_string();
                    Err(Failure::fail(format!(
                        "Dictionary does not contain key '{key}'."
                    )))
                },
            ),
        ],
    }
}
