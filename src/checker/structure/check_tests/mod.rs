//! Structure checker tests organized by domain.

mod basic_tests;
mod count_exclude_tests;
mod depth_tests;
mod limit_tests;
mod rule_priority_tests;
mod sibling_tests;
mod subtree_scope_tests;
mod validation_tests;

use std::ffi::OsString;

use crate::checker::EmptyDirPruning;
use crate::checker::structure::*;
use crate::config::{StructureConfig, StructureRule, UNLIMITED};

/// Build a raw child inventory with synthetic names for count-oriented tests
/// that only care about how many children a directory has.
fn dir_stats(file_count: usize, dir_count: usize, depth: usize) -> DirStats {
    DirStats {
        files: (0..file_count)
            .map(|i| OsString::from(format!("file_{i}.rs")))
            .collect(),
        dirs: (0..dir_count)
            .map(|i| OsString::from(format!("dir_{i}")))
            .collect(),
        empty_dir_pruning: EmptyDirPruning::default(),
        depth,
    }
}

/// Create a default config with no limits set.
fn default_config() -> StructureConfig {
    StructureConfig::default()
}

/// Create a config with only `max_files` set.
fn config_with_file_limit(max_files: i64) -> StructureConfig {
    StructureConfig {
        max_files: Some(max_files),
        ..Default::default()
    }
}

/// Create a config with only `max_dirs` set.
fn config_with_dir_limit(max_dirs: i64) -> StructureConfig {
    StructureConfig {
        max_dirs: Some(max_dirs),
        ..Default::default()
    }
}

/// Create a config with only `max_depth` set.
fn config_with_depth_limit(max_depth: i64) -> StructureConfig {
    StructureConfig {
        max_depth: Some(max_depth),
        ..Default::default()
    }
}

/// Create a basic structure rule with the given scope and `max_files`.
fn make_rule(scope: &str, max_files: Option<i64>) -> StructureRule {
    StructureRule {
        scope: scope.to_string(),
        max_files,
        ..Default::default()
    }
}
