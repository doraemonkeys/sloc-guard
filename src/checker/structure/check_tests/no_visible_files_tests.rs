//! Pure checker unit tests for `ScannedDirTree` validation, no-visible-file
//! directory pruning, `StructureCheckReport` summary counts, and `explain`
//! classification.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::SlocGuardError;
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
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        raw_dir(&[], &["src", "dead", "branch"], 0),
    );
    raw.insert(PathBuf::from("src"), raw_dir(&["main.rs"], &[], 1));
    raw.insert(PathBuf::from("dead"), raw_dir(&[], &["b"], 1));
    raw.insert(PathBuf::from("dead/b"), raw_dir(&[], &["c"], 2));
    raw.insert(PathBuf::from("dead/b/c"), raw_dir(&[], &[], 3));
    raw.insert(PathBuf::from("branch"), raw_dir(&[], &["b1", "b2"], 1));
    raw.insert(PathBuf::from("branch/b1"), raw_dir(&[], &[], 2));
    raw.insert(PathBuf::from("branch/b2"), raw_dir(&[], &[], 2));
    let tree = dir_tree(raw);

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

    // explain on an omitted subtree reports NoVisibleFiles while preserving raw subdir counts & names
    let dead_exp = checker.explain(
        &PathBuf::from("dead/b"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(
        dead_exp.inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 1,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["c".to_string()],
            omitted_from_dir_limits: true,
        }
    );

    // explain on an omitted parent with multiple empty children lists them sorted
    let branch_exp = checker.explain(
        &PathBuf::from("branch"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(
        branch_exp.inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 2,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["b1".to_string(), "b2".to_string()],
            omitted_from_dir_limits: true,
        }
    );

    // explain on a path absent from the scan reports ExcludedFromScan
    let excluded_exp = checker.explain(
        &PathBuf::from("vendor"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(excluded_exp.inventory, DirInventory::ExcludedFromScan);
}

#[test]
fn intermediate_wrapper_dirs_leading_to_files_are_preserved() {
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    raw.insert(PathBuf::from("src"), raw_dir(&[], &["main"], 1));
    raw.insert(PathBuf::from("src/main"), raw_dir(&[], &["java"], 2));
    raw.insert(
        PathBuf::from("src/main/java"),
        raw_dir(&["App.java"], &[], 3),
    );
    let tree = dir_tree(raw);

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
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&[], &[], 0));
    raw.insert(PathBuf::from(".."), raw_dir(&[], &["outside"], 1));
    raw.insert(PathBuf::from("../outside"), raw_dir(&["lib.rs"], &[], 2));
    let tree = dir_tree(raw);

    let checker = StructureChecker::new(&config_with_dir_limit(5)).unwrap();
    let report = checker.check_with_report(&tree);

    // ".." and "../outside" are populated; "." has no files, no subdirs, and no scanned parent,
    // so max_dirs = 5 does not omit anything from "." either.
    assert_eq!(report.active_dir_count, 2);
    assert_eq!(report.omitted_no_file_dir_count, 0);
    assert_eq!(
        checker
            .explain(
                &PathBuf::from("."),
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
}

#[test]
fn omitted_count_respects_rule_scopes_and_unlimited_overrides() {
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        raw_dir(&["Cargo.toml"], &["src", "docs", "tests"], 0),
    );
    raw.insert(
        PathBuf::from("src"),
        raw_dir(&["lib.rs"], &["empty_in_src"], 1),
    );
    raw.insert(PathBuf::from("src/empty_in_src"), raw_dir(&[], &[], 2));
    raw.insert(
        PathBuf::from("docs"),
        raw_dir(&["guide.md"], &["empty_in_docs"], 1),
    );
    raw.insert(PathBuf::from("docs/empty_in_docs"), raw_dir(&[], &[], 2));
    raw.insert(
        PathBuf::from("tests"),
        raw_dir(&["it.rs"], &["empty_in_tests"], 1),
    );
    raw.insert(PathBuf::from("tests/empty_in_tests"), raw_dir(&[], &[], 2));
    let tree = dir_tree(raw);

    // 1. max_files only -> 0 omitted dirs affected by dir/depth limits
    let max_files_only = StructureChecker::new(&config_with_file_limit(10)).unwrap();
    assert_eq!(
        max_files_only
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        0
    );

    // 2. Scoped rule: max_dirs = 5 on `src` (parent only) -> src/empty_in_src is counted,
    // and explain on src/empty_in_src matches check (`omitted_from_dir_limits == true`).
    let parent_only = StructureChecker::new(&StructureConfig {
        rules: vec![StructureRule {
            scope: "src".to_string(),
            max_dirs: Some(5),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        parent_only
            .check_with_report(&tree)
            .omitted_no_file_dir_count,
        1
    );
    assert_eq!(
        parent_only
            .explain(
                Path::new("src/empty_in_src"),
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
            omitted_from_dir_limits: true,
        }
    );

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
fn omitted_count_ignores_unscanned_parent_and_childless_leaf_under_max_dirs_only() {
    // Regression lock (Bug #1):
    // 1. Scanning only `src` (config root `.` not in tree) when only `.` has `max_dirs`
    //    must NOT treat `src` as affected by `.`'s rule.
    let mut only_src = HashMap::new();
    only_src.insert(PathBuf::from("src"), raw_dir(&[], &[], 1));
    let only_src_tree = dir_tree(only_src);

    let root_rule_only = StructureChecker::new(&StructureConfig {
        rules: vec![StructureRule {
            scope: ".".to_string(),
            max_dirs: Some(5),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        root_rule_only
            .check_with_report(&only_src_tree)
            .omitted_no_file_dir_count,
        0
    );

    // 2. A single empty leaf directory with no subdirs under `max_dirs`-only has nothing
    //    omitted from `max_dirs` (0 subdirs can never exceed any `max_dirs >= 0`).
    let global_max_dirs = StructureChecker::new(&config_with_dir_limit(2)).unwrap();
    assert_eq!(
        global_max_dirs
            .check_with_report(&only_src_tree)
            .omitted_no_file_dir_count,
        0
    );

    // 3. Once the empty root actually has empty child dirs, both the parent and children
    //    are affected by `max_dirs`.
    let mut empty_with_children = HashMap::new();
    empty_with_children.insert(PathBuf::from("tmp"), raw_dir(&[], &["a", "b", "c"], 0));
    empty_with_children.insert(PathBuf::from("tmp/a"), raw_dir(&[], &[], 1));
    empty_with_children.insert(PathBuf::from("tmp/b"), raw_dir(&[], &[], 1));
    empty_with_children.insert(PathBuf::from("tmp/c"), raw_dir(&[], &[], 1));
    let empty_with_children_tree = dir_tree(empty_with_children);
    assert_eq!(
        global_max_dirs
            .check_with_report(&empty_with_children_tree)
            .omitted_no_file_dir_count,
        4
    );

    // 4. An empty leaf under an UNLIMITED parent with its own `max_dirs = 5` (no subdirs,
    //    no `max_depth`) is also not affected.
    let mut under_unlimited = HashMap::new();
    under_unlimited.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &["leaf"], 1));
    under_unlimited.insert(PathBuf::from("src/leaf"), raw_dir(&[], &[], 2));
    let under_unlimited_tree = dir_tree(under_unlimited);
    let leaf_only_dir_limit = StructureChecker::new(&StructureConfig {
        rules: vec![
            StructureRule {
                scope: "src".to_string(),
                max_dirs: Some(UNLIMITED),
                ..Default::default()
            },
            StructureRule {
                scope: "src/leaf".to_string(),
                max_dirs: Some(5),
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        leaf_only_dir_limit
            .check_with_report(&under_unlimited_tree)
            .omitted_no_file_dir_count,
        0
    );
}

#[test]
fn omitted_count_ignores_zero_effective_depth_under_max_depth_only() {
    // 1. Single empty root at depth 0 under `max_depth`-only cannot exceed any valid
    //    `max_depth >= 0`, matching `max_dirs`-only behavior for childless leaves.
    let mut empty_root = HashMap::new();
    empty_root.insert(PathBuf::from("."), raw_dir(&[], &[], 0));
    let empty_root_tree = dir_tree(empty_root);

    let global_max_depth = StructureChecker::new(&config_with_depth_limit(2)).unwrap();
    assert_eq!(
        global_max_depth
            .check_with_report(&empty_root_tree)
            .omitted_no_file_dir_count,
        0
    );
    assert_eq!(
        global_max_depth
            .explain(
                Path::new("."),
                DirInventorySource::ConfiguredScan(&empty_root_tree)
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

    // 2. Nested empty chain under `max_depth`-only omits only directories with depth > 0.
    let mut empty_chain = HashMap::new();
    empty_chain.insert(PathBuf::from("."), raw_dir(&[], &["a"], 0));
    empty_chain.insert(PathBuf::from("a"), raw_dir(&[], &["b"], 1));
    empty_chain.insert(PathBuf::from("a/b"), raw_dir(&[], &[], 2));
    let empty_chain_tree = dir_tree(empty_chain);
    assert_eq!(
        global_max_depth
            .check_with_report(&empty_chain_tree)
            .omitted_no_file_dir_count,
        2 // `a` and `a/b`; root `.` has depth 0
    );
    assert_eq!(
        global_max_depth
            .explain(
                Path::new("."),
                DirInventorySource::ConfiguredScan(&empty_chain_tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 1,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["a".to_string()],
            omitted_from_dir_limits: false,
        }
    );
    assert_eq!(
        global_max_depth
            .explain(
                Path::new("a"),
                DirInventorySource::ConfiguredScan(&empty_chain_tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 1,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["b".to_string()],
            omitted_from_dir_limits: true,
        }
    );

    // 3. `relative_depth = true`: base directory has effective depth 0 (not affected),
    //    while its nested empty child has effective depth 1 (affected).
    let mut rel_tree_raw = HashMap::new();
    rel_tree_raw.insert(PathBuf::from("."), raw_dir(&["Cargo.toml"], &["src"], 0));
    rel_tree_raw.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &["features"], 1));
    rel_tree_raw.insert(
        PathBuf::from("src/features"),
        raw_dir(&[], &["empty_sub"], 2),
    );
    rel_tree_raw.insert(
        PathBuf::from("src/features/empty_sub"),
        raw_dir(&[], &[], 3),
    );
    let rel_tree = dir_tree(rel_tree_raw);

    let relative_depth_checker = StructureChecker::new(&StructureConfig {
        rules: vec![StructureRule {
            scope: "src/features/".to_string(),
            max_depth: Some(2),
            relative_depth: true,
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        relative_depth_checker
            .check_with_report(&rel_tree)
            .omitted_no_file_dir_count,
        1 // only `src/features/empty_sub` (effective depth 1); `src/features` has effective depth 0
    );
    assert_eq!(
        relative_depth_checker
            .explain(
                Path::new("src/features"),
                DirInventorySource::ConfiguredScan(&rel_tree)
            )
            .inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 1,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["empty_sub".to_string()],
            omitted_from_dir_limits: false,
        }
    );
    assert_eq!(
        relative_depth_checker
            .explain(
                Path::new("src/features/empty_sub"),
                DirInventorySource::ConfiguredScan(&rel_tree)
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
            omitted_from_dir_limits: true,
        }
    );
}

#[test]
fn count_exclude_and_no_visible_files_pruning_do_not_double_subtract() {
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("src"),
        raw_dir(&["main.rs"], &["active", "build", "empty_build", "logs"], 1),
    );
    raw.insert(PathBuf::from("src/active"), raw_dir(&["mod.rs"], &[], 2));
    raw.insert(PathBuf::from("src/build"), raw_dir(&["out.js"], &[], 2));
    raw.insert(PathBuf::from("src/empty_build"), raw_dir(&[], &[], 2));
    raw.insert(PathBuf::from("src/logs"), raw_dir(&[], &[], 2));
    let tree = dir_tree(raw);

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

#[test]
fn scanned_dir_tree_rejects_dangling_child_directory_deterministically() {
    let mut incomplete = HashMap::new();
    incomplete.insert(PathBuf::from("src"), raw_dir(&[], &["zeta", "alpha"], 1));

    let err = ScannedDirTree::try_from(incomplete).unwrap_err();
    assert_eq!(
        err,
        InvalidDirTreeError::MissingChildDirectory {
            parent: PathBuf::from("src"),
            child_name: "alpha".to_string(),
            expected_path: PathBuf::from("src/alpha"),
        }
    );
    assert!(err.to_string().contains("incomplete directory tree"));
    assert!(err.to_string().contains("src/alpha"));

    // Verify conversion into crate-level SlocGuardError and its diagnostic accessors.
    let crate_err: SlocGuardError = err.into();
    assert_eq!(crate_err.error_type(), "Structure");
    assert!(crate_err.message().contains("src/alpha"));
    assert!(crate_err.detail().is_none());
    assert!(
        crate_err
            .suggestion()
            .is_some_and(|s| s.contains("DirStats::dirs"))
    );
}

#[test]
fn scanned_dir_tree_resolves_normalized_key_collisions_deterministically() {
    // Both `./src` and `src` normalize to `src`. Regardless of HashMap order, the richer
    // populated entry always wins deterministically.
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("./src"), raw_dir(&["a.rs", "b.rs"], &[], 1));
    raw.insert(PathBuf::from("src"), raw_dir(&["only_one.rs"], &[], 1));

    let tree = ScannedDirTree::try_from(raw).unwrap();
    assert_eq!(tree.len(), 1);
    assert!(!tree.is_empty());
    assert!(tree.contains(Path::new("src")));
    assert!(tree.contains(Path::new(".//src")));
    assert!(tree.contains(Path::new("././src")));
    assert!(tree.is_populated(Path::new("src")));
    assert!(tree.is_populated(Path::new(".//src")));
    assert_eq!(tree.raw_stats(Path::new("src")).unwrap().files.len(), 2);
    assert_eq!(tree.raw_stats(Path::new("././src")).unwrap().files.len(), 2);

    // Same file/dir lengths: lexicographically smaller original path (`./src` < `src`) wins.
    let mut tied = HashMap::new();
    tied.insert(PathBuf::from("src"), raw_dir(&["b.rs"], &[], 1));
    tied.insert(PathBuf::from("./src"), raw_dir(&["a.rs"], &[], 1));
    let tied_tree = ScannedDirTree::try_from(tied).unwrap();
    assert_eq!(
        tied_tree.raw_stats(Path::new("src")).unwrap().files,
        vec![OsString::from("a.rs")]
    );

    let empty = ScannedDirTree::empty();
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert!(!empty.contains(Path::new("src")));
    assert!(!empty.is_populated(Path::new("src")));
    assert!(empty.raw_stats(Path::new("src")).is_none());
}

#[test]
fn rebase_logical_paths_preserves_topology_across_multi_level_folding() {
    use crate::project::ProjectPaths;

    // Simulates `sloc-guard check -c a/b/sloc-guard.toml .` where physical scan root `/repo`
    // strictly contains config_root `/repo/a/b`, folding `a` -> `..` and `a/b` -> `.`.
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&[], &["a", "empty_dir"], 0));
    raw.insert(PathBuf::from("./a"), raw_dir(&[], &["b"], 1));
    raw.insert(
        PathBuf::from("./a/b"),
        raw_dir(&["sloc-guard.toml"], &[], 2),
    );
    raw.insert(PathBuf::from("./empty_dir"), raw_dir(&[], &[], 1));

    let mut tree = ScannedDirTree::try_from(raw).unwrap();
    let project_paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from("/repo/a/b"), PathBuf::from("/repo"));
    tree.rebase_logical_paths(&project_paths);

    // Populated status must propagate upward through folded `.` -> `..` -> `../..`.
    assert!(tree.is_populated(Path::new(".")));
    assert!(tree.is_populated(Path::new("..")));
    assert!(tree.is_populated(Path::new("../..")));
    assert!(!tree.is_populated(Path::new("../../empty_dir")));
    assert_eq!(tree.active_dir_count(), 3);

    let checker = StructureChecker::new(&config_with_dir_limit(1)).unwrap();
    let report = checker.check_with_report(&tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.active_dir_count, 3);
    // `../../empty_dir` retains its validated parent (`../..`), which has max_dirs = 1.
    assert_eq!(report.omitted_no_file_dir_count, 1);

    let root_exp = checker.explain(
        Path::new("../.."),
        DirInventorySource::ConfiguredScan(&tree),
    );
    assert_eq!(
        root_exp.inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 2,
                effective_file_count: 0,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: vec!["empty_dir".to_string()],
        }
    );

    // Folded child `b` (now `.`) stays populated under `..` rather than being misclassified as omitted.
    let mid_exp = checker.explain(Path::new(".."), DirInventorySource::ConfiguredScan(&tree));
    assert_eq!(
        mid_exp.inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 1,
                effective_file_count: 0,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: Vec::new(),
        }
    );
}

#[test]
fn folded_child_dir_supports_basename_and_path_qualified_count_exclude() {
    use crate::project::ProjectPaths;

    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&[], &["configs", "src"], 0));
    raw.insert(
        PathBuf::from("./configs"),
        raw_dir(&["sloc-guard.toml"], &[], 1),
    );
    raw.insert(PathBuf::from("./src"), raw_dir(&["main.rs"], &[], 1));

    let mut tree = ScannedDirTree::try_from(raw).unwrap();
    let project_paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from("/repo/configs"), PathBuf::from("/repo"));
    tree.rebase_logical_paths(&project_paths);

    // 1. Unqualified basename pattern matches the folded child's real directory name.
    let by_basename = StructureChecker::new(&StructureConfig {
        max_dirs: Some(1),
        count_exclude: vec!["configs".to_string()],
        ..Default::default()
    })
    .unwrap();
    assert!(by_basename.check(&tree).is_empty());
    let exp = by_basename.explain(Path::new(".."), DirInventorySource::ConfiguredScan(&tree));
    assert_eq!(
        exp.count_exclude[0].hits.as_ref().unwrap().dirs,
        vec!["configs".to_string()]
    );

    // 2. Path-qualified `./configs` targets `<config_root>/configs`, NOT `<config_root>` itself.
    let by_qualified = StructureChecker::new(&StructureConfig {
        max_dirs: Some(1),
        count_exclude: vec!["./configs".to_string()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(by_qualified.check(&tree).len(), 1);

    // 3. Exact logical path `.` matches the folded config root directory.
    let by_dot = StructureChecker::new(&StructureConfig {
        max_dirs: Some(1),
        count_exclude: vec![".".to_string()],
        ..Default::default()
    })
    .unwrap();
    assert!(by_dot.check(&tree).is_empty());
}

#[test]
fn rebase_logical_paths_compacts_overlapping_physical_paths_and_handles_noops() {
    use crate::project::ProjectPaths;

    // Overlapping physical paths (`src` vs `sub/../src`) only collide after logical rebasing.
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    raw.insert(PathBuf::from("src"), raw_dir(&[], &["inner"], 1));
    raw.insert(PathBuf::from("src/inner"), raw_dir(&[], &[], 2));
    raw.insert(PathBuf::from("sub/../src"), raw_dir(&[], &["inner"], 1));
    raw.insert(
        PathBuf::from("sub/../src/inner"),
        raw_dir(&["lib.rs"], &[], 2),
    );

    let mut tree = ScannedDirTree::try_from(raw).unwrap();
    let before = tree.clone();

    // Unrooted rebase is a no-op.
    tree.rebase_logical_paths(&ProjectPaths::unrooted());
    assert_eq!(tree, before);

    // Empty rooted rebase is a no-op.
    let mut empty = ScannedDirTree::empty();
    let rooted = ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo"));
    empty.rebase_logical_paths(&rooted);
    assert!(empty.is_empty());

    // Rooted rebase compacts colliding physical paths deterministically and propagates populated upward.
    tree.rebase_logical_paths(&rooted);
    assert_eq!(tree.len(), 3); // ".", "src", "src/inner"
    assert!(tree.is_populated(Path::new(".")));
    assert!(tree.is_populated(Path::new("src")));
    assert!(tree.is_populated(Path::new("src/inner")));
    assert_eq!(tree.active_dir_count(), 3);
    assert_eq!(
        tree.raw_stats(Path::new("src/inner")).unwrap().files,
        vec![OsString::from("lib.rs")]
    );
}

#[test]
fn rebase_collision_tie_breaks_by_original_physical_path_and_preserves_parent_priority() {
    use crate::project::ProjectPaths;

    let rooted = ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo"));

    // 1. Equal stats and equal parent status: lexicographically smaller pre-rebase physical path
    //    (`a/../src` < `z/../src`) must win regardless of HashMap insertion order.
    let mut raw_ab = HashMap::new();
    raw_ab.insert(PathBuf::from("a/../src"), raw_dir(&["from_a.rs"], &[], 1));
    raw_ab.insert(PathBuf::from("z/../src"), raw_dir(&["from_z.rs"], &[], 1));
    let mut tree_ab = ScannedDirTree::try_from(raw_ab).unwrap();
    tree_ab.rebase_logical_paths(&rooted);

    let mut raw_ba = HashMap::new();
    raw_ba.insert(PathBuf::from("z/../src"), raw_dir(&["from_z.rs"], &[], 1));
    raw_ba.insert(PathBuf::from("a/../src"), raw_dir(&["from_a.rs"], &[], 1));
    let mut tree_ba = ScannedDirTree::try_from(raw_ba).unwrap();
    tree_ba.rebase_logical_paths(&rooted);

    assert_eq!(tree_ab, tree_ba);
    assert_eq!(
        tree_ab.raw_stats(Path::new("src")).unwrap().files,
        vec![OsString::from("from_a.rs")]
    );

    // 2. `parent.is_some()` must take priority over the physical-path tie-breaker:
    //    `./a/../src` < `src` lexicographically, yet `src` is attached to `.` and must win.
    let mut parent_vs_detached = HashMap::new();
    parent_vs_detached.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    parent_vs_detached.insert(PathBuf::from("src"), raw_dir(&["attached.rs"], &[], 1));
    parent_vs_detached.insert(
        PathBuf::from("./a/../src"),
        raw_dir(&["detached.rs"], &[], 1),
    );
    let mut attached_tree = ScannedDirTree::try_from(parent_vs_detached).unwrap();
    attached_tree.rebase_logical_paths(&rooted);

    assert_eq!(
        attached_tree.raw_stats(Path::new("src")).unwrap().files,
        vec![OsString::from("attached.rs")]
    );
    assert!(attached_tree.is_populated(Path::new(".")));
}

#[test]
fn rebase_collision_with_divergent_subdirs_leaves_no_one_way_parent_edges() {
    use crate::project::ProjectPaths;

    let rooted = ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo"));

    // Colliding physical paths with divergent `dirs`: `a/../src` wins over `z/../src`.
    // `z/../src/dropped_child` survives at logical path `src/dropped_child`, but must NOT retain
    // a one-way `parent -> src` pointer since the winning `src` does not list `dropped_child`.
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("a/../src"),
        raw_dir(&["keep.rs"], &["kept_child"], 1),
    );
    raw.insert(PathBuf::from("a/../src/kept_child"), raw_dir(&[], &[], 2));
    raw.insert(
        PathBuf::from("z/../src"),
        raw_dir(&["drop.rs"], &["dropped_child"], 1),
    );
    raw.insert(
        PathBuf::from("z/../src/dropped_child"),
        raw_dir(&[], &[], 2),
    );

    let mut tree = ScannedDirTree::try_from(raw).unwrap();
    tree.rebase_logical_paths(&rooted);

    let checker = StructureChecker::new(&config_with_dir_limit(1)).unwrap();
    let report = checker.check_with_report(&tree);
    assert!(report.violations.is_empty());
    // Only `src/kept_child` is a child of `src`; `src/dropped_child` has no parent edge.
    assert_eq!(report.omitted_no_file_dir_count, 1);

    assert_eq!(
        checker
            .explain(Path::new("src"), DirInventorySource::ConfiguredScan(&tree))
            .inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 1,
                raw_dir_count: 1,
                effective_file_count: 1,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: vec!["kept_child".to_string()],
        }
    );
    assert_eq!(
        checker
            .explain(
                Path::new("src/kept_child"),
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
            omitted_from_dir_limits: true,
        }
    );
    assert_eq!(
        checker
            .explain(
                Path::new("src/dropped_child"),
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
}

#[test]
fn scanned_dir_tree_equality_is_order_independent_and_compares_topology() {
    let mut first = HashMap::new();
    first.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    first.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &[], 1));
    let tree_a = ScannedDirTree::try_from(first).unwrap();

    let mut second = HashMap::new();
    second.insert(PathBuf::from("src"), raw_dir(&["lib.rs"], &[], 1));
    second.insert(PathBuf::from("."), raw_dir(&[], &["src"], 0));
    let tree_b = ScannedDirTree::try_from(second).unwrap();
    assert_eq!(tree_a, tree_b);

    // Different node count -> unequal.
    assert_ne!(tree_a, ScannedDirTree::empty());

    // Same node count & active count, different key -> unequal.
    let mut other_key = HashMap::new();
    other_key.insert(PathBuf::from("."), raw_dir(&[], &["app"], 0));
    other_key.insert(PathBuf::from("app"), raw_dir(&["lib.rs"], &[], 1));
    assert_ne!(tree_a, ScannedDirTree::try_from(other_key).unwrap());
}

#[cfg(unix)]
fn non_utf8_dir_name() -> OsString {
    use std::os::unix::ffi::OsStringExt;

    OsString::from_vec(b"bad\xff".to_vec())
}

#[cfg(windows)]
fn non_utf8_dir_name() -> OsString {
    use std::os::windows::ffi::OsStringExt;

    OsString::from_wide(&[u16::from(b'b'), u16::from(b'a'), u16::from(b'd'), 0xD800])
}

#[cfg(any(unix, windows))]
#[test]
fn scanned_dir_tree_links_non_utf8_child_directories_under_non_empty_parents() {
    let bad_name = non_utf8_dir_name();

    // Test both a relative parent (`src`, hits the no-backslash path on Unix) and a
    // forward-slash root (`C:/`, hits the no-backslash `Cow::Owned` path on Windows too).
    for parent_str in ["src", "C:/"] {
        let parent = PathBuf::from(parent_str);
        let child = parent.join(&bad_name);

        let mut raw = HashMap::new();
        raw.insert(
            parent.clone(),
            DirStats {
                files: Vec::new(),
                dirs: vec![bad_name.clone()],
                depth: 1,
            },
        );
        raw.insert(child.clone(), raw_dir(&["main.rs"], &[], 2));

        let tree = ScannedDirTree::try_from(raw)
            .expect("lossy-normalized non-UTF-8 child directory must link without error");
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.active_dir_count(), 2);
        assert!(tree.contains(&child));
        assert!(tree.is_populated(&parent));
        assert!(tree.is_populated(&child));
    }
}

#[test]
fn scanned_dir_tree_links_child_directories_with_trailing_separators() {
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("src"), raw_dir(&[], &[r"foo\", "bar/"], 1));
    raw.insert(PathBuf::from(r"src/foo\"), raw_dir(&["a.rs"], &[], 2));
    raw.insert(PathBuf::from("src/bar/"), raw_dir(&["b.rs"], &[], 2));

    let tree = ScannedDirTree::try_from(raw)
        .expect("trailing-separator child names must normalize identically to index keys");
    assert_eq!(tree.len(), 3);
    assert_eq!(tree.active_dir_count(), 3);
    assert!(tree.is_populated(Path::new("src")));
    assert!(tree.is_populated(Path::new("src/foo")));
    assert!(tree.is_populated(Path::new("src/bar")));
}
