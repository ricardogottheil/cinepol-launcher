# ADR 0017: Mod loader version requirements

## Status

Accepted.

## Context

A player updated every mod of the CINEPOL pack instance and the game no
longer started. Fabric refused to load: Architectury 21.2.14 and Fabric
Language Kotlin 1.14.4 need `fabricloader >=0.19.5`, and the instance ran
Fabric Loader 0.19.3.

- Mod catalogs (Modrinth, CurseForge) filter versions by game version and
  loader kind only (ADR 0013). The loader version a mod needs is written
  inside its jar, in `fabric.mod.json` (`depends.fabricloader`) or
  `quilt.mod.json` (`quilt_loader.depends`), so nothing caught it before the
  game did.
- The launcher could not change an instance's loader version.
- The CINEPOL instance is a packwiz pack that pins the loader, and every
  Play syncs it (ADR 0007), which reset the loader to the pack's version.

## Decision

- **Read the requirement from the jar.** A `ModJarInspector` port reads the
  `fabricloader` and `quilt_loader` requirements of a jar, and the required
  `forge` / `neoforge` dependencies of `META-INF/mods.toml` and
  `META-INF/neoforge.mods.toml` (size-capped metadata files, every one a jar
  ships, nested jars not opened). Raw control characters inside JSON strings
  are accepted, as Fabric accepts them (Entity Model Features ships a raw
  line break). Maven version ranges (`[47,)`, `(,48)`, `[1,2),[3,)`) become
  predicates; a bare version only recommends one and accepts any, and a
  server-only dependency is ignored. `LoaderRequirement` evaluates
  them with Fabric's predicate syntax: alternatives (a JSON list) where one
  must hold, each a set of space-separated predicates (`>=`, `<=`, `>`, `<`,
  `=`, `^`, `~`, `x` wildcards, `*`). Versions compare like the loader
  release list (ADR 0013's comparator, now in the domain), with missing
  release parts counted as zero (`0.19` is `0.19.0`), as Fabric reads them.
- **Never block on doubt.** A requirement the launcher cannot parse, a jar
  it cannot read, or a requirement on another loader kind (a Quilt instance
  is not held to `fabricloader` versions) is ignored; the loader still has
  the last word.
- **Check before writing and before launching.** Installing or updating a
  mod checks every jar after it is downloaded and verified, before it reaches
  `mods/`; launching checks the enabled jars in `mods/` first. Both fail with
  `loader_mismatch`, whose details name the instance, the loader, its version
  and each mod with its requirement.
- **Offer the upgrade.** `upgrade_loader` moves the instance to the newest
  stable release of its loader, for its game version and newer than its
  current one, that meets the requirements of the error and of the enabled
  jars in `mods/`; it never moves the loader back, and leaves a loader that
  already meets them alone. It only saves
  the instance; the next Play installs the loader (`not_installed`, then
  install). With no fitting stable release it fails with `loader_unavailable`
  and changes nothing.
- **Pack syncs keep a newer loader.** A Modrinth, CurseForge or packwiz update
  follows the pack's game version and loader (`Instance::follow_pack`),
  except that a newer version of the same loader is kept while the pack
  stays on the same game version and loader. A pack that moves to another
  game version, another loader or a newer loader version wins. A pack that
  moves its loader back on the same game version does not take the instance
  back with it.

## Consequences

- Players get the offer in the Mods tab, on the instance and on Home instead
  of a game that refuses to start.
- The CINEPOL pack can stay behind the loader a player needs; the pack still
  takes over when it moves on.
- Forge and NeoForge requirements are read from the ranges the jars
  declare; a range with an unresolved placeholder (`${...}`) is ignored.
- Launching reads the metadata of every enabled jar, a few kilobytes each,
  before the game starts.
