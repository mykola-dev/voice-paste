//! Produce immutable inference packs before compiling their catalog into the host.
use crate::{files, native, process::Runner};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::{Path, PathBuf},
};
use voicepaste_core::{
    models::Artifact,
    runtime_assets::{Catalog, Pack, STT_WORKER, TINYASR_WORKER},
};

pub fn directory(runner: &Runner, release: bool) -> PathBuf {
    runner
        .root
        .join("build/cache/runtime-packs")
        .join(crate::layout::profile(release))
}

fn artifact(directory: &Path, path: String) -> Result<Artifact> {
    let full = directory.join(&path);
    Ok(Artifact {
        path,
        bytes: fs::metadata(&full)?.len(),
        sha256: files::hash(&full)?,
    })
}

pub fn partition(inputs: &native::Inputs) -> Result<BTreeMap<String, Vec<String>>> {
    ensure!(
        inputs
            .runtime_packs
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            == BTreeSet::from(["cublas", "parakeet-cuda"]),
        "Invalid runtime pack classes"
    );
    let mut used = BTreeSet::new();
    for names in inputs.runtime_packs.values() {
        ensure!(!names.is_empty(), "Empty GPU runtime pack");
        for name in names {
            ensure!(
                inputs.runtime_files.contains(name) && used.insert(name),
                "Unknown or duplicate runtime pack member: {name}"
            );
        }
    }
    let mut groups = inputs.runtime_packs.clone();
    groups.insert(
        "base".into(),
        inputs
            .runtime_files
            .iter()
            .filter(|name| !used.contains(name))
            .cloned()
            .collect(),
    );
    Ok(groups)
}

pub fn prepare(runner: &Runner, source: &Path, release: bool) -> Result<PathBuf> {
    let inputs = native::inputs()?;
    let cache = directory(runner, release);
    fs::create_dir_all(&cache)?;
    let stage = tempfile::Builder::new()
        .prefix(".runtime-")
        .tempdir_in(&cache)?;
    let target = runner
        .root
        .join(crate::layout::TARGET)
        .join(crate::layout::profile(release));
    verify_gpl_worker(runner, source, &target, stage.path())?;
    let mut packs = Vec::new();
    for (kind, names) in partition(&inputs)? {
        let payload = stage.path().join(&kind);
        fs::create_dir_all(&payload)?;
        for name in names {
            files::copy(&source.join(&name), &payload.join(name))?;
        }
        if kind == "base" {
            for worker in [STT_WORKER, TINYASR_WORKER] {
                files::copy(&target.join(worker), &payload.join(worker))?;
            }
            crate::package::copy_license(runner, &payload.join("notices"))?;
            for relative in files::walk(&source.join("notices"))? {
                files::copy(
                    &source.join("notices").join(&relative),
                    &payload.join("notices").join(relative),
                )?;
            }
            files::copy(
                &runner.root.join("apps/stt-worker/THIRD_PARTY_NOTICES.md"),
                &payload.join("notices/Worker-and-Dictation-MIT.md"),
            )?;
            // CPU distribution must load without any GPU libraries adjacent.
            crate::package::verify_dependencies(runner, &payload)?;
        }
        let entries = files::walk(&payload)?
            .into_iter()
            .map(|name| artifact(&payload, name))
            .collect::<Result<Vec<_>>>()?;
        let identity = files::hash_reader(serde_json::to_vec(&entries)?.as_slice())?;
        let name = format!("VoicePaste-runtime-{kind}-{identity}.zip");
        let archive = cache.join(&name);
        // Reuse only a previously verified archive for these exact input bytes.
        let stamp = cache.join(format!("{name}.json"));
        let previous = files::read_json::<Artifact>(&stamp).ok();
        if !previous.as_ref().is_some_and(|entry| {
            entry.path == name
                && archive.is_file()
                && fs::metadata(&archive).is_ok_and(|m| m.len() == entry.bytes)
                && files::hash(&archive).is_ok_and(|hash| hash == entry.sha256)
        }) {
            eprintln!("Creating {kind} inference pack...");
            let temporary = stage.path().join(&name);
            let mut zip = zip::ZipWriter::new(File::create(&temporary)?);
            let options = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);
            for entry in &entries {
                zip.start_file(&entry.path, options)?;
                std::io::copy(&mut File::open(payload.join(&entry.path))?, &mut zip)?;
            }
            zip.finish()?;
            files::copy(&temporary, &archive)?;
        }
        let archive = artifact(&cache, name)?;
        verify(&cache.join(&archive.path), &entries)?;
        files::write_json(&stamp, &archive)?;
        packs.push(Pack {
            kind,
            archive,
            files: entries,
        });
    }
    let catalog = Catalog {
        schema: 1,
        // Stable hosting independent of app versions. Content-addressed names
        // and embedded hashes prohibit replacing an existing runtime asset.
        release: "runtimes".into(),
        packs,
    };
    let closure = stage.path().join("dependency-closure");
    fs::create_dir_all(&closure)?;
    for name in &inputs.runtime_files {
        let destination = closure.join(name);
        if fs::hard_link(source.join(name), &destination).is_err() {
            files::copy(&source.join(name), &destination)?;
        }
    }
    files::copy(&target.join(STT_WORKER), &closure.join(STT_WORKER))?;
    crate::package::verify_dependencies(runner, &closure)?;
    catalog.validate().map_err(anyhow::Error::msg)?;
    let path = cache.join("catalog.json");
    files::write_json(&path, &catalog)?;
    Ok(path)
}

/// The GPL program may import only Windows itself and the C runtime. Alone in a folder,
/// any CTranslate2, ONNX Runtime, CUDA or Intel import fails the build.
fn verify_gpl_worker(runner: &Runner, source: &Path, target: &Path, stage: &Path) -> Result<()> {
    let alone = stage.join("gpl-worker");
    fs::create_dir_all(&alone)?;
    files::copy(&target.join(TINYASR_WORKER), &alone.join(TINYASR_WORKER))?;
    files::copy(
        &source.join("vcruntime140.dll"),
        &alone.join("vcruntime140.dll"),
    )?;
    crate::package::verify_dependencies(runner, &alone)
        .context("TinyASR worker must not link proprietary libraries")
}

pub fn verify(path: &Path, expected: &[Artifact]) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(path)?)?;
    ensure!(
        zip.len() == expected.len(),
        "Unexpected runtime ZIP entries"
    );
    let mut seen = BTreeSet::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let wanted = expected
            .iter()
            .find(|file| file.path == entry.name())
            .context("Unexpected runtime ZIP path")?;
        ensure!(
            voicepaste_core::runtime_assets::safe_path(entry.name())
                && seen.insert(entry.name().to_ascii_lowercase())
                && entry.size() == wanted.bytes
                && entry
                    .unix_mode()
                    .is_none_or(|mode| mode & 0o170000 != 0o120000)
                && files::hash_reader(&mut entry)? == wanted.sha256,
            "Invalid runtime ZIP artifact"
        );
    }
    Ok(())
}

/// Local runnable builds seed verified downloads without contacting a release.
/// Personal settings/models and previously cached versions are not traversed.
pub fn seed(runner: &Runner, release: bool, destination: &Path) -> Result<()> {
    let cache = directory(runner, release);
    let catalog: Catalog = files::read_json(&cache.join("catalog.json"))?;
    let downloads = destination.join("data/runtimes/downloads");
    files::no_links(&downloads)?;
    fs::create_dir_all(&downloads)?;
    for pack in &catalog.packs {
        let target = downloads.join(&pack.archive.path);
        files::no_links(&target)?;
        if target.exists() {
            ensure!(
                files::hash(&target)? == pack.archive.sha256,
                "Modified local runtime archive: {}",
                target.display()
            );
            continue;
        }
        if fs::hard_link(cache.join(&pack.archive.path), &target).is_err() {
            files::copy(&cache.join(&pack.archive.path), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_native_file_belongs_to_exactly_one_pack() {
        let inputs = native::inputs().unwrap();
        let groups = partition(&inputs).unwrap();
        assert_eq!(
            groups.values().map(Vec::len).sum::<usize>(),
            inputs.runtime_files.len()
        );
        assert!(groups["base"].contains(&"onnxruntime.dll".into()));
        assert!(!groups["base"].iter().any(|name| name.starts_with("cu")));
        let mut invalid = native::inputs().unwrap();
        invalid
            .runtime_packs
            .get_mut("cublas")
            .unwrap()
            .push("missing.dll".into());
        assert!(partition(&invalid).is_err());
    }
}
