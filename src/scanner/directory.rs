use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::structure_scan::StructureScanState;
use super::{DirectoryPruner, FileFilter, FileScanner, ScanResult, StructureScanConfig};
use crate::error::Result;
use crate::project::ProjectPaths;

pub struct DirectoryScanner<F: FileFilter> {
    filter: F,
    use_gitignore: bool,
}

impl<F: FileFilter> DirectoryScanner<F> {
    #[must_use]
    pub const fn new(filter: F) -> Self {
        Self {
            filter,
            use_gitignore: false,
        }
    }

    #[must_use]
    pub const fn with_gitignore(filter: F, use_gitignore: bool) -> Self {
        Self {
            filter,
            use_gitignore,
        }
    }

    fn scan_impl(&self, root: &Path) -> Vec<PathBuf> {
        if self.use_gitignore {
            self.scan_with_gitignore(root)
        } else {
            self.scan_without_gitignore(root)
        }
    }

    fn scan_without_gitignore(&self, root: &Path) -> Vec<PathBuf> {
        let directory_pruner = self.filter.directory_pruner();
        WalkDir::new(root)
            .into_iter()
            .filter_entry(move |entry| {
                !entry.file_type().is_dir() || !directory_pruner(entry.path())
            })
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_type().is_file() && self.filter.should_include(e.path()))
            .map(walkdir::DirEntry::into_path)
            .collect()
    }

    fn scan_with_gitignore(&self, root: &Path) -> Vec<PathBuf> {
        use ignore::WalkBuilder;

        let directory_pruner = self.filter.directory_pruner();
        WalkBuilder::new(root)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .require_git(false)
            .hidden(false)
            .parents(true)
            .filter_entry(move |entry| {
                !entry
                    .file_type()
                    .is_some_and(|file_type| file_type.is_dir())
                    || !directory_pruner(entry.path())
            })
            .build()
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_type().is_some_and(|ft| ft.is_file()))
            .filter(|e| self.filter.should_include(e.path()))
            .map(ignore::DirEntry::into_path)
            .collect()
    }

    fn scan_with_structure_impl(
        &self,
        root: &Path,
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult> {
        if self.use_gitignore {
            self.scan_with_structure_gitignore(root, structure_config)
        } else {
            self.scan_with_structure_walkdir(root, structure_config)
        }
    }

    fn structure_path_context(&self, root: &Path) -> (ProjectPaths, ProjectPaths, bool) {
        let configured = self.filter.project_paths();
        if configured.is_rooted() {
            (configured.clone(), configured.clone(), false)
        } else {
            // Library callers that do not provide a project context historically match paths in
            // the namespace passed to `scan_with_structure`. Preserve that namespace for structure
            // rules while adding a scan-root-relative namespace specifically for scanner excludes.
            (
                configured.clone(),
                ProjectPaths::rooted(root.to_path_buf()),
                true,
            )
        }
    }

    fn combined_directory_pruner(
        &self,
        structure_config: Option<&StructureScanConfig>,
        project_paths: &ProjectPaths,
        match_identity_path: bool,
    ) -> Result<DirectoryPruner> {
        let filter_pruner = self.filter.directory_pruner();
        let config_pruner = structure_config
            .map(|config| {
                config.scanner_exclude_directory_pruner(project_paths.clone(), match_identity_path)
            })
            .transpose()?;

        Ok(std::sync::Arc::new(move |path| {
            filter_pruner(path)
                || config_pruner
                    .as_ref()
                    .is_some_and(|config_pruner| config_pruner(path))
        }))
    }

    fn scan_with_structure_walkdir(
        &self,
        root: &Path,
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult> {
        let (project_paths, scanner_project_paths, match_identity_path) =
            self.structure_path_context(root);
        let directory_pruner = self.combined_directory_pruner(
            structure_config,
            &scanner_project_paths,
            match_identity_path,
        )?;
        let mut state = StructureScanState::new(
            structure_config,
            project_paths,
            scanner_project_paths,
            match_identity_path,
        );
        // Use filter_entry to skip excluded directories entirely (prunes subtree)
        let walker = WalkDir::new(root).into_iter().filter_entry(move |entry| {
            !entry.file_type().is_dir() || !directory_pruner(entry.path())
        });

        for entry in walker {
            let Ok(entry) = entry else {
                continue;
            };

            let path = entry.path();
            let depth = entry.depth();
            let file_type = entry.file_type();

            if file_type.is_file() {
                state.process_file(path, depth, &self.filter, path);
            } else if file_type.is_dir() {
                state.process_directory(path, depth);
            } else if file_type.is_symlink() {
                state.process_symlink(path);
            }
        }

        Ok(state.finalize())
    }

    fn scan_with_structure_gitignore(
        &self,
        root: &Path,
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult> {
        use ignore::WalkBuilder;

        let (project_paths, scanner_project_paths, match_identity_path) =
            self.structure_path_context(root);
        let directory_pruner = self.combined_directory_pruner(
            structure_config,
            &scanner_project_paths,
            match_identity_path,
        )?;
        let mut state = StructureScanState::new(
            structure_config,
            project_paths,
            scanner_project_paths,
            match_identity_path,
        );
        let walker = WalkBuilder::new(root)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .require_git(false)
            .hidden(false)
            .parents(true)
            .filter_entry(move |entry| {
                !entry
                    .file_type()
                    .is_some_and(|file_type| file_type.is_dir())
                    || !directory_pruner(entry.path())
            })
            .build();

        for entry in walker.filter_map(std::result::Result::ok) {
            let path = entry.path();
            let depth = entry.depth();
            let file_type = entry.file_type();

            let Some(ft) = file_type else {
                continue;
            };

            if ft.is_file() {
                state.process_file(path, depth, &self.filter, path);
            } else if ft.is_dir() {
                state.process_directory(path, depth);
            } else if ft.is_symlink() {
                state.process_symlink(path);
            }
        }

        Ok(state.finalize())
    }
}

impl<F: FileFilter + Send + Sync> FileScanner for DirectoryScanner<F> {
    fn project_paths(&self) -> &ProjectPaths {
        self.filter.project_paths()
    }

    fn scan(&self, root: &Path) -> Result<Vec<PathBuf>> {
        Ok(self.scan_impl(root))
    }

    fn scan_with_structure(
        &self,
        root: &Path,
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult> {
        self.scan_with_structure_impl(root, structure_config)
    }
}
