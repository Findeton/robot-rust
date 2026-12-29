// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Robot Framework test data, execution, native Rust keyword libraries and schema 5 XML.
#![deny(unsafe_code)]

pub mod browser;
pub mod builtin;
pub mod cli;
mod convert;
pub mod exec;
pub mod expr;
pub mod library;
pub mod model;
pub mod names;
pub mod output;
pub mod parser;
pub mod registry;
pub mod select;
pub mod suite;
pub mod value;
pub mod vars;
