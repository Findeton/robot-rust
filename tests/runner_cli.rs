// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The robot-rust binary's exit status: errors in the test data fail a
//! `--dryrun --require-ported` run, the workflow's gate, and a malformed
//! selection pattern is an error rather than a pattern that matches nothing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

fn robot_rust(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_robot-rust"))
        .current_dir(directory)
        .args(["--output", "NONE", "--console", "quiet"])
        .args(args)
        .output()
        .expect("running robot-rust")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn data_errors_fail_a_require_ported_dry_run() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("broken.robot"),
        "*** Settings ***\nResource    missing.resource\nVariables    values.py\n\n\
         *** Unknown Section ***\nx\n\n*** Test Cases ***\nCase\n    No Operation\n",
    )
    .expect("suite");
    let gate = robot_rust(
        directory.path(),
        &["--dryrun", "--require-ported", "broken.robot"],
    );
    let errors = stderr(&gate);
    assert_eq!(gate.status.code(), Some(252), "{errors}");
    for expected in [
        "unrecognised section header \"*** Unknown Section ***\"",
        "importing resource 'missing.resource' failed",
        "variable files ('values.py') are not supported",
        // The missing resource is reported as unreadable and as a failed import.
        "--require-ported: the test data has 4 errors",
    ] {
        assert!(errors.contains(expected), "{expected:?} in:\n{errors}");
    }
    // Without the gate, data errors are reported and the passing test decides.
    let plain = robot_rust(directory.path(), &["--dryrun", "broken.robot"]);
    assert_eq!(plain.status.code(), Some(0), "{}", stderr(&plain));
    assert!(stderr(&plain).contains("unrecognised section header"));
}

#[test]
fn a_clean_require_ported_dry_run_passes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("clean.robot"),
        "*** Test Cases ***\nCase\n    No Operation\n",
    )
    .expect("suite");
    let output = robot_rust(
        directory.path(),
        &["--dryrun", "--require-ported", "clean.robot"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn a_malformed_selection_pattern_is_an_error() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("tagged.robot"),
        "*** Test Cases ***\nCase\n    [Tags]    lane-core\n    No Operation\n",
    )
    .expect("suite");
    let output = robot_rust(
        directory.path(),
        &["--dryrun", "--exclude", "lane-[z-a]", "tagged.robot"],
    );
    assert_eq!(output.status.code(), Some(252), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("--exclude: Invalid pattern 'lane-[z-a]'."),
        "{}",
        stderr(&output)
    );
}

#[test]
fn the_binary_runs_resources_and_reports_a_real_failure() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("checks.resource"), "*** Keywords ***\nCheck\n    [Arguments]    ${value}\n    Should Be Equal    ${value}    expected\n").unwrap();
    std::fs::write(dir.path().join("demo.robot"), "*** Settings ***\nResource    checks.resource\n*** Test Cases ***\nGood\n    Check    expected\nBad\n    Check    wrong\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_robot-rust"))
        .current_dir(dir.path())
        .arg("demo.robot")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1), "{}", stderr(&result));
    let xml = std::fs::read_to_string(dir.path().join("output.xml")).unwrap();
    assert!(xml.contains("schemaversion=\"5\""));
    assert!(xml.contains("pass=\"1\" fail=\"1\" skip=\"0\""));
    let selected = robot_rust(dir.path(), &["--test", "Good", "demo.robot"]);
    assert_eq!(selected.status.code(), Some(0), "{}", stderr(&selected));
}

#[test]
fn negative_variable_name_and_invalid_loop_header_in_schema_five() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("loops.robot"),
        r"*** Test Cases ***
Good
    Should Be Equal    ${-1}    negative
    FOR    ${i}    IN RANGE    1
        Log    ${i}
    END
Bad
    FOR    ${i}    IN INVALID    a
        Fail    Unexpected execution
    END
",
    )
    .unwrap();
    for extra in [vec![], vec!["--dryrun"]] {
        let result = Command::new(env!("CARGO_BIN_EXE_robot-rust"))
            .current_dir(dir.path())
            .args(extra)
            .args(["-v", "-1:negative", "loops.robot"])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{}", stderr(&result));
        let xml = std::fs::read_to_string(dir.path().join("output.xml")).unwrap();
        assert!(xml.contains(r#"<for flavor="IN RANGE">"#));
        assert!(xml.contains(r#"<for flavor="IN">"#));
        assert!(xml.contains("<var>IN INVALID</var>"));
        assert!(xml.contains("other valid separator."));
    }
}

#[test]
fn split_string_warns_on_empty_separator_and_reports_bad_limit() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("split.robot"),
        r"*** Settings ***
Library    String
*** Test Cases ***
Empty separator
    ${a}    ${b} =    Split String    one\ntwo    ${EMPTY}
    Should Be Equal    ${a}    one
    Should Be Equal    ${b}    two
Bad limit
    Split String    x    _    invalid
",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_robot-rust"))
        .current_dir(dir.path())
        .arg("split.robot")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(stderr(&result)
        .contains("Using an empty string as a value with argument 'separator' is deprecated."));
    assert!(std::fs::read_to_string(dir.path().join("output.xml")).unwrap().contains(
        "ValueError: Argument 'max_split' got value 'invalid' that cannot be converted to integer."
    ));
}
