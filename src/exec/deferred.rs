// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Keywords whose arguments cannot be interpolated at the call site. In
//! particular, unselected branches and unused defaults must stay untouched.
use super::*;
use crate::library::KeywordDef;
use crate::select::Glob;
use crate::vars::is_collection_reference;

pub(crate) fn keywords() -> Vec<KeywordDef> {
    let mut out = Vec::new();
    let mut add = |name: &str, args: &[&str]| {
        out.push(KeywordDef {
            name: name.into(),
            args: ArgSpec::parse(args),
            doc: String::new(),
            implementation: Implementation::Deferred,
            embedded: None,
        })
    };
    add("Comment", &["*messages"]);
    add("Pass Execution If", &["condition", "message", "*tags"]);
    add("Create Dictionary", &["*items"]);
    add("Get Variable Value", &["name", "default=None"]);
    for name in ["Variable Should Exist", "Variable Should Not Exist"] {
        add(name, &["name", "msg=None"]);
    }
    for name in [
        "Set Local Variable",
        "Set Test Variable",
        "Set Suite Variable",
        "Set Global Variable",
    ] {
        add(name, &["name", "*values"]);
    }
    for name in [
        "Run Keyword",
        "Run Keyword And Ignore Error",
        "Run Keyword And Return Status",
        "Run Keyword And Continue On Failure",
        "Run Keyword And Return",
        "Run Keyword And Warn On Failure",
    ] {
        add(name, &["name", "*args"]);
    }
    for name in [
        "Run Keyword If",
        "Run Keyword Unless",
        "Run Keyword And Return If",
    ] {
        add(name, &["condition", "name", "*args"]);
    }
    add("Run Keywords", &["*keywords"]);
    add(
        "Run Keyword And Expect Error",
        &["expected_error", "name", "*args"],
    );
    add("Return From Keyword", &["*values"]);
    add("Return From Keyword If", &["condition", "*values"]);
    add("Set Variable If", &["condition", "*values"]);
    out
}

pub(super) fn matches_error(message: &str, pattern: &str, mode: &str) -> Result<bool, Failure> {
    Ok(match mode {
        "EQUALS" | "LITERAL" => message == pattern,
        "STARTS" => message.starts_with(pattern),
        "GLOB" => Glob::exact(pattern)
            .map_err(Failure::fail)?
            .is_match(message),
        "REGEXP" => regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
            .map_err(|e| Failure::fail(e.to_string()))?
            .is_match(message),
        _ => {
            return Err(Failure::fail(format!(
                "Invalid EXCEPT pattern type '{mode}'."
            )))
        }
    })
}

type ConditionalCall<'a> = (Option<&'a str>, &'a [String]);

fn branches(mut cells: &[String]) -> Result<Vec<ConditionalCall<'_>>, Failure> {
    let mut out = Vec::new();
    loop {
        let end = cells
            .iter()
            .position(|v| v == "ELSE" || v == "ELSE IF")
            .unwrap_or(cells.len());
        if end < 2 {
            return Err(Failure::fail("ELSE IF requires condition and keyword."));
        }
        out.push((Some(cells[0].as_str()), &cells[1..end]));
        if end == cells.len() {
            break;
        }
        if cells[end] == "ELSE" {
            if cells.len() == end + 1 {
                return Err(Failure::fail("ELSE requires keyword."));
            }
            out.push((None, &cells[end + 1..]));
            break;
        }
        cells = &cells[end + 1..];
    }
    Ok(out)
}

fn groups(cells: &[String]) -> Result<Vec<&[String]>, Failure> {
    if !cells.iter().any(|s| s == "AND") {
        return Ok(cells.chunks(1).collect());
    }
    let out: Vec<_> = cells.split(|s| s == "AND").collect();
    if out.iter().any(|s| s.is_empty()) {
        return Err(Failure::fail("AND must have keyword before and after."));
    }
    Ok(out)
}

impl Runner {
    pub(crate) fn dry_children(
        &mut self,
        name: &str,
        cells: &[String],
        frame: &Frame,
    ) -> Result<(), Failure> {
        let groups = match name {
            "Run Keywords" => groups(cells)?,
            "Run Keyword If" => branches(cells)?.into_iter().map(|(_, g)| g).collect(),
            "Run Keyword And Expect Error" | "Run Keyword Unless" | "Run Keyword And Return If" => {
                vec![cells.get(1..).unwrap_or_default()]
            }
            _ => vec![cells],
        };
        let mut failures = Vec::new();
        for group in groups {
            if let Some((name, rest)) = group.split_first() {
                if !contains_variable(name) {
                    if let Err(e) = self.dry_run_nested(name, rest, frame) {
                        failures.push(e)
                    }
                }
            }
        }
        combine(failures).map_or(Ok(()), Err)
    }

    pub(super) fn deferred(
        &mut self,
        keyword: &KeywordDef,
        args: CallArgs<'_>,
        frame: &Frame,
    ) -> KwResult {
        let name = keyword.name.as_str();
        if name == "Comment" {
            return Ok(Value::None);
        }
        let mut temp = Vec::new();
        let mut cells = Vec::new();
        // Only expand through the keyword name. Later arguments belong to the
        // nested keyword and may contain invalid references in an unused branch.
        let prefix = match name {
            "Run Keyword If"
            | "Run Keyword Unless"
            | "Run Keyword And Expect Error"
            | "Run Keyword And Return If" => 2,
            n if n.starts_with("Run Keyword") && n != "Run Keywords" => 1,
            _ => 0,
        };
        let result = (|| {
            match args {
                CallArgs::Raw(raw) => {
                    for cell in raw {
                        if cells.len() < prefix
                            && cell.starts_with('@')
                            && is_collection_reference(cell)
                        {
                            let Value::List(items) =
                                self.vars.replace_scalar(cell).map_err(Failure::fail)?
                            else {
                                return Err(Failure::fail("Expected list variable."));
                            };
                            for item in items {
                                cells.push(self.held_arg(item, &mut temp));
                            }
                        } else {
                            cells.push(cell.clone())
                        }
                    }
                }
                CallArgs::Values(values) => {
                    for (i, x) in values.into_iter().enumerate() {
                        if matches!(x.as_str(), Some("AND" | "ELSE" | "ELSE IF"))
                            || i == 0 && name.contains("Variable")
                        {
                            cells.push(x.to_robot_string());
                        } else {
                            cells.push(self.held_arg(x, &mut temp));
                        }
                    }
                }
            }
            self.run_deferred(keyword, &cells, frame)
        })();
        for key in temp {
            self.vars.remove_local(&key);
        }
        result
    }

    fn held_arg(&mut self, value: Value, temp: &mut Vec<String>) -> String {
        let mut key = format!("__robot_arg_{}_{}", self.recording.len(), temp.len());
        while self.vars.get(&key).is_some() {
            key.push('x')
        }
        self.vars.set_local(&key, value);
        temp.push(key.clone());
        format!("${{{key}}}")
    }

    fn run_deferred(&mut self, keyword: &KeywordDef, cells: &[String], frame: &Frame) -> KwResult {
        let name = keyword.name.as_str();
        let required = keyword
            .args
            .positional
            .iter()
            .filter(|(_, d)| d.is_none())
            .count();
        if cells.len() < required
            || keyword.args.varargs.is_none() && cells.len() > keyword.args.positional.len()
        {
            return Err(Failure::syntax(format!(
                "Keyword 'BuiltIn.{name}' expected {}, got {}.",
                keyword.args.expected(),
                cells.len()
            )));
        }
        match name {
            "Create Dictionary" => self.create_dict(cells),
            "Pass Execution If" => {
                if self.condition(&cells[0])? {
                    self.call(
                        "BuiltIn.Pass Execution",
                        CallArgs::Raw(&cells[1..]),
                        &[],
                        None,
                        frame,
                    )
                } else {
                    Ok(Value::None)
                }
            }
            "Set Variable If" => {
                let mut rest = cells;
                while let [cond, yes, tail @ ..] = rest {
                    if self.condition(cond)? {
                        return self.vars.replace_scalar(yes).map_err(Failure::fail);
                    }
                    rest = tail;
                }
                match rest.first() {
                    Some(no) => self.vars.replace_scalar(no).map_err(Failure::fail),
                    None => Ok(Value::None),
                }
            }
            "Return From Keyword" | "Return From Keyword If" => {
                let conditional = name.ends_with(" If");
                if !conditional || self.condition(&cells[0])? {
                    self.pending_return =
                        Some(self.return_value(&cells[usize::from(conditional)..])?);
                }
                Ok(Value::None)
            }
            "Run Keyword If" => {
                for (condition, group) in branches(cells)? {
                    if !group[0].starts_with('@') {
                        self.vars.replace_string(&group[0]).map_err(Failure::fail)?;
                    }
                    if condition
                        .map(|s| self.condition(s))
                        .transpose()?
                        .unwrap_or(true)
                    {
                        return self.nested(group, frame);
                    }
                }
                Ok(Value::None)
            }
            "Run Keywords" => {
                let mut failures = vec![];
                for group in groups(cells)? {
                    if let Err(e) = self.nested(group, frame) {
                        let stop = !self.can_continue(&e, false)
                            && !std::mem::take(&mut self.continue_failure);
                        failures.push(e);
                        if stop {
                            break;
                        }
                    }
                    if self.pending_return.is_some() || self.pass_message.is_some() {
                        break;
                    }
                }
                combine(failures).map_or(Ok(Value::None), Err)
            }
            "Run Keyword Unless" | "Run Keyword And Return If" => {
                if self.condition(&cells[0])? == (name == "Run Keyword Unless") {
                    return Ok(Value::None);
                }
                let value = self.nested(&cells[1..], frame)?;
                if name.ends_with("Return If") {
                    self.pending_return = Some(value);
                    Ok(Value::None)
                } else {
                    Ok(value)
                }
            }
            "Run Keyword And Expect Error" => {
                let expected = self.vars.replace_string(&cells[0]).map_err(Failure::fail)?;
                match self.nested(&cells[1..], frame) {
                    Ok(_) => Err(Failure::fail(format!(
                        "Expected error '{expected}' did not occur."
                    ))),
                    Err(e) if e.ignorable() => {
                        self.continue_failure = false;
                        let (mode, pattern) = expected
                            .split_once(':')
                            .filter(|(m, _)| matches!(*m, "GLOB" | "EQUALS" | "STARTS" | "REGEXP"))
                            .unwrap_or(("GLOB", expected.as_str()));
                        let pattern = if pattern == expected {
                            pattern
                        } else {
                            pattern.trim_start()
                        };
                        if matches_error(&e.message, pattern, mode)? {
                            Ok(Value::Str(e.message))
                        } else {
                            Err(Failure::fail(format!(
                                "Expected error '{expected}' but got '{}'.",
                                e.message
                            )))
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            n if n.starts_with("Run Keyword") => {
                let result = self.nested(cells, frame);
                if result.as_ref().is_err_and(|e| !e.ignorable()) {
                    return result;
                }
                if name == "Run Keyword" {
                    return result;
                }
                self.continue_failure = false;
                match name {
                    "Run Keyword And Ignore Error" => Ok(Value::List(match result {
                        Ok(v) => vec![Value::str("PASS"), v],
                        Err(e) => vec![Value::str("FAIL"), Value::Str(e.message)],
                    })),
                    "Run Keyword And Return Status" => Ok(Value::Bool(result.is_ok())),
                    "Run Keyword And Return" => {
                        self.pending_return = Some(result?);
                        Ok(Value::None)
                    }
                    "Run Keyword And Continue On Failure" => {
                        self.continue_failure = result.is_err();
                        result
                    }
                    "Run Keyword And Warn On Failure" => result.or_else(|e| {
                        self.log(
                            "WARN",
                            format!("Executing keyword '{}' failed:\n{}", cells[0], e.message),
                        );
                        Ok(Value::None)
                    }),
                    _ => Err(Failure::syntax("Unsupported Run Keyword variant.")),
                }
            }
            _ => self.variable_keyword(name, &cells[0], &cells[1..], frame),
        }
    }

    fn nested(&mut self, cells: &[String], frame: &Frame) -> KwResult {
        let (name, rest) = cells
            .split_first()
            .ok_or_else(|| Failure::fail("Keyword name cannot be empty."))?;
        let name = self.vars.replace_string(name).map_err(Failure::fail)?;
        self.call(&name, CallArgs::Raw(rest), &[], None, frame)
    }

    pub(super) fn condition(&self, cell: &str) -> Result<bool, Failure> {
        let value = self.vars.replace_scalar(cell).map_err(Failure::fail)?;
        match value {
            Value::Str(s) => expr::calculate(&s, &self.vars)
                .map(|v| v.truthy())
                .map_err(Failure::fail),
            _ => Ok(value.truthy()),
        }
    }

    fn create_dict(&self, cells: &[String]) -> KwResult {
        let end = cells
            .iter()
            .position(|cell| {
                cell.starts_with('&') && is_collection_reference(cell)
                    || cell
                        .match_indices('=')
                        .any(|(i, _)| !crate::names::is_escaped(cell, i))
            })
            .unwrap_or(cells.len());
        let parts = self
            .vars
            .replace_args(&cells[..end])
            .map_err(Failure::fail)?;
        if parts.len() % 2 != 0 {
            return Err(Failure::fail(format!(
                "Expected even number of keys and values, got {}.",
                parts.len()
            )));
        }
        let mut dict = Value::Dict(IndexMap::new());
        for pair in parts.chunks_exact(2) {
            if let [Arg::Positional(key), Arg::Positional(v)] = pair {
                dict.insert(key.clone(), v.clone()).map_err(Failure::fail)?;
            } else {
                return Err(Failure::fail("Expected a dictionary key and value."));
            }
        }
        let rest = self
            .dict_value(&cells[end..])
            .map_err(|e| Failure::fail(format!("Creating dictionary variable failed: {e}")))?;
        if parts.is_empty() {
            return Ok(rest);
        }
        for (key, value) in rest
            .into_entries()
            .ok_or_else(|| Failure::fail("Expected a dictionary."))?
        {
            dict.insert(key, value).map_err(Failure::fail)?;
        }
        Ok(dict)
    }

    fn variable_keyword(
        &mut self,
        keyword: &str,
        raw: &str,
        cells: &[String],
        frame: &Frame,
    ) -> KwResult {
        let replaced = self.vars.replace_string(raw).unwrap_or_else(|_| raw.into());
        let name = replaced.strip_prefix('\\').unwrap_or(&replaced);
        let name =
            if name.starts_with(['$', '@', '&']) && name.len() > 1 && !name[1..].starts_with('{') {
                format!("{}{{{}}}", &name[..1], &name[1..])
            } else if bare_name(name).is_some() {
                name.to_string()
            } else {
                raw.to_string()
            };
        let fallback = |s: &Self| {
            cells.first().map_or(Ok(Value::None), |v| {
                s.vars.replace_scalar(v).map_err(Failure::fail)
            })
        };
        if keyword == "Get Variable Value" {
            if name.starts_with(['$', '@', '&']) && contains_variable(&name) {
                if let Ok(value) = self.vars.replace_scalar(&name) {
                    return Ok(value);
                }
                return fallback(self);
            }
            return Err(Failure::fail(format!("Invalid variable name '{name}'.")));
        }
        let (decoration, inner) = bare_name(&name)
            .ok_or_else(|| Failure::fail(format!("Invalid variable name '{name}'.")))?;
        if keyword.starts_with("Variable Should") {
            let exists = self.vars.replace_scalar(&name).is_ok();
            if exists == (keyword == "Variable Should Exist") {
                return Ok(Value::None);
            }
            let msg = fallback(self)?;
            return Err(Failure::fail(if msg.truthy() {
                msg.to_robot_string()
            } else {
                format!(
                    "Variable '{name}' {}.",
                    if exists { "exists" } else { "does not exist" }
                )
            }));
        }
        let inner = self.vars.replace_string(inner).map_err(Failure::fail)?;
        let (cells, children) = if keyword == "Set Suite Variable" {
            if let Some((last, rest)) = cells
                .split_last()
                .filter(|(last, _)| last.starts_with("children="))
            {
                let option = self
                    .vars
                    .replace_string(&last[9..])
                    .map_err(Failure::fail)?;
                (rest, crate::builtin::robot_bool(&option))
            } else {
                (cells, false)
            }
        } else {
            (cells, false)
        };
        if decoration == '$'
            && (cells.len() > 1
                || cells
                    .first()
                    .is_some_and(|c| c.starts_with('@') && is_collection_reference(c)))
        {
            return Err(Failure::fail(format!("Setting list value to scalar variable '{name}' is not supported anymore. Create list variable '@{{{inner}}}' instead.")));
        }
        let value = if cells.is_empty() {
            self.vars.replace_scalar(&name)
        } else {
            self.definition_value(decoration, cells)
        }
        .map_err(Failure::fail)?;
        let scope = keyword
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_ascii_uppercase();
        self.store_variable(&scope, &inner, value.clone(), frame)?;
        if children {
            if let Some(scope) = self.child_vars.last_mut() {
                scope.set(&inner, value.clone())
            }
        }
        self.log("INFO", format!("{name} = {}", value.assignment_text()));
        Ok(Value::None)
    }

    pub(super) fn store_variable(
        &mut self,
        scope: &str,
        name: &str,
        value: Value,
        frame: &Frame,
    ) -> Result<(), Failure> {
        let mut ctx = Ctx {
            runner: self,
            frame: frame.clone(),
            library: None,
        };
        match scope {
            "GLOBAL" => {
                ctx.runner.vars.global.set(name, value.clone());
                for suite in ctx
                    .runner
                    .vars
                    .suites
                    .iter_mut()
                    .chain(&mut ctx.runner.child_vars)
                {
                    suite.set(name, value.clone());
                }
                ctx.set_suite_variable(name, value)
            }
            "SUITES" => {
                if let Some(children) = ctx.runner.child_vars.last_mut() {
                    children.set(name, value.clone());
                }
                ctx.set_suite_variable(name, value)
            }
            "SUITE" => ctx.set_suite_variable(name, value),
            "TEST" | "TASK" => ctx.set_test_variable(name, value),
            "LOCAL" => ctx.set_local_variable(name, value),
            _ => return Err(Failure::fail(format!("Invalid variable scope '{scope}'."))),
        }
        Ok(())
    }
}
