# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Independent differential checks. Only these reviewed inputs run on Python."""

import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from robot.api import ExecutionResult
from xmlschema import XMLSchema


RUNS = {
    "cli/runfailed/runfailed1": [[]],
    "cli/runfailed/runfailed2": [[]],
    "cli/runfailed/suite/globs": [[]],
    "core/empty_testcase_and_uk": [[]],
    "core/failing_suite_setup": [[]],
    "core/failing_suite_teardown": [[]],
    "core/keyword_setup": [[]],
    "core/keyword_teardown": [[]],
    "core/overriding_default_settings_with_none": [[]],
    "core/passing_suite_setup": [[]],
    "keywords/user_keyword_arguments": [[]],
    "keywords/user_keyword_return_values": [[]],
    "misc/for_loops": [[]],
    "misc/many_tests": [
        [],
        ["-i", "t1ANDt2"],
        ["-e", "t1", "-t", "Fi*"],
        ["-t", "GlobTestCase[!3-9]"],
        ["-s", "Many Tests", "-t", "*one"],
        ["--runemptysuite", "-t", "missing"],
        ["--dryrun", "-t", "First"],
        ["--name", "Renamed", "-M", "Mode:CLI", "-t", "First"],
    ],
    "misc/normal": [[]],
    "misc/setups_and_teardowns": [[]],
    "misc/skip": [[]],
    "parsing/line_continuation": [[]],
    "parsing/spaces_and_tabs": [[]],
    "running/for/for_dict_iteration": [[]],
    "running/for/for_in_enumerate": [[]],
    "running/for/for_in_range": [[]],
    "running/if/complex_if": [[]],
    "running/if/else_if": [[]],
    "running/if/if_else": [[]],
    "running/return": [[]],
    "running/skip/skip_in_suite_setup": [[]],
    "running/skip/skip_in_suite_teardown": [[]],
    "running/steps_after_failure": [[]],
    "standard_libraries/builtin/fail": [[], ["--nostatusrc"]],
    "standard_libraries/builtin/fatal_error": [[]],
    "standard_libraries/builtin/misc": [[]],
    "standard_libraries/builtin/run_keyword_and_return_status": [[]],
    "standard_libraries/string/split_string": [["--test", "Split String*"]],
    "tags/default_and_force_tags": [[]],
    "tags/default_tags": [[]],
    "tags/force_tags": [[]],
    "tags/include_and_exclude": [[], ["-i", "incl1NOTincl2"], ["-e", "excl*"]],
    "tags/tags_are_not_normalized": [[]],
    "tags/test_tags": [[]],
    "variables/builtin_variables_can_be_overridden": [["-v", "space:space", "-v", "-1:negative"]],
    "variables/commandline_variables": [
        [
            "--variable",
            "NORMAL_TEXT:Hello",
            "--variable",
            "no_colon",
            "-v",
            "SPECIAL:I'll take spam & eggs!!",
            "-v",
            "sPEciAL2:${notvar}",
        ]
    ],
    "variables/variable_table_in_resource_file": [[]],
    "variables/variables_inside_variables": [[]],
}


def signature(node, *, omit_tests=False):
    # Compare ordered trees, retaining assignments, args, messages, statuses,
    # tags, IDs and source lines. Standard library help text is not executable.
    attrs = {k: v for k, v in node.items() if k not in ("start", "elapsed", "time")}
    children = []
    for child in node:
        if omit_tests and child.tag == "test":
            continue
        if child.tag == "doc" and node.tag == "kw" and node.get("owner") in ("BuiltIn", "String"):
            continue
        children.append(signature(child))
    return node.tag, attrs, node.text if not len(node) else None, children


def execute(command, args, source, output, schema):
    result = subprocess.run(
        [
            *command,
            "--console",
            "none",
            "-l",
            "NONE",
            "-r",
            "NONE",
            "-o",
            str(output),
            *args,
            str(source),
        ],
        capture_output=True,
        timeout=30,
    )
    if not output.is_file() or not 0 <= result.returncode <= 250:
        raise RuntimeError((source, result.returncode, result.stderr[:1000]))
    schema.validate(output)
    root = ET.parse(output).getroot()
    if root.get("schemaversion") != "5":
        raise RuntimeError("Not a schema 5 result")
    suite = root.find("suite")
    # Robot propagates parent teardown failures when reading the result.
    tests = {}
    for raw, test in zip(suite.findall("test"), ExecutionResult(output).suite.tests, strict=True):
        if not raw.get("id") or raw.get("id") in tests:
            raise RuntimeError(f"Missing or duplicate test ID in {output}")
        tests[raw.get("id")] = {
            "name": test.name,
            "line": int(raw.get("line")),
            "status": test.status,
            "message": test.message,
            "trace": signature(raw),
        }
    return {
        "selection": [t["name"] for t in tests.values()],
        "rc": result.returncode,
        "suite": signature(suite, omit_tests=True),
        "statistics": signature(root.find("statistics")),
        "errors": signature(root.find("errors")),
    }, tests


def compare(rf, binary, work):
    schema = XMLSchema(rf / "doc/schema/result.xsd")
    for name, scenarios in RUNS.items():
        source = rf / f"atest/testdata/{name}.robot"
        if name == "standard_libraries/string/split_string":
            # The original fixture depends on two absent assertion helpers.
            # Add equivalent exact assertions to a *separate* copy for both
            # engines. The acceptance run still uses the pristine original.
            adapted = work / source.name
            adapted.write_bytes(
                source.read_bytes() + (Path(__file__).with_name("length.resource")).read_bytes()
            )
            source = adapted
        for i, args in enumerate(scenarios):
            key = name + (f"#{i}" if i else "")
            py, rust = [
                execute(cmd, args, source, work / f"{label}-{key.replace('/', '_')}.xml", schema)
                for label, cmd in (
                    ("reference", [sys.executable, "-B", "-E", "-s", str(rf / "src/robot/run.py")]),
                    ("rust", [binary]),
                )
            ]
            yield key, "suite", args, py[0], rust[0]
            for test_id in sorted(py[1].keys() | rust[1].keys()):
                yield key, test_id, args, py[1].get(test_id, {}), rust[1].get(test_id, {})


def verify_checker(rf, binary, work):
    """Negative controls on real Rust output, never included in pass counts."""
    from TestCheckerLibrary import ProcessResults, TestCheckerLibrary

    checker = TestCheckerLibrary()
    output = work / "control.xml"
    source = rf / "atest/testdata/running/skip_with_template.robot"
    names = ["SKIP + PASS -> PASS", "FAIL + ANY -> FAIL", "Only SKIP -> SKIP"]
    args = [arg for name in names for arg in ("--test", name)]
    run = subprocess.run([binary, *args, "-o", output, source], capture_output=True, timeout=15)
    if run.returncode != 1:
        raise RuntimeError(f"Control should have one intentional failure: {run.stderr!r}")
    checker._validate_output(output)
    cases = ExecutionResult(output).suite.tests
    expected = list(zip(names, ("PASS", "FAIL", "SKIP"), ("", "Failed", "All iterations skipped.")))
    if [(t.name, t.status, t.message) for t in cases] != expected:
        raise AssertionError("Wrong or missing reference outcome in Rust control")
    parsed = checker._build_result_from_xml(output)
    parsed.visit(ProcessResults())
    for name in names:
        checker._check_test_status(checker._get_test_from_suite(parsed.suite, name))
    # Corrupt only the in-memory results, preserving return code and counts.
    bad = checker._get_test_from_suite(parsed.suite, names[1])
    bad.message = "unexpected"
    try:
        checker._check_test_status(bad)
    except AssertionError:
        pass
    else:
        raise AssertionError("Upstream accepted a wrong failure message")
    parsed.suite.tests.pop()
    try:
        checker._get_test_from_suite(parsed.suite, names[2])
    except RuntimeError as err:
        if "No test" not in str(err):
            raise
    else:
        raise AssertionError("Upstream accepted a missing skipped test")
    print("Schema 5 and PASS/FAIL/SKIP controls passed. Wrong message and missing test rejected.")
