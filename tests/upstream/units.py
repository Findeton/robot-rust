# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Run original unittest methods with their implementation imports bound to Rust."""

import ast
import importlib.util
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path


def as_list(arg):
    return [arg] if isinstance(arg, str) else list(arg or ())


class Filter:
    """Let the real CLI filter the tree built by upstream's FilterBaseTest."""

    def __init__(self, **options):
        flags = {
            "include_tags": "-i",
            "exclude_tags": "-e",
            "include_tests": "-t",
            "include_suites": "-s",
        }
        self.args = [
            item
            for k, v in options.items()
            for pattern in as_list(v)
            for item in (flags[k], pattern)
        ]

    def write(self, suite, path):
        if suite.tests:
            lines = ["*** Test Cases ***"]
            for test in suite.tests:
                lines += [test.name, "    [Tags]    " + "    ".join(test.tags), "    No Operation"]
            path.with_suffix(".robot").write_text("\n".join(lines) + "\n")
        else:
            path.mkdir()
            for child in suite.suites:
                self.write(child, path / child.name)

    def read(self, suite, xml):
        # Mutate the very same objects: upstream also asserts on removed branches.
        children = {c.get("name").lower(): c for c in xml.findall("suite")}
        for child in suite.suites:
            self.read(child, children.get(child.name, ET.Element("suite")))
        suite.suites = [s for s in suite.suites if s.name in children]
        tests = {t.name: t for t in suite.tests}
        suite.tests = [tests[t.get("name")] for t in xml.findall("test")]

    def visit_suite(self, suite):
        with tempfile.TemporaryDirectory() as work:
            self.write(suite, Path(work) / suite.name)
            subprocess.run(
                [self.binary, "--runemptysuite", *self.args, suite.name],
                cwd=work,
                check=True,
                stdout=subprocess.DEVNULL,
                timeout=15,
            )
            self.read(suite, ET.parse(Path(work) / "output.xml").find("suite"))


def adapters(probe, binary):
    class Patterns:
        def __init__(self, patterns):
            self.patterns = as_list(patterns)

        @classmethod
        def from_string(cls, pattern):
            return cls(pattern)

        def match(self, tags):
            return any(probe("tag_pattern", p, as_list(tags)) for p in self.patterns)

    class Glob:
        def __init__(self, pattern):
            self.pattern = pattern

        def match(self, text):
            return probe("glob", self.pattern, text)

        def match_any(self, texts):
            return any(self.match(t) for t in texts)

    Filter.binary = binary
    return {
        "model/test_filter.py": {"Filter": Filter},
        "model/test_tags.py": {
            "Tags": lambda values=(): probe("tags", as_list(values)),
            "TagPattern": Patterns,
            "TagPatterns": Patterns,
        },
        "utils/test_escaping.py": {"unescape": lambda text: probe("unescape", text)},
        "utils/test_match.py": {"Matcher": Glob},
    }


def supported(cls, method):
    match cls:
        case "TestFilterByIncludeTags" | "TestFilterBySuiteName" | "TestFilterByTestName":
            # The CLI cannot distinguish an explicit empty include list from None.
            return method != "test_empty_list_matches_none"
        case "TestFilterByExcludeTags" | "TestRemoveEmptySuitesDuringFilter" | "TestNormalizing":
            return True
        case "TestTags":
            return method in {
                "test_empty_init",
                "test_init_with_string",
                "test_init_with_iterable_and_normalization_and_sorting",
            }
        case "TestTagPatterns":
            return method not in {"test_str", "test_non_ascii", "test_seq2str", "test_is_constant"}
        case "TestUnEscape":
            return method != "test_no_backslash"  # passes a non-string through unchanged
        case "TestMatcher":
            return method in {
                "test_matches_with_string",
                "test_matches_with_slashes",
                "test_matches_no_pattern",
                "test_match_any",
                "test_glob_sequence_negative",
                "test_glob_range",
                "test_glob_range_negative",
                "test_escape_wildcards",
            }
    return False


def run(rf, probe, binary):
    if not __debug__:
        raise RuntimeError("Python assertions must be enabled")
    bindings = adapters(probe, binary)
    files = sorted((rf / "utest").rglob("test_*.py"))
    for path in files:
        name = path.relative_to(rf / "utest").as_posix()
        if name in bindings:
            spec = importlib.util.spec_from_file_location(path.stem, path)
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            for key, value in bindings[name].items():
                getattr(module, key)  # fail if a binding disappears
                setattr(module, key, value)
        # Static inventory; generated methods are not counted as declarations.
        for cls in ast.parse(path.read_bytes()).body:
            if not isinstance(cls, ast.ClassDef):
                continue
            for method in cls.body:
                if not isinstance(
                    method, (ast.FunctionDef, ast.AsyncFunctionDef)
                ) or not method.name.startswith("test_"):
                    continue
                case = f"{cls.name}.{method.name}"
                if name not in bindings or not supported(cls.name, method.name):
                    reason = f"Python robot.{name.split('/')[0]} interfaces"
                    if name in bindings:
                        reason = f"{cls.name} API outside Rust adapter"
                        if method.name == "test_empty_list_matches_none":
                            reason = "CLI cannot express explicit empty include list"
                        if cls.name == "TestUnEscape":
                            reason = "non-string unescape input"
                    yield name, case, "excluded", reason, ""
                    continue
                result = unittest.TestResult()
                getattr(module, cls.name)(method.name).run(result)
                if result.errors or result.skipped or result.testsRun != 1:
                    raise RuntimeError((name, case, result.errors, result.skipped))
                if result.failures:
                    yield name, case, "fail", "assertion", result.failures[0][1]
                else:
                    yield name, case, "pass", "", ""
