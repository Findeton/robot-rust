<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# robot-rust

Run space-separated Robot Framework suites and resources in Rust. This implements
a subset of Robot Framework 7.4.2 syntax and execution rules, including user
keywords, variables, setups, teardowns, tag selection and schema 5 `output.xml`.
The binary provides BuiltIn and String keywords. It does not import Python
libraries, execute arbitrary Python expressions or require Robot Framework.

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
