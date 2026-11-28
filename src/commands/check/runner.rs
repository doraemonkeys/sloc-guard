use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::analyzer::generate_split_suggestions_with_project_paths;
use crate::baseline::Baseline;
use crate::cache::{Cache, compute_config_hash};
use crate::checker::CheckResult;
use crate::cli::{CheckArgs, Cli};
use crate::config::{FetchPolicy, collect_expired_rules};
use crate::output::{
    OutputFormat, ProjectStatistics, SarifLevel, ScanProgress, StatsFormatter, StatsJsonFormatter,
};
use crate::state;
use crate::{EXIT_CONFIG_ERROR, EXIT_SUCCESS};

use super::check_args::{apply_cli_overrides, validate_and_resolve_paths};
use super::check_baseline_ops::{
    apply_baseline_comparison_with_project_paths, handle_baseline_ratchet, load_baseline,
    load_baseline_optional, update_baseline_from_results_with_project_paths,
};
use super::check_exit::determine_exit_code;
use super::check_output::{
    RenderOptions, format_output, structure_violation_to_check_result, write_additional_formats,
};
use super::check_processing::process_file_for_check_with_logical_path;
use super::check_scan::{partition_file_results, scan_or_filter_files};
use super::check_snapshot::perform_auto_snapshot;
use crate::commands::config_notice::{print_config_notice, print_preset_notice};
use crate::commands::context::{
    CheckContext, color_choice_to_mode, load_cache, load_config, resolve_config_root,
    resolve_exclude_patterns, save_cache, write_output,
};
use crate::output::{ColorMode, ErrorOutput};
use crate::project::ProjectPaths;
use crate::scanner::ScanResult;

/// Options for running a check with injected context.
///
/// Encapsulates all parameters needed by `run_check_with_context` to improve
/// readability and maintainability.
pub struct CheckOptions<'a> {
    pub args: &'a CheckArgs,
    pub cli: &'a Cli,
    pub paths: &'a [PathBuf],
    pub config: &'a crate::config::Config,
    pub ctx: &'a CheckContext,
    pub cache: &'a Mutex<Cache>,
    pub baseline: Option<&'a Baseline>,
    pub project_root: &'a Path,
}

/// Parameters for output writing operations.
#[derive(Debug)]
struct OutputParams<'a> {
    results: &'a [CheckResult],
    project_stats: Option<ProjectStatistics>,
    project_root: &'a Path,
    color_mode: ColorMode,
    /// Severity floor for SARIF output (resolved from CLI override / `[sarif] min_level`).
    sarif_min_level: SarifLevel,
}

/// Write check outputs: stats JSON, main output, and additional formats.
///
/// Note: `write_output` only suppresses stdout; file writes always proceed regardless
/// of the quiet flag. This means `--report-json` and `--output` both always write to
/// their target files—the quiet flag only affects console output.
fn write_check_outputs(
    args: &CheckArgs,
    cli: &Cli,
    params: &OutputParams<'_>,
) -> crate::Result<()> {
    // Write stats JSON if --report-json is specified
    // (file writes always proceed; quiet only suppresses stdout)
    if let Some(ref report_path) = args.report_json
        && let Some(ref stats) = params.project_stats
    {
        let stats_json = StatsJsonFormatter::new()
            .with_project_root(Some(params.project_root.to_path_buf()))
            .format(stats)?;
        write_output(Some(report_path), &stats_json, cli.quiet)?;
    }

    // Format main output
    let output = format_output(
        args.format,
        params.results,
        params.project_stats.clone(),
        Some(params.project_root.to_path_buf()),
        RenderOptions {
            color_mode: params.color_mode,
            verbose: cli.verbose,
            show_suggestions: args.suggest,
            sarif_min_level: params.sarif_min_level,
        },
    )?;

    // Write main output with "suppress success, preserve failure" semantics for stdout.
    // File writes always proceed regardless of quiet flag.
    let has_issues = params.results.iter().any(CheckResult::is_issue);
    let quiet_for_stdout = cli.quiet && !has_issues;
    write_output(args.output.as_deref(), &output, quiet_for_stdout)?;

    // Write additional format outputs (single-run multi-format for CI efficiency)
    write_additional_formats(
        args,
        params.results,
        params.color_mode,
        params.project_stats.clone(),
        params.project_root,
        cli,
        params.sarif_min_level,
    )?;

    Ok(())
}

#[must_use]
pub fn run_check(args: &CheckArgs, cli: &Cli) -> i32 {
    match run_check_impl(args, cli) {
        Ok(exit_code) => exit_code,
        Err(e) => {
            crate::output::print_error_full(
                e.error_type(),
                &e.message(),
                e.detail().as_deref(),
                None,
            );
            EXIT_CONFIG_ERROR
        }
    }
}

pub fn run_check_impl(args: &CheckArgs, cli: &Cli) -> crate::Result<i32> {
    // 0. Validate structure params require explicit path
    let paths = validate_and_resolve_paths(args)?;

    // 0.1 Discover project root for consistent state file resolution
    let project_root = state::discover_project_root(Path::new("."));

    // 1. Load configuration
    let load_result = load_config(
        args.config.as_deref(),
        cli.no_config,
        cli.no_extends,
        FetchPolicy::from_cli(cli.extends_policy),
    )?;
    print_config_notice(
        &load_result.origin,
        cli.quiet,
        cli.verbose,
        args.format == OutputFormat::Text,
        color_choice_to_mode(cli.color),
    );
    let config_root = resolve_config_root(&load_result, &project_root);
    let project_paths = ProjectPaths::rooted(config_root);
    let mut config = load_result.config;

    // 1.1 Print preset info if a preset was used
    if let Some(ref preset_name) = load_result.preset_used {
        print_preset_notice(
            preset_name,
            cli.quiet,
            cli.verbose,
            args.format == OutputFormat::Text,
            color_choice_to_mode(cli.color),
        );
    }

    // 2. Apply CLI argument overrides
    apply_cli_overrides(&mut config, args);

    // 2.1 Check for expired rules and emit warnings
    let expired_rules = collect_expired_rules(&config);
    for expired in &expired_rules {
        let reason_suffix = expired
            .reason
            .as_ref()
            .map_or(String::new(), |r| format!(" (reason: {r})"));
        crate::output::print_warning_full(
            &format!(
                "{}.rules[{}] (pattern: '{}') expired on {}{}",
                expired.rule_type, expired.index, expired.pattern, expired.expires, reason_suffix
            ),
            None,
            Some("Update the expiration date or remove the rule"),
        );
    }

    // 3. Load baseline if specified (allow non-existent if update-baseline is specified)
    let baseline = if args.update_baseline.is_some() {
        // When updating baseline, allow non-existent file
        load_baseline_optional(args.baseline.as_deref())?
    } else {
        load_baseline(args.baseline.as_deref())?
    };

    // 3.1 Load cache if not disabled
    let cache_path = state::cache_path(&project_root);
    let config_hash = compute_config_hash(&config);
    let cache = if args.no_sloc_cache {
        None
    } else {
        load_cache(&cache_path, &config_hash)
    };
    let cache = Mutex::new(cache.unwrap_or_else(|| Cache::new(config_hash)));

    // Apply CLI extensions override to config.content if provided
    if let Some(ref cli_extensions) = args.ext {
        config.content.extensions.clone_from(cli_extensions);
    }

    // 4. Build check context with dependencies
    let warn_threshold = args.warn_threshold.unwrap_or(config.content.warn_threshold);
    let exclude_patterns =
        resolve_exclude_patterns(&config.scanner.exclude, &args.exclude, &project_paths);
    let use_gitignore = config.scanner.gitignore && !args.no_gitignore;
    let ctx = CheckContext::from_config_with_project_paths(
        &config,
        warn_threshold,
        exclude_patterns,
        use_gitignore,
        project_paths,
    )?;

    // 5. Run check with context
    let options = CheckOptions {
        args,
        cli,
        paths: &paths,
        config: &config,
        ctx: &ctx,
        cache: &cache,
        baseline: baseline.as_ref(),
        project_root: &project_root,
    };
    run_check_with_context(&options)
}

/// Internal implementation accepting injectable context (for testing).
///
/// This function contains the core check logic and accepts pre-built dependencies,
/// enabling unit testing with custom/mock components.
pub fn run_check_with_context(opts: &CheckOptions<'_>) -> crate::Result<i32> {
    // Destructure options for convenient access
    let args = opts.args;
    let cli = opts.cli;
    let paths = opts.paths;
    let config = opts.config;
    let ctx = opts.ctx;
    let cache = opts.cache;
    let baseline = opts.baseline;
    let project_root = opts.project_root;

    // Scan or filter files based on mode
    let (all_files, scan_result, skip_structure_checks) =
        scan_or_filter_files(args, cli, paths, ctx, project_root)?;

    // Determine fail_fast mode from CLI or config
    let fail_fast = args.fail_fast || config.check.fail_fast;
    let failure_detected = AtomicBool::new(false);

    // 3. Process each file (parallel with rayon) using injected context
    let progress = ScanProgress::new(all_files.len() as u64, cli.quiet);
    let file_results: Vec<_> = all_files
        .par_iter()
        .filter(|file_path| {
            ctx.threshold_checker
                .should_process(&ctx.project_paths().logical(file_path))
        }) // Filter by extension and content.exclude using stable logical paths
        .filter_map(|file_path| {
            // Early exit check for fail_fast mode
            if fail_fast && failure_detected.load(Ordering::Relaxed) {
                progress.inc();
                return None;
            }

            let logical_path = ctx.project_paths().logical(file_path);
            let result = process_file_for_check_with_logical_path(
                file_path,
                &logical_path,
                &ctx.registry,
                &ctx.threshold_checker,
                cache,
                ctx.file_reader.as_ref(),
            );
            progress.inc();

            // Check if this result is a failure for fail_fast
            if fail_fast && result.is_failure() {
                failure_detected.store(true, Ordering::Relaxed);
            }

            Some(result)
        })
        .collect();
    progress.finish();

    // Separate successful results from errors
    let (mut results, file_stats, file_errors) = partition_file_results(file_results);

    // Report file processing errors (IO failures, lock errors) as warnings
    // These are critical path errors that could cause "missing files" in reports
    if !cli.quiet {
        for error in &file_errors {
            crate::output::print_warning(&format!("failed to process file: {error}"));
        }
    }

    // 4. Merge allowlist/denylist violations collected during scan
    //
    // These violations are produced by the structure-aware scanner based on:
    // - global allow/deny settings in [structure]
    // - per-rule allow/deny/naming settings in [[structure.rules]]
    //
    // They must be reported even when no directory count limits are configured.
    if !skip_structure_checks
        && let Some(ref scan_result) = scan_result
        && !scan_result.allowlist_violations.is_empty()
    {
        let allowlist_results: Vec<_> = scan_result
            .allowlist_violations
            .iter()
            .map(structure_violation_to_check_result)
            .collect();
        results.extend(allowlist_results);
    }

    // 5. Run structure checks if enabled (using pre-collected dir inventory from unified scan)
    // Skip in pure incremental mode (--files) since no directory scan was performed
    if !skip_structure_checks
        && let Some(ref scan_result) = scan_result
        && let Some(ref structure_checker) = ctx.structure_checker
        && structure_checker.is_enabled()
    {
        // Use active directory entries collected during unified scan
        let violations = structure_checker.check(scan_result.active_dirs());
        let structure_results: Vec<_> = violations
            .iter()
            .map(structure_violation_to_check_result)
            .collect();
        results.extend(structure_results);

        // Check for missing sibling files (co-location enforcement)
        let sibling_violations = structure_checker.check_siblings(&scan_result.files);
        let sibling_results: Vec<_> = sibling_violations
            .iter()
            .map(structure_violation_to_check_result)
            .collect();
        results.extend(sibling_results);
    }

    if !skip_structure_checks && let Some(ref scan_result) = scan_result {
        print_ignored_dirs_notice(scan_result, config, args, cli);
    }

    // 6. Save cache if not disabled (errors are non-critical)
    if !args.no_sloc_cache
        && let Ok(cache_guard) = cache.lock()
    {
        let cache_path = state::cache_path(project_root);
        let _ = save_cache(&cache_path, &cache_guard);
    }

    // 7. Apply baseline comparison: mark failures as grandfathered if in baseline
    // Clone is required because `tighten_baseline()` needs `&mut Baseline` for auto-update mode,
    // while the original `baseline` in CheckOptions is a shared reference (`Option<&Baseline>`).
    let mut baseline_for_ratchet = baseline.cloned();
    if let Some(ref baseline) = baseline_for_ratchet {
        apply_baseline_comparison_with_project_paths(&mut results, baseline, ctx.project_paths());
    }

    // 7.0.1 Check baseline ratchet (violations should only decrease)
    let ratchet_failed = handle_baseline_ratchet(
        args,
        config,
        &results,
        &mut baseline_for_ratchet,
        project_root,
        ctx.project_paths(),
        cli.quiet,
    )?;

    // 7.0.2 Update baseline if --update-baseline is specified
    if let Some(mode) = args.update_baseline {
        let baseline_path = args
            .baseline
            .clone()
            .unwrap_or_else(|| state::baseline_path(project_root));
        update_baseline_from_results_with_project_paths(
            &results,
            mode,
            &baseline_path,
            baseline_for_ratchet.as_ref(),
            ctx.project_paths(),
        )?;
    }

    // 7.1 Generate split suggestions for failed files if --suggest is enabled
    if args.suggest {
        generate_split_suggestions_with_project_paths(
            &mut results,
            &ctx.registry,
            ctx.project_paths(),
        );
    }

    // 7.2 Build project statistics for report-json, HTML charts, or auto-snapshot
    let auto_snapshot_enabled = config.trend.auto_snapshot_on_check == Some(true);
    let needs_stats =
        args.report_json.is_some() || args.format == OutputFormat::Html || auto_snapshot_enabled;
    let project_stats = if needs_stats {
        Some(ProjectStatistics::new(file_stats).with_language_breakdown())
    } else {
        None
    };

    // 8. Write all outputs (stats JSON, main output, additional formats)
    let color_mode = color_choice_to_mode(cli.color);
    let output_params = OutputParams {
        results: &results,
        project_stats: project_stats.clone(),
        project_root,
        color_mode,
        // Resolved earlier by `apply_cli_overrides` (CLI flag > `[sarif] min_level` > default error).
        sarif_min_level: config.sarif.min_level,
    };
    write_check_outputs(args, cli, &output_params)?;

    // 10. Determine exit code (CLI flags take precedence over config)
    let warnings_as_errors =
        args.warnings_as_errors || args.strict || config.check.warnings_as_errors;
    let exit_code =
        determine_exit_code(&results, args.warn_only, warnings_as_errors, ratchet_failed);

    // 11. Auto-snapshot on successful check if enabled
    if exit_code == EXIT_SUCCESS
        && auto_snapshot_enabled
        && let Some(ref stats) = project_stats
    {
        perform_auto_snapshot(stats, config, project_root, cli.quiet, cli.verbose);
    }

    Ok(exit_code)
}

const EMPTY_DIRS_SUGGESTION: &str = "Pass `--check-empty-dirs` or set `ignore_empty_dirs = false` under `[structure]` to check empty directories";
const EMPTY_DIRS_NO_CONFIG_SUGGESTION: &str =
    "Pass `--check-empty-dirs` to check empty directories";

/// Which actionable opt-out hint to display when empty directories are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyDirsHintMode {
    /// Configuration files are in play; suggest both CLI and TOML options.
    CliOrConfig,
    /// Running with `--no-config`; only the CLI flag is actionable.
    CliOnly,
}

impl EmptyDirsHintMode {
    const fn suggestion(self) -> &'static str {
        match self {
            Self::CliOrConfig => EMPTY_DIRS_SUGGESTION,
            Self::CliOnly => EMPTY_DIRS_NO_CONFIG_SUGGESTION,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct IgnoredDirsNoticeInput {
    pub has_active_dirs: bool,
    pub ignored_empty: usize,
    pub excluded_only: usize,
    pub quiet: bool,
    pub verbose: u8,
    pub human_text: bool,
    pub hint_mode: EmptyDirsHintMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredDirsNotice {
    pub message: String,
    pub suggestion: Option<&'static str>,
}

const fn dir_noun(count: usize) -> &'static str {
    if count == 1 {
        "directory"
    } else {
        "directories"
    }
}

/// Decide whether to emit a stderr notice about ignored empty or excluded-only directories.
///
/// High-frequency runs on populated repositories stay silent unless `-v` is passed.
/// When zero active directories remain and at least one physically empty directory was ignored,
/// text output announces the skip even without `-v` so ad-hoc checks on empty (or mixed
/// empty/excluded-only) directory trees do not silently look like passing structure rules.
///
/// Unlike [`crate::commands::config_notice::select_config_notice`], the zero-active notice
/// intentionally does not require `stderr_is_terminal`: non-interactive CI text logs should
/// still surface that zero directory checks ran, while structured output formats (`--format
/// json`/SARIF/etc.) stay clean unless `-v` is explicitly requested.
#[must_use]
pub fn select_ignored_dirs_notice(
    checks_directories: bool,
    input: IgnoredDirsNoticeInput,
) -> Option<IgnoredDirsNotice> {
    if input.quiet || !checks_directories {
        return None;
    }

    let empty_suggestion = input.hint_mode.suggestion();

    if !input.has_active_dirs && input.ignored_empty > 0 && (input.human_text || input.verbose > 0)
    {
        let message = match (input.ignored_empty, input.excluded_only) {
            (1, 0) => {
                "The scanned directory is empty and was ignored; no structure checks were evaluated."
                    .to_string()
            }
            (empty, 0) => format!(
                "All {empty} scanned directories are empty and were ignored; no structure checks were evaluated."
            ),
            (empty, excluded) => format!(
                "Ignored {empty} empty {} and skipped {excluded} {} whose entries are all excluded; no structure checks were evaluated.",
                dir_noun(empty),
                dir_noun(excluded)
            ),
        };
        return Some(IgnoredDirsNotice {
            message,
            suggestion: Some(empty_suggestion),
        });
    }

    if input.verbose == 0 {
        return None;
    }

    match (input.ignored_empty, input.excluded_only) {
        (0, 0) => None,
        (empty, 0) => Some(IgnoredDirsNotice {
            message: format!("Ignored {empty} empty {}.", dir_noun(empty)),
            suggestion: Some(empty_suggestion),
        }),
        (0, excluded) => Some(IgnoredDirsNotice {
            message: format!(
                "Skipped {excluded} {} whose entries are all excluded.",
                dir_noun(excluded)
            ),
            suggestion: None,
        }),
        (empty, excluded) => Some(IgnoredDirsNotice {
            message: format!(
                "Ignored {empty} empty {} and skipped {excluded} {} whose entries are all excluded.",
                dir_noun(empty),
                dir_noun(excluded)
            ),
            suggestion: Some(empty_suggestion),
        }),
    }
}

/// Emit a stderr notice when empty or excluded-only directories were omitted during structure checks.
fn print_ignored_dirs_notice(
    scan_result: &ScanResult,
    config: &crate::config::Config,
    args: &CheckArgs,
    cli: &Cli,
) {
    let hint_mode = if cli.no_config {
        EmptyDirsHintMode::CliOnly
    } else {
        EmptyDirsHintMode::CliOrConfig
    };
    let notice = select_ignored_dirs_notice(
        config.structure.checks_directories(),
        IgnoredDirsNoticeInput {
            has_active_dirs: scan_result.has_active_dirs(),
            ignored_empty: scan_result.total_ignored_empty_dirs(),
            excluded_only: scan_result.total_excluded_only_dirs(),
            quiet: cli.quiet,
            verbose: cli.verbose,
            human_text: args.format == OutputFormat::Text,
            hint_mode,
        },
    );
    if let Some(notice) = notice {
        let color_mode = color_choice_to_mode(cli.color);
        ErrorOutput::new(color_mode).print_info_with_detail(
            &notice.message,
            None,
            notice.suggestion,
        );
    }
}
