//! Reads what a mod jar declares about its loader's version: the
//! `fabricloader` dependency of `fabric.mod.json` and the `quilt_loader`
//! dependency of `quilt.mod.json`. Only those size-capped files are read;
//! nested jars are not opened.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::mrpack::{blocking, invalid, open};
use crate::domain::loader::LoaderKind;
use crate::domain::modpack::PackFileError;
use crate::domain::mods::{JarLoaderNeeds, ModJarInspector};

const FABRIC_METADATA: &str = "fabric.mod.json";
const QUILT_METADATA: &str = "quilt.mod.json";
/// Mod metadata is a few kilobytes; anything larger is not read.
const MAX_METADATA_BYTES: u64 = 1024 * 1024;

/// [`ModJarInspector`] over the `zip` crate, on the blocking thread pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZipModJarInspector;

impl ModJarInspector for ZipModJarInspector {
    async fn loader_needs(&self, jar: &Path) -> Result<JarLoaderNeeds, PackFileError> {
        let path = jar.to_path_buf();
        blocking(jar, move || read_needs(&path)).await
    }

    async fn loader_needs_in(
        &self,
        mods_dir: &Path,
    ) -> Result<Vec<(String, JarLoaderNeeds)>, PackFileError> {
        let dir = mods_dir.to_path_buf();
        blocking(mods_dir, move || {
            let mut found = Vec::new();
            for jar in enabled_jars(&dir)? {
                let Some(filename) = jar.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                match read_needs(&jar) {
                    Ok(needs) => found.push((filename.to_owned(), needs)),
                    Err(error) => {
                        tracing::warn!(%filename, %error, "could not read a mod jar's metadata");
                    }
                }
            }
            Ok(found)
        })
        .await
    }
}

/// Regular `*.jar` files directly inside `dir`, by name; none when it is missing.
fn enabled_jars(dir: &Path) -> Result<Vec<PathBuf>, PackFileError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(invalid(dir, error)),
    };
    let mut jars: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("jar"))
        })
        .collect();
    jars.sort();
    Ok(jars)
}

/// Both metadata files when a jar ships both (each loader reads its own);
/// the name comes from the first that gives one.
fn read_needs(jar: &Path) -> Result<JarLoaderNeeds, PackFileError> {
    let mut zip = open(jar)?;
    let mut found = JarLoaderNeeds::default();
    if let Some(bytes) = read_entry(&mut zip, jar, QUILT_METADATA)? {
        found = quilt_needs(&parse(jar, &bytes)?);
    }
    if let Some(bytes) = read_entry(&mut zip, jar, FABRIC_METADATA)? {
        let fabric = fabric_needs(&parse(jar, &bytes)?);
        found.name = found.name.or(fabric.name);
        found.needs.extend(fabric.needs);
    }
    Ok(found)
}

fn read_entry(
    zip: &mut zip::ZipArchive<std::fs::File>,
    jar: &Path,
    name: &str,
) -> Result<Option<Vec<u8>>, PackFileError> {
    let entry = match zip.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(invalid(jar, error)),
    };
    let mut bytes = Vec::new();
    entry
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| invalid(jar, error))?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(invalid(jar, format!("{name} is too large")));
    }
    Ok(Some(bytes))
}

fn parse<T: for<'de> Deserialize<'de>>(jar: &Path, bytes: &[u8]) -> Result<T, PackFileError> {
    serde_json::from_slice(bytes).map_err(|error| invalid(jar, error))
}

#[derive(Deserialize)]
struct FabricMod {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    depends: serde_json::Map<String, Value>,
}

fn fabric_needs(metadata: &FabricMod) -> JarLoaderNeeds {
    JarLoaderNeeds {
        name: metadata.name.clone(),
        needs: metadata
            .depends
            .get("fabricloader")
            .and_then(version_strings)
            .map(|versions| vec![(LoaderKind::Fabric, versions)])
            .unwrap_or_default(),
    }
}

#[derive(Deserialize)]
struct QuiltMod {
    quilt_loader: QuiltLoader,
}

#[derive(Deserialize)]
struct QuiltLoader {
    #[serde(default)]
    metadata: Option<QuiltMetadata>,
    #[serde(default)]
    depends: Vec<Value>,
}

#[derive(Deserialize)]
struct QuiltMetadata {
    #[serde(default)]
    name: Option<String>,
}

fn quilt_needs(metadata: &QuiltMod) -> JarLoaderNeeds {
    let loader = &metadata.quilt_loader;
    let needs = loader
        .depends
        .iter()
        .filter_map(|dependency| {
            let object = dependency.as_object()?;
            let optional = object.get("optional").and_then(Value::as_bool) == Some(true);
            let on_loader = object.get("id").and_then(Value::as_str) == Some("quilt_loader");
            if optional || !on_loader {
                return None;
            }
            // A bare id (or no `versions`) accepts any version.
            let versions = match object.get("versions") {
                Some(versions) => version_strings(versions)?,
                None => Vec::new(),
            };
            Some((LoaderKind::Quilt, versions))
        })
        .collect();
    JarLoaderNeeds {
        name: loader.metadata.as_ref().and_then(|meta| meta.name.clone()),
        needs,
    }
}

/// A version string or a list of them; any other shape is not understood.
fn version_strings(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(single) => Some(vec![single.clone()]),
        Value::Array(list) => list
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::io::Write;

    use super::*;

    fn jar(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let path = dir.join(name);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (entry, body) in files {
            zip.start_file(*entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    const ARCHITECTURY: &str = r#"{
        "schemaVersion": 1, "id": "architectury", "version": "21.2.14",
        "name": "Architectury",
        "depends": { "minecraft": "~26.2", "fabricloader": ">=0.19.5", "fabric-api": "*" }
    }"#;

    #[tokio::test]
    async fn reads_the_fabric_loader_requirement() {
        let dir = tempfile::tempdir().unwrap();
        let path = jar(
            dir.path(),
            "architectury.jar",
            &[(FABRIC_METADATA, ARCHITECTURY)],
        );
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name.as_deref(), Some("Architectury"));
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::Fabric, vec![">=0.19.5".to_owned()])]
        );
    }

    #[tokio::test]
    async fn reads_a_list_of_alternatives() {
        let dir = tempfile::tempdir().unwrap();
        let body = r#"{"id":"x","depends":{"fabricloader":[">=0.20","0.18.x"]}}"#;
        let path = jar(dir.path(), "x.jar", &[(FABRIC_METADATA, body)]);
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name, None);
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::Fabric, vec![">=0.20".into(), "0.18.x".into()])]
        );
    }

    #[tokio::test]
    async fn reads_the_quilt_loader_requirement_and_skips_optional_ones() {
        let dir = tempfile::tempdir().unwrap();
        let body = r#"{"schema_version":1,"quilt_loader":{
            "id":"q","version":"1","metadata":{"name":"Quilted"},
            "depends":["minecraft",
                {"id":"quilt_loader","versions":">=0.30.0"},
                {"id":"quilt_loader","versions":">=9","optional":true}]}}"#;
        let path = jar(dir.path(), "q.jar", &[(QUILT_METADATA, body)]);
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name.as_deref(), Some("Quilted"));
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::Quilt, vec![">=0.30.0".to_owned()])]
        );
    }

    #[tokio::test]
    async fn a_jar_with_both_metadata_files_declares_both_requirements() {
        let dir = tempfile::tempdir().unwrap();
        let quilt = r#"{"quilt_loader":{"id":"q","metadata":{"name":"Both"},
            "depends":[{"id":"quilt_loader","versions":">=0.30.0"}]}}"#;
        let path = jar(
            dir.path(),
            "both.jar",
            &[(QUILT_METADATA, quilt), (FABRIC_METADATA, ARCHITECTURY)],
        );
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name.as_deref(), Some("Both"));
        assert_eq!(
            needs.needs,
            vec![
                (LoaderKind::Quilt, vec![">=0.30.0".to_owned()]),
                (LoaderKind::Fabric, vec![">=0.19.5".to_owned()]),
            ]
        );
    }

    #[tokio::test]
    async fn a_jar_without_metadata_declares_nothing_and_a_broken_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let plain = jar(dir.path(), "plain.jar", &[("a.class", "x")]);
        assert_eq!(
            ZipModJarInspector.loader_needs(&plain).await.unwrap(),
            JarLoaderNeeds::default()
        );
        let broken = jar(dir.path(), "broken.jar", &[(FABRIC_METADATA, "{ not json")]);
        assert!(ZipModJarInspector.loader_needs(&broken).await.is_err());
        let not_zip = dir.path().join("text.jar");
        std::fs::write(&not_zip, "not a zip").unwrap();
        assert!(ZipModJarInspector.loader_needs(&not_zip).await.is_err());
    }

    #[tokio::test]
    async fn scans_only_enabled_jars_and_skips_unreadable_ones() {
        let dir = tempfile::tempdir().unwrap();
        jar(
            dir.path(),
            "architectury.jar",
            &[(FABRIC_METADATA, ARCHITECTURY)],
        );
        jar(
            dir.path(),
            "off.jar.disabled",
            &[(FABRIC_METADATA, ARCHITECTURY)],
        );
        std::fs::write(dir.path().join("broken.jar"), "not a zip").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        let found = ZipModJarInspector
            .loader_needs_in(dir.path())
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "architectury.jar");
        let missing = ZipModJarInspector
            .loader_needs_in(&dir.path().join("nope"))
            .await
            .unwrap();
        assert!(missing.is_empty());
    }
}
