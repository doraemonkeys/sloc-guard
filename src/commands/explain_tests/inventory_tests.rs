//! Tests for the config-driven scan inventory used by structure explain.

use std::ffi::OsString;
use std::path::Path;

use tempfile::TempDir;

use crate::checker::{DirInventorySource, EmptyDirPruning};
use crate::commands::context::CheckContext;
use crate::config::{Config, ScannerConfig, StructureConfig};
use crate::project::ProjectPaths;
use crate::scanner::ScannedDir;

use super::super::{scan_dir_inventory, scanned_dir_to_inventory_source};

fn config_with(exclude: &[&str], gitignore: bool) -> Config {
    Config {
        scanner: ScannerConfig {
            gitignore,
            exclude: exclude.iter().map(ToString::to_string).collect(),
        },
        structure: StructureConfig {
            max_files: Some(10),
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

    let Some(ScannedDir::Active(stats)) =
        scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap()
    else {
        panic!("pkg survives the scan");
    };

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

    let Some(ScannedDir::Active(stats)) =
        scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap()
    else {
        panic!("pkg survives the scan");
    };

    assert_eq!(stats.files, vec![OsString::from("kept.rs")]);
}

#[test]
fn scan_inventory_reports_pruned_directory_as_none() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("vendor")).unwrap();
    std::fs::write(dir.path().join("vendor").join("lib.rs"), "").unwrap();
    let config = config_with(&["vendor/**"], false);
    let ctx = context_rooted_at(dir.path(), &config);

    let result = scan_dir_inventory(&ctx, &dir.path().join("vendor"), Path::new("vendor")).unwrap();

    assert_eq!(result, None);
    assert!(matches!(
        scanned_dir_to_inventory_source(result.as_ref()),
        DirInventorySource::ExcludedFromScan
    ));
}

#[test]
fn scan_inventory_reports_empty_directory_as_empty() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("empty")).unwrap();
    let config = config_with(&[], false);
    let ctx = context_rooted_at(dir.path(), &config);

    let result = scan_dir_inventory(&ctx, &dir.path().join("empty"), Path::new("empty")).unwrap();

    assert_eq!(result, Some(ScannedDir::Empty));
    assert!(matches!(
        scanned_dir_to_inventory_source(result.as_ref()),
        DirInventorySource::Empty
    ));
}

#[test]
fn scan_inventory_reports_directory_with_only_ignored_files_as_all_entries_excluded() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir(dir.path().join("logs")).unwrap();
    std::fs::write(dir.path().join("logs").join("debug.log"), "").unwrap();
    let config = config_with(&[], true);
    let ctx = context_rooted_at(dir.path(), &config);

    let result = scan_dir_inventory(&ctx, &dir.path().join("logs"), Path::new("logs")).unwrap();

    assert_eq!(result, Some(ScannedDir::AllEntriesExcluded));
    assert!(matches!(
        scanned_dir_to_inventory_source(result.as_ref()),
        DirInventorySource::AllEntriesExcluded
    ));
}

#[test]
fn scan_inventory_retains_empty_dir_but_keeps_excluded_only_dir_pruned_when_ignore_empty_false() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir(dir.path().join("empty")).unwrap();
    std::fs::create_dir(dir.path().join("logs")).unwrap();
    std::fs::write(dir.path().join("logs").join("debug.log"), "").unwrap();
    let mut config = config_with(&[], true);
    config.structure.ignore_empty_dirs = false;
    let ctx = context_rooted_at(dir.path(), &config);

    let Some(ScannedDir::Active(stats)) =
        scan_dir_inventory(&ctx, &dir.path().join("empty"), Path::new("empty")).unwrap()
    else {
        panic!("empty dir should remain active when ignore_empty_dirs = false");
    };

    assert!(stats.files.is_empty());
    assert!(stats.dirs.is_empty());
    assert_eq!(stats.empty_dir_pruning, EmptyDirPruning::Disabled);

    let logs = scan_dir_inventory(&ctx, &dir.path().join("logs"), Path::new("logs")).unwrap();
    assert_eq!(logs, Some(ScannedDir::AllEntriesExcluded));
}

#[test]
fn scan_inventory_tallies_only_physically_empty_child_dirs_on_parent() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("active")).unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("empty1")).unwrap();
    std::fs::create_dir_all(dir.path().join("pkg").join("logs")).unwrap();
    std::fs::write(dir.path().join("pkg").join("active").join("lib.rs"), "").unwrap();
    std::fs::write(dir.path().join("pkg").join("logs").join("debug.log"), "").unwrap();
    let config = config_with(&[], true);
    let ctx = context_rooted_at(dir.path(), &config);

    let Some(ScannedDir::Active(stats)) =
        scan_dir_inventory(&ctx, &dir.path().join("pkg"), Path::new("pkg")).unwrap()
    else {
        panic!("pkg survives the scan");
    };

    assert_eq!(stats.dirs, vec![OsString::from("active")]);
    // Only empty1 is physically empty; logs is excluded-only and not counted as empty.
    assert_eq!(
        stats.empty_dir_pruning,
        EmptyDirPruning::Enabled {
            ignored_empty_dirs: 1
        }
    );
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

    let Some(ScannedDir::Active(stats)) = scan_dir_inventory(&ctx, &outside, &logical).unwrap()
    else {
        panic!("outside directory is scanned as its own root");
    };

    assert_eq!(stats.files, vec![OsString::from("file.rs")]);
}

#[test]
fn scan_inventory_outside_config_root_reports_empty_directory_as_empty() {
    let workspace = TempDir::new().unwrap();
    let project = workspace.path().join("project");
    let outside = workspace.path().join("outside_empty");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let config = config_with(&[], false);
    let ctx = context_rooted_at(&project, &config);
    let logical = ctx.project_paths().logical(&outside);

    let result = scan_dir_inventory(&ctx, &outside, &logical).unwrap();

    assert_eq!(result, Some(ScannedDir::Empty));
}
