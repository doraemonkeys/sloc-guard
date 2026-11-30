//! Structure checker tests organized by domain.

mod basic_tests;
mod count_exclude_tests;
mod depth_tests;
mod limit_tests;
mod no_visible_files_tests;
mod omitted_count_exclude_tests;
mod rule_priority_tests;
mod sibling_tests;
mod subtree_scope_tests;
mod validation_tests;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::checker::DirStats;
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
        depth,
    }
}

/// Build a validated [`ScannedDirTree`] from a synthetic raw map in tests.
fn dir_tree(stats: HashMap<PathBuf, DirStats>) -> ScannedDirTree {
    ScannedDirTree::try_from(stats).expect("test directory tree must be child-closed")
}

/// Insert a directory entry along with populated stub entries for each synthetic
/// child directory so tree-level no-visible-file pruning treats those children as active.
fn insert_populated_dir(
    stats: &mut HashMap<PathBuf, DirStats>,
    path: impl Into<PathBuf>,
    file_count: usize,
    dir_count: usize,
    depth: usize,
) {
    let dir_path = path.into();
    let entry = dir_stats(file_count, dir_count, depth);
    for child in &entry.dirs {
        let child_path = if dir_path == Path::new(".") {
            PathBuf::from(child)
        } else {
            dir_path.join(child)
        };
        stats.insert(child_path, dir_stats(1, 0, depth + 1));
    }
    stats.insert(dir_path, entry);
}

/// Insert a directory with explicit file/subdir names plus populated stub entries
/// for each named child directory.
fn insert_populated_children(
    stats: &mut HashMap<PathBuf, DirStats>,
    path: impl Into<PathBuf>,
    files: &[&str],
    dirs: &[&str],
    depth: usize,
) {
    let dir_path = path.into();
    for child in dirs {
        let child_path = if dir_path == Path::new(".") {
            PathBuf::from(child)
        } else {
            dir_path.join(child)
        };
        stats.insert(
            child_path,
            DirStats {
                files: vec![OsString::from("mod.rs")],
                dirs: Vec::new(),
                depth: depth + 1,
            },
        );
    }
    stats.insert(
        dir_path,
        DirStats {
            files: files.iter().map(OsString::from).collect(),
            dirs: dirs.iter().map(OsString::from).collect(),
            depth,
        },
    );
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
