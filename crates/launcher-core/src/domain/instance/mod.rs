//! Instances: isolated game directories with their own version, loader,
//! Java selection and launch settings.

mod names;
mod ports;
mod settings;

pub use names::{InstanceId, InstanceIdError, InstanceName, InstanceNameError};
pub use ports::{InstanceRepository, InstanceRepositoryError};
pub use settings::{
    EnvVars, GameVersion, GameVersionError, JavaSelection, JvmArgs, MAX_JVM_ARGS, MAX_MEMORY_MB,
    MIN_MEMORY_MB, MemorySettings, SettingsError, WindowSize,
};

use crate::domain::account::AccountId;
use crate::domain::loader::{LoaderSpec, compare_loader_versions};
use crate::domain::modpack::ModpackRef;

/// Who keeps an instance in sync besides the player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceOrigin {
    /// Created by the player from a version and a loader.
    Custom,
    /// The "Play on CINEPOL" instance; the launcher moves it to the recommended version.
    CinepolServer,
    /// Installed from a modpack, which may be updated later.
    Modpack(ModpackRef),
}

/// Launch settings an instance may override.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchSettings {
    pub java: JavaSelection,
    pub memory: MemorySettings,
    pub jvm_args: JvmArgs,
    /// `None` uses the game's default window.
    pub window: Option<WindowSize>,
    pub env: EnvVars,
    /// packwiz instances: sync the pack from its source before every launch.
    pub update_pack_on_launch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: InstanceId,
    pub name: InstanceName,
    pub game_version: GameVersion,
    pub loader: LoaderSpec,
    pub origin: InstanceOrigin,
    pub settings: LaunchSettings,
    /// Account to launch with when the player does not pick one.
    pub default_account: Option<AccountId>,
    /// Total time played, in seconds.
    pub playtime_secs: u64,
}

impl Instance {
    /// A new instance with default launch settings and no playtime.
    pub fn new(
        id: InstanceId,
        name: InstanceName,
        game_version: GameVersion,
        loader: LoaderSpec,
        origin: InstanceOrigin,
    ) -> Self {
        Self {
            id,
            name,
            game_version,
            loader,
            origin,
            settings: LaunchSettings::default(),
            default_account: None,
            playtime_secs: 0,
        }
    }

    /// Follows a pack's game version and loader. A newer version of the same
    /// loader the player moved to (for mods that need it) is kept while the
    /// pack stays on the same game version and loader; any other change of
    /// the pack wins.
    pub fn follow_pack(&mut self, game_version: GameVersion, loader: LoaderSpec) {
        let newer_kept = self.game_version == game_version
            && self.loader.kind() == loader.kind()
            && match (self.loader.version(), loader.version()) {
                (Some(mine), Some(pack)) => {
                    compare_loader_versions(mine.as_str(), pack.as_str()).is_gt()
                }
                _ => false,
            };
        self.game_version = game_version;
        if !newer_kept {
            self.loader = loader;
        }
    }

    /// Adds a finished session to the playtime, saturating instead of overflowing.
    pub fn record_playtime(&mut self, session_secs: u64) {
        self.playtime_secs = self.playtime_secs.saturating_add(session_secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn following(mine: (&str, LoaderSpec), pack: (&str, LoaderSpec)) -> Instance {
        let mut instance = Instance::new(
            InstanceId::parse("cinepol").unwrap(),
            InstanceName::parse("Cinepol").unwrap(),
            GameVersion::parse(mine.0).unwrap(),
            mine.1,
            InstanceOrigin::Custom,
        );
        instance.follow_pack(GameVersion::parse(pack.0).unwrap(), pack.1);
        instance
    }

    fn loader(kind: crate::domain::loader::LoaderKind, version: &str) -> LoaderSpec {
        LoaderSpec::new(
            kind,
            Some(crate::domain::loader::LoaderVersion::parse(version).unwrap()),
        )
        .unwrap()
    }

    #[test]
    fn a_pack_sync_keeps_the_newer_loader_the_player_moved_to() {
        use crate::domain::loader::LoaderKind::Fabric;
        // The CINEPOL pack pins Fabric 0.19.3; the player moved to 0.19.5.
        let kept = following(
            ("26.2", loader(Fabric, "0.19.5")),
            ("26.2", loader(Fabric, "0.19.3")),
        );
        assert_eq!(kept.loader, loader(Fabric, "0.19.5"));
        // The pack moving past the player wins.
        let newer_pack = following(
            ("26.2", loader(Fabric, "0.19.5")),
            ("26.2", loader(Fabric, "0.20.0")),
        );
        assert_eq!(newer_pack.loader, loader(Fabric, "0.20.0"));
    }

    #[test]
    fn a_pack_that_changes_game_version_or_loader_wins() {
        use crate::domain::loader::LoaderKind::{Fabric, Quilt};
        let new_game = following(
            ("26.2", loader(Fabric, "0.19.5")),
            ("26.3", loader(Fabric, "0.19.3")),
        );
        assert_eq!(new_game.loader, loader(Fabric, "0.19.3"));
        assert_eq!(new_game.game_version.as_str(), "26.3");
        let new_loader = following(
            ("26.2", loader(Fabric, "0.19.5")),
            ("26.2", loader(Quilt, "0.29.0")),
        );
        assert_eq!(new_loader.loader, loader(Quilt, "0.29.0"));
        let to_vanilla = following(
            ("26.2", loader(Fabric, "0.19.5")),
            ("26.2", LoaderSpec::vanilla()),
        );
        assert_eq!(to_vanilla.loader, LoaderSpec::vanilla());
    }

    #[test]
    fn new_instances_start_with_defaults_and_accumulate_playtime() {
        let mut instance = Instance::new(
            InstanceId::parse("cinepol").unwrap(),
            InstanceName::parse("CINEPOL").unwrap(),
            GameVersion::parse("26.2").unwrap(),
            LoaderSpec::vanilla(),
            InstanceOrigin::CinepolServer,
        );
        assert_eq!(instance.settings, LaunchSettings::default());
        assert_eq!(instance.settings.memory.max_mb(), 4096);
        instance.record_playtime(90);
        instance.record_playtime(u64::MAX);
        assert_eq!(instance.playtime_secs, u64::MAX);
    }
}
