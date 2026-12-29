# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Drive the pinned upstream acceptance harness, swapping only its runner."""

import os
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from interpreter import Interpreter
from robot.api import TestSuite

HERE = Path(__file__).resolve().parent


class Rust(Interpreter):
    @property
    def runner(self):
        return [os.environ["RUST_ROBOT"]]


def get_variables():
    # Upstream also configures Python paths, console colors and markers.
    # Rust already writes only output.xml to --outputdir by default.
    return {"INTERPRETER": Rust(sys.executable), "RUNNER DEFAULTS": ""}


# Suite-level options that would prevent even starting these fixtures.
# Retain the original assertions (including ones that need these options).
# Report these suites separately so they do not imply support for the flags.
ADAPTED = {
    "cli/console/verbose_layout": "--variable FAIL:YES --log mylog.html --report myreport.html",
    "cli/dryrun/run_keyword_variants": "--dryrun",
    "keywords/optional_given_when_then": "",
    "output/statistics": "",
    "parsing/same_setting_multiple_times": "",
    "rpa/task_aliases": "",
    "running/skip": "",
    "standard_libraries/builtin/length": "",
    "standard_libraries/builtin/run_keyword": "",
    "standard_libraries/builtin/should_be_equal": "",
    "standard_libraries/builtin/should_be_true": "",
    "variables/automatic_variables": "--exclude exclude -e e2 --include include_this_test",
}
GLOB = "variables/catenate_scalars_in_variable_table"
# The two JSON-only checks in this otherwise relevant suite would require
# an additional Python schema validator and a JSON output implementation.
EXCLUDE = {
    "core/suite_setup_and_teardown": {84: "JSON output", 96: "JSON output"},
    "parsing/data_formats/resource_extensions": {28: "docutils", 32: "docutils"},
}


class Outputs:
    """Capture each Rust output before upstream deletes it for the next run."""

    ROBOT_LISTENER_API_VERSION = 3

    def __init__(self, rf, binary):
        self.binary = str(binary)
        self.data = (rf / "atest/testdata").resolve()
        self.seen = {}
        self.launches = 0
        self.outputs = 0

    def end_library_keyword(self, data, implementation, result):
        if result.name != "Run Process":
            return
        messages = [m.message for m in result.body.filter(messages=True)]
        if not any(self.binary in m for m in messages):
            return  # Rebot may also read a Rust result.
        self.launches += 1
        output = Path(os.environ["TEMPDIR"]) / "output/output.xml"
        if not output.is_file():
            return  # CLI error, disabled output, or an alternate destination.
        root = ET.parse(output).getroot()
        self.outputs += 1
        generator = root.get("generator", "")
        if root.get("schemaversion") != "5" or not generator.startswith("Robot 7.4.2 (robot-rust "):
            raise RuntimeError(f"Unexpected result format: {root.attrib}")
        for suite in root.findall(".//suite[@source]"):
            path = Path(suite.get("source")).resolve()
            if path.is_relative_to(self.data) and path.suffix == ".robot":
                observed = self.seen.setdefault(str(path.relative_to(self.data)), {})
                for test in suite.findall("test"):
                    observed.setdefault(int(test.get("line")), set()).add(
                        test.find("status").get("status")
                    )


def run(rf, binary, out):
    names = (HERE / "suites.txt").read_text().splitlines()
    root = TestSuite(name="Rust")
    for name in names:
        suite = TestSuite.from_file_system(rf / f"atest/robot/{name}.robot")
        if name in EXCLUDE:
            suite.tests = [t for t in suite.tests if t.lineno not in EXCLUDE[name]]
        if name == "output/statistics":
            # "My Setup" constructs --tagstatcombine and other unported
            # options, then invokes Run Tests on this directory.
            suite.setup.name = "Run Tests"
            suite.setup.args = (ADAPTED[name], "misc/suites")
        elif name in ADAPTED:
            suite.setup.args = (ADAPTED[name], suite.setup.args[1])
        if name == GLOB:
            data = rf / "atest/testdata"
            sources = sorted(str(p.relative_to(data)) for p in data.glob(suite.setup.args[1]))
            suite.setup.args = (suite.setup.args[0], " ".join(sources))
        root.suites.append(suite)
    os.chdir(rf)  # TestCheckerLibrary loads doc/schema/result.xsd from here.
    os.environ.update(RUST_ROBOT=str(binary), PYTHONCASEOK="True", ATEST_VALIDATE_OUTPUT="TRUE")
    outputs = Outputs(rf, binary)
    root.run(
        listener=[outputs],
        variablefile=[str(Path(__file__).resolve())],
        console="none",
        log="NONE",
        report="NONE",
        output=str(out),
    )
    xml = ET.parse(out)
    errors = xml.findall("./errors/msg[@level='ERROR']")
    if errors:
        raise RuntimeError([e.text for e in errors])
    if outputs.launches < len(names) or not outputs.outputs:
        raise RuntimeError(
            f"Only {outputs.launches} Rust launches and {outputs.outputs} XML outputs"
        )
    return xml, outputs
