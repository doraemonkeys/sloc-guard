//! Tests for the config-driven scan inventory used by structure explain.

use std::ffi::OsString;
use std::path::Path;

use tempfile::TempDir;

use crate::checker::{DirInventory, DirInventorySource, StructureCounts};
use crate::commands::context::CheckContext;
use crate::config::{Config, ScannerConfig, StructureConfig};
use crate::project::ProjectPaths;

use super::super::scan_dir_inventory;

fn config_with(exclude: &[&str], gitignore: bool) -> Config {
    Config {
        scanner: ScannerConfig {
            gitignore,
            exclude: exclude.iter().map(ToString::to_string).collect(),
        },
        structure: StructureConfig {
            max_files: Some(10),
            max_dirs: Some(5),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn context_rooted_at(root: &Path, config: &Config) -> CheckContext {
    CheckContext::from_config_with_project_paths(
        config,
        config.content.warn_threshold,
        config.scanner.exclude.clone(),
        config.scanner.gitignore,
        ProjectPaths::rooted_with_cwd(root.to_path_buf(), root.to_path_buf()),
    )
    .unwrap()
}

#[test]
fn scan_inventory_drops_scanner_excluded_children() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("pkg")).unwrap();
    std::fs::write(dir.path().join("pkg").join("kept.rs"), "").unwrap();
    std::fs::write(dir.path().join("pkg").join("dropped.gen"), "").unwrap();
    let config = config_with(&["**/*.gen"], false);
    let ctx = context_rooted_at(dir.path(), &config);

    let dir_tree = scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap();
    let stats = dir_tree
        .raw_stats(Path::new("pkg"))
        .expect("pkg survives scan");

    assert_eq!(stats.files, vec![OsString::from("kept.rs")]);
    assert_eq!(stats.depth, 1);
}

#[test]
fn scan_inventory_drops_gitignored_children() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir(dir.path().join("pkg")).unwrap();
    std::fs::write(dir.path().join("pkg").join("kept.rs"), "").unwrap();
    std::fs::write(dir.path().join("pkg").join("ignored.log"), "").unwrap();
    let config = config_with(&[], true);
    let ctx = context_rooted_at(dir.path(), &config);

    let dir_tree = scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap();
    let stats = dir_tree
        .raw_stats(Path::new("pkg"))
        .expect("pkg survives scan");

    assert_eq!(stats.files, vec![OsString::from("kept.rs")]);
}

#[test]
fn scan_inventory_and_explain_classify_pruned_directory_as_excluded_from_scan() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("vendor")).unwrap();
    std::fs::write(dir.path().join("vendor").join("lib.rs"), "").unwrap();
    let config = config_with(&["vendor/**"], false);
    let ctx = context_rooted_at(dir.path(), &config);

    let dir_tree =
        scan_dir_inventory(&ctx, &dir.path().join("vendor"), Path::new("vendor")).unwrap();
    assert!(!dir_tree.contains(Path::new("vendor")));

    let explanation = ctx.structure_checker.as_ref().unwrap().explain(
        Path::new("vendor"),
        DirInventorySource::ConfiguredScan(&dir_tree),
    );
    assert_eq!(explanation.inventory, DirInventory::ExcludedFromScan);
}

#[test]
fn scan_inventory_and_explain_classify_empty_and_ignored_only_dirs_as_no_visible_files() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir(dir.path().join("empty")).unwrap();
    std::fs::create_dir(dir.path().join("logs")).unwrap();
    std::fs::write(dir.path().join("logs").join("debug.log"), "").unwrap();
    let config = config_with(&[], true);
    let ctx = context_rooted_at(dir.path(), &config);
    let checker = ctx.structure_checker.as_ref().unwrap();

    for name in ["empty", "logs"] {
        let dir_tree = scan_dir_inventory(&ctx, &dir.path().join(name), Path::new(name)).unwrap();
        assert!(dir_tree.contains(Path::new(name)));
        let explanation = checker.explain(
            Path::new(name),
            DirInventorySource::ConfiguredScan(&dir_tree),
        );
        assert_eq!(
            explanation.inventory,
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
}

#[test]
fn scan_inventory_and_explain_list_all_omitted_no_file_child_dirs_on_parent() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("active")).unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("empty1")).unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("logs")).unwrap();
    std::fs::write(dir.path().join("pkg").join("active").join("lib.rs"), "").unwrap();
    std::fs::write(dir.path().join("pkg").join("logs").join("debug.log"), "").unwrap();
    let config = config_with(&[], true);
    let ctx = context_rooted_at(dir.path(), &config);

    let dir_tree = scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap();
    let explanation = ctx.structure_checker.as_ref().unwrap().explain(
        Path::new("pkg"),
        DirInventorySource::ConfiguredScan(&dir_tree),
    );

    match explanation.inventory {
        DirInventory::ConfiguredScan {
            counts,
            omitted_no_file_dirs,
        } => {
            assert_eq!(counts.raw_dir_count, 3);
            assert_eq!(counts.effective_dir_count, 1);
            assert_eq!(omitted_no_file_dirs, vec!["empty1", "logs"]);
        }
        other => panic!("expected ConfiguredScan, got {other:?}"),
    }
}

#[test]
fn scan_inventory_outside_config_root_scans_directory_as_own_root() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("project");
    let outside = workspace.path().join("outside");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("file.rs"), "").unwrap();
    let config = config_with(&[], false);
    let ctx = context_rooted_at(&project, &config);
    let logical = ctx.project_paths().logical(&outside);

    let dir_tree = scan_dir_inventory(&ctx, &outside, &logical).unwrap();
    let stats = dir_tree.raw_stats(&logical).expect("outside dir scanned");

    assert_eq!(stats.files, vec![OsString::from("file.rs")]);
}

#[test]
fn scan_inventory_outside_config_root_reports_empty_directory_as_no_visible_files() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("project");
    let outside = workspace.path().join("outside_empty");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let config = config_with(&[], false);
    let ctx = context_rooted_at(&project, &config);
    let logical = ctx.project_paths().logical(&outside);

    let dir_tree = scan_dir_inventory(&ctx, &outside, &logical).unwrap();
    let explanation = ctx
        .structure_checker
        .as_ref()
        .unwrap()
        .explain(&logical, DirInventorySource::ConfiguredScan(&dir_tree));

    assert_eq!(
        explanation.inventory,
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
