// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Lookup and replacement of native keywords and declared signatures.

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::library::{Implementation, KeywordDef, LibraryDef};
use crate::names::normalize;

/// All importable libraries, keyed by normalized name.
#[derive(Clone, Default)]
pub struct Registry {
    libraries: IndexMap<String, Rc<LibraryDef>>,
}

impl Registry {
    /// BuiltIn, String and the caller's keyword libraries.
    pub fn standard(native: Vec<LibraryDef>) -> Self {
        let mut registry = Self::default();
        registry.insert(crate::builtin::builtin());
        registry.insert(crate::builtin::string());
        registry.insert(crate::builtin::collections());
        for library in native {
            registry.merge(library);
        }
        registry
    }

    fn insert(&mut self, library: LibraryDef) {
        self.libraries
            .insert(normalize(&library.name), Rc::new(library));
    }

    /// Adds a native library; its keywords replace pending ones of the same name.
    pub fn merge(&mut self, native: LibraryDef) {
        let key = normalize(&native.name);
        let Some(existing) = self.libraries.get(&key) else {
            self.insert(native);
            return;
        };
        let replaced: std::collections::HashSet<String> =
            native.keywords.iter().map(KeywordDef::normalized).collect();
        let mut keywords = native.keywords;
        keywords.extend(
            existing
                .keywords
                .iter()
                .filter(|keyword| !replaced.contains(&keyword.normalized()))
                .cloned(),
        );
        self.insert(LibraryDef {
            name: native.name,
            scope: native.scope,
            create: native.create,
            keywords,
        });
    }

    /// Finds a library by the name or path used in a `Library` import.
    pub fn find(&self, import: &str) -> Option<Rc<LibraryDef>> {
        let stem = std::path::Path::new(import)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| import.to_string());
        let stem = stem.rsplit('.').next().unwrap_or(&stem).to_string();
        self.libraries.get(&normalize(&stem)).cloned()
    }

    /// Every library.
    pub fn libraries(&self) -> impl Iterator<Item = &Rc<LibraryDef>> {
        self.libraries.values()
    }

    /// Ported and pending keyword counts per library.
    pub fn progress(&self) -> BTreeMap<String, (usize, usize)> {
        self.libraries
            .values()
            .map(|library| {
                let pending = library
                    .keywords
                    .iter()
                    .filter(|keyword| matches!(keyword.implementation, Implementation::Pending))
                    .count();
                (
                    library.name.clone(),
                    (library.keywords.len() - pending, pending),
                )
            })
            .collect()
    }
}
