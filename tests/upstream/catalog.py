# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Disposition of the upstream files and cases outside our execution set."""

from pathlib import Path


def exclusion(path):
    parts = Path(path).parts
    area, name = parts[0], Path(path).stem
    if name == "__init__":
        return "harness resource or initialization"
    if area in ("libdoc", "testdoc", "rebot", "external"):
        return f"{area} tool"
    if area == "test_libraries":
        return "Python test library protocol"
    if area == "standard_libraries" and len(parts) > 2:
        if parts[1] == "builtin":
            return f"unported BuiltIn: {name}"
        if parts[1] == "string":
            return f"unported String: {name}"
        return f"unported library: {parts[1]}"
    if area == "variables":
        return "VAR statement" if name == "var_syntax" else "Python or external variable file"
    if area == "keywords":
        if name.startswith("trace_log"):
            return "TRACE argument/return logging"
        if parts[1] == "type_conversion":
            return "Python argument type conversion"
        return "Python library keyword dispatch"
    if area == "tags":
        return "Rebot" if "rebot" in name else f"unsupported tag option: {name}"
    if area == "output":
        if parts[1] == "listener_interface":
            return "Python listener interface"
        return f"output feature: {name}"
    if area == "parsing":
        if parts[1] in ("data_formats", "utf8_data"):
            return f"additional source format: {name}"
        return f"parser feature: {name}"
    if area == "cli":
        if parts[1] == "rebot":
            return "Rebot"
        if parts[1] == "model_modifiers":
            return "Python model modifiers"
        return f"CLI {parts[1]}: {name}"
    if area == "running":
        if parts[1] in ("while", "try_except", "group"):
            return f"unsupported block: {parts[1]}"
        if name.startswith("timeouts"):
            return "timing and Python timeout hooks"
        if name in ("stopping_with_signal", "detect_recursion"):
            return "signal or recursion stress test"
        return f"execution feature: {name}"
    if area == "rpa":
        return "RPA mode"
    if area == "core" and name == "binary_data":
        return "Python bytes objects"
    if name == "easter":
        return "Easter library"
    return None


def reason(message):
    # The full original assertion message always accompanies this category
    # in the report. Classification never determines whether a test passed.
    if "\nActual:\n" in message:
        # An expected error is often itself a missing keyword or variable.
        # Diagnose only the actual outcome, preserving both texts in report.json.
        actual = message.rsplit("\nActual:\n", 1)[1]
        message = "had wrong message.\n" + actual
    if "unexpected argument" in message or "cannot be used multiple times" in message:
        return "unsupported CLI option"
    if "Errors in test execution:" in message:
        return "execution diagnostics"
    if "Wrong number of suites" in message or "More than one test" in message:
        return "selection or test names"
    if "does not exist" in message and ".html" in message:
        return "HTML output"
    if "has no item in index" in message:
        return "missing result item"
    if "Parent suite setup failed:" in message:
        return "fixture suite setup"
    if "No keyword with name " in message:
        return "keyword not found"
    if "not supported by robot-rust" in message:
        return "unsupported statement"
    if "Evaluating expression" in message or "Invalid IF condition" in message:
        return "expression"
    if "Variable '" in message or "variable '" in message:
        return "variable resolution"
    if "output.xml" in message and "FileNotFoundError" in message:
        return "CLI produced no XML"
    if "syslog.txt" in message:
        return "syslog"
    if (
        "No test '" in message
        or "Wrong number of tests" in message
        or "contains no tests" in message
    ):
        return "selection or test names"
    if "teardown failed" in message.lower() or "Setup failed:" in message:
        return "setup or teardown"
    if "had wrong message" in message:
        return "expected message"
    if "Status of '" in message:
        return "expected status"
    if "tag" in message.lower():
        return "tags"
    if "log message" in message.lower() or "IndexError" in message:
        return "keyword trace or log"
    if "should be" in message.lower() and "length" in message.lower():
        return "length assertion"
    if "Several failures" in message:
        return "multiple assertions"
    if "!=" in message or "different:" in message:
        return "value comparison"
    return "other assertion"
