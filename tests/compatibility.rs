// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! End-to-end regressions found by the upstream Robot comparison.

use std::process::Command;

fn run(suite: &str, options: &[&str], rc: i32) -> String {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("demo.robot"), suite).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_robot-rust"))
        .current_dir(dir.path())
        .args(options)
        .arg("demo.robot")
        .output()
        .unwrap();
    let xml = std::fs::read_to_string(dir.path().join("output.xml")).unwrap_or_default();
    assert_eq!(
        output.status.code(),
        Some(rc),
        "{}\n{}\n{xml}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    xml
}

#[test]
fn nested_dry_run_propagates_invalid_calls() {
    let xml = run(
        r"*** Test Cases ***
Missing
    Run Keyword    Nonexistent
Missing argument
    Run Keyword    Log
Delayed name
    Run Keyword    ${unknown}
",
        &["--dryrun", "--require-ported"],
        2,
    );
    assert!(xml.contains("No keyword with name 'Nonexistent' found."));
    assert!(xml.contains("expected 1 to"));
}

#[test]
fn invalid_structures_cannot_pass() {
    let xml = run(
        r"*** Variables ***
${VAR}    plain
*** Test Cases ***
Invalid IF
    IF    False
    ELSE
        No Operation
    END
Empty keyword
    Empty
Invalid default
    Wrong Default
Assignment
    ${x}=    ${y}    Set Variable    one    two
Timeout
    [Timeout]    1s    deprecated message
    No Operation
Bad timeout
    Timed
*** Keywords ***
Empty
    [Documentation]    Empty
Wrong Default
    [Arguments]    ${arg}=&{VAR}
    No Operation
Timed
    [Timeout]    invalid
    No Operation
",
        &[],
        6,
    );
    for msg in [
        "IF branch cannot be empty.",
        "User keyword cannot be empty.",
        "not dictionary or dictionary-like",
        "Assign mark",
        "accepts only one value",
        "Setting keyword timeout failed",
    ] {
        assert!(xml.contains(msg), "{msg} in {xml}");
    }
}

#[test]
fn selection_obeys_reserved_and_variable_tags() {
    let xml = run(
        r"*** Variables ***
${prefix}    robot
@{tags}    lane    ready
*** Test Cases ***
Excluded
    [Tags]    lane    robot:exclude
    Fail    Wrong
Dynamic exclusion
    [Tags]    lane    ROBOT${{':'}}EXCLUDE
    Fail    Wrong
Skipped
    [Tags]    lane    ${prefix}:skip
    [Setup]    Fail    Should not run
    Fail    Wrong
Included
    [Tags]    @{tags}
    No Operation
",
        &["--include", "lane"],
        0,
    );
    assert!(!xml.contains("Excluded") && !xml.contains("Dynamic exclusion"));
    assert!(xml.contains("Test skipped using 'robot:skip' tag."));
    assert!(xml.contains(r#"pass="1" fail="0" skip="1""#));
}

#[test]
fn delayed_calls_and_typed_collections_preserve_values_and_failures() {
    let xml = run(
        r"*** Variables ***
${later}    ${name}
${name}    hello
*** Test Cases ***
Collection
    Comment    ${ignored}
    @{items}    Create List    before    ${later}    after
    ${left}    @{middle}    ${right}    Set Variable    @{items}
    Should Be Equal    ${middle}[0]    hello
    &{d}    Create Dictionary    greeting=${middle}[0]    key=${42}
    Should Be Equal    ${d.greeting}    hello
    Should Be Equal    ${d}[key]    42    type=int
    Variable Should Not Exist    ${temporary}
    Make Variable    ${d}
    Variable Should Exist    \${from keyword}
    ${v}    Get Variable Value    $from_keyword    ${unresolved default}
    Should Be Equal    ${v.key}    ${42}
    ${out}    Run Keyword If    False    Fail    ${undefined}    ELSE    Set Variable    ok
    Should Be Equal    ${out}    ok
    Run Keyword And Expect Error    REGEXP: b.*m    Fail    boom
    Run Keywords    Log    first    AND    Log    second
    Run Keyword    @{EMPTY}    No Operation
    @{steps}    Create List    Log    arguments
    Run Keyword    @{steps}
    ${rv}    Return Early
    Should Be Equal    ${rv}    done
Wrong formatter
    Should Be Equal    same    same    formatter=bad
Both types
    Should Be Equal    1    1    type=int    types=int
Invalid type
    ${typed: list[bad]}    Create List    1    2
Bad order
    With Args    a=x    @{EMPTY}
Embedded extras
    Embed anything    extra
Unhashable
    &{bad}    Create Dictionary
    Create Dictionary    ${bad}=value
*** Keywords ***
With Args
    [Arguments]    ${a}    @{rest}
    No Operation
Make Variable
    [Arguments]    ${temporary}
    Set Test Variable    $from_keyword    ${temporary}
Embed ${value}
    Log    ${value}
Return Early
    Run Keyword And Return    Set Variable    done
    Fail    not reached
",
        &[],
        6,
    );
    for msg in [
        "Argument 'formatter'",
        "Cannot use both",
        "Unrecognized type 'bad'",
        "positional argument after named",
        "expected 0 arguments",
        "unhashable",
    ] {
        assert!(xml.contains(msg), "{msg} in {xml}");
    }
}

#[test]
fn control_flow_records_iterations_selected_handlers_and_finally() {
    let xml = run(
        r"*** Test Cases ***
Flow
    VAR    @{letters}    A    B    C
    VAR    @{numbers}    1    2
    FOR    ${a}    ${b}    IN ZIP    ${letters}    ${numbers}    mode=LONGEST    fill=X
        Log    ${a}${b}
    END
    Should Be Equal    ${b}    X
    FOR    ${i}    ${v}    IN ENUMERATE    @{letters}    start=5
        IF    $i == 5    CONTINUE
        IF    $i == 6    BREAK
        Fail    unreachable
    END
    Should Be Equal    ${v}    B
    VAR    ${n: int}    0
    WHILE    $n < 4    limit=4
        ${n}    Evaluate    $n + 1
        IF    $n == 2    BREAK
    END
    Should Be Equal    ${n}    ${2}
    TRY
        Fail    a failure
    EXCEPT    b*
        Fail    wrong match
    EXCEPT    a*    type=GLOB    AS    ${caught}
        Should Be Equal    ${caught}    a failure
    ELSE
        Fail    wrong branch
    FINALLY
        VAR    ${done}    result    ok    separator=-
    END
    Should Be Equal    ${done}    result-ok
Bounded
    WHILE    True    limit=2
        No Operation
    END
Strict
    VAR    @{a}    first    second
    VAR    @{b}    one
    FOR    ${x}    ${y}    IN ZIP    ${a}    ${b}    mode=STRICT
        No Operation
    END
Syntax
    TRY
        Nonexistent
    EXCEPT
        No Operation
    END
Skip
    TRY
        Skip    original skip
    EXCEPT
        Fail    skip was caught
    FINALLY
        Log    cleanup
    END
",
        &[],
        3,
    );
    for msg in [
        "<try>",
        r#"pattern_type="GLOB""#,
        "<break>",
        "<continue>",
        r#"status="NOT RUN""#,
        "2 iterations",
        "equal lengths",
        "Nonexistent",
        "cleanup",
        r#"pass="1" fail="3" skip="1""#,
    ] {
        assert!(xml.contains(msg), "{msg} in {xml}");
    }
}

#[test]
fn continued_failures_reach_teardown_and_dry_run_checks_unselected_calls() {
    let xml = run(
        r"*** Test Cases ***
Continue
    [Teardown]    Should Be Equal    ${TEST STATUS}    FAIL
    Run Keyword And Continue On Failure    Fail    intentional
    Log    reached
    Run Keyword And Continue On Failure    Fail    next
",
        &[],
        1,
    );
    assert!(
        xml.contains("1) intentional") && xml.contains("2) next") && xml.contains(">reached</msg>")
    );
    let xml = run(
        r"*** Test Cases ***
Conditional
    Run Keyword If    False    No Operation    ELSE    Missing
Loop
    WHILE    False    limit=2
        Log
    END
Handler
    TRY
        No Operation
    EXCEPT
        Missing2
    END
",
        &["--dryrun", "--require-ported"],
        3,
    );
    assert!(xml.contains("Missing2") && xml.contains("Missing") && xml.contains("expected 1 to"));
}

#[test]
fn native_library_operations_check_real_values_and_fail_on_mismatches() {
    let xml = run(
        r"*** Settings ***
Library    Collections
Library    String
*** Test Cases ***
Operations
    @{letters}    Split String From Right    ab:c:d    :    1
    ${last}    Get From List    ${letters}    -1
    Should Be Equal    ${last}    d
    @{expected}    Create List    ab:c    d
    Lists Should Be Equal    ${letters}    ${expected}
    ${text}    Replace String    ${letters}[0]    :    -
    ${text}    Convert To Upper Case    ${text}
    Should Be Equal    ${text}    AB-C
    ${emoji}    Get Substring    ab😀cd    2    -2
    Should Be Equal    ${emoji}    😀
    &{d}    Create Dictionary    a=${letters}    b=${text}
    Dictionary Should Contain Item    ${d}    b    AB-C
    ${words}    Get From Dictionary    ${d}    a
    List Should Contain Value    ${words}    AB:C    ignore_case=True
    ${copy}    Copy Dictionary    ${d}
    Dictionaries Should Be Equal    ${copy}    ${d}
Mismatch
    &{d}    Create Dictionary    a=first
    Dictionary Should Contain Item    ${d}    a    second
Invalid Index
    @{items}    Create List    one
    Get From List    ${items}    -2
",
        &[],
        2,
    );
    assert!(xml.contains("does not match") && xml.contains("Given index -2"));
}

#[test]
fn control_outcomes_cannot_discard_a_failure() {
    let xml = run(
        r"*** Test Cases ***
Pass
    [Teardown]    Log    cleanup
    Pass Execution    accepted
    Fail    not executed
Prior failure
    Run Keyword And Continue On Failure    Fail    kept failure
    Pass Execution    no override
Invalid return
    Invalid
Template
    [Template]    Log Many
    TRY
        row1
    EXCEPT
        row2
    END
Empty enumeration
    FOR    ${ix}    ${val}    IN ENUMERATE    start=1
        No Operation
    END
*** Keywords ***
Invalid
    TRY
        No Operation
    FINALLY
        RETURN    ok
    END
",
        &[],
        4,
    );
    for expected in [
        "accepted",
        "cleanup",
        "kept failure",
        "RETURN cannot be used in FINALLY branch.",
        "TRY does not support templates.",
        "FOR loop has no values.",
    ] {
        assert!(xml.contains(expected), "{expected} in {xml}")
    }
}

#[test]
fn skip_exit_and_tag_filters_run_in_the_correct_order() {
    let suite = r"*** Test Cases ***
Skipped
    [Tags]    wont-run
    [Setup]    Fail    skipped fixture
    Fail    skipped body
Expected
    [Tags]    known
    Fail    should be skipped
Runs
    [Tags]    smoke
    Log    visible    DEBUG
Fails
    Fail    stop here
After failure
    No Operation
";
    let xml = run(
        suite,
        &[
            "--skip",
            "wont-run",
            "--skiponfailure",
            "known",
            "--exitonfailure",
            "-L",
            "DEBUG",
        ],
        2,
    );
    for expected in [
        "Test skipped using 'wont-run' tag.",
        "Original failure:",
        "should be skipped",
        "robot:exit",
        "exit-on-failure",
        r#"pass="1" fail="2" skip="2""#,
        ">visible</msg>",
    ] {
        assert!(xml.contains(expected), "{expected} in {xml}")
    }
    assert!(!xml.contains("skipped fixture"));
    let xml = run(
        suite,
        &["--include", "smoke", "--settag", "new", "--settag=-smoke"],
        0,
    );
    assert!(
        xml.contains("<tag>new</tag>")
            && !xml.contains("<tag>smoke</tag>")
            && !xml.contains(">visible</msg>")
    );
    assert!(run(suite, &["--include", "new", "--settag", "new"], 252).is_empty());
}

#[test]
fn directory_initialization_honors_scope_and_dynamic_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("cases");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(
        data.join("__init__.robot"),
        r"*** Settings ***
Suite Setup    Initialize
Suite Teardown    Should Be Equal    ${SUITE STATUS}    PASS
*** Keywords ***
Initialize
    Set Suite Variable    $private    hidden
    Set Suite Variable    $shared    from parent    children=True
    Set Global Variable    $global    always
",
    )
    .unwrap();
    std::fs::write(
        data.join("case.robot"),
        r"*** Settings ***
Suite Setup    ${fixture}
Suite Teardown    Should Be Equal    ${fixture_local}    fixture value
*** Variables ***
${fixture}    Verify
*** Keywords ***
Verify
    Set Test Variable    $fixture_local    fixture value
    Variable Should Not Exist    $private
    Should Be Equal    ${shared}    from parent
    Should Be Equal    ${global}    always
*** Test Cases ***
First
    Variable Should Not Exist    $fixture_local
    Set Test Variable    $fixture_local    test value
Second
    Variable Should Not Exist    $fixture_local
    Should Be Equal    ${PREV TEST NAME}    First
    Should Be Equal    ${PREV TEST STATUS}    PASS
",
    )
    .unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_robot-rust"))
        .current_dir(dir.path())
        .arg("cases")
        .output()
        .unwrap();
    let xml = std::fs::read_to_string(dir.path().join("output.xml")).unwrap();
    assert!(
        status.status.success() && xml.contains(r#"pass="2" fail="0" skip="0""#),
        "{xml}"
    );
}

#[test]
fn item_types_and_argument_keys_are_preserved() {
    let xml = run(
        r"*** Settings ***
Library    Collections
*** Variables ***
&{types}    ${1}=integer    1=string    3=foo
*** Test Cases ***
Distinct keys and defaults
    Should Be Equal    ${types}[${1}]    integer
    Should Be Equal    ${types}[1]    string
    ${item}    Get From Dictionary    ${types}    ${1}
    Should Be Equal    ${item}    integer
    ${missing}    Get From Dictionary    ${types}    unknown    ${NONE}
    Should Be Equal    ${missing}    ${NONE}
Missing key
    Log    ${types}[${3}]
Missing key as string
    ${numbers}    Evaluate    {1: 2}
    Log    ${numbers}[1]
Non-string argument
    ${numbers}    Evaluate    {1: 2}
    With Named Arguments    &{numbers}
Immutable sequence
    ${tuple}    Evaluate    (1,)
    ${tuple}[0]    Set Variable    invalid
Wrong list value
    @{items}    Create List    x
    @{items}[0]    Set Variable    invalid
Wrong dictionary value
    &{dict}    Create Dictionary
    &{dict}[x]    Set Variable    invalid
*** Keywords ***
With Named Arguments
    [Arguments]    &{kwargs}
    No Operation
",
        &[],
        6,
    );
    for expected in [
        "has no key '3'.",
        "has no key '1'.",
        "Argument names must be strings.",
        "tuple and does not support item assignment.",
        "Expected list-like value, got string.",
        "Expected dictionary-like value, got string.",
    ] {
        assert!(xml.contains(expected), "{expected} in {xml}");
    }
}

#[test]
fn unnamed_test_retains_id_and_fails_before_fixtures() {
    for options in [&[][..], &["--dryrun"][..]] {
        let xml = run(
            r"*** Test Cases ***
    [Setup]    Fail    unexpected setup
    Log    unexpected body
    [Teardown]    Fail    unexpected teardown
Next
    [Documentation]    Wrapped \
    ...    text
    No Operation
*** Keywords ***
    [Documentation]    Unnamed
    No Operation
",
            options,
            1,
        );
        for expected in [
            r#"id="s1-t1" name="""#,
            r#"id="s1-t2" name="Next""#,
            "<doc>Wrapped text</doc>",
            "Test name cannot be empty.",
            "User keyword name cannot be empty.",
        ] {
            assert!(xml.contains(expected), "{expected} in {xml}");
        }
        assert!(!xml.contains("unexpected"));
    }
}

#[test]
fn invalid_headers_and_argument_declarations_fail_before_the_body() {
    for options in [&[][..], &["--dryrun"][..]] {
        let xml = run(
            r"*** Test Cases ***
Bad ELSE
    IF    True
        Fail    not executed
    ELSE    False
        No Operation
    END
Several conditions
    IF    True
        No Operation
    ELSE IF    False    True
        No Operation
    END
Bad defaults
    Required After Optional
Bad varargs
    Two Lists
Bad kwargs
    After Kwargs
No decoration
    Missing Decoration
*** Keywords ***
Required After Optional
    [Arguments]    ${one}=a    ${two}
    No Operation
Two Lists
    [Arguments]    @{x}    @{y}
    No Operation
After Kwargs
    [Arguments]    &{first}    ${last}
    No Operation
Missing Decoration
    [Arguments]    plain
    No Operation
",
            options,
            6,
        );
        for msg in [
            "ELSE does not accept arguments, got 'False'.",
            "ELSE IF cannot have more than one condition, got 'False' and 'True'.",
            "Non-default argument after default arguments.",
            "Cannot have multiple varargs.",
            "Only last argument can be kwargs.",
            "Invalid argument syntax 'plain'.",
            "Creating keyword 'After Kwargs' failed:",
        ] {
            assert!(xml.contains(msg), "{msg} in {xml}");
        }
        assert_eq!(xml.matches("<branch ").count(), 4);
        assert!(xml.matches(r#"status="NOT RUN""#).count() >= 6, "{xml}");
    }
}

#[test]
fn argument_names_can_include_equals_and_dynamic_names_do_not_recurse() {
    let xml = run(
        r"*** Test Cases ***
Typed
    Typed    n=42
Equals
    Equals    expected
Recursive name
    ${a}    Set Variable    \${b}
    ${b}    Set Variable    \${a}
    Invoke ${a}
*** Keywords ***
Typed
    [Arguments]    ${n: int}
    Should Be Equal    ${n}    ${42}
Equals
    [Arguments]    ${=}
    Should Be Equal    ${=}    expected
",
        &[],
        1,
    );
    assert!(
        xml.contains("No keyword with name 'Invoke ${b}' found."),
        "{xml}"
    );
}
