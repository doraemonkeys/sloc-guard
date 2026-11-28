//! Empty directory pruning tests for `scan_with_structure`.
//!
//! Covers physical empty directories, nested cascading empty subtrees,
//! effectively empty directories (all files filtered by `.gitignore` or
//! `scanner.exclude`), intermediate wrapper directory preservation, non-code
//! placeholder files (`.gitkeep`), deferred directory policy checks,
//! `ignore_empty_dirs = false`, and `ScanResult` merge/rebase invariants.

use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::checker::DirStats;
use crate::project::ProjectPaths;
use crate::scanner::{ScannedDir, TestConfigParams};

#[test]
fn physical_empty_subdir_is_omitted_and_tallied_on_parent() {
    let temp_dir = TempDir::new().unwrap();
    let src_dir = temp_dir.path().join("src");
    let good_dir = src_dir.join("good");
    let empty_dir = src_dir.join("empty_leftover");
    std::fs::create_dir_all(&good_dir).unwrap();
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::write(good_dir.join("lib.rs"), "").unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    let src_stats = result.dir_stats(&src_dir).expect("src should be active");
    assert!(result.dir_stats(&good_dir).is_some());
    assert!(result.dir_stats(&empty_dir).is_none());
    assert_eq!(src_stats.dirs, vec!["good"]);
    assert_eq!(src_stats.ignored_empty_dirs, 1);
    assert!(result.has_no_visible_files(&empty_dir));
    assert!(!result.has_no_visible_files(&src_dir));
    assert_eq!(result.ignored_empty_dir_count(), 1);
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

    assert!(result.dir_stats(&chain_root).is_none());
    assert!(result.dir_stats(&chain_mid).is_none());
    assert!(result.dir_stats(&chain_leaf).is_none());
    let root_stats = result.dir_stats(temp_dir.path()).unwrap();
    assert_eq!(root_stats.dirs, vec!["src"]);
    assert_eq!(root_stats.ignored_empty_dirs, 1);
    assert!(result.has_no_visible_files(&chain_root));
    assert!(result.has_no_visible_files(&chain_mid));
    assert!(result.has_no_visible_files(&chain_leaf));
    assert_eq!(result.ignored_empty_dir_count(), 3);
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

    assert!(result.dir_stats(&parent).is_none());
    assert!(result.dir_stats(&branch1).is_none());
    assert!(result.dir_stats(&branch2).is_none());
    let root_stats = result.dir_stats(temp_dir.path()).unwrap();
    assert_eq!(root_stats.dirs, vec!["keep"]);
    assert_eq!(root_stats.ignored_empty_dirs, 1);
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
    assert!(result.dir_stats(temp_dir.path()).is_some());
    assert!(result.dir_stats(&src).is_some());
    assert!(result.dir_stats(&main).is_some());
    assert!(result.dir_stats(&deep).is_some());
    assert_eq!(result.dir_stats(&src).unwrap().dirs, vec!["main"]);
    assert_eq!(result.dir_stats(&main).unwrap().dirs, vec!["java"]);
    assert_eq!(result.ignored_empty_dir_count(), 0);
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

    assert!(result.dir_stats(&placeholder).is_some());
    assert!(result.dir_stats(&assets).is_some());
    assert_eq!(result.ignored_empty_dir_count(), 0);
}

#[test]
fn completely_empty_scan_root_produces_no_active_dirs() {
    let temp_dir = TempDir::new().unwrap();
    let sub = temp_dir.path().join("nested").join("empty");
    std::fs::create_dir_all(&sub).unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert_eq!(result.files, Vec::<PathBuf>::new());
    assert_eq!(result.active_dirs().count(), 0);
    assert!(result.has_no_visible_files(temp_dir.path()));
    assert!(result.has_no_visible_files(&sub));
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
    assert!(result.dir_stats(&src).is_some());
    assert!(result.dir_stats(&logs_root).is_none());
    assert!(result.dir_stats(&logs).is_none());
    let root_stats = result.dir_stats(temp_dir.path()).unwrap();
    assert_eq!(root_stats.dirs, vec!["src"]);
    assert_eq!(root_stats.ignored_empty_dirs, 1);
    assert!(result.has_no_visible_files(&logs_root));
    assert!(result.has_no_visible_files(&logs));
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

        assert!(result.dir_stats(&src).is_some());
        assert!(result.dir_stats(&gen_root).is_none());
        assert!(result.dir_stats(&gen_nested).is_none());
        let root_stats = result.dir_stats(temp_dir.path()).unwrap();
        assert_eq!(root_stats.dirs, vec!["src"]);
        assert_eq!(root_stats.ignored_empty_dirs, 1);
        assert!(result.has_no_visible_files(&gen_root));
        assert!(result.has_no_visible_files(&gen_nested));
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
fn ignore_empty_dirs_false_retains_empty_dirs_and_enforces_policies() {
    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let ok = src.join("ok");
    let empty_forbidden = src.join("forbidden");
    std::fs::create_dir_all(&ok).unwrap();
    std::fs::create_dir_all(&empty_forbidden).unwrap();
    std::fs::write(ok.join("lib.rs"), "").unwrap();

    let deny_rule = AllowlistRuleBuilder::new("src".to_string())
        .with_deny_dirs(vec!["forbidden".to_string()])
        .build()
        .unwrap();
    let config = StructureScanConfig::new(TestConfigParams {
        ignore_empty_dirs: false,
        allowlist_rules: vec![deny_rule],
        ..Default::default()
    })
    .unwrap();

    let scanner = DirectoryScanner::new(RootedAcceptAllFilter::new(temp_dir.path()));
    let result = scanner
        .scan_with_structure(temp_dir.path(), Some(&config))
        .unwrap();

    assert!(result.dir_stats(&empty_forbidden).is_some());
    assert_eq!(result.ignored_empty_dir_count(), 0);
    let src_stats = result.dir_stats(&src).unwrap();
    assert_eq!(src_stats.dirs.len(), 2);
    assert_eq!(src_stats.ignored_empty_dirs, 0);
    assert_eq!(result.allowlist_violations.len(), 1);
    assert!(result.allowlist_violations[0].path.ends_with("forbidden"));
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
    assert!(result.has_no_visible_files(&logs));
}

#[test]
fn scan_result_merge_and_rebase_preserve_active_over_no_visible_files() {
    let path = PathBuf::from("pkg");

    // Incoming Active replaces NoVisibleFiles
    let mut a = ScanResult::default();
    a.directories
        .insert(path.clone(), ScannedDir::NoVisibleFiles);
    let mut b = ScanResult::default();
    b.directories
        .insert(path.clone(), ScannedDir::Active(DirStats::default()));
    a.merge(b);
    assert!(a.dir_stats(&path).is_some());
    assert!(!a.has_no_visible_files(&path));

    // Incoming NoVisibleFiles does not clobber existing Active
    let mut c = ScanResult::default();
    c.directories
        .insert(path.clone(), ScannedDir::NoVisibleFiles);
    a.merge(c);
    assert!(a.dir_stats(&path).is_some());
    assert!(!a.has_no_visible_files(&path));

    // Rebase collision between `./pkg` and `pkg` also preserves Active
    let project_paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo"));
    let mut d = ScanResult::default();
    d.directories.insert(
        PathBuf::from("./pkg"),
        ScannedDir::Active(DirStats::default()),
    );
    d.directories
        .insert(PathBuf::from("pkg"), ScannedDir::NoVisibleFiles);
    d.rebase_logical_paths(&project_paths);
    assert!(d.dir_stats(&path).is_some());
    assert_eq!(d.ignored_empty_dir_count(), 0);
}
