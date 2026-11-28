// Context injection and CLI structure parameters tests

use std::path::PathBuf;
use std::sync::Mutex;
use tempfile::TempDir;

use crate::EXIT_THRESHOLD_EXCEEDED;
use crate::cache::Cache;
use crate::checker::ThresholdChecker;
use crate::cli::{CheckArgs, Cli, ColorChoice, Commands, ExtendsPolicy, InitArgs};
use crate::config::Config;
use crate::language::LanguageRegistry;
use crate::output::OutputFormat;
use crate::scanner::{CompositeScanner, FileScanner};

use super::*;
use crate::commands::check::CheckOptions;
use crate::commands::context::{CheckContext, FileReader, RealFileReader};

fn make_cli_for_check(color: ColorChoice, verbose: u8, quiet: bool, no_config: bool) -> Cli {
    Cli {
        command: Commands::Init(InitArgs {
            output: PathBuf::from(".sloc-guard.toml"),
            force: false,
            detect: false,
        }),
        verbose,
        quiet,
        color,
        no_config,
        no_extends: false,
        extends_policy: ExtendsPolicy::Normal,
    }
}

fn make_check_args(paths: Vec<PathBuf>) -> CheckArgs {
    CheckArgs {
        paths,
        config: None,
        max_lines: None,
        ext: None,
        exclude: vec![],
        include: vec![],
        count_comments: false,
        count_blank: false,
        warn_threshold: None,
        format: OutputFormat::Text,
        output: None,
        warn_only: false,
        diff: None,
        staged: false,
        warnings_as_errors: false,
        fail_fast: false,
        strict: false,
        baseline: None,
        update_baseline: None,
        ratchet: None,
        no_sloc_cache: true,
        no_gitignore: true,
        suggest: false,
        max_files: None,
        max_dirs: None,
        max_depth: None,
        report_json: None,
        write_sarif: None,
        sarif_min_level: None,
        write_json: None,
        files: vec![],
    }
}

fn make_check_args_with_structure(
    paths: Vec<PathBuf>,
    max_files: Option<i64>,
    max_dirs: Option<i64>,
) -> CheckArgs {
    CheckArgs {
        ext: Some(vec!["rs".to_string()]),
        max_files,
        max_dirs,
        ..make_check_args(paths)
    }
}

// =============================================================================
// Context Injection Tests (Task 5.5.13: Testability Refactoring)
// =============================================================================

#[test]
fn check_context_from_config_creates_valid_context() {
    let config = Config::default();
    let ctx = CheckContext::from_config(&config, 0.9, Vec::new(), false).unwrap();

    if let Some(ref sc) = ctx.structure_checker {
        assert!(!sc.is_enabled());
    }
}

#[test]
fn check_context_new_allows_custom_injection() {
    let config = Config::default();
    let registry = LanguageRegistry::default();
    let threshold_checker = ThresholdChecker::new(config)
        .unwrap()
        .with_warning_threshold(0.5);
    let scanner: Box<dyn FileScanner> = Box::new(CompositeScanner::new(Vec::new(), false));
    let file_reader: Box<dyn FileReader> = Box::new(RealFileReader);

    let ctx = CheckContext::new(
        registry,
        threshold_checker,
        None,
        None,
        scanner,
        file_reader,
    );

    assert!(ctx.structure_checker.is_none());
}

#[test]
fn run_check_with_context_uses_injected_threshold_checker() {
    let temp_dir = TempDir::new().unwrap();

    let test_file = temp_dir.path().join("small.rs");
    std::fs::write(&test_file, "fn main() {}\n").unwrap();

    let mut config = Config::default();
    config.content.extensions = vec!["rs".to_string()];
    config.content.max_lines = 1;

    let ctx = CheckContext::from_config(&config, 0.9, Vec::new(), false).unwrap();
    let cache = Mutex::new(Cache::new(String::new()));

    let args = make_check_args(vec![temp_dir.path().to_path_buf()]);

    let cli = make_cli_for_check(ColorChoice::Never, 0, true, true);
    let paths = args.paths.clone();

    let options = CheckOptions {
        args: &args,
        cli: &cli,
        paths: &paths,
        config: &config,
        ctx: &ctx,
        cache: &cache,
        baseline: None,
        project_root: temp_dir.path(),
    };
    let result = run_check_with_context(&options);
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), crate::EXIT_SUCCESS);
}

#[test]
fn run_check_with_context_uses_injected_structure_checker() {
    let temp_dir = TempDir::new().unwrap();

    let sub_dir = temp_dir.path().join("subdir");
    std::fs::create_dir(&sub_dir).unwrap();
    std::fs::write(sub_dir.join("a.rs"), "fn a() {}").unwrap();
    std::fs::write(sub_dir.join("b.rs"), "fn b() {}").unwrap();
    std::fs::write(sub_dir.join("c.rs"), "fn c() {}").unwrap();

    let mut config = Config::default();
    config.content.extensions = vec!["rs".to_string()];
    config.structure.max_files = Some(2);

    let ctx = CheckContext::from_config(&config, 0.9, Vec::new(), false).unwrap();
    let cache = Mutex::new(Cache::new(String::new()));

    assert!(ctx.structure_checker.is_some());
    assert!(ctx.structure_checker.as_ref().unwrap().is_enabled());

    let args = make_check_args(vec![sub_dir.clone()]);

    let cli = make_cli_for_check(ColorChoice::Never, 0, true, true);
    let paths = vec![sub_dir];

    let options = CheckOptions {
        args: &args,
        cli: &cli,
        paths: &paths,
        config: &config,
        ctx: &ctx,
        cache: &cache,
        baseline: None,
        project_root: temp_dir.path(),
    };
    let result = run_check_with_context(&options);
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), EXIT_THRESHOLD_EXCEEDED);
}

// =============================================================================
// Task 6.1: CLI Structure Parameters Tests
// =============================================================================

#[test]
fn validate_and_resolve_paths_no_args_defaults_to_current_dir() {
    let args = make_check_args(vec![]);

    let result = validate_and_resolve_paths(&args);
    assert!(result.is_ok());
    let paths = result.unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0], PathBuf::from("."));
}

#[test]
fn validate_and_resolve_paths_max_files_without_path_returns_error() {
    let args = make_check_args_with_structure(vec![], Some(10), None);

    let result = validate_and_resolve_paths(&args);
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(
        err.to_string()
            .contains("--max-files/--max-dirs/--max-depth require a target <PATH>")
    );
}

#[test]
fn validate_and_resolve_paths_max_dirs_without_path_returns_error() {
    let args = make_check_args_with_structure(vec![], None, Some(5));

    let result = validate_and_resolve_paths(&args);
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(
        err.to_string()
            .contains("--max-files/--max-dirs/--max-depth require a target <PATH>")
    );
}

#[test]
fn validate_and_resolve_paths_max_files_with_path_succeeds() {
    let args = make_check_args_with_structure(vec![PathBuf::from("src")], Some(10), None);

    let result = validate_and_resolve_paths(&args);
    assert!(result.is_ok());
    let paths = result.unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0], PathBuf::from("src"));
}

#[test]
fn apply_cli_overrides_structure_max_files() {
    let mut config = Config::default();
    assert!(config.structure.max_files.is_none());

    let args = make_check_args_with_structure(vec![PathBuf::from("src")], Some(10), None);

    apply_cli_overrides(&mut config, &args);
    assert_eq!(config.structure.max_files, Some(10));
}

#[test]
fn apply_cli_overrides_structure_max_dirs() {
    let mut config = Config::default();
    assert!(config.structure.max_dirs.is_none());

    let args = make_check_args_with_structure(vec![PathBuf::from("src")], None, Some(5));

    apply_cli_overrides(&mut config, &args);
    assert_eq!(config.structure.max_dirs, Some(5));
}

#[test]
fn run_check_with_cli_max_files_overrides_config() {
    let temp_dir = TempDir::new().unwrap();

    std::fs::write(temp_dir.path().join("a.rs"), "fn a() {}").unwrap();
    std::fs::write(temp_dir.path().join("b.rs"), "fn b() {}").unwrap();
    std::fs::write(temp_dir.path().join("c.rs"), "fn c() {}").unwrap();

    let args = make_check_args_with_structure(vec![temp_dir.path().to_path_buf()], Some(2), None);

    let cli = make_cli_for_check(ColorChoice::Never, 0, true, true);

    let result = run_check_impl(&args, &cli);
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), EXIT_THRESHOLD_EXCEEDED);
}

#[test]
fn run_check_with_cli_max_dirs_overrides_config() {
    let temp_dir = TempDir::new().unwrap();

    for name in ["sub1", "sub2", "sub3"] {
        let sub = temp_dir.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("mod.rs"), "").unwrap();
    }

    let args = make_check_args_with_structure(vec![temp_dir.path().to_path_buf()], None, Some(2));

    let cli = make_cli_for_check(ColorChoice::Never, 0, true, true);

    let result = run_check_impl(&args, &cli);
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), EXIT_THRESHOLD_EXCEEDED);
}

// =============================================================================
// Omitted No-Visible-File Directory Notice Tests
// =============================================================================

#[test]
fn select_omitted_dirs_notice_handles_zero_active_and_populated_modes() {
    use crate::checker::StructureCheckReport;

    let none_omitted = StructureCheckReport {
        violations: Vec::new(),
        active_dir_count: 0,
        omitted_no_file_dir_count: 0,
    };
    assert_eq!(
        select_omitted_dirs_notice(&none_omitted, false, 1, true),
        None
    );

    // Zero-active scan: shown in text mode (even without -v) and under -v,
    // suppressed in non-text without -v and under --quiet.
    let zero_active_one = StructureCheckReport {
        violations: Vec::new(),
        active_dir_count: 0,
        omitted_no_file_dir_count: 1,
    };
    assert_eq!(
        select_omitted_dirs_notice(&zero_active_one, true, 1, true),
        None
    );
    assert_eq!(
        select_omitted_dirs_notice(&zero_active_one, false, 0, false),
        None
    );
    let notice = select_omitted_dirs_notice(&zero_active_one, false, 0, true).unwrap();
    assert_eq!(notice, OmittedDirsNotice::ZeroActive { omitted_paths: 1 });
    assert_eq!(
        notice.message(),
        "No visible files found; skipped 1 directory path for directory limits."
    );
    assert_eq!(
        notice.suggestion(),
        Some(
            "Add .gitkeep (or another permitted file) to keep an intentional empty directory counted"
        )
    );

    let zero_active_many = StructureCheckReport {
        violations: Vec::new(),
        active_dir_count: 0,
        omitted_no_file_dir_count: 4,
    };
    let notice = select_omitted_dirs_notice(&zero_active_many, false, 1, false).unwrap();
    assert_eq!(notice, OmittedDirsNotice::ZeroActive { omitted_paths: 4 });
    assert_eq!(
        notice.message(),
        "No visible files found; skipped 4 directory paths for directory limits."
    );
    assert_eq!(
        notice.suggestion(),
        Some(
            "Add .gitkeep (or another permitted file) to keep intentional empty directories counted"
        )
    );

    // Populated scan: silent without -v, surfaced under -v, suppressed by --quiet.
    let populated_one = StructureCheckReport {
        violations: Vec::new(),
        active_dir_count: 3,
        omitted_no_file_dir_count: 1,
    };
    assert_eq!(
        select_omitted_dirs_notice(&populated_one, false, 0, true),
        None
    );
    assert_eq!(
        select_omitted_dirs_notice(&populated_one, true, 1, true),
        None
    );
    let notice = select_omitted_dirs_notice(&populated_one, false, 1, true).unwrap();
    assert_eq!(notice, OmittedDirsNotice::Verbose { omitted_paths: 1 });
    assert_eq!(
        notice.message(),
        "Skipped 1 directory path with no visible files for directory limits."
    );
    assert_eq!(notice.suggestion(), None);

    let populated_many = StructureCheckReport {
        violations: Vec::new(),
        active_dir_count: 3,
        omitted_no_file_dir_count: 3,
    };
    let notice = select_omitted_dirs_notice(&populated_many, false, 1, false).unwrap();
    assert_eq!(notice, OmittedDirsNotice::Verbose { omitted_paths: 3 });
    assert_eq!(
        notice.message(),
        "Skipped 3 directory paths with no visible files for directory limits."
    );
}

// =============================================================================
// Pure SLOC vs Structure-Aware Scanner Dispatch Tests
// =============================================================================

#[test]
fn scan_or_filter_files_routes_pure_sloc_to_scan_all() {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::scanner::{ScanResult, StructureScanConfig};

    struct SpyScanner {
        scan_all_calls: Arc<AtomicUsize>,
        structure_calls: Arc<AtomicUsize>,
        files: Vec<PathBuf>,
    }

    impl FileScanner for SpyScanner {
        fn scan(&self, _root: &Path) -> crate::Result<Vec<PathBuf>> {
            Ok(self.files.clone())
        }

        fn scan_all(&self, _paths: &[PathBuf]) -> crate::Result<Vec<PathBuf>> {
            self.scan_all_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.files.clone())
        }

        fn scan_with_structure(
            &self,
            _root: &Path,
            _structure_config: Option<&StructureScanConfig>,
        ) -> crate::Result<ScanResult> {
            Ok(ScanResult {
                files: self.files.clone(),
                ..Default::default()
            })
        }

        fn scan_all_with_structure(
            &self,
            _paths: &[PathBuf],
            _structure_config: Option<&StructureScanConfig>,
        ) -> crate::Result<ScanResult> {
            self.structure_calls.fetch_add(1, Ordering::SeqCst);
            Ok(ScanResult {
                files: self.files.clone(),
                ..Default::default()
            })
        }
    }

    let temp_dir = TempDir::new().unwrap();
    let sample_file = temp_dir.path().join("lib.rs");
    let cli = make_cli_for_check(ColorChoice::Never, 0, true, true);
    let args = make_check_args(vec![temp_dir.path().to_path_buf()]);
    let paths = args.paths.clone();

    // 1. Pure SLOC: disabled structure checker + no structure_scan_config -> uses scan_all().
    let scan_all_calls = Arc::new(AtomicUsize::new(0));
    let structure_calls = Arc::new(AtomicUsize::new(0));
    let config = Config::default();
    let ctx = CheckContext::new(
        LanguageRegistry::default(),
        ThresholdChecker::new(config.clone()).unwrap(),
        Some(crate::checker::StructureChecker::new(&config.structure).unwrap()),
        None,
        Box::new(SpyScanner {
            scan_all_calls: Arc::clone(&scan_all_calls),
            structure_calls: Arc::clone(&structure_calls),
            files: vec![sample_file.clone()],
        }),
        Box::new(RealFileReader),
    );
    let (files, scan_result, skip_structure) =
        scan_or_filter_files(&args, &cli, &paths, &ctx, temp_dir.path()).unwrap();
    assert_eq!(files, vec![sample_file.clone()]);
    assert!(scan_result.is_none());
    assert!(skip_structure);
    assert_eq!(scan_all_calls.load(Ordering::SeqCst), 1);
    assert_eq!(structure_calls.load(Ordering::SeqCst), 0);

    // 2. Global allow/deny only (structure_scan_config = Some, checker disabled) -> uses structure scan.
    let scan_all_calls = Arc::new(AtomicUsize::new(0));
    let structure_calls = Arc::new(AtomicUsize::new(0));
    let ctx_allowlist = CheckContext::new(
        LanguageRegistry::default(),
        ThresholdChecker::new(config.clone()).unwrap(),
        Some(crate::checker::StructureChecker::new(&config.structure).unwrap()),
        Some(StructureScanConfig::default()),
        Box::new(SpyScanner {
            scan_all_calls: Arc::clone(&scan_all_calls),
            structure_calls: Arc::clone(&structure_calls),
            files: vec![sample_file.clone()],
        }),
        Box::new(RealFileReader),
    );
    let (files, scan_result, skip_structure) =
        scan_or_filter_files(&args, &cli, &paths, &ctx_allowlist, temp_dir.path()).unwrap();
    assert_eq!(files, vec![sample_file.clone()]);
    assert!(scan_result.is_some());
    assert!(!skip_structure);
    assert_eq!(scan_all_calls.load(Ordering::SeqCst), 0);
    assert_eq!(structure_calls.load(Ordering::SeqCst), 1);

    // 3. Enabled StructureChecker without structure_scan_config -> still uses structure scan.
    let scan_all_calls = Arc::new(AtomicUsize::new(0));
    let structure_calls = Arc::new(AtomicUsize::new(0));
    let mut structure_config = Config::default();
    structure_config.structure.max_files = Some(10);
    let ctx_checker = CheckContext::new(
        LanguageRegistry::default(),
        ThresholdChecker::new(structure_config.clone()).unwrap(),
        Some(crate::checker::StructureChecker::new(&structure_config.structure).unwrap()),
        None,
        Box::new(SpyScanner {
            scan_all_calls: Arc::clone(&scan_all_calls),
            structure_calls: Arc::clone(&structure_calls),
            files: vec![sample_file.clone()],
        }),
        Box::new(RealFileReader),
    );
    let (files, scan_result, skip_structure) =
        scan_or_filter_files(&args, &cli, &paths, &ctx_checker, temp_dir.path()).unwrap();
    assert_eq!(files, vec![sample_file]);
    assert!(scan_result.is_some());
    assert!(!skip_structure);
    assert_eq!(scan_all_calls.load(Ordering::SeqCst), 0);
    assert_eq!(structure_calls.load(Ordering::SeqCst), 1);
}
