//! Pure checker unit tests for no-visible-file directory pruning,
//! `StructureCheckReport` summary counts, and `explain` classification.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::checker::explain::{DirInventory, DirInventorySource, StructureCounts};

use super::*;

fn raw_dir(files: &[&str], dirs: &[&str], depth: usize) -> DirStats {
    DirStats {
        files: files.iter().map(OsString::from).collect(),
        dirs: dirs.iter().map(OsString::from).collect(),
        depth,
    }
}

#[test]
fn empty_child_and_nested_empty_chain_are_omitted_from_limits() {
    let mut tree = HashMap::new();
    tree.insert(
        PathBuf::from("."),
        raw_dir(&[], &["src", "dead", "branch"], 0),
    );
    tree.insert(PathBuf::from("src"), raw_dir(&["main.rs"], &[], 1));
    tree.insert(PathBuf::from("dead"), raw_dir(&[], &["b"], 1));
    tree.insert(PathBuf::from("dead/b"), raw_dir(&[], &["c"], 2));
    tree.insert(PathBuf::from("dead/b/c"), raw_dir(&[], &[], 3));
    tree.insert(PathBuf::from("branch"), raw_dir(&[], &["b1", "b2"], 1));
    tree.insert(PathBuf::from("branch/b1"), raw_dir(&[], &[], 2));
    tree.insert(PathBuf::from("branch/b2"), raw_dir(&[], &[], 2));

    let checker = StructureChecker::new(&StructureConfig {
        max_dirs: Some(1),
        max_depth: Some(1),
        ..Default::default()
    })
    .unwrap();

    let report = checker.check_with_report(&tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.active_dir_count, 2); // "." and "src"
    assert_eq!(report.omitted_no_file_dir_count, 6); // dead, dead/b, dead/b/c, branch, branch/b1, branch/b2

    // explain on config root "." reconciles raw (3) - omitted (2) = effective (1)
    let exp = checker.explain(
        &PathBuf::from("."),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(
        exp.inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 3,
                effective_file_count: 0,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: vec!["branch".to_string(), "dead".to_string()],
        }
    );

    // explain on an omitted subtree reports NoVisibleFiles
    let dead_exp = checker.explain(
        &PathBuf::from("dead/b"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(dead_exp.inventory, DirInventory::NoVisibleFiles);

    // explain on a path absent from the scan reports ExcludedFromScan
    let excluded_exp = checker.explain(
        &PathBuf::from("vendor"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(excluded_exp.inventory, DirInventory::ExcludedFromScan);
}

#[test]
fn intermediate_wrapper_dirs_leading_to_files_are_preserved() {
    let mut tree = HashMap::new();
    tree.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    tree.insert(PathBuf::from("src"), raw_dir(&[], &["main"], 1));
    tree.insert(PathBuf::from("src/main"), raw_dir(&[], &["java"], 2));
    tree.insert(
        PathBuf::from("src/main/java"),
        raw_dir(&["App.java"], &[], 3),
    );

    let checker = StructureChecker::new(&config_with_depth_limit(2)).unwrap();
    let report = checker.check_with_report(&tree);

    assert_eq!(report.active_dir_count, 4);
    assert_eq!(report.omitted_no_file_dir_count, 0);
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].path, PathBuf::from("src/main/java"));
    assert_eq!(report.violations[0].violation_type, ViolationType::MaxDepth);
}

#[test]
fn parent_traversal_paths_outside_root_do_not_wrap_into_config_root() {
    // Regression lock: `Path::new("..").parent()` is `Some("")` in std::path,
    // which must NOT wrap an outside-root directory's ancestry into config root `"."`.
    let mut tree = HashMap::new();
    tree.insert(PathBuf::from("."), raw_dir(&[], &[], 0));
    tree.insert(PathBuf::from(".."), raw_dir(&[], &["outside"], 1));
    tree.insert(PathBuf::from("../outside"), raw_dir(&["lib.rs"], &[], 2));

    let checker = StructureChecker::new(&config_with_dir_limit(5)).unwrap();
    let report = checker.check_with_report(&tree);

    // ".." and "../outside" are populated, while "." itself has no visible files and stays omitted.
    assert_eq!(report.active_dir_count, 2);
    assert_eq!(report.omitted_no_file_dir_count, 1);
    assert_eq!(
        checker
            .explain(
                &PathBuf::from("."),
                DirInventorySource::ConfiguredScan(&tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles
    );
}

#[test]
fn omitted_count_respects_rule_scopes_and_unlimited_overrides() {
    let mut tree = HashMap::new();
    tree.insert(
        PathBuf::from("."),
        raw_dir(&["Cargo.toml"], &["src", "docs", "tests"], 0),
    );
    tree.insert(
        PathBuf::from("src"),
        raw_dir(&["lib.rs"], &["empty_in_src"], 1),
    );
    tree.insert(PathBuf::from("src/empty_in_src"), raw_dir(&[], &[], 2));
    tree.insert(
        PathBuf::from("docs"),
        raw_dir(&["guide.md"], &["empty_in_docs"], 1),
    );
    tree.insert(PathBuf::from("docs/empty_in_docs"), raw_dir(&[], &[], 2));
    tree.insert(
        PathBuf::from("tests"),
        raw_dir(&["it.rs"], &["empty_in_tests"], 1),
    );
    tree.insert(PathBuf::from("tests/empty_in_tests"), raw_dir(&[], &[], 2));

    // 1. max_files only -> 0 omitted dirs affected by dir/depth limits
    let max_files_only = StructureChecker::new(&config_with_file_limit(10)).unwrap();
    assert_eq!(
        max_files_only
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        0
    );

    // 2. Scoped rule: max_dirs = 5 on `src/` only -> only `src/empty_in_src` is counted
    let scoped = StructureChecker::new(&StructureConfig {
        rules: vec![StructureRule {
            scope: "src/".to_string(),
            max_dirs: Some(5),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(scoped.check_with_report(&tree).omitted_no_file_dir_count, 1);

    // 3. Global max_dirs = 5 with `tests/` set to UNLIMITED -> tests/empty_in_tests excluded from count
    let with_unlimited = StructureChecker::new(&StructureConfig {
        max_dirs: Some(5),
        rules: vec![StructureRule {
            scope: "tests/".to_string(),
            max_dirs: Some(UNLIMITED),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        with_unlimited
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        2 // src/empty_in_src and docs/empty_in_docs only
    );
}

#[test]
fn count_exclude_and_no_visible_files_pruning_do_not_double_subtract() {
    let mut tree = HashMap::new();
    tree.insert(
        PathBuf::from("src"),
        raw_dir(&["main.rs"], &["active", "build", "empty_build", "logs"], 1),
    );
    tree.insert(PathBuf::from("src/active"), raw_dir(&["mod.rs"], &[], 2));
    tree.insert(PathBuf::from("src/build"), raw_dir(&["out.js"], &[], 2));
    tree.insert(PathBuf::from("src/empty_build"), raw_dir(&[], &[], 2));
    tree.insert(PathBuf::from("src/logs"), raw_dir(&[], &[], 2));

    let checker = StructureChecker::new(&StructureConfig {
        max_dirs: Some(1),
        count_exclude: vec!["*build".to_string()],
        ..Default::default()
    })
    .unwrap();

    // Only "active" remains after omitting empty_build & logs and count-excluding build.
    assert!(checker.check(&tree).is_empty());

    let exp = checker.explain(
        &PathBuf::from("src"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    // raw = 4, omitted (no visible files) = ["empty_build", "logs"], count_exclude hits = ["build"], effective = 1
    assert_eq!(
        exp.inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 1,
                raw_dir_count: 4,
                effective_file_count: 1,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: vec!["empty_build".to_string(), "logs".to_string()],
        }
    );
    assert_eq!(
        exp.count_exclude[0].hits.as_ref().unwrap().dirs,
        vec!["build".to_string()]
    );
}
