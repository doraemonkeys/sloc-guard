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
        matching_logical_path_globs(&matcher, &patterns, Path::new("nested/root.rs")).is_empty()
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
