//! Empty directory pruning tests for `scan_with_structure`.
//!
//! Covers physical empty directories, nested cascading empty subtrees,
//! effectively empty directories (all files filtered by `.gitignore` or
//! `scanner.exclude`), intermediate wrapper directory preservation, non-code
//! placeholder files (`.gitkeep`), and deferred directory policy checks.

use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::checker::DirStats;
use crate::scanner::TestConfigParams;

#[test]
fn physical_empty_subdir_is_omitted_from_dir_stats_and_parent_dirs() {
    let temp_dir = TempDir::new().unwrap();
    let src_dir = temp_dir.path().join("src");
    let good_dir = src_dir.join("good");
    let empty_dir = src_dir.join("empty_leftover");
    std::fs::create_dir_all(&good_dir).unwrap();
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::write(good_dir.join("lib.rs"), "").unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert!(result.dir_stats.contains_key(&src_dir));
    assert!(result.dir_stats.contains_key(&good_dir));
    assert!(!result.dir_stats.contains_key(&empty_dir));
    assert_eq!(result.dir_stats[&src_dir].dirs, vec!["good"]);
    assert!(result.empty_dirs.contains(&empty_dir));
    assert!(!result.empty_dirs.contains(&src_dir));
}

#[test]
fn nested_empty_directory_chain_cascades_upward() {
    let temp_dir = TempDir::new().unwrap();
    let keep = temp_dir.path().join("src");
    let chain_root = temp_dir.path().join("a");
    let chain_mid = chain_root.join("b");
    let chain_leaf = chain_mid.join("c");
    std::fs::create_dir_all(&keep).unwrap();
    std::fs::create_dir_all(&chain_leaf).unwrap();
    std::fs::write(keep.join("main.rs"), "").unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert!(!result.dir_stats.contains_key(&chain_root));
    assert!(!result.dir_stats.contains_key(&chain_mid));
    assert!(!result.dir_stats.contains_key(&chain_leaf));
    assert_eq!(result.dir_stats[temp_dir.path()].dirs, vec!["src"]);
    assert!(result.empty_dirs.contains(&chain_root));
    assert!(result.empty_dirs.contains(&chain_mid));
    assert!(result.empty_dirs.contains(&chain_leaf));
}

#[test]
fn branching_empty_subtree_cascades_to_prune_parent() {
    let temp_dir = TempDir::new().unwrap();
    let keep = temp_dir.path().join("keep");
    let parent = temp_dir.path().join("dead_branch");
    let branch1 = parent.join("b1");
    let branch2 = parent.join("b2");
    std::fs::create_dir_all(&keep).unwrap();
    std::fs::create_dir_all(&branch1).unwrap();
    std::fs::create_dir_all(&branch2).unwrap();
    std::fs::write(keep.join("main.rs"), "").unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert!(!result.dir_stats.contains_key(&parent));
    assert!(!result.dir_stats.contains_key(&branch1));
    assert!(!result.dir_stats.contains_key(&branch2));
    assert_eq!(result.dir_stats[temp_dir.path()].dirs, vec!["keep"]);
}

#[test]
fn intermediate_wrapper_directories_leading_to_files_are_preserved() {
    let temp_dir = TempDir::new().unwrap();
    let deep = temp_dir.path().join("src").join("main").join("java");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("App.java"), "").unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    let src = temp_dir.path().join("src");
    let main = src.join("main");
    assert!(result.dir_stats.contains_key(temp_dir.path()));
    assert!(result.dir_stats.contains_key(&src));
    assert!(result.dir_stats.contains_key(&main));
    assert!(result.dir_stats.contains_key(&deep));
    assert_eq!(result.dir_stats[&src].dirs, vec!["main"]);
    assert_eq!(result.dir_stats[&main].dirs, vec!["java"]);
    assert!(result.empty_dirs.is_empty());
}

#[test]
fn directory_with_only_non_code_or_gitkeep_file_is_preserved() {
    let temp_dir = TempDir::new().unwrap();
    let placeholder = temp_dir.path().join("placeholder");
    let assets = temp_dir.path().join("assets");
    std::fs::create_dir(&placeholder).unwrap();
    std::fs::create_dir(&assets).unwrap();
    std::fs::write(placeholder.join(".gitkeep"), "").unwrap();
    std::fs::write(assets.join("logo.png"), "").unwrap();

    // Even with a Rust-only file filter, structure inventory sees all non-excluded files.
    let scanner = DirectoryScanner::new(RustOnlyFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert!(result.dir_stats.contains_key(&placeholder));
    assert!(result.dir_stats.contains_key(&assets));
    assert!(result.empty_dirs.is_empty());
}

#[test]
fn completely_empty_scan_root_produces_empty_dir_stats() {
    let temp_dir = TempDir::new().unwrap();
    let sub = temp_dir.path().join("nested").join("empty");
    std::fs::create_dir_all(&sub).unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert_eq!(result.files, Vec::<PathBuf>::new());
    assert!(result.dir_stats.is_empty());
    assert!(result.empty_dirs.contains(temp_dir.path()));
    assert!(result.empty_dirs.contains(&sub));
}

#[test]
fn directory_with_only_gitignored_files_is_pruned_cascading() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join(".gitignore"), "*.log\n").unwrap();

    let src = temp_dir.path().join("src");
    let logs = temp_dir.path().join("logs").join("daily");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(src.join("main.rs"), "").unwrap();
    std::fs::write(logs.join("app.log"), "").unwrap();

    let scanner = DirectoryScanner::with_gitignore(AcceptAllFilter, true);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    let logs_root = temp_dir.path().join("logs");
    assert!(result.dir_stats.contains_key(&src));
    assert!(!result.dir_stats.contains_key(&logs_root));
    assert!(!result.dir_stats.contains_key(&logs));
    assert_eq!(result.dir_stats[temp_dir.path()].dirs, vec!["src"]);
    assert!(result.empty_dirs.contains(&logs_root));
    assert!(result.empty_dirs.contains(&logs));
}

#[test]
fn directory_with_only_scanner_excluded_files_is_pruned_both_walkers() {
    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let gen_nested = temp_dir.path().join("gen").join("sub");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&gen_nested).unwrap();
    std::fs::write(src.join("main.rs"), "").unwrap();
    std::fs::write(gen_nested.join("schema.gen"), "").unwrap();

    let config = StructureScanConfig::new(TestConfigParams {
        scanner_exclude_patterns: vec!["**/*.gen".to_string()],
        ..Default::default()
    })
    .unwrap();
    let gen_root = temp_dir.path().join("gen");

    for use_gitignore in [false, true] {
        let scanner = DirectoryScanner::with_gitignore(
            RootedAcceptAllFilter::new(temp_dir.path()),
            use_gitignore,
        );
        let result = scanner
            .scan_with_structure(temp_dir.path(), Some(&config))
            .unwrap();

        assert!(result.dir_stats.contains_key(&src));
        assert!(!result.dir_stats.contains_key(&gen_root));
        assert!(!result.dir_stats.contains_key(&gen_nested));
        assert_eq!(result.dir_stats[temp_dir.path()].dirs, vec!["src"]);
        assert!(result.empty_dirs.contains(&gen_root));
        assert!(result.empty_dirs.contains(&gen_nested));
    }
}

#[test]
fn empty_directories_do_not_trigger_global_or_rule_directory_policies() {
    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let allowed_sub = src.join("ok");
    let empty_denied_sub = src.join("forbidden");
    let empty_global_denied = temp_dir.path().join("node_modules");
    std::fs::create_dir_all(&allowed_sub).unwrap();
    std::fs::create_dir_all(&empty_denied_sub).unwrap();
    std::fs::create_dir_all(&empty_global_denied).unwrap();
    std::fs::write(allowed_sub.join("lib.rs"), "").unwrap();

    // Test deny policies (global deny_dirs, global deny_patterns with `/`, per-rule deny_dirs)
    let deny_rule = AllowlistRuleBuilder::new("src".to_string())
        .with_deny_dirs(vec!["forbidden".to_string()])
        .build()
        .unwrap();
    let deny_config = StructureScanConfig::new(TestConfigParams {
        allowlist_rules: vec![deny_rule],
        global_deny_dirs: vec!["node_modules".to_string()],
        global_deny_patterns: vec!["**/node_modules/".to_string()],
        ..Default::default()
    })
    .unwrap();

    let scanner = DirectoryScanner::new(RootedAcceptAllFilter::new(temp_dir.path()));
    let deny_result = scanner
        .scan_with_structure(temp_dir.path(), Some(&deny_config))
        .unwrap();
    assert_eq!(deny_result.allowlist_violations, Vec::new());

    // Test allow policies (global allow_dirs, per-rule allow_dirs)
    let allow_rule = AllowlistRuleBuilder::new("src".to_string())
        .with_allow_dirs(vec!["ok".to_string()])
        .build()
        .unwrap();
    let allow_config = StructureScanConfig::new(TestConfigParams {
        allowlist_rules: vec![allow_rule],
        global_allow_dirs: vec!["src".to_string(), "ok".to_string()],
        ..Default::default()
    })
    .unwrap();
    let allow_result = scanner
        .scan_with_structure(temp_dir.path(), Some(&allow_config))
        .unwrap();
    assert_eq!(allow_result.allowlist_violations, Vec::new());
}

#[test]
fn directory_with_only_gitignored_files_does_not_trigger_deny_dirs() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join(".gitignore"), "*.log\n").unwrap();
    let src = temp_dir.path().join("src");
    let logs = temp_dir.path().join("logs");
    std::fs::create_dir(&src).unwrap();
    std::fs::create_dir(&logs).unwrap();
    std::fs::write(src.join("main.rs"), "").unwrap();
    std::fs::write(logs.join("debug.log"), "").unwrap();

    let config = StructureScanConfig::new(TestConfigParams {
        global_deny_dirs: vec!["logs".to_string()],
        ..Default::default()
    })
    .unwrap();
    let scanner =
        DirectoryScanner::with_gitignore(RootedAcceptAllFilter::new(temp_dir.path()), true);
    let result = scanner
        .scan_with_structure(temp_dir.path(), Some(&config))
        .unwrap();

    assert_eq!(result.allowlist_violations, Vec::new());
    assert!(result.empty_dirs.contains(&logs));
}

#[test]
fn scan_result_merge_keeps_dir_stats_and_empty_dirs_disjoint() {
    let path = PathBuf::from("pkg");
    let mut a = ScanResult::default();
    a.empty_dirs.insert(path.clone());

    let mut b = ScanResult::default();
    b.dir_stats.insert(path.clone(), DirStats::default());

    a.merge(b);

    assert!(a.dir_stats.contains_key(&path));
    assert!(!a.empty_dirs.contains(&path));
}
