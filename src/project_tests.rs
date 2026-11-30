use super::*;

#[test]
fn child_invocation_maps_to_config_root_relative_logical_path() {
    let paths = ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo/core"));

    assert_eq!(
        paths.logical(Path::new("./session/receive_test.go")),
        PathBuf::from("core/session/receive_test.go")
    );
    assert_eq!(
        paths.physical(Path::new("core/session/receive_test.go")),
        PathBuf::from("/repo/core/session/receive_test.go")
    );
}

#[test]
fn unix_paths_are_lexically_normalized() {
    let paths = ProjectPaths::rooted_with_cwd(
        PathBuf::from("/repo/project/./"),
        PathBuf::from("/repo/project/core/../core"),
    );

    assert_eq!(
        paths.logical(Path::new("./session/generated/../receive_test.go")),
        PathBuf::from("core/session/receive_test.go")
    );
    assert_eq!(paths.config_root(), Some(Path::new("/repo/project")));
    assert_eq!(
        paths.invocation_cwd(),
        Some(Path::new("/repo/project/core"))
    );
}

#[test]
fn windows_paths_are_normalized_independently_of_host_platform() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\repo"), PathBuf::from(r"C:\repo\core"));

    assert_eq!(
        paths.logical(Path::new(r".\session\receive_test.go")),
        PathBuf::from("core/session/receive_test.go")
    );
    assert_eq!(
        paths.physical(Path::new("core/session/receive_test.go")),
        PathBuf::from("C:/repo/core/session/receive_test.go")
    );
}

#[test]
fn config_root_itself_has_dot_logical_path_and_zero_depth() {
    let paths = ProjectPaths::rooted_with_cwd(
        PathBuf::from("/repo/project"),
        PathBuf::from("/repo/project/core"),
    );

    assert_eq!(
        paths.logical(Path::new("/repo/project")),
        PathBuf::from(".")
    );
    assert_eq!(paths.logical_depth(Path::new("/repo/project")), 0);
    assert_eq!(paths.logical_depth(Path::new("/repo/project/src/api")), 2);
    assert_eq!(
        paths.logical_with_depth(Path::new("/repo/project")),
        (PathBuf::from("."), 0)
    );
    assert_eq!(
        paths.logical_with_depth(Path::new("/repo/project/src/api")),
        (PathBuf::from("src/api"), 2)
    );
}

#[test]
fn path_outside_root_uses_parent_components_and_round_trips() {
    let paths = ProjectPaths::rooted_with_cwd(
        PathBuf::from("/repo/project"),
        PathBuf::from("/repo/project/core"),
    );
    let physical = Path::new("/repo/shared/types.rs");
    let logical = paths.logical(physical);

    assert_eq!(logical, PathBuf::from("../shared/types.rs"));
    assert_eq!(paths.physical(&logical), physical);
    assert_eq!(paths.logical_depth(physical), 3);
}

#[test]
fn windows_path_on_another_drive_stays_absolute() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\repo"), PathBuf::from(r"C:\repo\core"));
    let physical = Path::new(r"D:\shared\types.rs");
    let logical = paths.logical(physical);

    assert_eq!(logical, PathBuf::from("D:/shared/types.rs"));
    assert_eq!(
        paths.physical(&logical),
        PathBuf::from("D:/shared/types.rs")
    );
}

#[test]
fn windows_anchor_and_components_are_ascii_case_insensitive() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\Repo"), PathBuf::from(r"c:\repo\Core"));

    assert_eq!(
        paths.logical(Path::new(r"C:\REPO\core\src\lib.rs")),
        PathBuf::from("core/src/lib.rs")
    );
}

#[test]
fn windows_root_relative_path_uses_invocation_drive() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\repo"), PathBuf::from(r"C:\repo\core"));

    assert_eq!(
        paths.logical(Path::new(r"\repo\src\lib.rs")),
        PathBuf::from("src/lib.rs")
    );
}

#[test]
fn windows_drive_relative_path_uses_matching_drive_cwd() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\repo"), PathBuf::from(r"C:\repo\core"));

    assert_eq!(
        paths.logical(Path::new(r"C:session\receive_test.go")),
        PathBuf::from("core/session/receive_test.go")
    );
}

#[test]
fn unc_paths_round_trip() {
    let paths = ProjectPaths::rooted_with_cwd(
        PathBuf::from(r"\\server\share\repo"),
        PathBuf::from(r"\\server\share\repo\core"),
    );
    let logical = paths.logical(Path::new(r".\src\lib.rs"));

    assert_eq!(logical, PathBuf::from("core/src/lib.rs"));
    assert_eq!(
        paths.physical(&logical),
        PathBuf::from("//server/share/repo/core/src/lib.rs")
    );
}

#[test]
fn relative_config_root_is_resolved_from_invocation_cwd() {
    let paths =
        ProjectPaths::rooted_with_cwd(PathBuf::from(".."), PathBuf::from("/repo/project/core"));

    assert_eq!(paths.config_root(), Some(Path::new("/repo/project")));
    assert_eq!(
        paths.logical(Path::new("./session/file.rs")),
        PathBuf::from("core/session/file.rs")
    );
}

#[test]
fn unrooted_and_default_are_identity_contexts() {
    let input = Path::new(r".\src\generated\..\lib.rs");
    for paths in [ProjectPaths::unrooted(), ProjectPaths::default()] {
        assert!(!paths.is_rooted());
        assert_eq!(paths.config_root(), None);
        assert_eq!(paths.invocation_cwd(), None);
        assert_eq!(paths.logical(input), input);
        assert_eq!(paths.physical(input), input);
        assert_eq!(paths.logical_depth(input), 2);
        assert_eq!(paths.logical_with_depth(input), (input.to_path_buf(), 2));
    }
}

#[test]
fn rooted_paths_preserve_drive_and_root_semantics_with_trailing_separators() {
    let unix = ProjectPaths::rooted_with_cwd(PathBuf::from("/"), PathBuf::from("/"));
    assert_eq!(unix.logical(Path::new("/")), PathBuf::from("."));
    assert_eq!(unix.logical(Path::new(".//")), PathBuf::from("."));
    assert_eq!(unix.logical(Path::new("src/")), PathBuf::from("src"));

    let win = ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\"), PathBuf::from(r"C:\sub"));
    assert_eq!(win.logical(Path::new(r"C:\")), PathBuf::from("."));
    assert_eq!(win.logical(Path::new(r"C:\sub\")), PathBuf::from("sub"));
    assert_eq!(
        win.logical(Path::new(r"C:file.rs")),
        PathBuf::from("sub/file.rs")
    );
}

#[test]
fn redundant_leading_dot_and_separators_stay_relative_in_lexical_paths() {
    let unix = ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo"));
    assert_eq!(unix.logical(Path::new(".//src")), PathBuf::from("src"));
    assert_eq!(unix.logical(Path::new("././src")), PathBuf::from("src"));
    assert_eq!(
        unix.logical(Path::new(".///server/share")),
        PathBuf::from("server/share")
    );
    assert_eq!(unix.logical(Path::new("./C:/foo")), PathBuf::from("C:/foo"));
    assert_eq!(
        unix.physical(Path::new(".//src")),
        PathBuf::from("/repo/src")
    );
    assert_eq!(unix.logical_depth(Path::new(".//src/lib.rs")), 2);

    let unix_sub =
        ProjectPaths::rooted_with_cwd(PathBuf::from("/repo"), PathBuf::from("/repo/core"));
    assert_eq!(
        unix_sub.logical(Path::new(".//src")),
        PathBuf::from("core/src")
    );
    assert_eq!(
        unix_sub.logical(Path::new("./C:/foo")),
        PathBuf::from("core/C:/foo")
    );

    let win = ProjectPaths::rooted_with_cwd(PathBuf::from(r"C:\repo"), PathBuf::from(r"C:\repo"));
    assert_eq!(win.logical(Path::new(r".\\src")), PathBuf::from("src"));
    assert_eq!(win.logical(Path::new(".//src")), PathBuf::from("src"));
    assert_eq!(win.logical(Path::new(r".\.\src")), PathBuf::from("src"));
    assert_eq!(
        win.physical(Path::new(r".\\src")),
        PathBuf::from("C:/repo/src")
    );
}
