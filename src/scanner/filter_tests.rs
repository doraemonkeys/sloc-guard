use std::path::{Path, PathBuf};

use super::*;
use crate::project::ProjectPaths;

#[test]
fn filter_by_extension() {
    let filter = GlobFilter::new(vec!["rs".to_string()], &[]).unwrap();

    assert!(filter.should_include(Path::new("src/main.rs")));
    assert!(!filter.should_include(Path::new("src/main.py")));
}

#[test]
fn filter_multiple_extensions() {
    let filter = GlobFilter::new(vec!["rs".to_string(), "go".to_string()], &[]).unwrap();

    assert!(filter.should_include(Path::new("main.rs")));
    assert!(filter.should_include(Path::new("main.go")));
    assert!(!filter.should_include(Path::new("main.py")));
}

#[test]
fn filter_empty_extensions_accepts_all() {
    let filter = GlobFilter::new(vec![], &[]).unwrap();

    assert!(filter.should_include(Path::new("main.rs")));
    assert!(filter.should_include(Path::new("main.py")));
    assert!(filter.should_include(Path::new("readme.txt")));
}

#[test]
fn filter_exclude_patterns() {
    let filter = GlobFilter::new(
        vec!["rs".to_string()],
        &["**/target/**".to_string(), "**/generated/**".to_string()],
    )
    .unwrap();

    assert!(filter.should_include(Path::new("src/main.rs")));
    assert!(!filter.should_include(Path::new("target/debug/main.rs")));
    assert!(!filter.should_include(Path::new("src/generated/code.rs")));
}

#[test]
fn filter_exclude_specific_files() {
    let filter =
        GlobFilter::new(vec!["rs".to_string()], &["**/*.generated.rs".to_string()]).unwrap();

    assert!(filter.should_include(Path::new("src/main.rs")));
    assert!(!filter.should_include(Path::new("src/code.generated.rs")));
}

#[test]
fn filter_invalid_pattern_returns_error() {
    let result = GlobFilter::new(vec![], &["[invalid".to_string()]);
    assert!(result.is_err());
}

#[test]
fn filter_complex_exclude_patterns() {
    let filter = GlobFilter::new(
        vec!["rs".to_string()],
        &[
            "**/target/**".to_string(),
            "**/node_modules/**".to_string(),
            "**/.git/**".to_string(),
        ],
    )
    .unwrap();

    assert!(filter.should_include(Path::new("src/lib.rs")));
    assert!(!filter.should_include(Path::new("target/release/build/main.rs")));
    assert!(!filter.should_include(Path::new(".git/hooks/pre-commit.rs")));
}

#[test]
fn filter_file_without_extension_accepted_when_empty_extensions() {
    let filter = GlobFilter::new(vec![], &[]).unwrap();

    assert!(filter.should_include(Path::new("Makefile")));
    assert!(filter.should_include(Path::new("Dockerfile")));
    assert!(filter.should_include(Path::new(".gitignore")));
}

#[test]
fn filter_file_without_extension_rejected_when_extensions_set() {
    let filter = GlobFilter::new(vec!["rs".to_string()], &[]).unwrap();

    assert!(!filter.should_include(Path::new("Makefile")));
    assert!(!filter.should_include(Path::new("Dockerfile")));
}

#[test]
fn filter_exclude_by_filename() {
    let filter = GlobFilter::new(vec![], &["*.lock".to_string()]).unwrap();

    assert!(filter.should_include(Path::new("Cargo.toml")));
    assert!(!filter.should_include(Path::new("Cargo.lock")));
}

#[test]
fn directory_pruner_uses_complete_terminal_recursive_prefixes() {
    let project_root = PathBuf::from("/repo");
    let project_paths = ProjectPaths::rooted_with_cwd(project_root.clone(), project_root.clone());
    let filter = GlobFilter::with_project_paths(
        Vec::new(),
        &["core/vendor/**".to_string(), "vendor/[!x]*".to_string()],
        project_paths,
    )
    .unwrap();
    let pruner = filter.directory_pruner();

    assert!(pruner(&project_root.join("core/vendor")));
    assert!(!pruner(&project_root.join("apps/vendor")));
    assert!(!pruner(&project_root.join("vendor")));
    assert!(!filter.should_include(&project_root.join("vendor/a.rs")));
    assert!(filter.should_include(&project_root.join("vendor/x.rs")));
}

#[test]
fn dot_prefixed_exclusion_is_normalized_to_the_logical_root() {
    let project_root = PathBuf::from("/repo");
    let project_paths = ProjectPaths::rooted_with_cwd(project_root.clone(), project_root.clone());
    let filter =
        GlobFilter::with_project_paths(Vec::new(), &["./vendor/**".to_string()], project_paths)
            .unwrap();
    let pruner = filter.directory_pruner();

    assert!(pruner(&project_root.join("vendor")));
    assert!(!pruner(&project_root.join("apps/vendor")));
    assert!(!filter.should_include(&project_root.join("vendor/a.rs")));
    assert!(filter.should_include(&project_root.join("apps/vendor/a.rs")));
}

#[test]
fn unrooted_directory_pruner_matches_trailing_slash_scan_root() {
    let filter = GlobFilter::new(Vec::new(), &["src/**".to_string()]).unwrap();
    let pruner = filter.directory_pruner();

    assert!(pruner(Path::new("src")));
    assert!(pruner(Path::new("src/")));
    assert!(pruner(Path::new("./src/")));
    assert!(!pruner(Path::new("other/")));
}

#[test]
fn directory_pruner_never_prunes_configuration_root_under_wildcard_exclude() {
    let project_root = PathBuf::from("/repo");
    let project_paths = ProjectPaths::rooted_with_cwd(project_root.clone(), project_root.clone());
    let filter =
        GlobFilter::with_project_paths(Vec::new(), &["*/**".to_string()], project_paths).unwrap();
    let pruner = filter.directory_pruner();

    assert!(!pruner(&project_root));
    assert!(!pruner(&project_root.join(".")));
    assert!(pruner(&project_root.join("src")));
    assert!(pruner(&project_root.join("src/nested")));
    assert!(filter.should_include(&project_root.join("main.rs")));
    assert!(!filter.should_include(&project_root.join("src/lib.rs")));

    let unrooted = GlobFilter::new(Vec::new(), &["*/**".to_string()]).unwrap();
    let unrooted_pruner = unrooted.directory_pruner();
    assert!(!unrooted_pruner(Path::new(".")));
    assert!(!unrooted_pruner(Path::new("./")));
    assert!(unrooted_pruner(Path::new("src")));
}

#[test]
fn directory_pruner_keeps_config_root_ancestors_traversable_and_prunes_siblings() {
    let config_root = PathBuf::from("/repo/team/pkg");
    let invocation_cwd = PathBuf::from("/repo/team");
    let project_paths = ProjectPaths::rooted_with_cwd(config_root.clone(), invocation_cwd);
    let filter =
        GlobFilter::with_project_paths(Vec::new(), &["../**".to_string()], project_paths).unwrap();
    let pruner = filter.directory_pruner();

    assert!(!pruner(&config_root));
    assert!(!pruner(Path::new("/repo/team")));
    assert!(!pruner(Path::new("/repo")));
    assert!(pruner(Path::new("/repo/team/other_pkg")));
    assert!(pruner(Path::new("/repo/other_team")));
    assert!(!pruner(&config_root.join("src")));

    let unrooted = GlobFilter::new(Vec::new(), &["../**".to_string()]).unwrap();
    assert!(unrooted.directory_pruner()(Path::new("..")));
}

#[test]
fn directory_pruner_prunes_descendants_of_excluded_prefix() {
    let project_root = PathBuf::from("/repo");
    let project_paths = ProjectPaths::rooted_with_cwd(project_root.clone(), project_root.clone());
    let filter =
        GlobFilter::with_project_paths(Vec::new(), &["vendor/**".to_string()], project_paths)
            .unwrap();
    let pruner = filter.directory_pruner();

    assert!(pruner(&project_root.join("vendor")));
    assert!(pruner(&project_root.join("vendor/sub")));
    assert!(!pruner(&project_root.join("src")));
}
