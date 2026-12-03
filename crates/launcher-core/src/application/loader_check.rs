//! Checks mod jars against the version of the loader they will run on, so
//! a mod that needs a newer loader is caught before the game refuses to
//! start.

use std::path::{Path, PathBuf};

use crate::domain::loader::LoaderSpec;
use crate::domain::mods::{LoaderMismatch, ModJarInspector, UnmetLoaderNeed, unmet_loader_need};

/// Fails when one of `jars` (`(file name, path)`) needs another version of
/// `loader`. A jar that cannot be read is not held against the install.
pub(crate) async fn check_jars<J: ModJarInspector>(
    inspector: &J,
    loader: &LoaderSpec,
    jars: &[(&str, PathBuf)],
) -> Result<(), LoaderMismatch> {
    let mut unmet = Vec::new();
    for (filename, path) in jars {
        match inspector.loader_needs(path).await {
            Ok(needs) => unmet.extend(unmet_loader_need(&needs, filename, loader)),
            Err(error) => {
                tracing::warn!(%filename, %error, "could not read a mod jar's loader requirement");
            }
        }
    }
    mismatch(loader, unmet)
}

/// Fails when an enabled jar in `mods_dir` needs another version of
/// `loader`. A folder that cannot be read is not held against the launch.
pub(crate) async fn check_mods_dir<J: ModJarInspector>(
    inspector: &J,
    loader: &LoaderSpec,
    mods_dir: &Path,
) -> Result<(), LoaderMismatch> {
    let found = match inspector.loader_needs_in(mods_dir).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, "could not read the mods folder's loader requirements");
            return Ok(());
        }
    };
    let unmet = found
        .iter()
        .filter_map(|(filename, needs)| unmet_loader_need(needs, filename, loader))
        .collect();
    mismatch(loader, unmet)
}

fn mismatch(loader: &LoaderSpec, unmet: Vec<UnmetLoaderNeed>) -> Result<(), LoaderMismatch> {
    match (loader.version(), unmet.is_empty()) {
        (Some(current), false) => Err(LoaderMismatch {
            kind: loader.kind(),
            current: current.clone(),
            unmet,
        }),
        _ => Ok(()),
    }
}
