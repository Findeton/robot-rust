// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The parsed form of a `.robot` or `.resource` file.

use std::path::PathBuf;

/// Whether a file holds tests or is an imported resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// A `.robot` file: a suite.
    Suite,
    /// A `.resource` file: keywords and variables only.
    Resource,
}

/// One parsed data file.
#[derive(Clone, Debug)]
pub struct File {
    /// Absolute path of the file.
    pub path: PathBuf,
    /// Suite or resource.
    pub kind: FileKind,
    /// The `*** Settings ***` section.
    pub settings: Settings,
    /// The `*** Variables ***` section, in order.
    pub variables: Vec<VariableDef>,
    /// The `*** Test Cases ***` section, in order.
    pub tests: Vec<TestDef>,
    /// The `*** Keywords ***` section, in order.
    pub keywords: Vec<UserKeyword>,
    /// Problems found while parsing; Robot reports these and keeps going.
    pub errors: Vec<String>,
}

/// A setting that may be explicitly disabled with `NONE`.
#[derive(Clone, Debug, Default)]
pub enum Fixture {
    /// Not given.
    #[default]
    Unset,
    /// Given as `NONE`.
    Disabled,
    /// A keyword call.
    Call(Call),
}

impl Fixture {
    /// The call, if one is configured.
    pub fn call(&self) -> Option<&Call> {
        match self {
            Fixture::Call(call) => Some(call),
            _ => None,
        }
    }

    /// This value, or `parent` when this one is not given.
    pub fn or<'a>(&'a self, parent: &'a Fixture) -> &'a Fixture {
        match self {
            Fixture::Unset => parent,
            other => other,
        }
    }
}

/// The settings of a file.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// `Documentation`.
    pub documentation: Option<String>,
    /// `Name`.
    pub name: Option<String>,
    /// `Metadata` entries.
    pub metadata: Vec<(String, String)>,
    /// `Suite Setup`.
    pub suite_setup: Fixture,
    /// `Suite Teardown`.
    pub suite_teardown: Fixture,
    /// `Test Setup`.
    pub test_setup: Fixture,
    /// `Test Teardown`.
    pub test_teardown: Fixture,
    /// `Test Template`.
    pub test_template: Option<String>,
    /// `Test Timeout`.
    pub test_timeout: Option<String>,
    /// `Test Tags` (or `Force Tags`).
    pub test_tags: Vec<String>,
    /// `Default Tags`.
    pub default_tags: Vec<String>,
    /// `Keyword Tags`.
    pub keyword_tags: Vec<String>,
    /// `Library`, `Resource` and `Variables` imports, in order.
    pub imports: Vec<Import>,
}

/// An import in the settings.
#[derive(Clone, Debug)]
pub enum Import {
    /// `Library  name  args...`.
    Library {
        /// The library name or path as written.
        name: String,
        /// Arguments to the library.
        args: Vec<String>,
        /// Alias given with `AS`.
        alias: Option<String>,
        /// Source line.
        line: usize,
    },
    /// `Resource  path`.
    Resource {
        /// The path as written.
        path: String,
        /// Source line.
        line: usize,
    },
    /// `Variables  path  args...`.
    Variables {
        /// The path as written.
        path: String,
        /// Source line.
        line: usize,
    },
}

/// A `*** Variables ***` entry.
#[derive(Clone, Debug)]
pub struct VariableDef {
    /// The name with its decoration, e.g. `${NAME}`, `@{LIST}` or `&{DICT}`.
    pub name: String,
    /// The value cells.
    pub values: Vec<String>,
    /// Source line.
    pub line: usize,
}

/// A keyword call, or a data row of a templated test.
#[derive(Clone, Debug)]
pub struct Call {
    /// Source line.
    pub line: usize,
    /// Variables the result is assigned to, with their trailing `=` removed.
    pub assign: Vec<String>,
    /// The keyword name.
    pub name: String,
    /// The arguments as written.
    pub args: Vec<String>,
}

/// A `FOR` loop.
#[derive(Clone, Debug)]
pub struct ForLoop {
    /// Source line.
    pub line: usize,
    /// The loop variables.
    pub variables: Vec<String>,
    /// `IN`, `IN RANGE`, `IN ENUMERATE` or `IN ZIP`.
    pub flavor: String,
    /// The values after the flavor.
    pub values: Vec<String>,
    /// The loop body.
    pub body: Vec<Step>,
}

/// One `IF` / `ELSE IF` / `ELSE` branch.
#[derive(Clone, Debug)]
pub struct Branch {
    /// Source line.
    pub line: usize,
    /// `IF`, `ELSE IF` or `ELSE`.
    pub kind: BranchKind,
    /// Header errors invalidate the whole IF, including unselected branches.
    pub error: Option<String>,
    /// The condition; empty for `ELSE`.
    pub condition: Option<String>,
    /// The branch body.
    pub body: Vec<Step>,
}

/// The kind of an `IF` branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchKind {
    /// `IF`.
    If,
    /// `ELSE IF`.
    ElseIf,
    /// `ELSE`.
    Else,
}

/// Control statements whose options and body are part of the result model.
#[derive(Clone, Debug)]
pub struct Control {
    pub line: usize,
    pub kind: ControlKind,
    pub body: Vec<Step>,
}

#[derive(Clone, Debug)]
pub enum ControlKind {
    Var {
        name: String,
        values: Vec<String>,
        scope: Option<String>,
        separator: Option<String>,
    },
    While {
        condition: Option<String>,
        limit: Option<String>,
        on_limit: Option<String>,
        on_limit_message: Option<String>,
    },
    Group(Option<String>),
    Break,
    Continue,
    Try(Vec<TryBranch>),
}

/// One arm of a TRY statement, including EXCEPT matching and assignment.
#[derive(Clone, Debug)]
pub struct TryBranch {
    pub kind: &'static str,
    pub patterns: Vec<String>,
    pub pattern_type: Option<String>,
    pub assign: Option<String>,
    pub body: Vec<Step>,
}

/// Extract only trailing options. An option-like value in the middle is data.
pub(crate) fn take_option(cells: &mut Vec<String>, keys: &[&str]) -> Option<(String, String)> {
    let (key, value) = cells.last()?.split_once('=')?;
    let key = key.to_ascii_lowercase();
    if !keys.contains(&key.as_str()) {
        return None;
    }
    let value = value.to_string();
    cells.pop();
    Some((key, value))
}

impl ForLoop {
    /// Separate the values and mode-specific named options of a FOR header.
    pub fn arguments(&self) -> (Vec<String>, std::collections::BTreeMap<String, String>) {
        let keys: &[&str] = match self.flavor.as_str() {
            "IN ENUMERATE" => &["start"],
            "IN ZIP" => &["mode", "fill"],
            _ => &[],
        };
        let mut values = self.values.clone();
        let mut options = std::collections::BTreeMap::new();
        while let Some((key, value)) = take_option(&mut values, keys) {
            options.entry(key).or_insert(value);
        }
        (values, options)
    }
}

/// A step in a test or keyword body.
#[derive(Clone, Debug)]
pub enum Step {
    Control(Control),
    /// A keyword call.
    Call(Call),
    /// A templated data row: the arguments to the template keyword.
    Row {
        /// Source line.
        line: usize,
        /// The cells of the row.
        args: Vec<String>,
    },
    /// A `FOR` loop.
    For(ForLoop),
    /// An `IF` structure.
    If {
        /// Source line of the `IF`.
        line: usize,
        /// Assignment before an inline IF.
        assign: Vec<String>,
        /// The branches, in order.
        branches: Vec<Branch>,
    },
    /// `RETURN  values`.
    Return {
        /// Source line.
        line: usize,
        /// The returned values.
        values: Vec<String>,
    },
    /// A statement the runner does not support; running it fails with the message.
    Invalid {
        /// Source line.
        line: usize,
        /// Why it is invalid.
        message: String,
    },
}

/// A test case.
#[derive(Clone, Debug)]
pub struct TestDef {
    /// The test name.
    pub name: String,
    /// Source line of the name.
    pub line: usize,
    /// `[Documentation]`.
    pub documentation: Option<String>,
    /// `[Tags]`.
    pub tags: Option<Vec<String>>,
    /// `[Setup]`.
    pub setup: Fixture,
    /// `[Teardown]`.
    pub teardown: Fixture,
    /// `[Template]`; `Some("NONE")` disables the suite template.
    pub template: Option<String>,
    /// `[Timeout]`.
    pub timeout: Option<String>,
    /// The body.
    pub body: Vec<Step>,
}

/// A user keyword from a `*** Keywords ***` section.
#[derive(Clone, Debug)]
pub struct UserKeyword {
    /// The keyword name, possibly with embedded arguments.
    pub name: String,
    /// Source line of the name.
    pub line: usize,
    /// `[Arguments]`.
    pub arguments: Vec<String>,
    /// Source line of the argument declaration, when present.
    pub arguments_line: Option<usize>,
    /// `[Documentation]`.
    pub documentation: Option<String>,
    /// `[Tags]`.
    pub tags: Vec<String>,
    /// `[Setup]`.
    pub setup: Fixture,
    /// `[Teardown]`.
    pub teardown: Fixture,
    /// `[Timeout]`.
    pub timeout: Option<String>,
    /// `[Return]` values, the old form of `RETURN`.
    pub legacy_return: Vec<String>,
    /// The body.
    pub body: Vec<Step>,
}
