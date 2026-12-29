// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared argument parsing and command-line execution for native test runners.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};

use crate::exec::{RunOptions, Runner};
use crate::output::{self, Message, SuiteResult};
use crate::registry::Registry;
use crate::suite::{self, BuildErrors, Selection};

#[derive(Default)]
pub(crate) struct Filters(Vec<(String, crate::select::TagPattern)>);

impl Filters {
    fn compile(raw: &[String]) -> Result<Self, String> {
        raw.iter()
            .map(|s| Ok((s.clone(), crate::select::TagPattern::new(s)?)))
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }

    pub(crate) fn reason(&self, tags: &[String], reserved: &str) -> Option<String> {
        if tags.iter().any(|s| crate::names::normalize(s) == reserved) {
            return Some(format!("'{reserved}' tag"));
        }
        if !self.0.iter().any(|(_, p)| p.matches(tags)) {
            return None;
        }
        let mut labels = self
            .0
            .iter()
            .map(|(v, _)| format!("'{v}'"))
            .collect::<Vec<_>>();
        let last = labels.pop()?;
        let plural = if labels.is_empty() { "" } else { "s" };
        let patterns = if labels.is_empty() {
            last
        } else {
            format!("{} and {last}", labels.join(", "))
        };
        let kind = if self.0.iter().any(|(s, _)| {
            s.contains(['*', '?', '['])
                || s.contains("AND")
                || s.contains("OR")
                || s.contains("NOT")
        }) {
            "tag pattern"
        } else {
            "tag"
        };
        Some(format!("{patterns} {kind}{plural}"))
    }
}

#[derive(Default)]
pub(crate) struct Execution {
    pub(crate) skip: Filters,
    pub(crate) skip_on_failure: Filters,
    pub(crate) exit_on_failure: bool,
    pub(crate) doc: Option<String>,
}

pub(crate) fn valid_level(level: &str) -> bool {
    matches!(
        level,
        "TRACE" | "DEBUG" | "INFO" | "WARN" | "ERROR" | "NONE"
    )
}

/// Common runner options. Flatten these into the host's clap parser.
#[derive(clap::Args, Debug)]
pub struct Options {
    /// Check the data and keyword arguments without running library keywords.
    #[arg(long = "dryrun")]
    dry_run: bool,
    /// The output.xml file, relative to --outputdir; NONE writes none.
    #[arg(short = 'o', long, default_value = "output.xml")]
    output: String,
    /// The directory for outputs.
    #[arg(short = 'd', long = "outputdir", default_value = ".")]
    output_dir: PathBuf,
    /// Accepted for compatibility: robot-rust writes no log.html.
    #[arg(short = 'l', long)]
    log: Option<String>,
    /// Accepted for compatibility: robot-rust writes no report.html.
    #[arg(short = 'r', long)]
    report: Option<String>,
    /// The top suite's name.
    #[arg(short = 'N', long)]
    name: Option<String>,
    /// Override the top suite documentation.
    #[arg(short = 'D', long)]
    doc: Option<String>,
    /// Add tags to selected tests or remove tags matching -pattern.
    #[arg(short = 'G', long = "settag", alias = "set-tag")]
    set_tag: Vec<String>,
    /// Keep tests matching these tags in output as skipped.
    #[arg(long)]
    skip: Vec<String>,
    /// Mark failures matching these tags as skipped.
    #[arg(long="skiponfailure",aliases=["skip-on-failure","SkipOnFailure"])]
    skip_on_failure: Vec<String>,
    /// Stop executing tests after the first failure.
    #[arg(short = 'X', long = "exitonfailure", alias = "exit-on-failure")]
    exit_on_failure: bool,
    /// Minimum message level recorded in output.xml.
    #[arg(
        short = 'L',
        long = "loglevel",
        alias = "log-level",
        default_value = "INFO"
    )]
    log_level: String,
    /// Width of the console summary.
    #[arg(short = 'W', long = "consolewidth", default_value_t = 78)]
    console_width: usize,
    /// Run only tests whose tags match this pattern (AND, OR, NOT, * and ?).
    #[arg(short = 'i', long)]
    include: Vec<String>,
    /// Do not run tests whose tags match this pattern.
    #[arg(short = 'e', long)]
    exclude: Vec<String>,
    /// Run only tests whose name or long name matches this pattern.
    #[arg(short = 't', long, alias = "task")]
    test: Vec<String>,
    /// Run only suites whose name or long name matches this pattern.
    #[arg(short = 's', long)]
    suite: Vec<String>,
    /// Set a global variable: NAME:value.
    #[arg(short = 'v', long, allow_hyphen_values = true)]
    variable: Vec<String>,
    /// Set top suite metadata: NAME:value.
    #[arg(short = 'M', long)]
    metadata: Vec<String>,
    /// Do not fail when the selection leaves no tests.
    #[arg(long = "runemptysuite")]
    run_empty_suite: bool,
    /// Always exit with status 0 after a run.
    #[arg(long = "nostatusrc")]
    no_status_rc: bool,
    /// Accepted and ignored, for compatibility with Robot Framework's command
    /// lines: the keyword libraries are compiled in.
    #[arg(short = 'P', long = "pythonpath", value_name = "PATH")]
    _python_path: Vec<String>,
    /// Console output: verbose, dotted, quiet or none.
    #[arg(long, default_value = "verbose")]
    console: String,
    /// In a dry run, fail tests that use keywords not yet ported to Rust, and
    /// fail the run (exit status 252) on any error in the test data.
    #[arg(long = "require-ported")]
    require_ported: bool,
    /// Print the ported and pending keyword counts per library, then exit.
    #[arg(long)]
    pub progress: bool,
    /// After a run, list the pending keywords the selected tests reached.
    #[arg(long = "list-pending")]
    list_pending: bool,
}

/// A host can install listeners, release resources and write additional reports.
pub trait Hooks {
    fn before_run(
        &mut self,
        _runner: &mut Runner,
        _name: &str,
        _metadata: &[(String, String)],
    ) -> Result<()> {
        Ok(())
    }

    /// Called immediately after execution, before any report I/O.
    fn after_run(&mut self) {}

    fn report(
        &self,
        _suite: &SuiteResult,
        _errors: &[Message],
        _generated: &DateTime<Local>,
    ) -> Result<()> {
        Ok(())
    }
}

impl Hooks for () {}

fn pair(text: &str) -> (String, String) {
    match text.split_once(':') {
        Some((name, value)) => (name.to_string(), value.to_string()),
        None => (text.to_string(), String::new()),
    }
}

/// Run the requested suites. The return value follows Robot's exit status convention.
pub fn run(
    cli: Options,
    paths: &[PathBuf],
    registry: Registry,
    hooks: &mut impl Hooks,
) -> Result<u8> {
    let mut stdout = std::io::stdout();
    let registry = Rc::new(registry);
    if cli.progress {
        let mut total = (0, 0);
        for (library, (ported, pending)) in registry.progress() {
            writeln!(
                stdout,
                "{library:<24} {ported:>4} ported {pending:>4} pending"
            )?;
            total.0 += ported;
            total.1 += pending;
        }
        writeln!(
            stdout,
            "{:<24} {:>4} ported {:>4} pending",
            "Total", total.0, total.1
        )?;
        return Ok(0);
    }
    let mut build_errors = BuildErrors::default();
    let mut root = match suite::build(paths, cli.name.as_deref(), &mut build_errors) {
        Ok(root) => root,
        Err(error) => {
            writeln!(std::io::stderr(), "[ ERROR ] {error:#}")?;
            return Ok(252);
        }
    };
    let output_dir = if cli.output_dir.is_absolute() {
        cli.output_dir.clone()
    } else {
        std::env::current_dir()?.join(&cli.output_dir)
    };
    let output_file =
        (!cli.output.eq_ignore_ascii_case("NONE")).then(|| output_dir.join(&cli.output));
    let options = RunOptions {
        dry_run: cli.dry_run,
        variables: cli.variable.iter().map(|v| pair(v)).collect(),
        metadata: cli.metadata.iter().map(|m| pair(m)).collect(),
        output_dir: output_dir.clone(),
        output_file: output_file.clone(),
        require_ported: cli.require_ported,
        verbose_console: cli.console == "verbose",
    };
    // The first SIGINT or SIGTERM stops gracefully. A second signal exits at once.
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        let flag = crate::exec::stop_requested().clone();
        signal_hook::flag::register_conditional_shutdown(signal, 253, flag.clone())?;
        signal_hook::flag::register(signal, flag)?;
    }
    let generated = Local::now();
    let metadata = options.metadata.clone();
    let mut runner = Runner::new(registry, options);
    let level = cli
        .log_level
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if !valid_level(&level) || cli.console_width > 10000 {
        writeln!(
            std::io::stderr(),
            "[ ERROR ] Invalid log level or console width."
        )?;
        return Ok(252);
    }
    let (skip, skip_on_failure) = match Filters::compile(&cli.skip)
        .and_then(|s| Ok((s, Filters::compile(&cli.skip_on_failure)?)))
    {
        Ok(settings) => settings,
        Err(error) => {
            writeln!(std::io::stderr(), "[ ERROR ] {error}")?;
            return Ok(252);
        }
    };
    runner.settings = Execution {
        skip,
        skip_on_failure,
        exit_on_failure: cli.exit_on_failure,
        doc: cli.doc.clone(),
    };
    runner.log_level = level;
    runner.configure_variables(
        &cli.include,
        &cli.exclude,
        &cli.skip,
        &cli.skip_on_failure,
        cli.console_width,
    );
    runner.prepare_selection(&mut root);
    fn add_tags(node: &mut crate::suite::SuiteNode, tags: &[String]) {
        for t in &mut node.tests {
            t.tags = crate::suite::inherit_tags(&t.tags, tags);
        }
        for c in &mut node.children {
            add_tags(c, tags);
        }
    }
    let selection = Selection {
        include: cli.include.clone(),
        exclude: cli.exclude.clone(),
        tests: cli.test.clone(),
        suites: cli.suite.clone(),
    };
    if let Err(error) = suite::try_filter(&mut root, &selection) {
        writeln!(std::io::stderr(), "[ ERROR ] {error:#}")?;
        return Ok(252);
    }
    if !cli.set_tag.is_empty() {
        add_tags(&mut root, &cli.set_tag)
    }
    if root.test_count() == 0 && !cli.run_empty_suite {
        let mut criteria = Vec::new();
        for tag in &cli.include {
            criteria.push(format!("tag '{tag}'"));
        }
        for tag in &cli.exclude {
            criteria.push(format!("excluding tag '{tag}'"));
        }
        for test in &cli.test {
            criteria.push(format!("test '{test}'"));
        }
        writeln!(
            std::io::stderr(),
            "[ ERROR ] Suite '{}' contains no tests matching {}.",
            root.name,
            if criteria.is_empty() {
                "the selection".to_string()
            } else {
                criteria.join(" and ")
            }
        )?;
        return Ok(252);
    }
    hooks.before_run(&mut runner, &root.name, &metadata)?;
    let result = runner.run(&mut root);
    hooks.after_run();
    let mut errors: Vec<Message> = build_errors
        .0
        .into_iter()
        .map(|text| Message {
            time: generated,
            level: "ERROR",
            text,
        })
        .collect();
    errors.extend(runner.errors().iter().cloned());
    for error in &errors {
        writeln!(std::io::stderr(), "[ {} ] {}", error.level, error.text)?;
    }
    if let Some(path) = &output_file {
        output::write(path, &result, &errors, &generated)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    hooks.report(&result, &errors, &generated)?;
    // Counts and the exit status are those of the result as Robot reads it back.
    let counts = result.with_suite_teardown_failures().counts();
    let total = counts.pass + counts.fail + counts.skip;
    writeln!(stdout, "{}", "=".repeat(cli.console_width))?;
    writeln!(
        stdout,
        "{} | {} |\n{total} tests, {} passed, {} failed, {} skipped",
        result.name,
        result.status.as_str(),
        counts.pass,
        counts.fail,
        counts.skip
    )?;
    if let Some(path) = &output_file {
        writeln!(stdout, "Output:  {}", path.display())?;
    }
    if !runner.pending_used.is_empty() {
        writeln!(
            stdout,
            "{} keywords reached by this run are not yet ported to Rust{}",
            runner.pending_used.len(),
            if cli.list_pending {
                ":"
            } else {
                " (list them with --list-pending)."
            }
        )?;
        if cli.list_pending {
            for keyword in &runner.pending_used {
                writeln!(stdout, "  {keyword}")?;
            }
        }
    }
    if cli
        .log
        .as_deref()
        .is_some_and(|log| !log.eq_ignore_ascii_case("NONE"))
        || cli
            .report
            .as_deref()
            .is_some_and(|report| !report.eq_ignore_ascii_case("NONE"))
    {
        writeln!(
            stdout,
            "Only output.xml is supported. Use an external viewer for HTML reports."
        )?;
    }
    // Errors in the test data: unrecognised sections and settings, imports that
    // failed or are not supported, __init__.robot files, invalid variables.
    let data_errors = errors.iter().filter(|error| error.level == "ERROR").count();
    if cli.require_ported && data_errors > 0 {
        writeln!(
            std::io::stderr(),
            "[ ERROR ] --require-ported: the test data has {data_errors} error{} (listed above).",
            if data_errors == 1 { "" } else { "s" }
        )?;
        return Ok(252);
    }
    if cli.no_status_rc {
        return Ok(0);
    }
    Ok(u8::try_from(counts.fail.min(250)).unwrap_or(250))
}

/// Convert an execution or I/O error to the command-line status.
pub fn exit_code(result: Result<u8>) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "[ ERROR ] {error:#}");
            ExitCode::from(255)
        }
    }
}
