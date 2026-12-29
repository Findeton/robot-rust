// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Test-only bridge to the public Rust APIs used by the upstream tests.
//! Each input line is a JSON request and yields exactly one JSON response.

use std::io::{self, BufRead, Write};
use std::path::Path;

use robot_rust::model::{BranchKind, FileKind, Fixture, Import, Step};
use robot_rust::parser::parse_file;
use robot_rust::select::{Glob, TagPattern};
use robot_rust::suite::normalize_tags;
use robot_rust::vars::unescape;
use serde_json::{json, Value};

fn fixture(setting: &Fixture) -> Value {
    match setting {
        Fixture::Unset => Value::Null,
        Fixture::Disabled => json!(false),
        Fixture::Call(c) => json!([c.line, c.name, c.args]),
    }
}

fn body(steps: &[Step]) -> Vec<Value> {
    steps
        .iter()
        .map(|step| match step {
            Step::Call(c) => json!([c.line, "call", c.assign, c.name, c.args]),
            Step::Row { line, args } => json!([line, "row", args]),
            Step::Return { line, values } => json!([line, "return", values]),
            Step::Invalid { line, message } => json!([line, "invalid", message]),
            Step::For(f) => {
                let (values, options) = f.arguments();
                json!([
                    f.line,
                    "for",
                    f.variables,
                    f.flavor,
                    values,
                    options,
                    body(&f.body)
                ])
            }
            Step::Control(c) => {
                use robot_rust::model::ControlKind::*;
                let line = c.line;
                match &c.kind {
                    Var {
                        name,
                        values,
                        scope,
                        separator,
                    } => json!([line, "var", name, values, scope, separator]),
                    While {
                        condition,
                        limit,
                        on_limit,
                        on_limit_message,
                    } => json!([
                        line,
                        "while",
                        condition,
                        limit,
                        on_limit,
                        on_limit_message,
                        body(&c.body)
                    ]),
                    Group(name) => json!([line, "group", name, body(&c.body)]),
                    Break => json!([line, "break"]),
                    Continue => json!([line, "continue"]),
                    Try(branches) => json!([
                        line,
                        "try",
                        branches
                            .iter()
                            .map(|b| json!([
                                b.kind,
                                b.patterns,
                                b.pattern_type,
                                b.assign,
                                body(&b.body)
                            ]))
                            .collect::<Vec<_>>()
                    ]),
                }
            }
            Step::If {
                line,
                assign,
                branches,
            } => {
                let arms: Vec<_> = branches
                    .iter()
                    .map(|b| {
                        let kind = match b.kind {
                            BranchKind::If => "IF",
                            BranchKind::ElseIf => "ELSE IF",
                            BranchKind::Else => "ELSE",
                        };
                        json!([kind, b.condition, body(&b.body)])
                    })
                    .collect();
                json!([line, "if", assign, arms])
            }
        })
        .collect()
}

fn model(path: &Path) -> anyhow::Result<Value> {
    let kind = if path.extension().is_some_and(|ext| ext == "resource") {
        FileKind::Resource
    } else {
        FileKind::Suite
    };
    let file = parse_file(path, kind)?;
    let settings = file.settings;
    let imports: Vec<_> = settings
        .imports
        .iter()
        .map(|item| match item {
            Import::Library {
                name,
                args,
                alias,
                line,
            } => json!([line, "LibraryImport", name, args, alias]),
            Import::Resource { path, line } => json!([line, "ResourceImport", path]),
            Import::Variables { path, line } => json!([line, "VariablesImport", path]),
        })
        .collect();
    let variables: Vec<_> = file
        .variables
        .iter()
        .map(|v| json!([v.line, v.name, v.values]))
        .collect();
    let tests: Vec<_> = file
        .tests
        .iter()
        .map(|t| {
            json!({
                "name": t.name, "line": t.line, "doc": t.documentation, "tags": t.tags,
                "setup": fixture(&t.setup), "teardown": fixture(&t.teardown),
                "template": t.template, "timeout": t.timeout, "body": body(&t.body)
            })
        })
        .collect();
    let keywords: Vec<_> = file
        .keywords
        .iter()
        .map(|k| {
            json!({
                "name": k.name, "line": k.line, "doc": k.documentation, "tags": k.tags,
                "setup": fixture(&k.setup), "teardown": fixture(&k.teardown),
                "arguments": k.arguments, "return": k.legacy_return,
                "timeout": k.timeout, "body": body(&k.body)
            })
        })
        .collect();
    Ok(json!({
        "imports": imports, "variables": variables, "tests": tests, "keywords": keywords,
        "name": settings.name, "doc": settings.documentation, "metadata": settings.metadata,
        "suite_setup": fixture(&settings.suite_setup), "suite_teardown": fixture(&settings.suite_teardown),
        "test_setup": fixture(&settings.test_setup), "test_teardown": fixture(&settings.test_teardown),
        "template": settings.test_template, "timeout": settings.test_timeout,
        "test_tags": settings.test_tags, "default_tags": settings.default_tags, "keyword_tags": settings.keyword_tags
    }))
}

fn request(args: &[Value]) -> anyhow::Result<Value> {
    let string = |n: usize| args[n].as_str().expect("string input");
    let strings = |n: usize| serde_json::from_value::<Vec<String>>(args[n].clone());
    Ok(match string(0) {
        "model" => model(Path::new(string(1)))?,
        "unescape" => json!(unescape(string(1))),
        "tags" => json!(normalize_tags(strings(1)?)),
        "glob" => json!(Glob::new(string(1))
            .map_err(anyhow::Error::msg)?
            .matches(string(2))),
        "tag_pattern" => json!(TagPattern::new(string(1))
            .map_err(anyhow::Error::msg)?
            .matches(&strings(2)?)),
        operation => anyhow::bail!("unknown request {operation}"),
    })
}

fn main() -> anyhow::Result<()> {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let args: Vec<Value> = serde_json::from_str(&line?)?;
        writeln!(out, "{}", request(&args)?)?;
        out.flush()?;
    }
    Ok(())
}
