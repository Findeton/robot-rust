<!-- SPDX-FileCopyrightText: 2026 robot-rust contributors -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Compatibility with Robot Framework 7.4.2

Run from the repository root with the pinned Rust toolchain, curl and CPython
3.13 on a Unix host. Python runs the upstream tests and reference engine.
The Rust binary and `cargo test --locked` have no Python dependency.

```sh
cargo test --locked --jobs 2
python3.13 -m venv target/venv
target/venv/bin/python -m pip install --disable-pip-version-check --require-hashes --only-binary=:all: -r tests/upstream/requirements.txt
target/venv/bin/python -I -B tests/upstream/run.py
```

The last command builds the CLI and test probe, verifies the source archive,
then runs from a fresh extraction. After the first download and build, the
archive in `target/upstream` can be reused offline. Use a disposable test
environment with no credentials. These are executable upstream tests.
The driver clears the environment for the tests and uses a temporary home.

**A successful run means the recorded results were reproduced.** Run with
`--strict` to fail on any remaining mismatch. The ordinary check also fails
on improvements until their changes to [baseline.json](baseline.json) have
been reviewed. Neither mode edits expectations or accepts a new snapshot.

## What is counted

These groups overlap. A parser model, a fixture observation and a paired
execution can all refer to the same file.

| Check | Matched | Mismatched | Excluded |
| --- | ---: | ---: | ---: |
| Upstream acceptance cases with original suite setup | 1,222 | 1,611 | 4 |
| Acceptance cases with adapted setup | 104 | 148 | 0 |
| Other acceptance cases | 0 | 0 | 4,046 |
| Original Python unit methods with Rust bindings | 76 | 0 | 2,238 |
| Shared parser models, by file | 1,157 | 165 | 18 |
| Paired test results, by command and XML ID | 259 | 229 | — |
| Paired suite results, by command | 40 | 24 | — |

* **Acceptance**. [suites.txt](suites.txt) selects 206 of the 600
  `atest/robot` files. Python runs their original assertions against the Rust
  executable. [acceptance.py](acceptance.py) substitutes `Interpreter.runner`
  directly because `atest/run.py -I` still appends Python's `robot/run.py`.
  It drops Python-specific runner defaults. The same 13 adapted launches
  as in the initial baseline still omit options or expand an input glob.
  The paired commands exercise flags such as `--doc`, `--skip`, `--settag`
  and `--loglevel` directly. The harness checks that every scheduled suite
  ran against the Rust executable. The four individual
  exclusions require JSON output or docutils. A failed suite teardown
  invalidates otherwise passing bodies. Original status and message checks
  use upstream's `TestCheckerLibrary`, including GLOB, STARTS and REGEXP.
* **Fixtures**. The 714 `atest/testdata/*.robot` files, including subdirectories,
  supply 6,357 input cases. The listener saw 3,209 unique source lines in
  default Rust XML from 272 files. Paired commands exercised another 28.
  Another 2,774 share a path with an excluded harness suite and 346 were
  unobserved, including cases filtered by selection or using other outputs.
  Observed statuses are raw XML data. A FAIL can be the intended outcome.
* **Unit tests**. [units.py](units.py) inventories class methods beginning
  with `test_` in 108 `utest/test_*.py` files. Dynamically generated tests
  are outside this count. Four modules exercise unescaping, glob and tag
  matching, tag normalization and filtering. The adapters bind the original
  methods to [probe.rs](probe.rs) or round-trip their suite trees through
  the CLI. Other methods target Python APIs outside those bindings.
* **Parsing**. [models.py](models.py) compares both trees' `.robot` and
  `.resource` files with Robot's data-only model. It checks ordered calls,
  assignments, nested control flow, names, source lines, variables, imports,
  settings and fixtures. It excludes one non-UTF-8 file and 17 empty
  projections. Comments, token trivia and diagnostic parity are out of scope.
* **Paired execution**. [oracle.py](oracle.py) runs 64 commands on 48 reviewed
  inputs with both engines. It validates schema 5 against the upstream XSD
  and uses Robot's `ExecutionResult` to propagate teardown failures. It
  compares ordered selections, test names, messages, status, keyword trees,
  assignments, arguments, logs, setup, teardown, metadata, statistics,
  diagnostics and exit code. It omits timing attributes and standard keyword
  help text. Exact test matches include 175 PASS, 80 FAIL and 4 SKIP. For the
  String comparison both engines get a separate copy with two missing
  assertion helpers implemented in [length.resource](length.resource).
  The acceptance run always uses the upstream fixture unchanged.

Every run also checks a known PASS, FAIL and SKIP in a real Rust XML file.
It verifies that upstream rejects a corrupted failure message and a missing
skipped test. It checks the nested child, parent keyword and test status for
two invalid dry-run calls. It also checks reserved skip and exclusion tags,
the names of selected tests and an empty selection before `--settag`. These
controls are excluded from the counts.

## Change from the initial baseline

| Initial acceptance result | Now matched | Now mismatched | Still excluded |
| --- | ---: | ---: | ---: |
| 453 matched | 453 | 0 | 0 |
| 1,918 mismatched | 528 | 1,390 | 0 |
| 4,764 excluded | 345 | 369 | 4,050 |

The comparison uses path and source line at the pinned revision. The
original 168 suites and all their assertions are still scheduled. All
previous matches in each group were retained. Four old mismatched XML
IDs were extra Rust results for `robot:exclude` tests. They disappeared
when selection was fixed. Both engines now select the same tests in the
same order across all 64 paired commands. Of the 488 paired tests, 51
expected passes still fail in Rust. A further 178 agree on status but
differ in messages or traces.

The acceptance assertions are a broader check. Three explicitly expected
failures still produce a passing Rust test and remain **mismatches**.
`keywords/keyword_namespaces.robot:73` needs competing Python libraries.
`variables/extended_assign.robot:29` and
`standard_libraries/builtin/variable_should_exist.robot:59` rely on Python
object attributes. The summary in the snapshot groups remaining differences
by symptom. A single setup or missing keyword can affect many cases.

## Investigate a difference

* `target/upstream/report.json` contains every inventory entry, named
  exclusions, assertion messages, documented status patterns, parser field
  differences and paired traces. IDs use the pinned path and source line,
  unit class and method, or fixture, command index and XML test ID.
  The `source_alignment` section also compares the paired tests by command
  and source line to diagnose shifted IDs. It cannot override a strict
  mismatch or replace a missing result.
* `target/upstream/acceptance.xml` is the outer harness log. Inspect it
  for subprocess commands and assertion details. Both detailed reports
  can contain machine paths.
* `target/upstream/observed.json` is the portable snapshot. It gates on
  per-case dispositions, failure categories, observed fixture statuses,
  differing parser fields, unit results and paired comparison fields and
  statuses. A mismatch within the same category may require inspecting the
  detailed report. [catalog.py](catalog.py) groups failures by symptom.

For example, inspect the original Split String acceptance checks and the
full change to the recorded results with

```sh
jq '.robot["standard_libraries/string/split_string.robot"]' target/upstream/report.json
diff -u tests/upstream/baseline.json target/upstream/observed.json
```

When adding support, extend the suite list or bindings where applicable.
Check the relevant upstream assertions and review every changed ID before
copying the new snapshot into the same change.

## Source and license

[Robot Framework v7.4.2](https://github.com/robotframework/robotframework/tree/b30225f7f9de452b5799830d833d9661d3a419d3)
is pinned to commit `b30225f7f9de452b5799830d833d9661d3a419d3`.
[run.py](run.py) checks the GitHub tarball against SHA-256
`5a5b3e96ad9d989f91d92467f84b8d6db8ae475a9342970f0bc66802ad9fc132`.
The original [copyright notice](COPYRIGHT.txt) and
[Apache License 2.0](../../LICENSES/Apache-2.0.txt) cover the upstream
material, including the derived suite list and case identifiers. The
archive retains upstream notices. The local harness is AGPL-3.0-only.
The only additional Python packages are the hash-pinned XML schema
validator and its XPath dependency in [requirements.txt](requirements.txt).
