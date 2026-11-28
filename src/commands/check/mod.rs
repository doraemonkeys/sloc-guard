mod check_args;
mod check_baseline_ops;
mod check_exit;
mod check_git_diff;
mod check_output;
mod check_processing;
mod check_scan;
mod check_snapshot;
mod runner;

pub use runner::run_check;

// Re-export internal items for tests
#[cfg(test)]
pub(crate) use check_args::{apply_cli_overrides, validate_and_resolve_paths};
#[cfg(test)]
pub(crate) use check_baseline_ops::{
    apply_baseline_comparison, check_baseline_ratchet, is_structure_violation, load_baseline,
    parse_structure_violation,
};
#[cfg(test)]
pub(crate) use check_git_diff::{DiffRange, parse_diff_range};
#[cfg(test)]
pub(crate) use check_output::{RenderOptions, format_output, structure_violation_to_check_result};
#[cfg(test)]
pub(crate) use check_processing::{
    CheckFileResult, compute_effective_stats, process_file_for_check,
    process_file_for_check_with_logical_path,
};
#[cfg(test)]
pub(crate) use check_scan::scan_or_filter_files;
#[cfg(test)]
pub(crate) use runner::{
    CheckOptions, EmptyDirsHintMode, IgnoredDirsNoticeInput, run_check_impl,
    run_check_with_context, select_ignored_dirs_notice,
};

#[cfg(test)]
mod check_baseline_tests;
#[cfg(test)]
mod check_context_structure_tests;
#[cfg(test)]
mod check_git_diff_tests;
#[cfg(test)]
mod check_output_tests;
#[cfg(test)]
mod check_processing_tests;
#[cfg(test)]
mod check_run_auto_snapshot_tests;
#[cfg(test)]
mod check_run_exit_code_tests;
#[cfg(test)]
mod check_run_filter_tests;
#[cfg(test)]
mod check_run_output_format_tests;
#[cfg(test)]
mod check_run_quiet_mode_tests;
#[cfg(test)]
mod check_run_sidecar_output_tests;
#[cfg(test)]
mod check_run_strict_warn_tests;
#[cfg(test)]
mod check_tests;
