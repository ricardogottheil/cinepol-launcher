//! Moves an instance to a loader version its mods accept: the newest stable
//! release of the same loader, for the same game version, that meets what
//! the enabled jars in `mods/` and the requirements the caller passes (a
//! mod an install refused) ask. The next launch installs it.

use thiserror::Error;

use crate::application::install_mod::MODS_DIR;
use crate::application::list_loader_versions::{ListLoaderVersionsError, list_loader_versions};
use crate::domain::instance::{Instance, InstanceId, InstanceRepository, InstanceRepositoryError};
use crate::domain::launch::LauncherPaths;
use crate::domain::loader::{LoaderKind, LoaderMetadata, LoaderRequirement, LoaderSpec};
use crate::domain::mods::ModJarInspector;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UpgradeLoaderError {
    #[error(transparent)]
    Instance(#[from] InstanceRepositoryError),
    #[error(transparent)]
    Releases(#[from] ListLoaderVersionsError),
    #[error("the instance runs {} and has no loader version to change", .0.id())]
    NoLoaderVersion(LoaderKind),
    #[error("no stable {} release for this game version meets {}", .kind.id(), .requirements.join(", "))]
    NoCompatibleRelease {
        kind: LoaderKind,
        requirements: Vec<String>,
    },
}

/// Everything the loader upgrade talks to. `releases` lists the releases
/// of the instance's own loader.
pub struct UpgradeLoaderDeps<'a, I, L, J> {
    pub instances: &'a I,
    pub releases: &'a L,
    pub jars: &'a J,
    pub paths: &'a LauncherPaths,
}

/// Saves the instance on the newest stable release that meets every
/// requirement and returns it. An instance whose version already is that
/// release is returned unchanged.
pub async fn upgrade_loader<I, L, J>(
    deps: &UpgradeLoaderDeps<'_, I, L, J>,
    id: &InstanceId,
    requested: &[LoaderRequirement],
) -> Result<Instance, UpgradeLoaderError>
where
    I: InstanceRepository,
    L: LoaderMetadata,
    J: ModJarInspector,
{
    let mut instance = deps.instances.get(id).await?;
    let kind = instance.loader.kind();
    if instance.loader.version().is_none() || deps.releases.kind() != kind {
        return Err(UpgradeLoaderError::NoLoaderVersion(kind));
    }
    let mut requirements = requested.to_vec();
    let mods_dir = deps.paths.game_dir(id).join(MODS_DIR);
    match deps.jars.loader_needs_in(&mods_dir).await {
        Ok(found) => requirements.extend(
            found
                .iter()
                .flat_map(|(_, needs)| &needs.needs)
                .filter(|(needed, _)| *needed == kind)
                .filter_map(|(_, alternatives)| LoaderRequirement::parse(alternatives)),
        ),
        Err(error) => {
            tracing::warn!(%error, "could not read the mods folder's loader requirements")
        }
    }
    let releases = list_loader_versions(instance.game_version.as_str(), deps.releases).await?;
    let chosen = releases
        .into_iter()
        .filter(|release| release.stable)
        .find(|release| {
            requirements
                .iter()
                .all(|requirement| requirement.is_met_by(&release.version))
        })
        .ok_or_else(|| UpgradeLoaderError::NoCompatibleRelease {
            kind,
            requirements: requested.iter().map(ToString::to_string).collect(),
        })?;
    if instance.loader.version() == Some(&chosen.version) {
        return Ok(instance);
    }
    instance.loader = LoaderSpec::new(kind, Some(chosen.version))
        .map_err(|_| UpgradeLoaderError::NoLoaderVersion(kind))?;
    deps.instances.save(&instance).await?;
    tracing::info!(loader = kind.id(), version = ?instance.loader.version(), "upgraded the instance's loader for its mods");
    Ok(instance)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::domain::instance::GameVersion;
    use crate::domain::loader::{LoaderRelease, LoaderVersion};
    use crate::testing::{
        FakeLoaderMetadata, FakeModJarInspector, InMemoryInstanceRepository, fabric_instance,
    };

    fn id() -> InstanceId {
        InstanceId::parse("cinepol").unwrap()
    }

    fn requirement(text: &str) -> LoaderRequirement {
        LoaderRequirement::from_text(text).unwrap()
    }

    /// Fabric releases for 1.21.1 (the test instance's game version).
    fn fabric(releases: &[(&str, bool)]) -> FakeLoaderMetadata {
        FakeLoaderMetadata {
            kind: LoaderKind::Fabric,
            releases: releases
                .iter()
                .map(|(version, stable)| LoaderRelease {
                    version: LoaderVersion::parse(version).unwrap(),
                    game_version: GameVersion::parse("1.21.1").unwrap(),
                    stable: *stable,
                })
                .collect(),
        }
    }

    struct World {
        instances: InMemoryInstanceRepository,
        releases: FakeLoaderMetadata,
        jars: FakeModJarInspector,
        paths: LauncherPaths,
    }

    impl World {
        /// A Fabric 0.19.5 instance on 1.21.1.
        async fn new(releases: FakeLoaderMetadata, jars: FakeModJarInspector) -> Self {
            let instances = InMemoryInstanceRepository::default();
            fabric_instance(&instances, &id()).await;
            Self {
                instances,
                releases,
                jars,
                paths: LauncherPaths::new("/data"),
            }
        }

        async fn upgrade(&self, requested: &[&str]) -> Result<Instance, UpgradeLoaderError> {
            let requested: Vec<LoaderRequirement> =
                requested.iter().map(|text| requirement(text)).collect();
            let deps = UpgradeLoaderDeps {
                instances: &self.instances,
                releases: &self.releases,
                jars: &self.jars,
                paths: &self.paths,
            };
            upgrade_loader(&deps, &id(), &requested).await
        }

        async fn saved_version(&self) -> String {
            let instance = self.instances.get(&id()).await.unwrap();
            instance.loader.version().unwrap().to_string()
        }
    }

    #[tokio::test]
    async fn moves_to_the_newest_stable_release_the_mods_accept() {
        let world = World::new(
            fabric(&[("0.21.0-beta.1", false), ("0.20.2", true), ("0.19.5", true)]),
            FakeModJarInspector::default(),
        )
        .await;
        let upgraded = world.upgrade(&[">=0.20.0"]).await.unwrap();
        assert_eq!(upgraded.loader.version().unwrap().as_str(), "0.20.2");
        assert_eq!(world.saved_version().await, "0.20.2");
    }

    #[tokio::test]
    async fn keeps_what_the_installed_mods_ask_too() {
        let world = World::new(
            fabric(&[("0.21.0", true), ("0.20.2", true), ("0.19.5", true)]),
            FakeModJarInspector::default().listing("old.jar", LoaderKind::Fabric, &["<0.21"]),
        )
        .await;
        world.upgrade(&[">=0.20.0"]).await.unwrap();
        assert_eq!(world.saved_version().await, "0.20.2");
    }

    #[tokio::test]
    async fn the_mods_folder_alone_is_enough_after_a_refused_launch() {
        let world = World::new(
            fabric(&[("0.20.2", true), ("0.19.5", true)]),
            FakeModJarInspector::default().listing("new.jar", LoaderKind::Fabric, &[">=0.20"]),
        )
        .await;
        world.upgrade(&[]).await.unwrap();
        assert_eq!(world.saved_version().await, "0.20.2");
    }

    #[tokio::test]
    async fn no_stable_release_that_fits_leaves_the_instance_alone() {
        let world = World::new(
            fabric(&[("0.21.0-beta.1", false), ("0.19.5", true)]),
            FakeModJarInspector::default(),
        )
        .await;
        let error = world.upgrade(&[">=0.21.0-beta.1"]).await.unwrap_err();
        assert_eq!(
            error,
            UpgradeLoaderError::NoCompatibleRelease {
                kind: LoaderKind::Fabric,
                requirements: vec![">=0.21.0-beta.1".into()],
            }
        );
        assert_eq!(world.saved_version().await, "0.19.5");
    }

    #[tokio::test]
    async fn another_loader_s_release_list_is_refused() {
        let mut releases = fabric(&[("0.30.0", true)]);
        releases.kind = LoaderKind::Quilt;
        let world = World::new(releases, FakeModJarInspector::default()).await;
        assert_eq!(
            world.upgrade(&[]).await.unwrap_err(),
            UpgradeLoaderError::NoLoaderVersion(LoaderKind::Fabric)
        );
    }
}
