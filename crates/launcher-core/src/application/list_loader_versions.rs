//! The releases of a loader for a game version, newest first, so the UI can
//! offer the latest stable one by default.

use thiserror::Error;

use crate::domain::instance::{GameVersion, GameVersionError};
use crate::domain::loader::{
    LoaderMetadata, LoaderMetadataError, LoaderRelease, compare_loader_versions,
};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ListLoaderVersionsError {
    #[error(transparent)]
    InvalidGameVersion(#[from] GameVersionError),
    #[error(transparent)]
    Metadata(#[from] LoaderMetadataError),
}

pub async fn list_loader_versions<M: LoaderMetadata>(
    game_version: &str,
    metadata: &M,
) -> Result<Vec<LoaderRelease>, ListLoaderVersionsError> {
    let game = GameVersion::parse(game_version.trim())?;
    let mut releases = metadata.releases(&game).await?;
    releases.sort_by(|a, b| compare_loader_versions(b.version.as_str(), a.version.as_str()));
    Ok(releases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::loader::{LoaderKind, LoaderVersion};
    use crate::testing::FakeLoaderMetadata;

    fn release(version: &str, stable: bool) -> LoaderRelease {
        LoaderRelease {
            version: LoaderVersion::parse(version).unwrap(),
            game_version: GameVersion::parse("26.2").unwrap(),
            stable,
        }
    }

    fn versions(releases: &[LoaderRelease]) -> Vec<&str> {
        releases.iter().map(|r| r.version.as_str()).collect()
    }

    #[tokio::test]
    async fn lists_newest_first_with_releases_above_their_betas() {
        let metadata = FakeLoaderMetadata {
            kind: LoaderKind::Quilt,
            releases: vec![
                release("0.20.0-beta.9", false),
                release("0.24.0", true),
                release("0.20.0-beta.10", false),
                release("0.20.0", true),
                release("0.19.5", true),
            ],
        };
        let listed = list_loader_versions("26.2", &metadata).await.unwrap();
        assert_eq!(
            versions(&listed),
            [
                "0.24.0",
                "0.20.0",
                "0.20.0-beta.10",
                "0.20.0-beta.9",
                "0.19.5"
            ]
        );
    }

    #[tokio::test]
    async fn rejects_an_invalid_game_version_and_passes_metadata_errors_through() {
        let metadata = FakeLoaderMetadata {
            kind: LoaderKind::Fabric,
            releases: vec![release("0.20.0", false)],
        };
        assert!(matches!(
            list_loader_versions("../26.2", &metadata).await,
            Err(ListLoaderVersionsError::InvalidGameVersion(_))
        ));
        assert!(matches!(
            list_loader_versions("1.8.9", &metadata).await,
            Err(ListLoaderVersionsError::Metadata(
                LoaderMetadataError::UnsupportedGameVersion(LoaderKind::Fabric, _)
            ))
        ));
    }
}
