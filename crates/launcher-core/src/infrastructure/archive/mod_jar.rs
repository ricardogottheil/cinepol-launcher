//! Reads what a mod jar declares about its loader's version: the
//! `fabricloader` dependency of `fabric.mod.json`, the `quilt_loader`
//! dependency of `quilt.mod.json`, and the required `forge` / `neoforge`
//! dependencies of `META-INF/mods.toml` and `META-INF/neoforge.mods.toml`
//! (Maven version ranges, turned into version predicates). Only those
//! size-capped files are read; nested jars are not opened.

use std::collections::BTreeMap;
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
const FORGE_METADATA: &str = "META-INF/mods.toml";
const NEOFORGE_METADATA: &str = "META-INF/neoforge.mods.toml";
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

/// Every metadata file a jar ships (each loader reads its own); the name
/// comes from the first that gives one.
fn read_needs(jar: &Path) -> Result<JarLoaderNeeds, PackFileError> {
    let mut zip = open(jar)?;
    let mut found = JarLoaderNeeds::default();
    let mut add = |more: JarLoaderNeeds| {
        found.name = found.name.take().or(more.name);
        found.needs.extend(more.needs);
    };
    if let Some(bytes) = read_entry(&mut zip, jar, QUILT_METADATA)? {
        add(quilt_needs(&parse(jar, &bytes)?));
    }
    if let Some(bytes) = read_entry(&mut zip, jar, FABRIC_METADATA)? {
        add(fabric_needs(&parse(jar, &bytes)?));
    }
    for name in [NEOFORGE_METADATA, FORGE_METADATA] {
        if let Some(bytes) = read_entry(&mut zip, jar, name)? {
            add(forge_needs(&parse_toml(jar, &bytes)?));
        }
    }
    Ok(found)
}

fn parse_toml<T: for<'de> Deserialize<'de>>(jar: &Path, bytes: &[u8]) -> Result<T, PackFileError> {
    let text = std::str::from_utf8(bytes).map_err(|error| invalid(jar, error))?;
    toml::from_str(text).map_err(|error| invalid(jar, error))
}

#[derive(Deserialize)]
struct ForgeMods {
    #[serde(default)]
    mods: Vec<ForgeMod>,
    #[serde(default)]
    dependencies: BTreeMap<String, Vec<ForgeDependency>>,
}

#[derive(Deserialize)]
struct ForgeMod {
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct ForgeDependency {
    #[serde(rename = "modId")]
    mod_id: String,
    /// Forge's older flag; `type` replaces it.
    #[serde(default)]
    mandatory: Option<bool>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(rename = "versionRange", default)]
    version_range: Option<String>,
    #[serde(default)]
    side: Option<String>,
}

fn forge_needs(metadata: &ForgeMods) -> JarLoaderNeeds {
    let needs = metadata
        .dependencies
        .values()
        .flatten()
        .filter_map(|dependency| {
            let loader = match dependency.mod_id.as_str() {
                "forge" => LoaderKind::Forge,
                "neoforge" => LoaderKind::NeoForge,
                _ => return None,
            };
            let required = match &dependency.kind {
                Some(kind) => kind.eq_ignore_ascii_case("required"),
                None => dependency.mandatory.unwrap_or(true),
            };
            // The launcher runs the client: a server-only need is not its concern.
            let server_only = dependency
                .side
                .as_deref()
                .is_some_and(|side| side.eq_ignore_ascii_case("SERVER"));
            if !required || server_only {
                return None;
            }
            let range = dependency.version_range.as_deref().unwrap_or("");
            Some((loader, maven_range_alternatives(range)?))
        })
        .collect();
    JarLoaderNeeds {
        name: metadata
            .mods
            .iter()
            .find_map(|declared| declared.display_name.clone()),
        needs,
    }
}

/// A Maven version range (`[47,)`, `(,48)`, `[1.0,2.0)`, `[47.1.3]`, or a
/// union of them separated by commas) as version predicate alternatives. A
/// bare version only recommends one, so any version is accepted. `None`
/// when the range cannot be read (an unresolved `${...}` placeholder).
fn maven_range_alternatives(spec: &str) -> Option<Vec<String>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Some(vec!["*".to_owned()]);
    }
    if !spec.starts_with(['[', '(']) {
        return is_plain_version(spec).then(|| vec!["*".to_owned()]);
    }
    let mut alternatives = Vec::new();
    let mut rest = spec;
    while !rest.is_empty() {
        let open = rest.chars().next()?;
        if !matches!(open, '[' | '(') {
            return None;
        }
        let close_at = rest.find([']', ')'])?;
        let close = rest[close_at..].chars().next()?;
        alternatives.push(range_predicates(open, &rest[1..close_at], close)?);
        rest = rest[close_at + 1..].trim_start();
        if let Some(next) = rest.strip_prefix(',') {
            rest = next.trim_start();
            if rest.is_empty() {
                return None;
            }
        } else if !rest.is_empty() {
            return None;
        }
    }
    Some(alternatives)
}

fn range_predicates(open: char, inner: &str, close: char) -> Option<String> {
    let Some((low, high)) = inner.split_once(',') else {
        let exact = inner.trim();
        return (open == '[' && close == ']' && is_plain_version(exact))
            .then(|| format!("={exact}"));
    };
    let (low, high) = (low.trim(), high.trim());
    let mut predicates = Vec::new();
    if !low.is_empty() {
        let operator = if open == '[' { ">=" } else { ">" };
        predicates.push(format!(
            "{operator}{}",
            is_plain_version(low).then_some(low)?
        ));
    }
    if !high.is_empty() {
        let operator = if close == ']' { "<=" } else { "<" };
        predicates.push(format!(
            "{operator}{}",
            is_plain_version(high).then_some(high)?
        ));
    }
    Some(match predicates.is_empty() {
        true => "*".to_owned(),
        false => predicates.join(" "),
    })
}

fn is_plain_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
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
    serde_json::from_slice(&escape_control_in_strings(bytes)).map_err(|error| invalid(jar, error))
}

/// Escapes raw control characters (line breaks, tabs) inside JSON strings,
/// which strict JSON refuses but Fabric's own reader accepts and real mods
/// ship (Entity Model Features' description holds a raw line break).
fn escape_control_in_strings(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let (mut in_string, mut escaped) = (false, false);
    for &byte in bytes {
        if in_string && !escaped && byte < 0x20 {
            match byte {
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\t' => out.extend_from_slice(b"\\t"),
                other => out.extend_from_slice(format!("\\u{other:04x}").as_bytes()),
            }
            continue;
        }
        match (in_string, escaped, byte) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (_, _, b'"') => in_string = !in_string,
            _ => {}
        }
        out.push(byte);
    }
    out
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
    async fn reads_metadata_with_raw_control_characters_in_strings_like_fabric() {
        // Entity Model Features ships a description with a raw line break.
        let dir = tempfile::tempdir().unwrap();
        let body = "{\"id\":\"emf\",\"name\":\"EMF\",\n\"description\":\"CEM packs.\nWhile\tstill\",\n\"depends\":{\"fabricloader\":\">=0.19.3\"}}";
        let path = jar(dir.path(), "emf.jar", &[(FABRIC_METADATA, body)]);
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name.as_deref(), Some("EMF"));
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::Fabric, vec![">=0.19.3".to_owned()])]
        );
    }

    const FORGE_MODS_TOML: &str = r#"
modLoader="javafml"
loaderVersion="[65,)"
[[mods]]
modId="jei"
displayName="Just Enough Items"
version="${file.jarVersion}"
[[dependencies.jei]]
    modId="forge"
    mandatory=true
    versionRange="[65.1,)"
    ordering="NONE"
    side="BOTH"
[[dependencies.jei]]
    modId="minecraft"
    mandatory=true
    versionRange="[26.2,26.3)"
"#;

    #[tokio::test]
    async fn reads_the_forge_requirement_from_mods_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = jar(dir.path(), "jei.jar", &[(FORGE_METADATA, FORGE_MODS_TOML)]);
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(needs.name.as_deref(), Some("Just Enough Items"));
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::Forge, vec![">=65.1".to_owned()])]
        );
    }

    #[tokio::test]
    async fn reads_the_neoforge_requirement_and_skips_optional_and_server_ones() {
        let dir = tempfile::tempdir().unwrap();
        let body = r#"
[[mods]]
modId="sodium"
displayName="Sodium"
[[dependencies.sodium]]
    modId="neoforge"
    type="required"
    versionRange="[26.2.0.80,26.3)"
[[dependencies.sodium]]
    modId="neoforge"
    type="optional"
    versionRange="[99,)"
[[dependencies.sodium]]
    modId="neoforge"
    type="required"
    versionRange="[99,)"
    side="SERVER"
"#;
        let path = jar(dir.path(), "sodium.jar", &[(NEOFORGE_METADATA, body)]);
        let needs = ZipModJarInspector.loader_needs(&path).await.unwrap();
        assert_eq!(
            needs.needs,
            vec![(LoaderKind::NeoForge, vec![">=26.2.0.80 <26.3".to_owned()])]
        );
    }

    #[test]
    fn maven_ranges_become_version_predicates() {
        let read = |spec: &str| maven_range_alternatives(spec);
        assert_eq!(read("[47,)"), Some(vec![">=47".to_owned()]));
        assert_eq!(read("(,48)"), Some(vec!["<48".to_owned()]));
        assert_eq!(read("(47,48]"), Some(vec![">47 <=48".to_owned()]));
        assert_eq!(read("[47.1.3]"), Some(vec!["=47.1.3".to_owned()]));
        assert_eq!(
            read("[1,2),[3,)"),
            Some(vec![">=1 <2".to_owned(), ">=3".to_owned()])
        );
        // A bare version only recommends one: any version is accepted.
        assert_eq!(read("47.1"), Some(vec!["*".to_owned()]));
        assert_eq!(read(""), Some(vec!["*".to_owned()]));
        assert_eq!(read("${forge_version_range}"), None);
        assert_eq!(read("[47,"), None);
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
