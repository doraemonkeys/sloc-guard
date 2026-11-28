//! Logical-path normalization and glob matching.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use globset::{Glob, GlobMatcher, GlobSet};

use crate::error::{Result, SlocGuardError};

/// Compiled matcher for a directory-scope pattern (structure `scope` fields).
///
/// Scope patterns select directories with plain glob semantics — `X` exact,
/// `X/*` direct children, `X/**` strict descendants — plus one addition: a
/// trailing separator selects the *subtree*, i.e. `X/` matches the directory
/// itself and every descendant. The subtree form exists because globset's
/// `X/**` excludes the base directory, which would otherwise force every
/// subtree rule to be written twice (`X` and `X/**`).
#[derive(Debug, Clone)]
pub enum ScopeMatcher {
    /// Scope without a trailing separator: plain glob semantics.
    Pattern(GlobMatcher),
    /// Trailing-separator scope (`X/`) with a non-root base: the base
    /// directories plus all their descendants — never the config root, even
    /// when the base glob (e.g. `*`) happens to match the empty path.
    Subtree {
        base: GlobMatcher,
        descendants: GlobMatcher,
    },
    /// Explicit root-subtree scope (`./`): the config root and everything below.
    RootSubtree,
}

impl ScopeMatcher {
    /// Compile a configuration-root-relative directory-scope pattern.
    ///
    /// # Errors
    /// Returns an invalid-pattern error containing the original user-authored scope.
    pub fn compile(scope: &str) -> Result<Self> {
        let trimmed = scope.trim_end_matches(['/', '\\']);
        if trimmed.len() == scope.len() {
            return Ok(Self::Pattern(
                compile_logical_path_glob(scope)?.compile_matcher(),
            ));
        }

        let base = normalize_pattern_for_matching(trimmed);
        // `.` (the config root) normalizes to an empty base; its subtree is everything.
        if base.is_empty() {
            return Ok(Self::RootSubtree);
        }
        let descendants = format!("{base}/**");
        let compile = |pattern: &str| {
            Glob::new(pattern).map_err(|source| SlocGuardError::InvalidPattern {
                pattern: scope.to_string(),
                source,
            })
        };
        Ok(Self::Subtree {
            base: compile(&base)?.compile_matcher(),
            descendants: compile(&descendants)?.compile_matcher(),
        })
    }

    /// Whether a normalized logical directory path falls inside this scope.
    pub fn is_match(&self, logical_path: impl AsRef<Path>) -> bool {
        let path = logical_path.as_ref();
        match self {
            Self::Pattern(matcher) => matcher.is_match(path),
            Self::Subtree { base, descendants } => {
                // The config root (empty logical path) belongs only to the
                // explicit `./` scope; a non-root base must not capture it via
                // glob empty-string quirks.
                !path.as_os_str().is_empty() && (base.is_match(path) || descendants.is_match(path))
            }
            Self::RootSubtree => true,
        }
    }
}

/// Strip trailing path separators from a candidate path while preserving filesystem roots
/// (`/` and Windows drive roots such as `C:/`).
fn strip_trailing_non_root_separators(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.len() == path.len() {
        return path;
    }

    if trimmed.is_empty() {
        // Pure separator path (`/` or `\`, possibly repeated): preserve one root separator.
        return &path[..1];
    }

    let bytes = trimmed.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        // Windows drive root (`C:/`, `C:\`, `C:///`): keep one separator so it does not
        // degrade into a drive-relative path (`C:`).
        return &path[..3];
    }

    trimmed
}

/// Shared leading-dot and separator normalization used by both candidate paths and path globs.
fn normalize_logical_prefix_and_separators(raw: &str) -> String {
    // Strip all redundant leading `./` / `.\` prefixes and any immediately following repeated
    // separators (e.g. `.//src`, `././src`) without touching `../` or dotfiles like `.github`.
    // Stopping after one `strip_prefix("./")` would leave `/src` for `.//src`, turning a relative
    // path into a Unix root path.
    let mut stripped = raw;
    while let Some(after_dot) = stripped.strip_prefix('.')
        && after_dot.starts_with(['/', '\\'])
    {
        stripped = after_dot.trim_start_matches(['/', '\\']);
    }

    if stripped.is_empty() || stripped == "." {
        return String::new();
    }

    if stripped.contains('\\') {
        stripped.replace('\\', "/")
    } else {
        stripped.to_string()
    }
}

/// Normalize a candidate logical path for consistent `globset` matching.
///
/// Non-root trailing separators are stripped so paths such as `src/` match exact scopes
/// (`src`) instead of missing them or falsely triggering descendant globs (`src/*`, `src/**`).
/// Redundant leading `./` (or `.\`) prefixes and immediately following separators are removed,
/// separators are converted to `/`, and a bare `.` becomes an empty path representing the
/// configuration root.
#[must_use]
pub fn normalize_for_matching(path: &Path) -> PathBuf {
    let path_str = path.to_string_lossy();
    let trimmed = strip_trailing_non_root_separators(&path_str);
    PathBuf::from(normalize_logical_prefix_and_separators(trimmed))
}

/// Normalize a configuration glob into the same namespace as logical path candidates.
///
/// Removes redundant leading `./` (or `.\`) prefixes and immediately following separators and
/// normalizes path separators while preserving parent components such as `../` and trailing
/// separators (which carry pattern semantics such as subtree scopes and directory-only rules).
/// Basename-only patterns should not use this helper.
#[must_use]
pub fn normalize_pattern_for_matching(pattern: &str) -> String {
    normalize_logical_prefix_and_separators(pattern)
}

/// Compile a configuration-root-relative path glob with shared logical-path normalization.
///
/// # Errors
/// Returns an invalid-pattern error containing the original user-authored pattern.
pub fn compile_logical_path_glob(pattern: &str) -> Result<Glob> {
    Glob::new(&normalize_pattern_for_matching(pattern)).map_err(|source| {
        SlocGuardError::InvalidPattern {
            pattern: pattern.to_string(),
            source,
        }
    })
}

/// Whether a pattern explicitly addresses a path rather than an unqualified basename.
#[must_use]
fn pattern_is_path_qualified(pattern: &str) -> bool {
    let pattern = pattern
        .strip_suffix('/')
        .or_else(|| pattern.strip_suffix('\\'))
        .unwrap_or(pattern);
    pattern.starts_with("./")
        || pattern.starts_with(r".\")
        || pattern.contains('/')
        || pattern.contains('\\')
}

/// Return matching pattern indices for a logical path while preserving basename semantics.
///
/// Every pattern is tested against the full normalized logical path. Patterns without an explicit
/// path component are additionally tested against the basename, preserving legacy patterns such as
/// `temp_*`. Explicit patterns such as `./root.rs` never gain basename semantics after their leading
/// dot is normalized away.
#[must_use]
pub fn matching_logical_path_globs(
    matcher: &GlobSet,
    original_patterns: &[String],
    path: &Path,
) -> Vec<usize> {
    let normalized = normalize_for_matching(path);
    matching_normalized_path_globs(
        matcher,
        original_patterns,
        &normalized,
        normalized.file_name(),
    )
}

/// Like [`matching_logical_path_globs`], but uses an explicit directory/file `basename` for
/// unqualified patterns.
///
/// Needed when a child's logical path folded into `.` or `..` (e.g. `../configs` → `.`) so
/// `normalized.file_name()` is `None`, yet unqualified patterns like `"configs"` must still match
/// the child's actual name while path-qualified patterns match only the logical path.
#[must_use]
pub fn matching_logical_path_globs_with_basename(
    matcher: &GlobSet,
    original_patterns: &[String],
    path: &Path,
    basename: &OsStr,
) -> Vec<usize> {
    let normalized = normalize_for_matching(path);
    matching_normalized_path_globs(matcher, original_patterns, &normalized, Some(basename))
}

fn matching_normalized_path_globs(
    matcher: &GlobSet,
    original_patterns: &[String],
    normalized: &Path,
    basename: Option<&OsStr>,
) -> Vec<usize> {
    // Missing metadata can occur when older library callers manually populate a public GlobSet.
    // Treat such entries as legacy unqualified patterns instead of silently disabling them.
    let mut match_flags = vec![false; matcher.len()];

    for index in matcher.matches(normalized) {
        if let Some(value) = match_flags.get_mut(index) {
            *value = true;
        }
    }

    if let Some(file_name) = basename {
        for index in matcher.matches(file_name) {
            if !original_patterns
                .get(index)
                .is_some_and(|pattern| pattern_is_path_qualified(pattern))
                && let Some(value) = match_flags.get_mut(index)
            {
                *value = true;
            }
        }
    }

    match_flags
        .into_iter()
        .enumerate()
        .filter_map(|(index, matches)| matches.then_some(index))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_path_globs_share_candidate_normalization() {
        assert_eq!(normalize_pattern_for_matching("."), "");
        assert_eq!(normalize_pattern_for_matching("./src/**"), "src/**");
        assert_eq!(normalize_pattern_for_matching(r".\src\**"), "src/**");
        assert_eq!(
            normalize_pattern_for_matching("../shared/**"),
            "../shared/**"
        );

        let root = compile_logical_path_glob(".").unwrap().compile_matcher();
        assert!(root.is_match(normalize_for_matching(Path::new("."))));
        assert!(!root.is_match(normalize_for_matching(Path::new("src"))));

        let src = compile_logical_path_glob("./src/**")
            .unwrap()
            .compile_matcher();
        assert!(src.is_match(normalize_for_matching(Path::new("./src/lib"))));
    }

    #[test]
    fn normalize_for_matching_strips_non_root_trailing_separators() {
        assert_eq!(
            normalize_for_matching(Path::new("src/")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new("src///")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r"src\")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new("./src/lib/")),
            PathBuf::from("src/lib")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r".\src\lib\")),
            PathBuf::from("src/lib")
        );
        assert_eq!(
            normalize_for_matching(Path::new("../")),
            PathBuf::from("..")
        );
        assert_eq!(
            normalize_for_matching(Path::new("../src/")),
            PathBuf::from("../src")
        );
        assert_eq!(normalize_for_matching(Path::new(".//")), PathBuf::new());
        assert_eq!(normalize_for_matching(Path::new("./.")), PathBuf::new());
        assert_eq!(normalize_for_matching(Path::new("././")), PathBuf::new());
        assert_eq!(normalize_for_matching(Path::new("././.")), PathBuf::new());
    }

    #[test]
    fn normalize_for_matching_strips_repeated_leading_dot_and_separators() {
        assert_eq!(
            normalize_for_matching(Path::new(".//src")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new(".///src/lib/")),
            PathBuf::from("src/lib")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r".\\src")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r"./\src\lib/")),
            PathBuf::from("src/lib")
        );
        assert_eq!(
            normalize_for_matching(Path::new("././src")),
            PathBuf::from("src")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r".\.\src\lib")),
            PathBuf::from("src/lib")
        );
        assert_eq!(
            normalize_for_matching(Path::new(".//..")),
            PathBuf::from("..")
        );
        assert_eq!(
            normalize_for_matching(Path::new("../src")),
            PathBuf::from("../src")
        );
        assert_eq!(
            normalize_for_matching(Path::new(".github")),
            PathBuf::from(".github")
        );
        assert_eq!(
            normalize_for_matching(Path::new(".//.github")),
            PathBuf::from(".github")
        );
        assert_eq!(
            normalize_for_matching(Path::new("././.github/")),
            PathBuf::from(".github")
        );
    }

    #[test]
    fn normalize_for_matching_preserves_filesystem_roots() {
        assert_eq!(normalize_for_matching(Path::new("/")), PathBuf::from("/"));
        assert_eq!(normalize_for_matching(Path::new("///")), PathBuf::from("/"));
        assert_eq!(normalize_for_matching(Path::new(r"\")), PathBuf::from("/"));
        assert_eq!(
            normalize_for_matching(Path::new("C:/")),
            PathBuf::from("C:/")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r"C:\")),
            PathBuf::from("C:/")
        );
        assert_eq!(
            normalize_for_matching(Path::new("C:///")),
            PathBuf::from("C:/")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r"C:\\")),
            PathBuf::from("C:/")
        );
        assert_eq!(normalize_for_matching(Path::new("C:")), PathBuf::from("C:"));
        assert_eq!(
            normalize_for_matching(Path::new("C:/repo/")),
            PathBuf::from("C:/repo")
        );
        assert_eq!(
            normalize_for_matching(Path::new(r"\\server\share\")),
            PathBuf::from("//server/share")
        );
    }

    #[test]
    fn normalize_pattern_for_matching_preserves_trailing_separators() {
        assert_eq!(normalize_pattern_for_matching("src/"), "src/");
        assert_eq!(normalize_pattern_for_matching(r"src\"), "src/");
        assert_eq!(normalize_pattern_for_matching("./src/"), "src/");
        assert_eq!(normalize_pattern_for_matching(".//src/"), "src/");
        assert_eq!(normalize_pattern_for_matching("././src/"), "src/");
        assert_eq!(normalize_pattern_for_matching(".//src/**"), "src/**");
        assert_eq!(normalize_pattern_for_matching("././src/**"), "src/**");
        assert_eq!(normalize_pattern_for_matching("../src/"), "../src/");
        assert_eq!(normalize_pattern_for_matching(".github/"), ".github/");
        assert_eq!(normalize_pattern_for_matching(".//.github/"), ".github/");
        assert_eq!(
            normalize_pattern_for_matching("**/node_modules/"),
            "**/node_modules/"
        );
        assert_eq!(normalize_pattern_for_matching("./"), "");
        assert_eq!(normalize_pattern_for_matching(r".\"), "");
        assert_eq!(normalize_pattern_for_matching(".//"), "");
        assert_eq!(normalize_pattern_for_matching("././"), "");
        assert_eq!(normalize_pattern_for_matching("././."), "");
    }

    #[test]
    fn trailing_slash_candidate_matches_exact_scope_without_triggering_descendants() {
        let candidate = normalize_for_matching(Path::new("src/"));

        assert!(ScopeMatcher::compile("src").unwrap().is_match(&candidate));
        assert!(ScopeMatcher::compile("src/").unwrap().is_match(&candidate));
        assert!(!ScopeMatcher::compile("src/*").unwrap().is_match(&candidate));
        assert!(
            !ScopeMatcher::compile("src/**")
                .unwrap()
                .is_match(&candidate)
        );
    }

    #[test]
    fn scope_without_trailing_separator_keeps_plain_glob_semantics() {
        let exact = ScopeMatcher::compile("web/src").unwrap();
        assert!(exact.is_match(Path::new("web/src")));
        assert!(!exact.is_match(Path::new("web/src/components")));

        let descendants = ScopeMatcher::compile("web/src/**").unwrap();
        assert!(!descendants.is_match(Path::new("web/src")));
        assert!(descendants.is_match(Path::new("web/src/components")));
    }

    #[test]
    fn trailing_separator_scope_matches_base_and_descendants() {
        for scope in ["web/src/", r"web\src\", "web/src//"] {
            let matcher = ScopeMatcher::compile(scope).unwrap();
            assert!(matcher.is_match(Path::new("web/src")), "base for {scope}");
            assert!(
                matcher.is_match(Path::new("web/src/components/button")),
                "descendant for {scope}"
            );
            assert!(
                !matcher.is_match(Path::new("web/src2")),
                "sibling prefix for {scope}"
            );
            assert!(!matcher.is_match(Path::new("web")), "parent for {scope}");
        }
    }

    #[test]
    fn trailing_separator_scope_supports_brace_alternation() {
        let matcher = ScopeMatcher::compile("web/{src,test}/").unwrap();
        assert!(matcher.is_match(Path::new("web/src")));
        assert!(matcher.is_match(Path::new("web/test")));
        assert!(matcher.is_match(Path::new("web/test/fixtures")));
        assert!(!matcher.is_match(Path::new("web/docs")));
    }

    #[test]
    fn config_root_subtree_scope_matches_everything() {
        let matcher = ScopeMatcher::compile("./").unwrap();
        assert!(matcher.is_match(normalize_for_matching(Path::new("."))));
        assert!(matcher.is_match(Path::new("src")));
        assert!(matcher.is_match(Path::new("src/nested/deep")));
    }

    #[test]
    fn star_subtree_scope_excludes_config_root() {
        // Globset's `*` matches the empty string, but the config root (empty
        // logical path) must stay reserved for the explicit `./` scope.
        let matcher = ScopeMatcher::compile("*/").unwrap();
        assert!(!matcher.is_match(normalize_for_matching(Path::new("."))));
        assert!(!matcher.is_match(Path::new("")));
        assert!(matcher.is_match(Path::new("top")));
        assert!(matcher.is_match(Path::new("top/nested")));
    }

    #[test]
    fn invalid_subtree_scope_error_reports_authored_pattern() {
        let error = ScopeMatcher::compile("web/{src/").unwrap_err();
        match error {
            SlocGuardError::InvalidPattern { pattern, .. } => assert_eq!(pattern, "web/{src/"),
            other => panic!("expected InvalidPattern, got {other:?}"),
        }
    }

    #[test]
    fn explicit_paths_do_not_gain_basename_semantics() {
        assert!(!pattern_is_path_qualified("node_modules/"));
        assert!(pattern_is_path_qualified("./node_modules/"));
        assert!(pattern_is_path_qualified("src/node_modules/"));

        let patterns = vec!["temp_*".to_string(), "./root.rs".to_string()];
        let mut builder = globset::GlobSetBuilder::new();
        for pattern in &patterns {
            builder.add(compile_logical_path_glob(pattern).unwrap());
        }
        let matcher = builder.build().unwrap();

        assert_eq!(
            matching_logical_path_globs(&matcher, &patterns, Path::new("nested/temp_cache")),
            vec![0]
        );
        assert_eq!(
            matching_logical_path_globs(&matcher, &[], Path::new("nested/temp_cache")),
            vec![0]
        );
        assert_eq!(
            matching_logical_path_globs(&matcher, &patterns, Path::new("root.rs")),
            vec![1]
        );
        assert!(
            matching_logical_path_globs(&matcher, &patterns, Path::new("nested/root.rs"))
                .is_empty()
        );

        let repeated_dot_patterns = vec![".//root.rs".to_string(), "././root.rs".to_string()];
        let mut repeated_builder = globset::GlobSetBuilder::new();
        for pattern in &repeated_dot_patterns {
            repeated_builder.add(compile_logical_path_glob(pattern).unwrap());
        }
        let repeated_matcher = repeated_builder.build().unwrap();
        assert_eq!(
            matching_logical_path_globs(
                &repeated_matcher,
                &repeated_dot_patterns,
                Path::new(".//root.rs")
            ),
            vec![0, 1]
        );
        assert!(
            matching_logical_path_globs(
                &repeated_matcher,
                &repeated_dot_patterns,
                Path::new("nested/root.rs")
            )
            .is_empty()
        );
    }
}
