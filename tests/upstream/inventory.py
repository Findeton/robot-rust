# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Inventory by source file and case, plus a compact reviewable regression gate."""

from collections import Counter, defaultdict
from pathlib import Path

import acceptance
import catalog
import models
import oracle
import units


def declared(row):
    # Keep upstream FAIL/SKIP/PASS plus GLOB/REGEXP/STARTS text verbatim.
    doc = next((r.value for r in row.body if models.kind(r) == "Documentation"), "")
    for marker in ("FAIL", "SKIP", "PASS"):
        if marker in doc:
            return dict(name=row.name, documented=marker, pattern=doc.split(marker, 1)[1].lstrip())
    return dict(name=row.name, documented="PASS", pattern="")


def files(rf, probe, report):
    for folder in ("testdata", "robot"):
        base = rf / "atest" / folder
        for path in sorted(base.rglob("*")):
            if path.suffix not in (".robot", ".resource"):
                continue
            name = path.relative_to(base).as_posix()
            model, status, reason, delta = models.compare(path, probe)
            report["parser"][f"{folder}/{name}"] = dict(status=status, reason=reason, delta=delta)
            if path.suffix == ".robot":
                rows = (
                    [
                        row
                        for section in model.sections
                        for row in section.body
                        if models.kind(row) == "TestCase"
                    ]
                    if model
                    else []
                )
                report[folder][name] = {
                    "tests": {
                        row.lineno: declared(row) if folder == "testdata" else {"name": row.name}
                        for row in rows
                    }
                }


def cases(rf, binary, target, report):
    xml, outputs = acceptance.run(rf, binary, target / "acceptance.xml")
    scheduled = set((Path(__file__).parent / "suites.txt").read_text().splitlines())
    executed = {
        Path(s.get("source")).relative_to(rf / "atest/robot").with_suffix("").as_posix()
        for s in xml.findall("./suite/suite")
    }
    if executed != scheduled:
        raise RuntimeError(f"Unexpected suite set: {executed ^ scheduled}")
    runs = report["robot"]
    for suite in xml.findall("./suite/suite"):
        name = Path(suite.get("source")).relative_to(rf / "atest/robot").as_posix()
        entry = runs[name]
        path = name.removesuffix(".robot")
        if "status" in entry:
            raise RuntimeError(f"Duplicate execution: {name}")
        entry["status"] = (
            "adapted" if path in acceptance.ADAPTED or path == acceptance.GLOB else "original"
        )
        for line, why in acceptance.EXCLUDE.get(path, {}).items():
            entry["tests"][line].update(status="excluded", reason=why)
        # Catch a wrong interpreter, a crash or a broken checker even if
        # the same cases already had known failures.
        messages = [m.text or "" for m in suite.findall(".//msg")]
        if not any(m.startswith("Starting process:") and str(binary) in m for m in messages):
            raise RuntimeError(f"{name}: no Rust invocation")
        bad = (
            "panicked at ",
            "has overflowed its stack",
            "XMLSchemaValidationError",
            "Incompatible schema versions",
            "Processing output failed:",
        )
        if any(marker in m for m in messages for marker in bad):
            raise RuntimeError(f"{name}: runner or XML error, see acceptance.xml")
        if suite.find("./kw[@type='SETUP']/status[@status='FAIL']") is not None:
            raise RuntimeError(
                f"{name}: unexpected harness setup failure: {suite.findtext('status')}"
            )
        teardown = suite.find("./kw[@type='TEARDOWN']/status[@status='FAIL']")
        if teardown is not None:
            entry["teardown"] = teardown.text
        for test in suite.findall("test"):
            line = int(test.get("line"))
            case = entry["tests"][line]
            if "status" in case:
                raise RuntimeError(f"Duplicate result: {name}:{line}")
            result = test.find("status")
            if result.get("status") == "PASS":
                case.update(status="pass", reason="")
            elif result.get("status") == "FAIL":
                case.update(status="fail", reason=catalog.reason(result.text), message=result.text)
            else:
                raise RuntimeError(f"{name}:{line}: unexpected {result.get('status')}")
            # A failed suite teardown invalidates even the passing test bodies.
            if teardown is not None and case["status"] == "pass":
                case.update(status="fail", reason="harness suite teardown", message=teardown.text)
    for name, entry in runs.items():
        if "status" not in entry:
            why = catalog.exclusion(name)
            if not entry["tests"]:
                why = "harness resource or initialization"
            entry.update(
                status="excluded" if why else "unexercised", reason=why or "no launch mapped"
            )
            for case in entry["tests"].values():
                case.update(status=entry["status"], reason=entry["reason"])
        for line, case in entry["tests"].items():
            if "status" not in case:
                raise RuntimeError(f"Missing result: {name}:{line}")
    report["processes"] = dict(rust=outputs.launches, default_xml=outputs.outputs)
    for name, entry in report["testdata"].items():
        seen = outputs.seen.get(name, {})
        if not entry["tests"]:
            entry.update(status="excluded", reason="no test declarations")
        for line, case in entry["tests"].items():
            if line in seen:
                case.update(status="observed", outcomes=sorted(seen[line]))
            else:
                why = (
                    catalog.exclusion(name)
                    if name in runs and runs[name]["status"] == "excluded"
                    else None
                )
                case.update(
                    status="excluded" if why else "unexercised",
                    reason=why or "not observed in default Rust XML",
                )


def differential(rf, binary, work, report):
    # One missing selected test can shift every following XML ID. Keep the
    # strict comparison below, and diagnose those shifts by source line.
    by_line = defaultdict(dict)
    for name, key, args, expected, actual in oracle.compare(rf, binary, work):
        fields = sorted(
            k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k)
        )
        group = "oracle_suite" if key == "suite" else "oracle_test"
        if group == "oracle_test":
            for side, test in (("expected", expected), ("actual", actual)):
                if test:
                    identifiers = by_line[f"{name}:{test['line']}"]
                    if side in identifiers:
                        raise RuntimeError(f"Duplicate source line in {name}: {test['line']}")
                    identifiers[side] = f"{name}:{key}"
        if group == "oracle_test" and actual:
            source = name.split("#")[0] + ".robot"
            case = report["testdata"][source]["tests"][actual["line"]]
            case.setdefault("oracle", []).append(f"{name}:{key}")
            if case["status"] != "observed":
                case.update(status="oracle_only", reason="paired command only")
        report[group][f"{name}:{key}"] = dict(
            status="fail" if fields else "pass",
            reason=", ".join(fields),
            args=args,
            expected=expected,
            actual=actual,
        )

    for location, identifiers in by_line.items():
        tests = report["oracle_test"]
        left = tests[identifiers["expected"]]["expected"] if "expected" in identifiers else {}
        right = tests[identifiers["actual"]]["actual"] if "actual" in identifiers else {}
        report["source_alignment"][location] = dict(
            identifiers=identifiers,
            differences=sorted(
                k for k in left.keys() | right.keys() if left.get(k) != right.get(k)
            ),
        )


def run(rf, binary, target, work, probe):
    report = defaultdict(dict)
    files(rf, probe, report)
    if (len(report["robot"]), len(report["testdata"])) != (600, 714):
        raise RuntimeError("Unexpected upstream source inventory")
    for path, case, status, reason, detail in units.run(rf, probe, binary):
        report["utest"].setdefault(path, {})[case] = dict(
            status=status, reason=reason, message=detail
        )
    if len(report["utest"]) != 108:
        raise RuntimeError("Incomplete unit file inventory")
    print(
        "Compared parser models and ran unit methods. Running upstream acceptance suites...",
        flush=True,
    )
    cases(rf, binary, target, report)
    oracle.verify_checker(rf, binary, work)
    differential(rf, binary, work, report)
    return report


def counts(rows):
    return dict(sorted(Counter(row["status"] for row in rows).items()))


def summary(report):
    result = {}
    for group in ("robot", "testdata", "utest"):
        rows = [
            case
            for entry in report[group].values()
            for case in (entry if group == "utest" else entry["tests"]).values()
        ]
        result[group] = dict(files=len(report[group]), cases=counts(rows))
        if group == "testdata":
            result["fixture_exclusions"] = dict(
                Counter(c["reason"] for c in rows if c["status"] == "excluded")
            )
        if group == "robot":
            result["suite_files"] = counts(report[group].values())
            for status in ("original", "adapted"):
                result[status] = counts(
                    case
                    for entry in report[group].values()
                    if entry["status"] == status
                    for case in entry["tests"].values()
                )
            result["failures"] = dict(Counter(c["reason"] for c in rows if c["status"] == "fail"))
            result["exclusions"] = dict(
                Counter(c["reason"] for c in rows if c["status"] == "excluded")
            )
    for group in ("parser", "oracle_test", "oracle_suite"):
        result[group] = counts(report[group].values())
    result["oracle_matched"] = dict(
        Counter(
            c["expected"]["status"] for c in report["oracle_test"].values() if c["status"] == "pass"
        )
    )
    result["oracle_inputs"] = len(oracle.RUNS)
    result["observed_files"] = sum(
        any(c["status"] == "observed" for c in entry["tests"].values())
        for entry in report["testdata"].values()
    )
    result["declared_unit_exclusions"] = dict(
        Counter(
            c["reason"]
            for entry in report["utest"].values()
            for c in entry.values()
            if c["status"] == "excluded"
        )
    )
    result["processes"] = report["processes"]
    return result


def snapshot(report):
    # Keep case identity, not just totals. Details and complete messages stay
    # in report.json. The pin fixes each line number and its original assertions.
    rows = {}
    for name, suite in report["robot"].items():
        if suite["status"] not in ("original", "adapted"):
            continue
        groups = defaultdict(list)
        for line, case in suite["tests"].items():
            groups[case["reason"] or "pass"].append(line)
        rows[name] = dict(groups)
    parser = {}
    for name, row in report["parser"].items():
        if row["status"] == "fail":
            parser[name] = [d["field"] for d in row["delta"]]
        elif row["status"] == "excluded":
            parser[name] = row["reason"]
    methods = {
        f"{path}:{name}": row["status"]
        for path, cases in report["utest"].items()
        for name, row in cases.items()
        if row["status"] != "excluded"
    }
    checks = {
        name: [row["reason"] or "pass", row["expected"].get("status"), row["actual"].get("status")]
        if "status" in row["expected"] or "status" in row["actual"]
        else row["reason"] or "pass"
        for group in ("oracle_test", "oracle_suite")
        for name, row in report[group].items()
    }
    # A missing or extra fixture result is a regression even if it is in
    # a failing acceptance case. These are raw XML observations, not passes.
    observed = {}
    for name, entry in report["testdata"].items():
        groups = defaultdict(list)
        for line, case in entry["tests"].items():
            if case["status"] == "observed":
                groups[",".join(case["outcomes"])].append(line)
        if groups:
            observed[name] = dict(groups)
    totals = summary(report)
    totals["commit"] = report["commit"]
    return dict(
        summary=totals,
        acceptance=rows,
        observed=observed,
        parser=parser,
        units=methods,
        oracle=checks,
    )
