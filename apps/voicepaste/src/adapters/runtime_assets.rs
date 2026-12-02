//! Immutable worker/runtime packs. Shares provisioning ownership, transport,
//! integrity, publication and receipts with models; never changes loaded DLLs.
use super::{
    files,
    model_preparation::{Progress, check_cancel, prepare_artifact, verify},
    models::{fetch_artifact, verification::Receipt},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use voicepaste_core::{
    models::Artifact,
    runtime_assets::{Catalog, Pack},
    settings::Settings,
};

fn catalog() -> Result<Catalog, String> {
    let catalog: Option<Catalog> = serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/runtime-catalog.json"
    )))
    .map_err(|e| e.to_string())?;
    let catalog =
        catalog.ok_or("Inference catalog missing; build the application with cargo xtask build")?;
    catalog.validate()?;
    Ok(catalog)
}

fn identity(packs: &[&Pack]) -> String {
    let mut hash = Sha256::new();
    for pack in packs {
        hash.update(pack.archive.sha256.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

struct ArtifactSet {
    revision: String,
    files: Vec<Artifact>,
}

fn receipt(revision: String, artifacts: Vec<Artifact>) -> ArtifactSet {
    ArtifactSet {
        revision,
        files: artifacts,
    }
}

fn cache(root: &Path) -> PathBuf {
    root.join("data/runtimes")
}

pub(crate) fn local_path(root: &Path, settings: &Settings) -> Result<PathBuf, String> {
    let catalog = catalog()?;
    local_path_catalog(root, settings, &catalog)
}

fn local_path_catalog(
    root: &Path,
    settings: &Settings,
    catalog: &Catalog,
) -> Result<PathBuf, String> {
    let required = catalog.selected(&settings.model, settings.device);
    // GPU sets contain the same base CPU libraries. Recovery must be able to
    // launch a CPU retry immediately, without provisioning during dictation.
    let candidates = [
        required.clone(),
        catalog.selected("large-v3", voicepaste_core::settings::Device::CudaAuto),
        catalog.packs.iter().collect(),
    ];
    for selected in candidates {
        if !required.iter().all(|needed| {
            selected
                .iter()
                .any(|pack| pack.archive.sha256 == needed.archive.sha256)
        }) {
            continue;
        }
        let id = identity(&selected);
        let directory = cache(root).join("sets").join(&id);
        files::reject_links(&directory)?;
        let model = receipt(
            id,
            selected
                .iter()
                .flat_map(|pack| pack.files.clone())
                .collect(),
        );
        if Receipt::current(&directory, &model.revision, &model.files) {
            return Ok(directory);
        }
    }
    Err("Inference runtime is not ready. Start recording again to retry preparation.".into())
}

pub(crate) fn ensure(
    root: &Path,
    settings: &Settings,
    network: bool,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Result<PathBuf, String> {
    ensure_catalog(root, settings, &catalog()?, network, cancel, progress)
}

fn ensure_catalog(
    root: &Path,
    settings: &Settings,
    catalog: &Catalog,
    network: bool,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Result<PathBuf, String> {
    catalog.validate()?;
    check_cancel(cancel)?;
    let selected = catalog.selected(&settings.model, settings.device);
    let id = identity(&selected);
    let cache = cache(root);
    files::reject_links(&cache)?;
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let lock_path = cache.join(".prepare.lock");
    files::reject_links(&lock_path)?;
    let _lock = files::exclusive_options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|e| format!("Runtime preparation is locked or unwritable: {e}"))?;
    let destination = cache.join("sets").join(&id);
    files::reject_links(&destination)?;
    let expected = receipt(
        id.clone(),
        selected
            .iter()
            .flat_map(|pack| pack.files.clone())
            .collect(),
    );
    if Receipt::current(&destination, &expected.revision, &expected.files) {
        return Ok(destination);
    }
    if destination.is_dir() && all_verified(&destination, &expected.files, cancel)? {
        Receipt::inspect(&destination, &expected.revision, &expected.files)
            .ok_or("Runtime changed during verification")?
            .save(&destination)?;
        return Ok(destination);
    }
    let mut sources = Vec::new();
    for pack in selected {
        let directory = prepare_pack(
            root,
            &cache,
            &catalog.release,
            pack,
            network,
            cancel,
            progress,
        )?;
        sources.push((pack, directory));
    }
    let stage = cache.join("sets").join(format!(".stage-{id}"));
    files::reject_links(&stage)?;
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    for (pack, directory) in &sources {
        for file in &pack.files {
            check_cancel(cancel)?;
            let target = stage.join(&file.path);
            files::reject_links(&target)?;
            if verify(&target, file, cancel)? {
                continue;
            }
            if target.exists() {
                fs::remove_file(&target).map_err(|e| e.to_string())?;
            }
            fs::create_dir_all(target.parent().ok_or("Runtime artifact has no parent")?)
                .map_err(|e| e.to_string())?;
            let source = directory.join(&file.path);
            files::reject_links(&source)?;
            // Both locations are application-local. Hard links avoid a second
            // multi-GB copy when several backend/device sets share native DLLs.
            if fs::hard_link(&source, &target).is_err() {
                copy_verified(&source, &target, file, cancel)?;
            }
        }
    }
    publish_directory(&stage, &destination, &expected, cancel)?;
    Ok(destination)
}

fn copy_verified(
    source: &Path,
    target: &Path,
    artifact: &Artifact,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut source = files::stable_read(source).map_err(|e| e.to_string())?;
    let mut output = files::exclusive_options()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    copy_bounded(&mut source, &mut output, artifact.bytes, cancel)?;
    output.sync_all().map_err(|e| e.to_string())?;
    drop(output);
    if !verify(target, artifact, cancel)? {
        return Err("Copied runtime hash mismatch".into());
    }
    Ok(())
}

fn copy_bounded(
    input: &mut impl Read,
    output: &mut impl Write,
    expected: u64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut count = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .ok_or("Runtime artifact overflow")?;
        if count > expected {
            return Err("Runtime entry exceeds pinned size".into());
        }
        output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
    if count != expected {
        return Err("Truncated runtime entry".into());
    }
    Ok(())
}

fn prepare_pack(
    root: &Path,
    cache: &Path,
    release: &str,
    pack: &Pack,
    network: bool,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Result<PathBuf, String> {
    let expected = receipt(pack.archive.sha256.clone(), pack.files.clone());
    let destination = cache.join("packs").join(&pack.archive.sha256);
    files::reject_links(&destination)?;
    if Receipt::current(&destination, &expected.revision, &expected.files) {
        return Ok(destination);
    }
    if destination.is_dir() && all_verified(&destination, &expected.files, cancel)? {
        Receipt::inspect(&destination, &expected.revision, &expected.files)
            .ok_or("Runtime changed during verification")?
            .save(&destination)?;
        return Ok(destination);
    }
    let stage = cache
        .join("packs")
        .join(format!(".stage-{}", pack.archive.sha256));
    files::reject_links(&stage)?;
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    // Migrate compatible files from an earlier full portable distribution. Only
    // exact pinned bytes are reused, never merely a matching DLL filename.
    for artifact in &pack.files {
        let legacy = root.join("runtime").join(&artifact.path);
        files::reject_links(&legacy)?;
        let target = stage.join(&artifact.path);
        files::reject_links(&target)?;
        if !target.exists() && verify(&legacy, artifact, cancel)? {
            fs::create_dir_all(target.parent().ok_or("Missing artifact parent")?)
                .map_err(|e| e.to_string())?;
            copy_verified(&legacy, &target, artifact, cancel)?;
        }
    }
    if !all_verified(&stage, &pack.files, cancel)? {
        let downloads = cache.join("downloads");
        files::reject_links(&downloads)?;
        fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
        let archive = downloads.join(&pack.archive.path);
        let partial = downloads.join(format!("{}.partial", pack.archive.path));
        files::reject_links(&archive)?;
        files::reject_links(&partial)?;
        if !verify(&archive, &pack.archive, cancel)? {
            let object = format!(
                "/mykola-dev/voice-paste/releases/download/{release}/{}",
                pack.archive.path
            );
            progress.phase(pack.archive.bytes);
            fetch_artifact(
                (&partial, &archive),
                &pack.archive,
                ("github.com", &object),
                cancel,
                network,
                (progress, 0),
            )
            .map_err(|e| format!("Could not prepare {} runtime: {e}", pack.kind))?;
        }
        progress.message(format!("Unpacking {} runtime", pack.kind));
        extract(&archive, &stage, &pack.files, cancel)?;
        publish_directory(&stage, &destination, &expected, cancel)?;
        // Completed packs are sufficient for offline reuse; retain only partial
        // transfers after failure, rather than keeping a duplicate compressed GB.
        let _ = fs::remove_file(&archive);
    } else {
        publish_directory(&stage, &destination, &expected, cancel)?;
    }
    Ok(destination)
}

fn all_verified(
    directory: &Path,
    artifacts: &[Artifact],
    cancel: &AtomicBool,
) -> Result<bool, String> {
    for artifact in artifacts {
        let path = directory.join(&artifact.path);
        files::reject_links(&path)?;
        if !verify(&path, artifact, cancel)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn extract(
    archive: &Path,
    stage: &Path,
    artifacts: &[Artifact],
    cancel: &AtomicBool,
) -> Result<(), String> {
    let locked = files::stable_read(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(locked).map_err(|e| e.to_string())?;
    if zip.len() != artifacts.len() {
        return Err("Unexpected runtime ZIP entries".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let artifact = artifacts
            .iter()
            .find(|file| file.path == entry.name())
            .ok_or("Unexpected runtime ZIP path")?;
        if !voicepaste_core::runtime_assets::safe_path(entry.name())
            || !seen.insert(entry.name().to_ascii_lowercase())
            || entry.size() != artifact.bytes
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("Invalid runtime ZIP entry".into());
        }
        let target = stage.join(&artifact.path);
        files::reject_links(&target)?;
        if verify(&target, artifact, cancel)? {
            continue;
        }
        let partial = target.with_extension("unpacking");
        files::reject_links(&partial)?;
        fs::create_dir_all(target.parent().ok_or("Missing runtime parent")?)
            .map_err(|e| e.to_string())?;
        prepare_artifact(
            (&partial, &target),
            artifact,
            cancel,
            true,
            |path| {
                files::exclusive_options()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(path)
                    .map_err(|e| e.to_string())
            },
            |output, _| copy_bounded(&mut entry, output, artifact.bytes, cancel),
        )?;
    }
    Ok(())
}

fn publish_directory(
    stage: &Path,
    destination: &Path,
    expected: &ArtifactSet,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if !all_verified(stage, &expected.files, cancel)? {
        return Err("Incomplete runtime; not published".into());
    }
    Receipt::inspect(stage, &expected.revision, &expected.files)
        .ok_or("Runtime changed during verification")?
        .save(stage)?;
    check_cancel(cancel)?;
    if destination.exists() {
        // Preserve corrupted prior bytes and never overwrite a mapped DLL.
        let quarantine = destination.with_extension(format!("corrupt-{}", std::process::id()));
        files::reject_links(&quarantine)?;
        fs::rename(destination, quarantine).map_err(|e| {
            format!("Cannot retain damaged runtime; close other instances before retrying: {e}")
        })?;
    }
    fs::rename(stage, destination).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use voicepaste_core::settings::Device;

    struct Fixture {
        root: PathBuf,
        catalog: Catalog,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    fn artifact(path: &str, bytes: &[u8]) -> Artifact {
        Artifact {
            path: path.into(),
            bytes: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }
    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::FileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "voicepaste-runtime-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let mut fixture = Self {
                root,
                catalog: Catalog {
                    schema: 1,
                    release: "v1.0.0".into(),
                    packs: vec![],
                },
            };
            for (kind, name) in [
                ("base", "voicepaste-stt-worker.exe"),
                ("cublas", "cublas.dll"),
                ("parakeet-cuda", "provider.dll"),
            ] {
                let bytes = zip_bytes(&[(name, kind.as_bytes())]);
                fixture.catalog.packs.push(Pack {
                    kind: kind.into(),
                    archive: artifact(&format!("{kind}.zip"), &bytes),
                    files: vec![artifact(name, kind.as_bytes())],
                });
                let directory = cache(&fixture.root).join("downloads");
                fs::create_dir_all(&directory).unwrap();
                fs::write(directory.join(format!("{kind}.zip")), bytes).unwrap();
            }
            fixture.catalog.validate().unwrap();
            fixture
        }
        fn prepare(&self, model: &str, device: Device) -> Result<PathBuf, String> {
            let settings = Settings {
                model: model.into(),
                device,
                ..Settings::initial().unwrap()
            };
            ensure_catalog(
                &self.root,
                &settings,
                &self.catalog,
                false,
                &AtomicBool::new(false),
                &Progress::cumulative(String::new(), 1),
            )
        }
    }

    #[test]
    fn cpu_whisper_gpu_and_parakeet_gpu_share_packs_and_reuse_them_across_app_releases_offline() {
        let mut fixture = Fixture::new();
        let cpu = fixture.prepare("large-v3", Device::Cpu).unwrap();
        assert!(cpu.join("voicepaste-stt-worker.exe").is_file());
        assert!(!cpu.join("cublas.dll").exists());
        assert!(cache(&fixture.root).join("downloads/cublas.zip").exists());
        let whisper = fixture.prepare("large-v3", Device::CudaAuto).unwrap();
        assert!(whisper.join("cublas.dll").exists());
        assert!(!whisper.join("provider.dll").exists());
        assert!(
            cache(&fixture.root)
                .join("downloads/parakeet-cuda.zip")
                .exists()
        );
        let parakeet = fixture
            .prepare(voicepaste_core::models::PARAKEET_ID, Device::CudaOnly)
            .unwrap();
        assert!(parakeet.join("provider.dll").exists());
        fixture.catalog.release = "v9.0.0".into();
        assert_eq!(fixture.prepare("large-v3", Device::Cpu).unwrap(), cpu);
        assert_eq!(
            fixture
                .prepare(voicepaste_core::models::PARAKEET_ID, Device::CudaOnly)
                .unwrap(),
            parakeet
        );
        fs::remove_file(cpu.join(".verified.json")).unwrap();
        assert_eq!(fixture.prepare("large-v3", Device::Cpu).unwrap(), cpu);
    }

    #[test]
    fn cuda_auto_cpu_recovery_reuses_the_gpu_set_without_a_download_or_cpu_set() {
        let fixture = Fixture::new();
        let gpu = fixture.prepare("large-v3", Device::CudaAuto).unwrap();
        let cpu = Settings {
            device: Device::Cpu,
            model: "large-v3".into(),
            ..Settings::initial().unwrap()
        };
        assert_eq!(
            local_path_catalog(&fixture.root, &cpu, &fixture.catalog).unwrap(),
            gpu
        );
        let parakeet = Settings {
            device: Device::CudaOnly,
            model: voicepaste_core::models::PARAKEET_ID.into(),
            ..Settings::initial().unwrap()
        };
        assert!(local_path_catalog(&fixture.root, &parakeet, &fixture.catalog).is_err());
    }

    #[test]
    fn complete_partial_recovers_offline_and_corrupt_archive_never_publishes_a_set() {
        let fixture = Fixture::new();
        let archive = cache(&fixture.root).join("downloads/base.zip");
        fs::rename(&archive, archive.with_file_name("base.zip.partial")).unwrap();
        assert!(fixture.prepare("large-v3", Device::Cpu).is_ok());
        let fixture = Fixture::new();
        fs::write(cache(&fixture.root).join("downloads/base.zip"), b"corrupt").unwrap();
        assert!(fixture.prepare("large-v3", Device::Cpu).is_err());
        assert!(!cache(&fixture.root).join("sets").exists());
    }

    #[test]
    fn exact_legacy_bytes_migrate_without_network_and_preparation_has_one_writer() {
        let fixture = Fixture::new();
        let legacy = fixture.root.join("runtime");
        fs::create_dir(&legacy).unwrap();
        fs::write(legacy.join("voicepaste-stt-worker.exe"), b"base").unwrap();
        fs::remove_file(cache(&fixture.root).join("downloads/base.zip")).unwrap();
        assert!(fixture.prepare("large-v3", Device::Cpu).is_ok());
        let lock = files::exclusive_options()
            .read(true)
            .write(true)
            .open(cache(&fixture.root).join(".prepare.lock"))
            .unwrap();
        assert!(
            fixture
                .prepare("large-v3", Device::Cpu)
                .unwrap_err()
                .contains("locked")
        );
        drop(lock);
        let cancelled = AtomicBool::new(true);
        assert!(
            ensure_catalog(
                &fixture.root,
                &Settings::initial().unwrap(),
                &fixture.catalog,
                false,
                &cancelled,
                &Progress::cumulative(String::new(), 1)
            )
            .unwrap_err()
            .contains("cancelled")
        );
    }

    #[test]
    fn zip_rejects_traversal_duplicate_wrong_sizes_and_bad_content() {
        for files in [
            vec![("../escape", b"base".as_slice())],
            vec![
                ("voicepaste-stt-worker.exe", b"base".as_slice()),
                ("voicepaste-stt-worker.exe", b"base".as_slice()),
            ],
            vec![("voicepaste-stt-worker.exe", b"x".as_slice())],
            vec![("voicepaste-stt-worker.exe", b"evil".as_slice())],
        ] {
            let fixture = Fixture::new();
            let archive = fixture.root.join("bad.zip");
            fs::write(&archive, zip_bytes(&files)).unwrap();
            let stage = fixture.root.join("stage");
            fs::create_dir(&stage).unwrap();
            assert!(
                extract(
                    &archive,
                    &stage,
                    &fixture.catalog.packs[0].files,
                    &AtomicBool::new(false)
                )
                .is_err()
            );
            assert!(!stage.join("voicepaste-stt-worker.exe").exists());
            assert!(!fixture.root.join("escape").exists());
        }
    }

    #[test]
    #[ignore = "requires VOICEPASTE_RUNTIME_PACKAGE canonical build and VOICEPASTE_RUNTIME_FIXTURE synthetic WAV; uses existing models, no downloads/settings changes"]
    fn packaged_runtime_transcribes_both_backends_on_cpu_auto_and_cuda_only() {
        use super::super::{models::Preparation, storage::Storage, worker::Worker};
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };
        let root = PathBuf::from(
            std::env::var_os("VOICEPASTE_RUNTIME_PACKAGE").expect("Missing canonical package path"),
        );
        let fixture = PathBuf::from(
            std::env::var_os("VOICEPASTE_RUNTIME_FIXTURE").expect("Missing synthetic WAV"),
        );
        let temp = root.parent().unwrap().join(format!(
            "cache/research/runtime-inference-{}",
            std::process::id()
        ));
        fs::create_dir(&temp).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _temp = Temp(temp.clone());
        for model in ["large-v3-turbo", voicepaste_core::models::PARAKEET_ID] {
            for device in [Device::Cpu, Device::CudaAuto, Device::CudaOnly] {
                let settings = Settings {
                    model: model.into(),
                    device,
                    ..Settings::initial().unwrap()
                };
                let mut preparation =
                    Preparation::start_with_download(root.clone(), &settings, false).unwrap();
                let start = Instant::now();
                loop {
                    if let Some(result) = preparation.poll() {
                        result.unwrap();
                        break;
                    }
                    assert!(
                        start.elapsed() < Duration::from_secs(120),
                        "Offline preparation timeout"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                let storage = Arc::new(Storage {
                    root: root.clone(),
                    temp: temp.clone(),
                    settings: settings.clone(),
                });
                let mut worker = Worker::new(storage);
                let text = worker.transcribe_file(&fixture, &settings).unwrap();
                assert!(!text.trim().is_empty(), "{model} {device:?}");
                eprintln!("Verified {model} {device:?}: nonempty transcription");
            }
        }
    }
}
