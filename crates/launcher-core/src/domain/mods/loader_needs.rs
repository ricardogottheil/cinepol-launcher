//! What mod jars ask of the loader's version, and which of those asks the
//! instance's loader does not meet.

use std::future::Future;
use std::path::Path;

use thiserror::Error;

use crate::domain::instance::InstanceId;
use crate::domain::loader::{LoaderKind, LoaderRequirement, LoaderSpec, LoaderVersion};
use crate::domain::modpack::PackFileError;

/// What a mod jar declares about the loader version it runs on, read from
/// `fabric.mod.json` or `quilt.mod.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JarLoaderNeeds {
    /// The mod's display name, when the jar gives one.
    pub name: Option<String>,
    /// For each loader the jar names, the version alternatives it accepts,
    /// as written.
    pub needs: Vec<(LoaderKind, Vec<String>)>,
}

/// One mod whose loader requirement the instance's loader does not meet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmetLoaderNeed {
    /// The mod's name, or its file name when the jar gives none.
    pub title: String,
    pub requirement: LoaderRequirement,
}

/// Mods that need another version of the instance's loader than the one it
/// runs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{} {current} does not meet {}", .kind.id(), describe(.unmet))]
pub struct LoaderMismatch {
    pub instance: InstanceId,
    pub kind: LoaderKind,
    pub current: LoaderVersion,
    pub unmet: Vec<UnmetLoaderNeed>,
}

fn describe(unmet: &[UnmetLoaderNeed]) -> String {
    unmet
        .iter()
        .map(|need| format!("{} ({})", need.title, need.requirement))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The loader requirement in `needs` that `loader` does not meet, if any.
/// Only requirements on the loader's own kind count (a Quilt instance is
/// not held to `fabricloader` versions), and unreadable ones never do.
pub fn unmet_loader_need(
    needs: &JarLoaderNeeds,
    filename: &str,
    loader: &LoaderSpec,
) -> Option<UnmetLoaderNeed> {
    let version = loader.version()?;
    needs
        .needs
        .iter()
        .filter(|(kind, _)| *kind == loader.kind())
        .filter_map(|(_, alternatives)| LoaderRequirement::parse(alternatives))
        .find(|requirement| !requirement.is_met_by(version))
        .map(|requirement| UnmetLoaderNeed {
            title: needs
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| filename.to_owned()),
            requirement,
        })
}

/// Reads what mod jars declare about their loader.
pub trait ModJarInspector: Send + Sync {
    /// What `jar` declares; empty when it declares nothing.
    fn loader_needs(
        &self,
        jar: &Path,
    ) -> impl Future<Output = Result<JarLoaderNeeds, PackFileError>> + Send;
    /// What each enabled jar (`*.jar`) directly inside `mods_dir` declares,
    /// by file name. A missing folder has none; a jar that cannot be read is
    /// left out.
    fn loader_needs_in(
        &self,
        mods_dir: &Path,
    ) -> impl Future<Output = Result<Vec<(String, JarLoaderNeeds)>, PackFileError>> + Send;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::domain::loader::LoaderVersion;

    fn fabric(version: &str) -> LoaderSpec {
        LoaderSpec::new(
            LoaderKind::Fabric,
            Some(LoaderVersion::parse(version).unwrap()),
        )
        .unwrap()
    }

    fn needs(kind: LoaderKind, alternatives: &[&str]) -> JarLoaderNeeds {
        JarLoaderNeeds {
            name: Some("Architectury".into()),
            needs: vec![(kind, alternatives.iter().map(|s| (*s).to_owned()).collect())],
        }
    }

    #[test]
    fn an_older_loader_misses_the_requirement() {
        let unmet = unmet_loader_need(
            &needs(LoaderKind::Fabric, &[">=0.19.5"]),
            "architectury.jar",
            &fabric("0.19.3"),
        )
        .unwrap();
        assert_eq!(unmet.title, "Architectury");
        assert_eq!(unmet.requirement.as_str(), ">=0.19.5");
        assert_eq!(
            unmet_loader_need(
                &needs(LoaderKind::Fabric, &[">=0.19.5"]),
                "a.jar",
                &fabric("0.19.5")
            ),
            None
        );
    }

    #[test]
    fn only_the_instance_loader_kind_and_readable_requirements_count() {
        assert_eq!(
            unmet_loader_need(
                &needs(LoaderKind::Quilt, &[">=9"]),
                "a.jar",
                &fabric("0.19.3")
            ),
            None
        );
        assert_eq!(
            unmet_loader_need(
                &needs(LoaderKind::Fabric, &["?"]),
                "a.jar",
                &fabric("0.19.3")
            ),
            None
        );
        assert_eq!(
            unmet_loader_need(
                &needs(LoaderKind::Fabric, &[">=1"]),
                "a.jar",
                &LoaderSpec::vanilla()
            ),
            None
        );
    }

    #[test]
    fn a_jar_without_a_name_is_named_by_its_file() {
        let mut nameless = needs(LoaderKind::Fabric, &[">=0.19.5"]);
        nameless.name = None;
        let unmet = unmet_loader_need(&nameless, "kotlin.jar", &fabric("0.19.3")).unwrap();
        assert_eq!(unmet.title, "kotlin.jar");
    }
}
