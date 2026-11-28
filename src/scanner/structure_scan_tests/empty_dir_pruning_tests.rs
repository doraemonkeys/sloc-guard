//! Empty and effectively-empty directory pruning tests for `scan_with_structure`.
//!
//! Covers physical empty directories, nested/branching empty subtrees,
//! filter-emptied directories (all entries excluded by `.gitignore`,
//! `scanner.exclude`, or no-follow symlink handling), intermediate wrapper
//! directory preservation, non-code placeholder files (`.gitkeep`),
//! immediate directory allow/deny policy enforcement on empty directories,
//! and `ScanResult` merge/rebase precedence invariants.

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
    assert_eq!(result.total_ignored_empty_dirs(), 1);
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
    assert_eq!(result.total_ignored_empty_dirs(), 3);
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
    assert_eq!(result.total_ignored_empty_dirs(), 0);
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
    assert_eq!(result.total_ignored_empty_dirs(), 0);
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
    assert_eq!(result.total_ignored_empty_dirs(), 3);
}

#[test]
fn directory_with_only_gitignored_files_is_omitted_from_limits_and_tallied_on_parent() {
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
    assert_eq!(result.total_ignored_empty_dirs(), 2);
}

#[test]
fn directory_with_only_scanner_excluded_files_is_omitted_both_walkers() {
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
        assert_eq!(result.total_ignored_empty_dirs(), 2);
    }
}

#[test]
fn directory_with_only_pruned_excluded_subdir_has_no_visible_files() {
    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let wrapper = temp_dir.path().join("wrapper");
    let vendor = wrapper.join("vendor");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&vendor).unwrap();
    std::fs::write(src.join("main.rs"), "").unwrap();
    std::fs::write(vendor.join("dep.rs"), "").unwrap();

    let config = StructureScanConfig::new(TestConfigParams {
        scanner_exclude_patterns: vec!["wrapper/vendor/**".to_string()],
        ..Default::default()
    })
    .unwrap();
    let scanner = DirectoryScanner::new(RootedAcceptAllFilter::new(temp_dir.path()));
    let result = scanner
        .scan_with_structure(temp_dir.path(), Some(&config))
        .unwrap();

    assert!(result.dir_stats(&wrapper).is_none());
    assert!(result.has_no_visible_files(&wrapper));
    assert_eq!(result.dir_stats(temp_dir.path()).unwrap().dirs, vec!["src"]);
    assert_eq!(
        result
            .dir_stats(temp_dir.path())
            .unwrap()
            .ignored_empty_dirs,
        1
    );
}

#[test]
fn empty_directories_still_trigger_global_and_rule_directory_policies() {
    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let allowed_sub = src.join("ok");
    let empty_denied_sub = src.join("forbidden");
    let empty_global_denied = temp_dir.path().join("node_modules");
    std::fs::create_dir_all(&allowed_sub).unwrap();
    std::fs::create_dir_all(&empty_denied_sub).unwrap();
    std::fs::create_dir_all(&empty_global_denied).unwrap();
    std::fs::write(allowed_sub.join("lib.rs"), "").unwrap();

    // Deny policies (global deny_dirs, global deny_patterns with `/`, per-rule deny_dirs)
    // still reject matching empty directories even though they are excluded from max_dirs/max_depth.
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
    assert!(
        deny_result
            .allowlist_violations
            .iter()
            .any(|v| v.path.ends_with("forbidden"))
    );
    assert!(
        deny_result
            .allowlist_violations
            .iter()
            .any(|v| v.path.ends_with("node_modules"))
    );
    assert!(deny_result.has_no_visible_files(&empty_denied_sub));
    assert!(deny_result.has_no_visible_files(&empty_global_denied));

    // Allow policies (global allow_dirs, per-rule allow_dirs) also reject disallowed empty dirs.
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
    assert!(
        allow_result
            .allowlist_violations
            .iter()
            .any(|v| v.path.ends_with("forbidden"))
    );
    assert!(
        allow_result
            .allowlist_violations
            .iter()
            .any(|v| v.path.ends_with("node_modules"))
    );
}

#[test]
fn directory_with_only_gitignored_files_still_triggers_deny_dirs_unless_dir_itself_is_ignored() {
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

    // `logs` itself is not gitignored (only `*.log` is), so deny_dirs still rejects it,
    // avoiding the non-monotonic paradox where adding a gitignored file hides a forbidden dir.
    assert_eq!(result.allowlist_violations.len(), 1);
    assert!(result.allowlist_violations[0].path.ends_with("logs"));
    assert!(result.has_no_visible_files(&logs));
}

#[cfg(unix)]
#[test]
fn symlink_only_directory_is_classified_as_no_visible_files() {
    use std::os::unix::fs::symlink;

    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let links = temp_dir.path().join("links");
    std::fs::create_dir(&src).unwrap();
    std::fs::create_dir(&links).unwrap();
    let target = src.join("main.rs");
    std::fs::write(&target, "").unwrap();
    symlink(&target, links.join("main_link.rs")).unwrap();

    for use_gitignore in [false, true] {
        let scanner = DirectoryScanner::with_gitignore(AcceptAllFilter, use_gitignore);
        let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

        assert!(result.has_no_visible_files(&links));
        assert_eq!(
            result
                .dir_stats(temp_dir.path())
                .unwrap()
                .ignored_empty_dirs,
            1
        );
    }
}

#[test]
fn scan_result_merge_and_rebase_preserve_active_precedence() {
    let path = PathBuf::from("pkg");

    // Active replaces NoVisibleFiles
    let mut a = ScanResult::default();
    a.directories
        .insert(path.clone(), ScannedDir::NoVisibleFiles);
    let mut active = ScanResult::default();
    active
        .directories
        .insert(path.clone(), ScannedDir::Active(DirStats::default()));
    a.merge(active);
    assert!(a.dir_stats(&path).is_some());
    assert!(!a.has_no_visible_files(&path));

    // NoVisibleFiles does not clobber existing Active
    let mut clobber = ScanResult::default();
    clobber
        .directories
        .insert(path.clone(), ScannedDir::NoVisibleFiles);
    a.merge(clobber);
    assert!(a.dir_stats(&path).is_some());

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
    assert_eq!(d.total_ignored_empty_dirs(), 0);
}
