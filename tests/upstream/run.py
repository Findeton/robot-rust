# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""From the repository root, run with target/venv/bin/python -I -B tests/upstream/run.py."""

import argparse
import difflib
import hashlib
import json
import os
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = ROOT / "target/upstream"
COMMIT = "b30225f7f9de452b5799830d833d9661d3a419d3"  # v7.4.2
SHA256 = "5a5b3e96ad9d989f91d92467f84b8d6db8ae475a9342970f0bc66802ad9fc132"


def source(work):
    archive = TARGET / f"{COMMIT}.tar.gz"
    download = not archive.is_file()
    if download:
        url = f"https://codeload.github.com/robotframework/robotframework/tar.gz/{COMMIT}"
        partial = work / "download"
        subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", partial, url], check=True)
    data = (partial if download else archive).read_bytes()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise RuntimeError(f"Unverified Robot archive: {archive}")
    if download:
        archive.write_bytes(data)
    # Re-extract the verified archive every time, including on an offline rerun.
    with tarfile.open(archive) as tar:
        tar.extractall(work, filter="data")
    return work / f"robotframework-{COMMIT}"


def run(work):
    rf = source(work)
    sys.path[:0] = [str(p) for p in (HERE, rf / "src", rf / "atest", rf / "atest/resources")]
    import robot
    import inventory

    if robot.__version__ != "7.4.2" or not Path(robot.__file__).is_relative_to(rf):
        raise RuntimeError("Not using the verified Robot source tree")
    os.environ.clear()
    os.environ.update(
        PATH=os.defpath,
        HOME=str(work),
        TEMPDIR=str(work),
        TMPDIR=str(work),
        LC_ALL="C",
        PYTHONUTF8="1",
        TZ="UTC",
    )
    debug = ROOT / "target/debug"
    binary = debug / "robot-rust"
    with subprocess.Popen(
        [debug / "examples/upstream-probe"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    ) as process:

        def probe(*args):
            print(json.dumps(args), file=process.stdin, flush=True)
            return json.loads(process.stdout.readline())

        report = inventory.run(rf, binary, TARGET, work, probe)
        process.stdin.close()
        if process.wait(timeout=10) != 0:
            raise RuntimeError("Rust probe failed")
    report["commit"] = COMMIT
    snapshot = inventory.snapshot(report)
    report["summary"] = snapshot["summary"]
    (TARGET / "report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2))
    return snapshot


def render(snapshot):
    # One row per source or scenario to keep diffs reviewable.
    groups = []
    for key, entries in snapshot.items():
        if key == "summary":
            value = json.dumps(entries, indent=2, sort_keys=True).replace("\n", "\n  ")
            groups.append(f'  "{key}": {value}')
            continue
        lines = [
            f"    {json.dumps(k)}: {json.dumps(v, sort_keys=True)}"
            for k, v in sorted(entries.items())
        ]
        groups.append(f'  "{key}": {{\n' + ",\n".join(lines) + "\n  }")
    return "{\n" + ",\n".join(groups) + "\n}\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--strict", action="store_true", help="fail also on known mismatches")
    options = parser.parse_args()
    TARGET.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--jobs",
            "2",
            "--target-dir",
            ROOT / "target",
            "--bin",
            "robot-rust",
            "--example",
            "upstream-probe",
        ],
        cwd=ROOT,
        check=True,
    )
    with tempfile.TemporaryDirectory() as temp:
        try:
            snapshot = run(Path(temp).resolve())
        finally:
            os.chdir(ROOT)
    new = render(snapshot)
    (TARGET / "observed.json").write_text(new)
    for name, value in snapshot["summary"].items():
        if not name.endswith("exclusions"):
            print(f"{name}: {value}")
    print(f"Details: {TARGET}/report.json")
    baseline = HERE / "baseline.json"
    old = baseline.read_text() if baseline.is_file() else ""
    if new != old:
        diff = difflib.unified_diff(old.splitlines(), new.splitlines(), n=0)
        for i, line in enumerate(diff):
            if i == 30:
                break
            print(line[:300])
        sys.exit(
            "Compatibility changed. Review target/upstream/observed.json against baseline.json."
        )
    if options.strict and (
        snapshot["summary"]["utest"]["cases"].get("fail")
        or any(
            snapshot["summary"][key].get("fail")
            for key in ("original", "adapted", "parser", "oracle_test", "oracle_suite")
        )
    ):
        sys.exit("Known mismatches remain.")
    print("No changes to the recorded compatibility gaps.")


if __name__ == "__main__":
    main()
