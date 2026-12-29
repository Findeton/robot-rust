<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# robot-rust

Run space-separated Robot Framework suites and resources in Rust. This implements
a subset of Robot Framework 7.4.2 syntax and execution rules, including user
keywords, variables, setups, teardowns, tag selection and schema 5 `output.xml`.
The binary provides native BuiltIn, String and Collections keywords. It does
not import Python libraries, execute arbitrary Python or require Robot Framework.

## Supported behavior and limits

* Use `VAR`, scalar, list and dictionary assignments, scopes, user keyword
  arguments, and delayed calls such as `Run Keyword If` and
  `Run Keyword And Expect Error`. A dry run checks statically known nested
  calls, including unselected branches. Dynamic names can require a real run.
* The runner handles block and inline `IF`, `FOR` (including `IN RANGE`,
  `IN ZIP` and `IN ENUMERATE`), `BREAK`, `CONTINUE`, bounded `WHILE`, and
  `TRY` with `EXCEPT`, `ELSE` and `FINALLY`. The default `WHILE` limit is
  10,000 iterations. Unbounded loops are disabled. Safety limits are 100,000
  `WHILE` iterations and 1,000,000 range values.
* Expressions use a restricted Rust evaluator. It supports native literals,
  indexing, comparisons, selected arithmetic and a small set of functions.
  Collections are passed by value. The Collections library focuses on
  inspection, copying and assertions. In-place mutation through multiple
  aliases, arbitrary Python objects, Python listeners, and full Python regex
  and type compatibility are outside this subset.
* Selection honors variable tags and `robot:exclude`. `--settag` modifies
  selected tests. `robot:skip` and `--skip` retain skipped results in the XML.
  Other options include `--skiponfailure`, `--exitonfailure`, `--doc` and
  `--loglevel`. Only XML is generated. See the upstream checks below for
  differences in messages, control flow, keyword traces and selection.

## Run a suite

```sh
cargo test --locked
cargo run --locked -- --dryrun --require-ported examples/smoke.robot
cargo run --locked -- --test 'Repeat *' examples/smoke.robot
```

Use `--help` for selections, variables and output options. The normal exit
code is the number of failed tests, capped at 250. Invalid selections and
strict dry-run data errors return 252. Use trusted suites and native libraries.

## Check upstream compatibility

The [Robot Framework 7.4.2 suite](tests/upstream/README.md) runs upstream
acceptance assertions against this CLI and checks parser models, selected
unit methods and schema 5 XML. Its [baseline](tests/upstream/baseline.json)
records known differences by case. Python is only needed for these checks.

## Embed the runner

Build a Rust binary with your own `library::LibraryDef` entries. Pass them to
`registry::Registry::standard`, flatten `cli::Options` into your clap parser
and call `cli::run`. Implement `cli::Hooks` for listeners, post-run cleanup and
reporting. [The host test](tests/host.rs) shows a native keyword and these hooks.
Hosts matching public enums exhaustively should handle the new control flow,
deferred keyword, tuple and typed dictionary variants. Hosts constructing
model objects directly should provide `Step::If.assign`, `Branch.error` and
`UserKeyword.arguments_line`.

The synchronous [browser client](src/browser/mod.rs) speaks the Playwright
1.65 wire protocol. To exercise it with Chromium, start a Playwright 1.65.2
run-server with its matching Chromium installed on the same host, then run

```sh
PLAYWRIGHT_WS=ws://127.0.0.1:39333/ cargo test --locked --test browser -- --ignored
```

## Origin and license

Extracted from [Sequent Step](https://github.com/sequentech/step/tree/868650306b5f47eee3d6ccd3fd564d0bef381d24/packages/step-robot)
and adapted to allow independent host libraries and reporting.
Copyright 2026 Sequent Tech Inc. See [AGPL-3.0-only](LICENSES/AGPL-3.0-only.txt).
The browser modules document their ports of the Microsoft Playwright Python
client, licensed under [Apache-2.0](LICENSES/Apache-2.0.txt).
