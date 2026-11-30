//! Tests for interaction between no-visible-file omission diagnostics and
//! `count_exclude` (global, rule-scoped, path-qualified, folded paths, and
//! self `max_dirs`), plus direct populated-child iteration in `check`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::checker::explain::{DirInventory, DirInventorySource, StructureCounts};
use crate::project::ProjectPaths;

use super::*;

fn raw_dir(files: &[&str], dirs: &[&str], depth: usize) -> DirStats {
    DirStats {
        files: files.iter().map(OsString::from).collect(),
        dirs: dirs.iter().map(OsString::from).collect(),
        depth,
    }
}

#[test]
fn count_excluded_empty_dir_is_not_affected_by_parent_max_dirs() {
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&["main.rs"], &["cache"], 0));
    raw.insert(PathBuf::from("cache"), raw_dir(&[], &[], 1));
    let tree = dir_tree(raw);

    let checker = StructureChecker::new(&StructureConfig {
        max_dirs: Some(0),
        count_exclude: vec!["cache".to_string()],
        ..Default::default()
    })
    .unwrap();

    let report = checker.check_with_report(&tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.omitted_no_file_dir_count, 0);

    assert_eq!(
        checker
            .explain(
                Path::new("cache"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 0,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: Vec::new(),
            omitted_from_dir_limits: false,
        }
    );

    // Populating `cache` with `.gitkeep` still leaves the parent's effective dir count at 0.
    let mut with_gitkeep = HashMap::new();
    with_gitkeep.insert(PathBuf::from("."), raw_dir(&["main.rs"], &["cache"], 0));
    with_gitkeep.insert(PathBuf::from("cache"), raw_dir(&[".gitkeep"], &[], 1));
    let populated_tree = dir_tree(with_gitkeep);

    assert!(checker.check(&populated_tree).is_empty());
    assert_eq!(
        checker
            .explain(
                Path::new("."),
                DirInventorySource::ConfiguredScan(&populated_tree),
            )
            .inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 1,
                raw_dir_count: 1,
                effective_file_count: 1,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: Vec::new(),
        }
    );
}

#[test]
fn parent_rule_count_exclude_and_path_qualified_patterns_govern_omission() {
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        raw_dir(&["Cargo.toml"], &["cache", "src"], 0),
    );
    raw.insert(PathBuf::from("cache"), raw_dir(&[], &[], 1));
    raw.insert(
        PathBuf::from("src"),
        raw_dir(&["lib.rs"], &["cache", "work"], 1),
    );
    raw.insert(PathBuf::from("src/cache"), raw_dir(&[], &[], 2));
    raw.insert(PathBuf::from("src/work"), raw_dir(&[], &[], 2));
    let tree = dir_tree(raw);

    // 1. Rule-scoped `count_exclude` on `src` excludes `src/cache` from `src`'s `max_dirs`,
    //    while `src/work` (not excluded) remains affected.
    let rule_scoped = StructureChecker::new(&StructureConfig {
        rules: vec![StructureRule {
            scope: "src".to_string(),
            max_dirs: Some(0),
            count_exclude: vec!["cache".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        rule_scoped
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        1
    );
    assert!(matches!(
        rule_scoped
            .explain(
                Path::new("src/cache"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: false,
            ..
        }
    ));
    assert!(matches!(
        rule_scoped
            .explain(
                Path::new("src/work"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));

    // 2. Path-qualified `./cache` excludes only root's `cache`, not `src/cache`.
    let path_qualified = StructureChecker::new(&StructureConfig {
        max_dirs: Some(0),
        count_exclude: vec!["./cache".to_string()],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        path_qualified
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        2 // `src/cache` and `src/work` only; root `cache` is count-excluded
    );
    assert!(matches!(
        path_qualified
            .explain(
                Path::new("cache"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: false,
            ..
        }
    ));
    assert!(matches!(
        path_qualified
            .explain(
                Path::new("src/cache"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));
}

#[test]
fn count_excluded_empty_dir_remains_affected_when_finite_max_depth_applies() {
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&["main.rs"], &["cache"], 0));
    raw.insert(PathBuf::from("cache"), raw_dir(&[], &[], 1));
    let tree = dir_tree(raw);

    // `count_exclude` only filters `max_files`/`max_dirs`, never `max_depth`.
    let checker = StructureChecker::new(&StructureConfig {
        max_dirs: Some(0),
        max_depth: Some(2),
        count_exclude: vec!["cache".to_string()],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        checker.check_with_report(&tree).omitted_no_file_dir_count,
        1
    );
    assert!(matches!(
        checker
            .explain(
                Path::new("cache"),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));
}

#[test]
fn folded_empty_dir_respects_basename_and_path_qualified_count_exclude() {
    // Simulates `sloc-guard check -c configs/sloc-guard.toml .` where `configs` is empty
    // and folds to logical `.` (empty normalized path) under logical parent `..`.
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&["root.rs"], &["configs"], 0));
    raw.insert(PathBuf::from("./configs"), raw_dir(&[], &[], 1));

    let mut tree = ScannedDirTree::try_from(raw).unwrap();
    let project_paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from("/repo/configs"), PathBuf::from("/repo"));
    tree.rebase_logical_paths(&project_paths);

    // Unqualified basename pattern matches the folded child's real name (`configs`).
    let by_basename = StructureChecker::new(&StructureConfig {
        max_dirs: Some(0),
        count_exclude: vec!["configs".to_string()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        by_basename
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        0
    );
    assert!(matches!(
        by_basename
            .explain(Path::new("."), DirInventorySource::ConfiguredScan(&tree))
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: false,
            ..
        }
    ));

    // Path-qualified `./configs` targets `<config_root>/configs`, NOT `<config_root>` itself.
    let by_qualified = StructureChecker::new(&StructureConfig {
        max_dirs: Some(0),
        count_exclude: vec!["./configs".to_string()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        by_qualified
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        1
    );
    assert!(matches!(
        by_qualified
            .explain(Path::new("."), DirInventorySource::ConfiguredScan(&tree))
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));
}

#[test]
fn empty_parent_with_all_children_count_excluded_is_not_affected_by_own_max_dirs() {
    let checker = StructureChecker::new(&StructureConfig {
        count_exclude: vec!["cache".to_string()],
        rules: vec![
            StructureRule {
                scope: "src".to_string(),
                max_dirs: Some(UNLIMITED),
                ..Default::default()
            },
            StructureRule {
                scope: "src/empty".to_string(),
                max_dirs: Some(0),
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();

    // `src/empty` has finite `max_dirs = 0`, but its only child `cache` is count-excluded.
    let mut only_excluded = HashMap::new();
    only_excluded.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &["empty"], 1));
    only_excluded.insert(PathBuf::from("src/empty"), raw_dir(&[], &["cache"], 2));
    only_excluded.insert(PathBuf::from("src/empty/cache"), raw_dir(&[], &[], 3));
    let only_excluded_tree = dir_tree(only_excluded);

    assert_eq!(
        checker
            .check_with_report(&only_excluded_tree)
            .omitted_no_file_dir_count,
        0
    );
    assert!(matches!(
        checker
            .explain(
                Path::new("src/empty"),
                DirInventorySource::ConfiguredScan(&only_excluded_tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: false,
            ..
        }
    ));

    // Adding one non-excluded empty child makes both `src/empty` and `src/empty/real` affected.
    let mut with_real_child = HashMap::new();
    with_real_child.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &["empty"], 1));
    with_real_child.insert(
        PathBuf::from("src/empty"),
        raw_dir(&[], &["cache", "real"], 2),
    );
    with_real_child.insert(PathBuf::from("src/empty/cache"), raw_dir(&[], &[], 3));
    with_real_child.insert(PathBuf::from("src/empty/real"), raw_dir(&[], &[], 3));
    let with_real_tree = dir_tree(with_real_child);

    assert_eq!(
        checker
            .check_with_report(&with_real_tree)
            .omitted_no_file_dir_count,
        2
    );
    assert!(matches!(
        checker
            .explain(
                Path::new("src/empty"),
                DirInventorySource::ConfiguredScan(&with_real_tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));
}

#[test]
fn check_and_explain_agree_with_unsorted_empty_children_and_populated_sibling() {
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        raw_dir(
            &["main.rs"],
            &["z_empty", "active", "a_empty", "m_empty"],
            0,
        ),
    );
    raw.insert(PathBuf::from("active"), raw_dir(&["mod.rs"], &[], 1));
    raw.insert(PathBuf::from("z_empty"), raw_dir(&[], &[], 1));
    raw.insert(PathBuf::from("a_empty"), raw_dir(&[], &[], 1));
    raw.insert(PathBuf::from("m_empty"), raw_dir(&[], &[], 1));
    let tree = dir_tree(raw);

    let checker = StructureChecker::new(&config_with_dir_limit(1)).unwrap();
    let report = checker.check_with_report(&tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.active_dir_count, 2);
    assert_eq!(report.omitted_no_file_dir_count, 3);

    // `explain` still sorts omitted child names deterministically.
    assert_eq!(
        checker
            .explain(Path::new("."), DirInventorySource::ConfiguredScan(&tree))
            .inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 1,
                raw_dir_count: 4,
                effective_file_count: 1,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: vec![
                "a_empty".to_string(),
                "m_empty".to_string(),
                "z_empty".to_string(),
            ],
        }
    );
}
