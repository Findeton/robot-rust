// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! An embedding binary supplies the keyword catalogue and optional reporting hooks.

use std::path::PathBuf;

use chrono::{DateTime, Local};
use clap::Parser;
use robot_rust::cli::{self, Hooks};
use robot_rust::exec::Runner;
use robot_rust::library::{no_state, KeywordDef, LibraryDef, Scope};
use robot_rust::output::{Message, SuiteResult};
use robot_rust::registry::Registry;
use robot_rust::value::Value;

#[derive(Parser)]
struct Command {
    #[command(flatten)]
    options: cli::Options,
}

#[derive(Default)]
struct Host {
    name: String,
    finished: bool,
}

impl Hooks for Host {
    fn before_run(
        &mut self,
        _: &mut Runner,
        name: &str,
        metadata: &[(String, String)],
    ) -> anyhow::Result<()> {
        self.name = name.to_owned();
        assert_eq!(metadata, &[("Mode".to_owned(), "test".to_owned())]);
        Ok(())
    }

    fn after_run(&mut self) {
        self.finished = true;
    }

    fn report(
        &self,
        suite: &SuiteResult,
        errors: &[Message],
        _: &DateTime<Local>,
    ) -> anyhow::Result<()> {
        assert!(self.finished);
        assert!(errors.is_empty());
        assert_eq!(self.name, "Example");
        assert_eq!(suite.counts().pass, 1);
        Ok(())
    }
}

#[test]
fn a_host_adds_keywords_and_receives_results_after_cleanup() {
    let host_library = LibraryDef {
        name: "Sample".into(),
        scope: Scope::Suite,
        create: no_state,
        keywords: vec![KeywordDef::native("Double", &["text"], |_, args| {
            Ok(Value::Str(args.string("text")?.repeat(2)))
        })],
    };
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("example.robot");
    std::fs::write(&path, "*** Settings ***\nLibrary    Sample\n*** Test Cases ***\nCase\n    ${answer}=    Double    ha\n    Should Be Equal    ${answer}    haha\n").unwrap();
    let command = Command::parse_from(["sample", "--output", "NONE", "--metadata", "Mode:test"]);
    let mut host = Host::default();
    let exit = cli::run(
        command.options,
        &[path],
        Registry::standard(vec![host_library]),
        &mut host,
    )
    .unwrap();
    assert_eq!(exit, 0);
    assert!(host.finished);
}
