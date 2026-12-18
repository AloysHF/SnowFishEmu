//! ZIP game-package loader shared by every frontend.
//!
//! A per-title ZIP keeps the guest's directory layout: the `.app` application
//! and its companion resource containers sit in the same directory, exactly
//! as they would beside a bare package on disk. The machine itself is built
//! from bytes, so this module is content-loading infrastructure only — it
//! extracts an archive and resolves which inner `.app` boots; the emulation
//! never touches the host filesystem.
//!
//! Entry-point resolution is deterministic and refuses to guess: a lone
//! `.app` boots, and otherwise the resource containers (names matching
//! [`crate::res::is_resource_container_name`], the rule the sibling-resource
//! scan uses) are excluded — exactly one remaining application boots, any
//! other shape is refused. In the browser EmulatorJS extracts the archive
//! itself and hands the core the first entry matching `core.json`'s
//! extension list — not the archive — so [`prefer_main_app`] re-decides from
//! the handed file's directory when a resource container came first,
//! matching what [`load_zip_game`] boots for the same archive on desktop.

use std::fs;
use std::path::{Path, PathBuf};

use crate::res::is_resource_container_name;

/// Re-exported so frontends can keep the handle alive without adding their
/// own `tempfile` dependency.
pub use crate::temp::TempDir;

/// Failed to turn a ZIP game package into a bootable application.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("cannot open {path}: {source}")]
    Open {
        path: String,
        source: std::io::Error,
    },
    #[error("cannot read ZIP archive {path}: {source}")]
    Read {
        path: String,
        source: zip::result::ZipError,
    },
    #[error("cannot create the ZIP extraction directory: {source}")]
    TempDir { source: std::io::Error },
    /// Zip-API and filesystem failures are unified here: the entry name is
    /// the useful context for both.
    #[error("cannot extract {entry}: {source}")]
    Extract {
        entry: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error(
        "no unambiguous bootable application in the archive: expected one .app, \
         or exactly one non-resource .app beside its *Res*/*.pak containers"
    )]
    NoEntrypoint,
}

/// Extracts the archive to a temporary directory, preserving the entry
/// layout.
///
/// The `TempDir` handle is returned alongside the path so the caller can
/// keep it alive; the directory is removed when the handle drops.
fn extract_zip(zip_path: &Path) -> Result<(TempDir, PathBuf), ArchiveError> {
    let path = zip_path.display().to_string();
    let file = fs::File::open(zip_path).map_err(|source| ArchiveError::Open {
        path: path.clone(),
        source,
    })?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|source| ArchiveError::Read { path, source })?;

    let temp_dir = crate::temp::tempdir().map_err(|source| ArchiveError::TempDir { source })?;
    let extract_path = temp_dir.path().to_path_buf();

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|source| ArchiveError::Extract {
                entry: index.to_string(),
                source: Box::new(source),
            })?;
        let entry_name = entry
            .name()
            .map_err(|source| ArchiveError::Extract {
                entry: index.to_string(),
                source: Box::new(source),
            })?
            .into_owned();
        // `mangled_name` sanitizes absolute paths and `..` components, so a
        // crafted archive cannot write outside the extraction directory.
        let target =
            extract_path.join(
                entry
                    .mangled_name()
                    .map_err(|source| ArchiveError::Extract {
                        entry: entry_name.clone(),
                        source: Box::new(source),
                    })?,
            );
        if entry_name.ends_with('/') {
            fs::create_dir_all(&target).map_err(|source| ArchiveError::Extract {
                entry: entry_name.clone(),
                source: Box::new(source),
            })?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| ArchiveError::Extract {
                entry: entry_name.clone(),
                source: Box::new(source),
            })?;
        }
        let mut outfile = fs::File::create(&target).map_err(|source| ArchiveError::Extract {
            entry: entry_name.clone(),
            source: Box::new(source),
        })?;
        std::io::copy(&mut entry, &mut outfile).map_err(|source| ArchiveError::Extract {
            entry: entry_name,
            source: Box::new(source),
        })?;
    }
    Ok((temp_dir, extract_path))
}

/// Selects the entry point from the collected `.app` paths.
///
/// A single application boots; among several, the resource-named containers
/// are excluded and exactly one remaining application boots. Any other shape
/// is refused (`None`).
fn select_entry(applications: &[PathBuf]) -> Option<PathBuf> {
    match applications {
        [only] => Some(only.clone()),
        many if many.len() > 1 => {
            let mains: Vec<&PathBuf> = many
                .iter()
                .filter(|path| {
                    !path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(is_resource_container_name)
                })
                .collect();
            match mains.as_slice() {
                [main] => Some((*main).clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn collect_applications(dir: &Path, found: &mut Vec<PathBuf>, depth: usize) {
    if depth > 16 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_applications(&path, found, depth + 1);
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            found.push(path);
        }
    }
}

/// Finds the archive entry point in an extracted package.
///
/// This is the `.app` the same archive boots on desktop: a lone application,
/// or the single non-resource application beside its `*Res*`/`*.pak`
/// containers. Returns `None` and logs the candidates when the shape is
/// ambiguous.
pub fn find_package_entrypoint(dir: &Path) -> Option<PathBuf> {
    let mut applications = Vec::new();
    collect_applications(dir, &mut applications, 0);
    applications.sort();
    let entry = select_entry(&applications);
    if entry.is_none() {
        let names: Vec<String> = applications
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        log::warn!(
            "refusing to guess the ZIP entry point; applications found: {}",
            names.join(", ")
        );
    }
    entry
}

/// Processes a ZIP game package: extracts it and resolves the entry point.
///
/// Returns the `TempDir` handle — keep it alive for the session, the machine
/// reads the application and its sibling containers out of the extracted
/// tree — and the path of the entry-point `.app`. The temporary directory is
/// removed when the handle drops without a bootable application.
pub fn load_zip_game(zip_path: &Path) -> Result<(TempDir, PathBuf), ArchiveError> {
    log::info!("extracting ZIP game package: {}", zip_path.display());
    let (temp_dir, extract_path) = extract_zip(zip_path)?;
    match find_package_entrypoint(&extract_path) {
        Some(entry) => {
            log::info!("ZIP entry point: {}", entry.display());
            Ok((temp_dir, entry))
        }
        None => Err(ArchiveError::NoEntrypoint),
    }
}

/// Resolves launch content for the desktop frontends.
///
/// A ZIP package is extracted and its entry point returned; any other path
/// passes through unchanged. The returned `TempDir` — present only for
/// packages — must stay alive while the content is in use: the application
/// and its sibling resource containers are read out of the extracted tree.
pub fn resolve_content(path: &Path) -> Result<(Option<TempDir>, PathBuf), ArchiveError> {
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
    {
        let (archive_dir, entry) = load_zip_game(path)?;
        Ok((Some(archive_dir), entry))
    } else {
        Ok((None, path.to_path_buf()))
    }
}

/// Re-decides the content to boot when a frontend hands the core one
/// extracted archive entry instead of the archive.
///
/// EmulatorJS extracts a selected archive itself and hands the core the
/// first entry matching `core.json`'s extension list, in archive order. Our
/// per-title packages keep the application first, but a user-made archive
/// may list the resource container first; when the handed file is a resource
/// container and exactly one non-resource `.app` sits beside it, that
/// application boots instead — the same entry [`load_zip_game`] picks for
/// the archive on desktop. Any other shape keeps the requested path.
pub fn prefer_main_app(requested: PathBuf) -> PathBuf {
    let Some(name) = requested.file_name().and_then(|name| name.to_str()) else {
        return requested;
    };
    if !is_resource_container_name(name) {
        return requested;
    }
    let Some(dir) = requested.parent() else {
        return requested;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return requested;
    };
    let mains: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|sibling| sibling.to_str())
                    .is_some_and(|sibling| {
                        !is_resource_container_name(sibling)
                            && path
                                .extension()
                                .and_then(|ext| ext.to_str())
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
                    })
        })
        .collect();
    match mains.as_slice() {
        [main] => {
            log::info!(
                "content is a resource container; booting {} instead",
                main.display()
            );
            main.clone()
        }
        [] => requested,
        _ => {
            log::warn!(
                "several non-resource applications beside the handed content; keeping {}",
                requested.display()
            );
            requested
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Writes a ZIP with the given `(name, bytes)` entries in order.
    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn app_paths(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| dir.join(name)).collect()
    }

    #[test]
    fn a_lone_application_boots() {
        let dir = Path::new("/game");
        let apps = app_paths(dir, &["game.app"]);
        assert_eq!(select_entry(&apps), Some(dir.join("game.app")));
    }

    #[test]
    fn the_non_resource_application_boots_regardless_of_order() {
        let dir = Path::new("/game");
        let apps = app_paths(
            dir,
            &["cjnsRes_QVGA_SNOWFISH.app", "cjns_QVGA_SNOWFISHV2.app"],
        );
        assert_eq!(
            select_entry(&apps),
            Some(dir.join("cjns_QVGA_SNOWFISHV2.app"))
        );
    }

    #[test]
    fn resource_containers_are_excluded_until_one_main_remains() {
        let dir = Path::new("/game");
        let apps = app_paths(
            dir,
            &[
                "Mengde_iRes1_QVGA_SNOWFISH.app",
                "Mengde_iRes2_QVGA_SNOWFISH.app",
                "Mengde_i_QVGA_SNOWFISHV2.app",
            ],
        );
        assert_eq!(
            select_entry(&apps),
            Some(dir.join("Mengde_i_QVGA_SNOWFISHV2.app"))
        );
    }

    #[test]
    fn resource_only_archives_are_refused() {
        let dir = Path::new("/game");
        let apps = app_paths(dir, &["aRes_QVGA_SNOWFISH.app", "b.pak"]);
        assert_eq!(select_entry(&apps), None);
    }

    #[test]
    fn several_main_applications_are_refused() {
        let dir = Path::new("/game");
        let apps = app_paths(dir, &["first.app", "second.app"]);
        assert_eq!(select_entry(&apps), None);
    }

    #[test]
    fn the_resource_rule_matches_case_insensitively() {
        let dir = Path::new("/game");
        let apps = app_paths(dir, &["GAME.RES", "Main.APP"]);
        // "GAME.RES" names a container by the shared rule, so Main.APP boots.
        assert_eq!(select_entry(&apps), Some(dir.join("Main.APP")));
    }

    #[test]
    fn load_zip_game_boots_the_main_application_from_a_nested_layout() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("超级女生梦工场.zip");
        write_test_zip(
            &zip_path,
            &[
                ("超级女生梦工场/cjnsRes_QVGA_SNOWFISH.app", b"res bytes"),
                ("超级女生梦工场/cjns_QVGA_SNOWFISHV2.app", b"main bytes"),
            ],
        );

        let (archive_dir, entry) = load_zip_game(&zip_path).unwrap();
        assert_eq!(entry.file_name().unwrap(), "cjns_QVGA_SNOWFISHV2.app");
        assert_eq!(fs::read(&entry).unwrap(), b"main bytes");
        // The companion container is served out of the same extracted tree.
        let res = entry.parent().unwrap().join("cjnsRes_QVGA_SNOWFISH.app");
        assert_eq!(fs::read(&res).unwrap(), b"res bytes");
        drop(archive_dir);
        assert!(!entry.exists(), "the extraction directory is cleaned up");
    }

    #[test]
    fn load_zip_game_reports_ambiguous_archives() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("two-mains.zip");
        write_test_zip(&zip_path, &[("first.app", b"a"), ("second.app", b"b")]);
        assert!(matches!(
            load_zip_game(&zip_path),
            Err(ArchiveError::NoEntrypoint)
        ));
    }

    #[test]
    fn load_zip_game_rejects_non_zip_files() {
        let dir = tempfile::tempdir().unwrap();
        let not_zip = dir.path().join("not.zip");
        fs::write(&not_zip, b"plain text").unwrap();
        assert!(matches!(
            load_zip_game(&not_zip),
            Err(ArchiveError::Read { .. })
        ));
    }

    #[test]
    fn prefer_main_app_switches_away_from_a_handed_resource_container() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("cjns_QVGA_SNOWFISHV2.app");
        let res = dir.path().join("cjnsRes_QVGA_SNOWFISH.app");
        fs::write(&main, b"main").unwrap();
        fs::write(&res, b"res").unwrap();

        assert_eq!(prefer_main_app(res.clone()), main);
    }

    #[test]
    fn prefer_main_app_keeps_a_handed_application() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("cjns_QVGA_SNOWFISHV2.app");
        let res = dir.path().join("cjnsRes_QVGA_SNOWFISH.app");
        fs::write(&main, b"main").unwrap();
        fs::write(&res, b"res").unwrap();

        assert_eq!(prefer_main_app(main.clone()), main);
    }

    #[test]
    fn prefer_main_app_keeps_the_request_without_a_main_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let res = dir.path().join("cjnsRes_QVGA_SNOWFISH.app");
        fs::write(&res, b"res").unwrap();

        assert_eq!(prefer_main_app(res.clone()), res);
    }

    #[test]
    fn prefer_main_app_keeps_the_request_when_the_main_is_ambiguous() {
        let dir = tempfile::tempdir().unwrap();
        let res = dir.path().join("cjnsRes_QVGA_SNOWFISH.app");
        fs::write(&res, b"res").unwrap();
        fs::write(dir.path().join("first.app"), b"a").unwrap();
        fs::write(dir.path().join("second.app"), b"b").unwrap();

        assert_eq!(prefer_main_app(res.clone()), res);
    }

    #[test]
    fn prefer_main_app_ignores_non_application_files() {
        let dir = tempfile::tempdir().unwrap();
        let res = dir.path().join("cjnsRes_QVGA_SNOWFISH.app");
        fs::write(&res, b"res").unwrap();
        fs::write(dir.path().join("notes.txt"), b"text").unwrap();
        fs::write(dir.path().join("resource.bin"), b"bin").unwrap();

        assert_eq!(prefer_main_app(res.clone()), res);
    }

    #[test]
    fn resolve_content_passes_a_bare_application_through() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("game.app");
        fs::write(&app, b"app").unwrap();

        let (archive_dir, content) = resolve_content(&app).unwrap();
        assert!(archive_dir.is_none());
        assert_eq!(content, app);
    }

    #[test]
    fn resolve_content_extracts_a_package_and_names_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("game.zip");
        write_test_zip(
            &zip_path,
            &[
                ("gameRes_QVGA_SNOWFISH.app", b"res"),
                ("game_QVGA_SNOWFISHV2.app", b"main"),
            ],
        );

        let (archive_dir, content) = resolve_content(&zip_path).unwrap();
        let archive_dir = archive_dir.expect("the package keeps its extraction directory");
        assert_eq!(content.file_name().unwrap(), "game_QVGA_SNOWFISHV2.app");
        assert!(content.is_file());
        drop(archive_dir);
        assert!(!content.exists(), "the extraction directory is cleaned up");
    }

    #[test]
    fn resolve_content_reports_a_broken_package() {
        let dir = tempfile::tempdir().unwrap();
        let not_zip = dir.path().join("broken.zip");
        fs::write(&not_zip, b"plain text").unwrap();

        assert!(matches!(
            resolve_content(&not_zip),
            Err(ArchiveError::Read { .. })
        ));
    }
}
