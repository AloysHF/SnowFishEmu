use std::io::Write;
use std::path::{Path, PathBuf};

use snowfishemu_core::archive_loader::load_zip_game;
use snowfishemu_core::res::sibling_res_candidates;
use snowfishemu_core::SnowFishMachine;

const BUDGET: u64 = 200_000_000;

/// Writes a ZIP with the given `(name, bytes)` entries in order, DEFLATE 9
/// like `scripts/package-games.py` produces.
fn write_package_zip(path: &Path, entries: &[(String, Vec<u8>)]) {
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(false);
    for (name, data) in entries {
        zip.start_file(name.to_string(), options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

/// The browser hands the core archive entries in archive order, so a
/// user-made package may list the resource container first. The loader must
/// still boot the application, and the machine must find its companion
/// container in the extracted tree.
#[test]
#[ignore = "requires the QVGA Super Girl Dream Factory title directory (set SF_CJNS_DIR)"]
fn a_resource_first_zip_boots_the_application_and_serves_its_container() {
    let title_dir = PathBuf::from(std::env::var_os("SF_CJNS_DIR").expect("set SF_CJNS_DIR"));
    let apps: Vec<PathBuf> = std::fs::read_dir(&title_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
        })
        .collect();
    assert_eq!(
        apps.len(),
        2,
        "the title ships one application and one container"
    );
    let main = apps
        .iter()
        .find(|path| {
            !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(snowfishemu_core::res::is_resource_container_name)
        })
        .expect("one non-resource application")
        .clone();
    let container = apps
        .iter()
        .find(|path| path.file_name().unwrap() != main.file_name().unwrap())
        .unwrap()
        .clone();

    let work = tempfile::tempdir().unwrap();
    let zip_path = work.path().join("user-made.zip");
    // Resource container first: exactly what EmulatorJS would hand the core
    // without the entry-point correction.
    write_package_zip(
        &zip_path,
        &[
            (
                main.parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
                    + "/"
                    + container.file_name().unwrap().to_str().unwrap(),
                std::fs::read(&container).unwrap(),
            ),
            (
                main.parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
                    + "/"
                    + main.file_name().unwrap().to_str().unwrap(),
                std::fs::read(&main).unwrap(),
            ),
        ],
    );

    let (archive_dir, entry) = load_zip_game(&zip_path).unwrap();
    assert_eq!(
        entry.file_name().unwrap(),
        main.file_name().unwrap(),
        "the loader must boot the application, not the resource container"
    );

    // The extracted tree keeps the package and its container together, so
    // the sibling discovery serves the container and the title renders.
    let extracted_dir = entry.parent().unwrap().to_path_buf();
    let names: Vec<String> = std::fs::read_dir(&extracted_dir)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    let resources: Vec<Vec<u8>> = sibling_res_candidates(
        entry.file_stem().and_then(|stem| stem.to_str()),
        entry.file_name().unwrap().to_str().unwrap(),
        names,
    )
    .into_iter()
    .map(|name| std::fs::read(extracted_dir.join(name)).unwrap())
    .collect();
    assert_eq!(resources.len(), 1, "the companion container is served");

    let mut game = SnowFishMachine::load(std::fs::read(&entry).unwrap(), &resources).unwrap();
    game.boot(BUDGET).unwrap();
    let from_zip = run_title_frames(&mut game);

    // The same package loaded the bare way, with the containers served out
    // of the extracted tree, must produce the identical frames.
    let mut bare_with_resources =
        SnowFishMachine::load(std::fs::read(&main).unwrap(), &resources).unwrap();
    bare_with_resources.boot(BUDGET).unwrap();
    let bare_frames = run_title_frames(&mut bare_with_resources);
    assert_eq!(
        from_zip, bare_frames,
        "the ZIP package must boot exactly like the bare package beside its container"
    );

    // And it must not park on the resource-download notice the way a
    // package without its container does.
    let mut bare_without_resources =
        SnowFishMachine::load(std::fs::read(&main).unwrap(), &[]).unwrap();
    bare_without_resources.boot(BUDGET).unwrap();
    let stranded_frames = run_title_frames(&mut bare_without_resources);
    assert_ne!(
        from_zip, stranded_frames,
        "the served container must let the game past the download notice"
    );

    drop(archive_dir);
}

/// Boots-independent frame capture: 200 guest frames after the boot state.
fn run_title_frames(game: &mut SnowFishMachine) -> Vec<u32> {
    for _ in 0..200 {
        game.run_frame(BUDGET).unwrap();
    }
    game.frame_pixels()
}
