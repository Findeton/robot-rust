// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Parses Robot Framework's space-separated format.
//!
//! Cells are separated by two or more spaces or a tab. A cell starting with
//! `#` starts a comment. A row whose first data cell is `...` continues the
//! previous statement. Only the implemented subset of the language is
//! supported; anything else becomes an [`Step::Invalid`] that fails when run,
//! so an unsupported construct can never pass silently.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use regex::Regex;

use crate::model::{
    take_option, Branch, BranchKind, Call, Control, ControlKind, File, FileKind, Fixture, ForLoop,
    Import, Settings, Step, TestDef, TryBranch, UserKeyword, VariableDef,
};

/// The error of a `RETURN` in a test, as Robot 7 gives it.
pub const RETURN_OUTSIDE_KEYWORD: &str = "RETURN can only be used inside a user keyword.";

/// A row of cells from one physical line.
#[derive(Debug)]
struct Row {
    line: usize,
    cells: Vec<String>,
}

/// A logical statement: one row and its `...` continuations.
#[derive(Debug)]
struct Statement {
    line: usize,
    /// The cells of each physical row, without indentation or `...`.
    rows: Vec<Vec<String>>,
}

impl Statement {
    fn cells(&self) -> Vec<String> {
        self.rows.iter().flatten().cloned().collect()
    }

    /// Continuation rows normally start on a new line. A trailing unescaped
    /// backslash joins the next row, and a literal \n supplies its own newline.
    fn text_after_first(&self) -> String {
        let mut text = String::new();
        for (i, row) in self.rows.iter().enumerate() {
            let cells = if i == 0 { &row[1..] } else { &row[..] };
            if i == 0 && cells.is_empty() {
                continue;
            }
            for (j, cell) in cells.iter().enumerate() {
                if j > 0 {
                    text.push(' ');
                }
                if crate::names::is_escaped(cell, cell.len()) {
                    text.push_str(&cell[..cell.len() - 1]);
                } else {
                    text.push_str(cell);
                }
            }
            let joined = cells.last().is_some_and(|cell| {
                let end = cell.strip_suffix('n').unwrap_or(cell);
                crate::names::is_escaped(end, end.len())
            });
            if !joined {
                text.push('\n');
            }
        }
        text.trim_end().to_string()
    }
}

fn separator() -> &'static Regex {
    static SEPARATOR: OnceLock<Regex> = OnceLock::new();
    SEPARATOR.get_or_init(|| Regex::new(r"[ \t]*\t[ \t]*| {2,}").expect("valid separator regex"))
}

fn assignment() -> &'static Regex {
    static ASSIGN: OnceLock<Regex> = OnceLock::new();
    ASSIGN.get_or_init(|| {
        Regex::new(r"^[$@&]\{(?:[^{}]|\{[^{}]*\})+\}(\[[^\]]*\])?( ?=)?$")
            .expect("valid assign regex")
    })
}

/// Splits one physical line into cells, dropping comments.
fn split_line(line: &str) -> Vec<String> {
    let trimmed = line.trim_end();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut cells: Vec<String> = separator().split(trimmed).map(str::to_string).collect();
    if let Some(first) = cells.first_mut() {
        // A single leading space is not a separator, but it is not data either.
        if first.starts_with(' ') {
            *first = first.trim_start().to_string();
        }
    }
    if let Some(comment) = cells.iter().position(|cell| cell.starts_with('#')) {
        cells.truncate(comment);
    }
    while cells.last().is_some_and(String::is_empty) {
        cells.pop();
    }
    cells
}

fn rows_of(text: &str, directory: &Path) -> Vec<Row> {
    let curdir = directory.to_string_lossy();
    text.trim_start_matches('\u{feff}')
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line = line.replace("${CURDIR}", &curdir);
            let cells = split_line(&line);
            (!cells.is_empty()).then(|| Row {
                line: index + 1,
                cells,
            })
        })
        .collect()
}

/// Which section a header names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Settings,
    Variables,
    Tests,
    Keywords,
    Comments,
    Unknown,
}

fn section_of(header: &str) -> Section {
    let name = header
        .trim_matches(|c: char| c == '*' || c.is_whitespace())
        .to_lowercase();
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.as_str() {
        "settings" | "setting" => Section::Settings,
        "variables" | "variable" => Section::Variables,
        "test cases" | "test case" | "tasks" | "task" => Section::Tests,
        "keywords" | "keyword" => Section::Keywords,
        "comments" | "comment" => Section::Comments,
        _ => Section::Unknown,
    }
}

/// Parses a file from disk.
///
/// # Errors
/// When the file cannot be read.
pub fn parse_file(path: &Path, kind: FileKind) -> Result<File> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(parse_text(&text, path, kind))
}

/// Parses file contents. `path` names the source and its directory replaces `${CURDIR}`.
pub fn parse_text(text: &str, path: &Path, kind: FileKind) -> File {
    let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut file = File {
        path: path.to_path_buf(),
        kind,
        settings: Settings::default(),
        variables: Vec::new(),
        tests: Vec::new(),
        keywords: Vec::new(),
        errors: Vec::new(),
    };
    let mut section: Option<Section> = None;
    // Statements of the current section; for tests and keywords, grouped per item.
    let mut flat: Vec<Statement> = Vec::new();
    let mut items: Vec<(String, usize, Vec<Statement>)> = Vec::new();

    let flush = |section: Option<Section>,
                 flat: &mut Vec<Statement>,
                 items: &mut Vec<(String, usize, Vec<Statement>)>,
                 file: &mut File| {
        match section {
            Some(Section::Settings) => {
                for statement in flat.drain(..) {
                    setting(&statement, file);
                }
            }
            Some(Section::Variables) => {
                for statement in flat.drain(..) {
                    let mut cells = statement.cells().into_iter();
                    if let Some(name) = cells.next() {
                        let name = name.trim_end_matches('=').trim_end().to_string();
                        file.variables.push(VariableDef {
                            name,
                            values: cells.collect(),
                            line: statement.line,
                        });
                    }
                }
            }
            Some(Section::Tests) => {
                let template = file.settings.test_template.clone();
                for (name, line, statements) in items.drain(..) {
                    let test = test_case(name, line, statements, template.as_deref());
                    file.tests.push(test);
                }
            }
            Some(Section::Keywords) => {
                for (name, line, statements) in items.drain(..) {
                    file.keywords.push(user_keyword(name, line, statements));
                }
            }
            _ => {
                flat.clear();
                items.clear();
            }
        }
    };

    for row in rows_of(text, &directory) {
        let first = row.cells.first().cloned().unwrap_or_default();
        if first.starts_with('*') {
            flush(section, &mut flat, &mut items, &mut file);
            let found = section_of(&first);
            if found == Section::Unknown {
                file.errors.push(format!(
                    "{}:{}: unrecognised section header {first:?}",
                    path.display(),
                    row.line
                ));
            }
            if kind == FileKind::Resource && found == Section::Tests {
                file.errors.push(format!(
                    "{}: a resource file cannot contain tests",
                    path.display()
                ));
            }
            section = Some(found);
            continue;
        }
        let Some(current) = section else { continue };
        let leading = row.cells.iter().take_while(|cell| cell.is_empty()).count();
        let data: Vec<String> = row.cells.iter().skip(leading).cloned().collect();
        let is_continuation = data.first().is_some_and(|cell| cell == "...");
        match current {
            Section::Settings | Section::Variables => {
                if is_continuation {
                    if let Some(last) = flat.last_mut() {
                        last.rows.push(data.into_iter().skip(1).collect());
                    }
                } else {
                    flat.push(Statement {
                        line: row.line,
                        rows: vec![data],
                    });
                }
            }
            Section::Tests | Section::Keywords => {
                // A leading indented row declares an item with an empty name.
                // Preserve the item and its line so subsequent IDs stay stable.
                if leading > 0 && !is_continuation && items.is_empty() {
                    items.push((String::new(), row.line, Vec::new()));
                }
                if is_continuation {
                    if let Some((_, _, statements)) = items.last_mut() {
                        if let Some(last) = statements.last_mut() {
                            last.rows.push(data.into_iter().skip(1).collect());
                        } else {
                            statements.push(Statement {
                                line: row.line,
                                rows: vec![vec![String::new()]],
                            });
                        }
                    }
                } else if leading == 0 {
                    let mut rest = row.cells.into_iter();
                    let name = rest.next().unwrap_or_default();
                    let mut statements = Vec::new();
                    let rest: Vec<String> = rest.collect();
                    if !rest.is_empty() {
                        statements.push(Statement {
                            line: row.line,
                            rows: vec![rest],
                        });
                    }
                    items.push((name, row.line, statements));
                } else if let Some((_, _, statements)) = items.last_mut() {
                    statements.push(Statement {
                        line: row.line,
                        rows: vec![data],
                    });
                }
            }
            Section::Comments | Section::Unknown => {}
        }
    }
    flush(section, &mut flat, &mut items, &mut file);
    file
}

fn normalized_setting(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn fixture(values: &[String], line: usize) -> Fixture {
    match values.split_first() {
        None => Fixture::Disabled,
        Some((name, _)) if name.eq_ignore_ascii_case("NONE") || name.is_empty() => {
            Fixture::Disabled
        }
        Some((name, args)) => Fixture::Call(Call {
            line,
            assign: Vec::new(),
            name: name.clone(),
            args: args.to_vec(),
        }),
    }
}

fn setting(statement: &Statement, file: &mut File) {
    let cells = statement.cells();
    let Some((name, values)) = cells.split_first() else {
        return;
    };
    let settings = &mut file.settings;
    let line = statement.line;
    match normalized_setting(name).as_str() {
        "documentation" => settings.documentation = Some(statement.text_after_first()),
        "name" => settings.name = values.first().cloned(),
        "metadata" => {
            if let Some((key, rest)) = values.split_first() {
                settings.metadata.push((key.clone(), rest.join(" ")));
            }
        }
        "suite setup" | "suite precondition" => settings.suite_setup = fixture(values, line),
        "suite teardown" | "suite postcondition" => settings.suite_teardown = fixture(values, line),
        "test setup" | "task setup" | "test precondition" => {
            settings.test_setup = fixture(values, line)
        }
        "test teardown" | "task teardown" | "test postcondition" => {
            settings.test_teardown = fixture(values, line);
        }
        "test template" | "task template" => settings.test_template = values.first().cloned(),
        "test timeout" | "task timeout" => settings.test_timeout = values.first().cloned(),
        "test tags" | "task tags" | "force tags" => {
            settings.test_tags.extend(values.iter().cloned())
        }
        "default tags" => settings.default_tags.extend(values.iter().cloned()),
        "keyword tags" => settings.keyword_tags.extend(values.iter().cloned()),
        "library" => {
            if let Some((library, rest)) = values.split_first() {
                let mut args = rest.to_vec();
                let mut alias = None;
                if let Some(position) = args
                    .iter()
                    .position(|cell| cell == "AS" || cell == "WITH NAME")
                {
                    alias = args.get(position + 1).cloned();
                    args.truncate(position);
                }
                settings.imports.push(Import::Library {
                    name: library.clone(),
                    args,
                    alias,
                    line,
                });
            }
        }
        "resource" => {
            if let Some(path) = values.first() {
                settings.imports.push(Import::Resource {
                    path: path.clone(),
                    line,
                });
            }
        }
        "variables" => {
            if let Some(path) = values.first() {
                settings.imports.push(Import::Variables {
                    path: path.clone(),
                    line,
                });
            }
        }
        other => file.errors.push(format!(
            "{}:{line}: non-existing setting {other:?}",
            file.path.display()
        )),
    }
}

fn simple_control(
    line: usize,
    keyword: &str,
    mut args: Vec<String>,
    nested: bool,
    in_loop: bool,
) -> Step {
    let kind = if keyword == "VAR" {
        let name = if args.is_empty() {
            String::new()
        } else {
            args.remove(0)
        };
        let (mut scope, mut separator) = (None, None);
        let options: &[&str] = if name.starts_with('$') {
            &["scope", "separator"]
        } else {
            &["scope"]
        };
        while let Some((key, value)) = take_option(&mut args, options) {
            if key == "scope" {
                scope = Some(value)
            } else {
                separator = Some(value)
            }
        }
        ControlKind::Var {
            name,
            values: args,
            scope,
            separator,
        }
    } else {
        if !in_loop || !args.is_empty() {
            let why = if !nested {
                "is not allowed in this context."
            } else if !in_loop {
                "can only be used inside a loop."
            } else {
                "does not accept arguments."
            };
            return Step::Invalid {
                line,
                message: format!("{keyword} {why}"),
            };
        }
        if keyword == "BREAK" {
            ControlKind::Break
        } else {
            ControlKind::Continue
        }
    };
    Step::Control(Control {
        line,
        kind,
        body: Vec::new(),
    })
}

#[cfg(test)]
fn inline_if(line: usize, cells: &[String]) -> Step {
    inline_if_with_context(line, cells, false, false)
}

/// `IF  cond  Keyword  args  ELSE IF  cond  Keyword  ELSE  Keyword` on one line.
fn inline_if_with_context(line: usize, cells: &[String], in_loop: bool, keyword: bool) -> Step {
    let mut branches: Vec<Branch> = Vec::new();
    let mut kind = BranchKind::If;
    let mut rest = cells.iter().peekable();
    loop {
        let condition = match kind {
            BranchKind::Else => None,
            _ => match rest.next() {
                Some(condition) => Some(condition.clone()),
                None => {
                    return Step::Invalid {
                        line,
                        message: "Inline IF branch has no condition.".into(),
                    }
                }
            },
        };
        let mut call: Vec<String> = Vec::new();
        let mut next = None;
        for cell in rest.by_ref() {
            match cell.as_str() {
                "ELSE IF" => {
                    next = Some(BranchKind::ElseIf);
                    break;
                }
                "ELSE" => {
                    next = Some(BranchKind::Else);
                    break;
                }
                _ => call.push(cell.clone()),
            }
        }
        if call.is_empty() {
            return Step::Invalid {
                line,
                message: "Inline IF branch cannot be empty.".into(),
            };
        }
        if assignment().is_match(&call[0]) {
            return Step::Invalid {
                line,
                message: "Inline IF branches cannot contain assignments.".into(),
            };
        }
        let name = call.remove(0);
        branches.push(Branch {
            line,
            kind,
            error: None,
            condition,
            body: vec![match name.as_str() {
                "BREAK" | "CONTINUE" | "VAR" => simple_control(line, &name, call, true, in_loop),
                "RETURN" if keyword => Step::Return { line, values: call },
                "RETURN" => Step::Invalid {
                    line,
                    message: RETURN_OUTSIDE_KEYWORD.into(),
                },
                _ => Step::Call(Call {
                    line,
                    assign: Vec::new(),
                    name,
                    args: call,
                }),
            }],
        });
        match next {
            Some(following) if kind != BranchKind::Else => kind = following,
            Some(_) => {
                return Step::Invalid {
                    line,
                    message: "Inline IF has a branch after ELSE.".into(),
                }
            }
            None => break,
        }
    }
    Step::If {
        line,
        branches,
        assign: vec![],
    }
}

/// Builds the body of a test or keyword from its statements, handling blocks.
struct BodyBuilder {
    templated: bool,
    /// A user keyword's body, where `RETURN` is allowed.
    keyword: bool,
    /// Open blocks: the steps collected so far for each nesting level.
    stack: Vec<Frame>,
}

enum Frame {
    Root(Vec<Step>),
    For(ForLoop),
    Control(Control),
    If { line: usize, branches: Vec<Branch> },
}

impl Frame {
    fn steps(&mut self) -> &mut Vec<Step> {
        match self {
            Frame::Root(steps) => steps,
            Frame::For(for_loop) => &mut for_loop.body,
            Frame::Control(control) => match &mut control.kind {
                ControlKind::Try(branches) => {
                    &mut branches.last_mut().expect("initial TRY branch").body
                }
                _ => &mut control.body,
            },
            Frame::If { branches, .. } => {
                &mut branches
                    .last_mut()
                    .expect("an IF frame always has a branch")
                    .body
            }
        }
    }
}

impl BodyBuilder {
    fn new(templated: bool, keyword: bool) -> Self {
        Self {
            templated,
            keyword,
            stack: vec![Frame::Root(Vec::new())],
        }
    }

    fn push(&mut self, step: Step) {
        self.stack
            .last_mut()
            .expect("the root frame is never popped")
            .steps()
            .push(step);
    }

    fn in_loop(&self) -> bool {
        self.stack.iter().any(|f| {
            matches!(
                f,
                Frame::For(_)
                    | Frame::Control(Control {
                        kind: ControlKind::While { .. },
                        ..
                    })
            )
        })
    }

    fn statement(&mut self, line: usize, cells: Vec<String>) {
        let Some(first) = cells.first().cloned() else {
            return;
        };
        match first.as_str() {
            "" => self.push(Step::Invalid {
                line,
                message: "Keyword name cannot be empty.".into(),
            }),
            "FOR" => {
                let mut rest = cells.into_iter().skip(1);
                let mut variables = Vec::new();
                // Robot normalizes individual whitespace characters in a separator,
                // but an arbitrary cell starting with IN is not a loop flavor.
                let mut flavor = String::new();
                for cell in rest.by_ref() {
                    let normalized = cell.replace(char::is_whitespace, " ");
                    if matches!(
                        normalized.as_str(),
                        "IN" | "IN RANGE" | "IN ZIP" | "IN ENUMERATE"
                    ) {
                        flavor = normalized;
                        break;
                    }
                    variables.push(cell);
                }
                let values = rest.collect();
                self.stack.push(Frame::For(ForLoop {
                    line,
                    variables,
                    flavor,
                    values,
                    body: Vec::new(),
                }));
            }
            "IF" => {
                if cells.len() > 2 {
                    self.push(inline_if_with_context(
                        line,
                        &cells[1..],
                        self.in_loop(),
                        self.keyword,
                    ));
                    return;
                }
                let branch = Branch {
                    line,
                    kind: BranchKind::If,
                    error: None,
                    condition: cells.get(1).cloned(),
                    body: Vec::new(),
                };
                self.stack.push(Frame::If {
                    line,
                    branches: vec![branch],
                });
            }
            "EXCEPT" | "ELSE" | "FINALLY"
                if matches!(
                    self.stack.last(),
                    Some(Frame::Control(Control {
                        kind: ControlKind::Try(_),
                        ..
                    }))
                ) =>
            {
                let mut patterns = cells[1..].to_vec();
                let kind = match first.as_str() {
                    "EXCEPT" => "EXCEPT",
                    "ELSE" => "ELSE",
                    _ => "FINALLY",
                };
                let mut assign = None;
                if kind == "EXCEPT" && patterns.len() >= 2 && patterns[patterns.len() - 2] == "AS" {
                    assign = patterns.pop();
                    patterns.pop();
                }
                let pattern_type = take_option(&mut patterns, &["type"]).map(|(_, v)| v);
                if let Some(Frame::Control(Control {
                    kind: ControlKind::Try(branches),
                    ..
                })) = self.stack.last_mut()
                {
                    branches.push(TryBranch {
                        kind,
                        patterns,
                        pattern_type,
                        assign,
                        body: vec![],
                    })
                }
            }
            "ELSE IF" | "ELSE" => {
                let kind = if first == "ELSE" {
                    BranchKind::Else
                } else {
                    BranchKind::ElseIf
                };
                match self.stack.last_mut() {
                    Some(Frame::If { branches, .. }) => {
                        let args = &cells[1..];
                        let error = if kind == BranchKind::Else && !args.is_empty()
                            || args.len() > 1
                        {
                            let mut parts: Vec<_> = args.iter().map(|s| format!("'{s}'")).collect();
                            let last = parts.pop().unwrap_or_default();
                            let got = if parts.is_empty() {
                                last
                            } else {
                                format!("{} and {last}", parts.join(", "))
                            };
                            let rule = if kind == BranchKind::Else {
                                "ELSE does not accept arguments"
                            } else {
                                "ELSE IF cannot have more than one condition"
                            };
                            Some(format!("{rule}, got {got}."))
                        } else {
                            None
                        };
                        branches.push(Branch {
                            line,
                            kind,
                            error,
                            condition: (!args.is_empty()).then(|| args.join(", ")),
                            body: Vec::new(),
                        });
                    }
                    _ => self.push(Step::Invalid {
                        line,
                        message: format!("{first} without an IF"),
                    }),
                }
            }
            "END" => {
                if self.stack.len() == 1 {
                    self.push(Step::Invalid {
                        line,
                        message: "END without an opening block".into(),
                    });
                    return;
                }
                let step = match self.stack.pop() {
                    Some(Frame::For(for_loop)) => Step::For(for_loop),
                    Some(Frame::Control(control)) => Step::Control(control),
                    Some(Frame::If {
                        line: if_line,
                        branches,
                    }) => Step::If {
                        line: if_line,
                        branches,
                        assign: vec![],
                    },
                    _ => return,
                };
                self.push(step);
            }
            "RETURN" if self.keyword => self.push(Step::Return {
                line,
                values: cells.into_iter().skip(1).collect(),
            }),
            "RETURN" => self.push(Step::Invalid {
                line,
                message: RETURN_OUTSIDE_KEYWORD.into(),
            }),
            "TRY" | "WHILE" | "GROUP" => {
                let mut args = cells[1..].to_vec();
                let mut invalid = None;
                let kind = match first.as_str() {
                    "TRY" => ControlKind::Try(vec![TryBranch {
                        kind: "TRY",
                        patterns: args,
                        pattern_type: None,
                        assign: None,
                        body: vec![],
                    }]),
                    "GROUP" => ControlKind::Group(args.first().cloned()),
                    _ => {
                        let (mut limit, mut on_limit, mut on_limit_message) = (None, None, None);
                        while let Some((key, value)) =
                            take_option(&mut args, &["limit", "on_limit", "on_limit_message"])
                        {
                            match key.as_str() {
                                "limit" => limit = Some(value),
                                "on_limit" => on_limit = Some(value),
                                _ => on_limit_message = Some(value),
                            }
                        }
                        if args.len() > 1 {
                            invalid = Some(format!(
                                "WHILE accepts only one condition, got {} conditions.",
                                args.len()
                            ));
                        }
                        if limit.is_none() && on_limit.is_some() {
                            invalid = Some(
                                "WHILE option 'on_limit' cannot be used without 'limit'."
                                    .to_string(),
                            );
                        }
                        if limit.is_none() && on_limit_message.is_some() {
                            invalid = Some(
                                "WHILE option 'on_limit_message' cannot be used without 'limit'."
                                    .to_string(),
                            );
                        }
                        ControlKind::While {
                            condition: args.first().cloned(),
                            limit,
                            on_limit,
                            on_limit_message,
                        }
                    }
                };
                self.stack.push(Frame::Control(Control {
                    line,
                    kind,
                    body: vec![],
                }));
                if cells.len() > 2 && first == "GROUP" {
                    invalid = Some("GROUP accepts only one argument.".into());
                }
                if let Some(message) = invalid {
                    self.push(Step::Invalid { line, message });
                }
            }
            "VAR" | "BREAK" | "CONTINUE" => {
                self.push(simple_control(
                    line,
                    &first,
                    cells[1..].to_vec(),
                    self.stack.len() > 1,
                    self.in_loop(),
                ));
            }
            "EXCEPT" | "FINALLY" => self.push(Step::Invalid {
                line,
                message: format!("{first} is not allowed in this context."),
            }),
            _ if self.templated => self.push(Step::Row { line, args: cells }),
            _ => self.push(call(line, cells)),
        }
    }

    fn finish(mut self) -> Vec<Step> {
        while self.stack.len() > 1 {
            let (line, message) = match self.stack.last() {
                Some(Frame::For(for_loop)) => (for_loop.line, "FOR loop has no closing END"),
                Some(Frame::Control(control)) => (
                    control.line,
                    match control.kind {
                        ControlKind::Try(_) => "TRY structure must have closing END.",
                        ControlKind::While { .. } => "WHILE loop must have closing END.",
                        _ => "GROUP must have closing END.",
                    },
                ),
                Some(Frame::If { line, .. }) => (*line, "IF has no closing END"),
                _ => (0, ""),
            };
            // A malformed loop must never execute before the syntax error.
            self.stack.pop();
            self.push(Step::Invalid {
                line,
                message: message.into(),
            });
        }
        match self.stack.pop() {
            Some(Frame::Root(steps)) => steps,
            _ => Vec::new(),
        }
    }
}

/// A keyword call row: leading variable cells are the assignment.
fn call(line: usize, cells: Vec<String>) -> Step {
    let mut assign = Vec::new();
    let mut rest = cells.into_iter().peekable();
    while let Some(cell) = rest.peek() {
        if assignment().is_match(cell) {
            let cell = rest.next().unwrap_or_default();
            if cell.ends_with('=') && rest.peek().is_some_and(|s| assignment().is_match(s)) {
                return Step::Invalid {
                    line,
                    message: "Assign mark '=' can be used only with the last variable.".into(),
                };
            }
            assign.push(cell.trim_end_matches('=').trim_end().to_string());
        } else {
            break;
        }
    }
    match rest.next() {
        Some(name) if name == "IF" && !assign.is_empty() => {
            let mut step = inline_if_with_context(line, &rest.collect::<Vec<_>>(), false, false);
            if let Step::If {
                assign: targets, ..
            } = &mut step
            {
                *targets = assign
            }
            step
        }
        Some(name) => Step::Call(Call {
            line,
            assign,
            name,
            args: rest.collect(),
        }),
        None => Step::Invalid {
            line,
            message: "Keyword name cannot be empty.".into(),
        },
    }
}

fn test_case(
    name: String,
    line: usize,
    statements: Vec<Statement>,
    suite_template: Option<&str>,
) -> TestDef {
    let mut test = TestDef {
        name,
        line,
        documentation: None,
        tags: None,
        setup: Fixture::Unset,
        teardown: Fixture::Unset,
        template: None,
        timeout: None,
        body: Vec::new(),
    };
    // Settings may appear anywhere in the body; read them first to know about a template.
    let mut body = Vec::new();
    for statement in statements {
        let cells = statement.cells();
        let first = cells.first().map(String::as_str).unwrap_or_default();
        if first.starts_with('[') && first.ends_with(']') {
            let values: Vec<String> = cells.iter().skip(1).cloned().collect();
            match normalized_setting(first.trim_matches(|c| c == '[' || c == ']')).as_str() {
                "documentation" => test.documentation = Some(statement.text_after_first()),
                "tags" => test.tags.get_or_insert_with(Vec::new).extend(values),
                "setup" | "precondition" => test.setup = fixture(&values, statement.line),
                "teardown" | "postcondition" => test.teardown = fixture(&values, statement.line),
                "template" => {
                    test.template = Some(values.first().cloned().unwrap_or_else(|| "NONE".into()))
                }
                "timeout" if values.len() > 1 => body.push((
                    statement.line,
                    Err(format!(
                        "Setting 'Timeout' accepts only one value, got {}.",
                        values.len()
                    )),
                )),
                "timeout" => test.timeout = values.first().cloned(),
                other => body.push((
                    statement.line,
                    Err(format!("Non-existing setting '[{other}]'.")),
                )),
            }
        } else {
            body.push((statement.line, Ok(cells)));
        }
    }
    let template = match test.template.as_deref() {
        Some(own) => (!own.eq_ignore_ascii_case("NONE")).then_some(own),
        None => suite_template.filter(|t| !t.eq_ignore_ascii_case("NONE")),
    };
    let mut builder = BodyBuilder::new(template.is_some(), false);
    for (line, step) in body {
        match step {
            Ok(cells) => builder.statement(line, cells),
            Err(message) => builder.push(Step::Invalid { line, message }),
        }
    }
    test.body = builder.finish();
    test
}

fn user_keyword(name: String, line: usize, statements: Vec<Statement>) -> UserKeyword {
    let mut keyword = UserKeyword {
        name,
        line,
        arguments: Vec::new(),
        arguments_line: None,
        documentation: None,
        tags: Vec::new(),
        setup: Fixture::Unset,
        teardown: Fixture::Unset,
        timeout: None,
        legacy_return: Vec::new(),
        body: Vec::new(),
    };
    let mut builder = BodyBuilder::new(false, true);
    for statement in statements {
        let cells = statement.cells();
        let first = cells.first().map(String::as_str).unwrap_or_default();
        if first.starts_with('[') && first.ends_with(']') {
            let values: Vec<String> = cells.iter().skip(1).cloned().collect();
            match normalized_setting(first.trim_matches(|c| c == '[' || c == ']')).as_str() {
                "arguments" => {
                    keyword.arguments = values;
                    keyword.arguments_line = Some(statement.line);
                }
                "documentation" => keyword.documentation = Some(statement.text_after_first()),
                "tags" => keyword.tags = values,
                "setup" => keyword.setup = fixture(&values, statement.line),
                "teardown" => keyword.teardown = fixture(&values, statement.line),
                "timeout" if values.len() > 1 => builder.push(Step::Invalid {
                    line: statement.line,
                    message: format!(
                        "Setting 'Timeout' accepts only one value, got {}.",
                        values.len()
                    ),
                }),
                "timeout" => keyword.timeout = values.first().cloned(),
                "return" => keyword.legacy_return = values,
                other => builder.push(Step::Invalid {
                    line: statement.line,
                    message: format!("Non-existing setting '[{other}]'."),
                }),
            }
        } else {
            builder.statement(statement.line, cells);
        }
    }
    keyword.body = builder.finish();
    keyword
}

/// Resolves an import path relative to the importing file's directory.
pub fn resolve_relative(base: &Path, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base.parent().unwrap_or(Path::new(".")).join(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_if_has_one_call_per_branch() {
        let cells: Vec<String> = ["$a", "Kw A", "x", "ELSE IF", "$b", "Kw B", "ELSE", "Kw C"]
            .iter()
            .map(ToString::to_string)
            .collect();
        let Step::If { branches, .. } = inline_if(3, &cells) else {
            panic!("not an IF")
        };
        assert_eq!(branches.len(), 3);
        assert_eq!(branches[2].kind, BranchKind::Else);
        let Step::Call(call) = &branches[0].body[0] else {
            panic!("not a call")
        };
        assert_eq!(
            (call.name.as_str(), call.args.as_slice()),
            ("Kw A", ["x".to_string()].as_slice())
        );
    }

    fn parse(text: &str) -> File {
        parse_text(text, Path::new("/data/example.robot"), FileKind::Suite)
    }

    #[test]
    fn splits_cells_and_drops_comments() {
        assert_eq!(
            split_line("    Log    a  b\tc   # note"),
            vec!["", "Log", "a", "b", "c"]
        );
        assert_eq!(
            split_line("Name with one space"),
            vec!["Name with one space"]
        );
        assert_eq!(split_line("    \\#    x"), vec!["", "\\#", "x"]);
    }

    #[test]
    fn parses_tests_templates_and_continuations() {
        let file = parse(
            "*** Settings ***\nTest Template    Row\nTest Tags    a    b\n...    c\n\n\
             *** Test Cases ***    A    B\nFirst\n    [Tags]    x\n    1    2\n    ...    3\n\
             Second\n    [Template]    NONE\n    ${x}=    Get    1\n    Log    ${x}\n",
        );
        assert_eq!(file.settings.test_tags, vec!["a", "b", "c"]);
        let first = &file.tests[0];
        assert_eq!(first.tags.as_deref(), Some(&["x".to_string()][..]));
        match &first.body[0] {
            Step::Row { args, .. } => assert_eq!(args, &["1", "2", "3"]),
            other => panic!("unexpected {other:?}"),
        }
        match &file.tests[1].body[0] {
            Step::Call(call) => {
                assert_eq!(call.assign, vec!["${x}"]);
                assert_eq!(call.name, "Get");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_blocks() {
        let file = parse(
            "*** Keywords ***\nK\n    [Arguments]    ${a}\n    FOR    ${x}    ${y}    IN    1    2\n        \
             IF    $a == '1'\n            Log    one\n        ELSE IF    $a\n            Log    two\n        \
             ELSE\n            Log    three\n        END\n    END\n    RETURN    done\n",
        );
        let keyword = &file.keywords[0];
        assert_eq!(keyword.arguments, vec!["${a}"]);
        let Step::For(for_loop) = &keyword.body[0] else {
            panic!("expected FOR")
        };
        assert_eq!(for_loop.variables, vec!["${x}", "${y}"]);
        assert_eq!(for_loop.values, vec!["1", "2"]);
        let Step::If { branches, .. } = &for_loop.body[0] else {
            panic!("expected IF")
        };
        assert_eq!(branches.len(), 3);
        assert!(matches!(keyword.body[1], Step::Return { .. }));
    }

    #[test]
    fn documentation_joins_rows_with_newlines() {
        let file = parse("*** Settings ***\nDocumentation    One    two\n...\n...    three\n");
        assert_eq!(
            file.settings.documentation.as_deref(),
            Some("One two\n\nthree")
        );
    }
}
