//! Raw directory scanning, policy enforcement on empty/filter-emptied
//! directories, and scanner-to-checker pruning integration tests.
//!
//! The scanner faithfully records every reached directory's raw child inventory
//! and immediately enforces `allow_dirs`/`deny_dirs`/directory `deny_patterns`.
//! `StructureChecker` then omits subtrees with no visible regular files from
//! directory limits (`max_dirs`/`max_depth`).

use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::checker::{DirInventory, DirInventorySource, StructureChecker};
use crate::config::StructureConfig;
use crate::scanner::TestConfigParams;

fn checker_with_dir_and_depth_limits(max_dirs: i64, max_depth: i64) -> StructureChecker {
    StructureChecker::new(&StructureConfig {
        max_dirs: Some(max_dirs),
        max_depth: Some(max_depth),
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn scanner_records_empty_and_filter_emptied_dirs_in_raw_inventory_and_checker_omits_them() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join(".gitignore"), "*.log\n").unwrap();

    let src = temp_dir.path().join("src");
    let good = src.join("good");
    let empty_leftover = src.join("empty_leftover");
    let empty_chain = src.join("chain").join("b").join("c");
    let logs = src.join("logs").join("daily");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::create_dir_all(&empty_leftover).unwrap();
    std::fs::create_dir_all(&empty_chain).unwrap();
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(good.join("lib.rs"), "").unwrap();
    std::fs::write(logs.join("app.log"), "").unwrap();

    let scanner = DirectoryScanner::with_gitignore(AcceptAllFilter, true);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    // Scanner preserves the complete raw inventory (including empty & gitignored-only dirs).
    assert_eq!(result.dir_stats[&src].dirs.len(), 4);
    assert!(result.dir_stats[&empty_leftover].files.is_empty());
    assert!(result.dir_stats[&logs].files.is_empty());

    // Checker omits all no-visible-file subtrees from max_dirs and max_depth.
    let checker = checker_with_dir_and_depth_limits(1, 2);
    let dir_tree = result.into_dir_tree().unwrap();
    let report = checker.check_with_report(&dir_tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.active_dir_count, 3); // root, src, src/good
    // empty_leftover, chain, chain/b, chain/b/c, logs, logs/daily = 6 paths
    assert_eq!(report.omitted_no_file_dir_count, 6);

    let explanation = checker.explain(&src, DirInventorySource::ConfiguredScan(&dir_tree));
    match explanation.inventory {
        DirInventory::ConfiguredScan {
            counts,
            omitted_no_file_dirs,
        } => {
            assert_eq!(counts.raw_dir_count, 4);
            assert_eq!(counts.effective_dir_count, 1);
            assert_eq!(
                omitted_no_file_dirs,
                vec!["chain", "empty_leftover", "logs"]
            );
        }
        other => panic!("expected ConfiguredScan, got {other:?}"),
    }
}

#[test]
fn directory_with_only_non_code_or_gitkeep_file_is_preserved_for_limits() {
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

    let checker = checker_with_dir_and_depth_limits(1, 5);
    let dir_tree = result.into_dir_tree().unwrap();
    let report = checker.check_with_report(&dir_tree);
    assert_eq!(report.active_dir_count, 3);
    assert_eq!(report.omitted_no_file_dir_count, 0);
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].actual, 2);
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
    let checker = checker_with_dir_and_depth_limits(1, 1);

    for use_gitignore in [false, true] {
        let scanner = DirectoryScanner::with_gitignore(
            RootedAcceptAllFilter::new(temp_dir.path()),
            use_gitignore,
        );
        let result = scanner
            .scan_with_structure(temp_dir.path(), Some(&config))
            .unwrap();

        let dir_tree = result.into_dir_tree().unwrap();
        let report = checker.check_with_report(&dir_tree);
        assert!(report.violations.is_empty());
        assert_eq!(report.active_dir_count, 2); // root + src
        assert_eq!(report.omitted_no_file_dir_count, 2); // gen + gen/sub

        let exp = checker.explain(&gen_root, DirInventorySource::ConfiguredScan(&dir_tree));
        assert!(matches!(
            exp.inventory,
            DirInventory::NoVisibleFiles {
                omitted_from_dir_limits: true,
                ..
            }
        ));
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

    let checker = checker_with_dir_and_depth_limits(1, 5);
    let dir_tree = result.into_dir_tree().unwrap();
    let report = checker.check_with_report(&dir_tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.omitted_no_file_dir_count, 1);

    let exp = checker.explain(&wrapper, DirInventorySource::ConfiguredScan(&dir_tree));
    assert!(matches!(
        exp.inventory,
        DirInventory::NoVisibleFiles {
            omitted_from_dir_limits: true,
            ..
        }
    ));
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
    // still reject matching empty directories even though they are omitted from max_dirs/max_depth.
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
    assert!(deny_result.dir_stats[&empty_denied_sub].files.is_empty());
    assert!(deny_result.dir_stats[&empty_global_denied].files.is_empty());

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
    assert!(result.dir_stats[&logs].files.is_empty());
}

#[cfg(unix)]
#[test]
fn symlink_only_directory_is_recorded_empty_and_omitted_by_checker() {
    use std::os::unix::fs::symlink;

    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let links = temp_dir.path().join("links");
    std::fs::create_dir(&src).unwrap();
    std::fs::create_dir(&links).unwrap();
    let target = src.join("main.rs");
    std::fs::write(&target, "").unwrap();
    symlink(&target, links.join("main_link.rs")).unwrap();

    let checker = checker_with_dir_and_depth_limits(1, 5);
    for use_gitignore in [false, true] {
        let scanner = DirectoryScanner::with_gitignore(AcceptAllFilter, use_gitignore);
        let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

        assert!(result.dir_stats[&links].files.is_empty());
        let dir_tree = result.into_dir_tree().unwrap();
        let report = checker.check_with_report(&dir_tree);
        assert!(report.violations.is_empty());
        assert_eq!(report.omitted_no_file_dir_count, 1);

        let exp = checker.explain(&links, DirInventorySource::ConfiguredScan(&dir_tree));
        assert!(matches!(
            exp.inventory,
            DirInventory::NoVisibleFiles {
                omitted_from_dir_limits: true,
                ..
            }
        ));
    }
}

#[test]
fn completely_empty_scan_root_produces_zero_active_dirs_in_checker() {
    let temp_dir = TempDir::new().unwrap();
    let sub = temp_dir.path().join("nested").join("empty");
    std::fs::create_dir_all(&sub).unwrap();

    let scanner = DirectoryScanner::new(AcceptAllFilter);
    let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

    assert_eq!(result.files, Vec::<PathBuf>::new());
    assert_eq!(result.dir_stats.len(), 3);

    let checker = checker_with_dir_and_depth_limits(1, 1);
    let dir_tree = result.into_dir_tree().unwrap();
    let report = checker.check_with_report(&dir_tree);
    assert!(report.violations.is_empty());
    assert_eq!(report.active_dir_count, 0);
    assert_eq!(report.omitted_no_file_dir_count, 3);
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_subdirectory_scans_and_links_under_both_walkers() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let temp_dir = TempDir::new().unwrap();
    let src = temp_dir.path().join("src");
    let bad_dir = src.join(OsString::from_vec(b"bad\xff".to_vec()));
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(bad_dir.join("main.rs"), "fn main() {}\n").unwrap();

    for use_gitignore in [false, true] {
        let scanner = DirectoryScanner::with_gitignore(AcceptAllFilter, use_gitignore);
        let result = scanner.scan_with_structure(temp_dir.path(), None).unwrap();

        assert_eq!(result.files.len(), 1);
        let dir_tree = result.into_dir_tree().unwrap();
        assert_eq!(dir_tree.active_dir_count(), 3);
        assert!(dir_tree.is_populated(&bad_dir));
    }
}
