import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AccountDto,
  AccountPolicyDto,
  AccountsDto,
  AppError,
  AppInfo,
  AppUpdateStatusDto,
  CapeDto,
  Commands,
  CommunityServerDto,
  DeviceCodeDto,
  DiagnosticDto,
  DiagnosticStateDto,
  ErrorCode,
  Events,
  GameVersionsDto,
  HopDto,
  HopZoneDto,
  InstalledModDto,
  InstallSummaryDto,
  InstanceDto,
  InstanceSettingsDto,
  IssueKindDto,
  JavaChoiceDto,
  JavaKindDto,
  LatencyStatsDto,
  LaunchOutcomeDto,
  LoaderMismatchDetails,
  LoaderReleaseDto,
  LogLevelDto,
  LogLineDto,
  ManualDownloadsDto,
  ManualFileDto,
  ModEntryDto,
  ModInstallPreviewDto,
  ModOriginDto,
  ModPageDto,
  ModpackCatalogsDto,
  ModpackDetailsDto,
  ModpackExportDto,
  ModpackInstallDto,
  ModpackPageDto,
  ModpackSummaryDto,
  ModpackUpdateDto,
  ModpackVersionDto,
  ModSummaryDto,
  ModUpdateDto,
  ModUpdatesDto,
  PackFilesDto,
  PackwizInstallDto,
  PackwizUpdateDto,
  PlannedModDto,
  PremiumNameDto,
  ProgressEvent,
  ProgressStageDto,
  ProgressUnitDto,
  SavedServerDto,
  SavedServerFormDto,
  ServerConfigDto,
  ServerDto,
  ServerEditDto,
  ServerListDto,
  ServerStatusDto,
  SharedReportDto,
  SkinDto,
  VerdictDto,
} from "./bindings";

/**
 * The only module that talks to the backend. Components and hooks call these
 * typed functions; they never import `bindings.ts` or `@tauri-apps/api/core`.
 */

export type {
  AccountDto,
  AccountPolicyDto,
  AccountsDto,
  AppInfo,
  AppUpdateStatusDto,
  CapeDto,
  CommunityServerDto,
  DeviceCodeDto,
  DiagnosticDto,
  DiagnosticStateDto,
  ErrorCode,
  GameVersionsDto,
  HopDto,
  HopZoneDto,
  InstalledModDto,
  InstallSummaryDto,
  InstanceDto,
  InstanceSettingsDto,
  IssueKindDto,
  JavaChoiceDto,
  JavaKindDto,
  LatencyStatsDto,
  LaunchOutcomeDto,
  LoaderMismatchDetails,
  LoaderReleaseDto,
  LogLevelDto,
  LogLineDto,
  ManualDownloadsDto,
  ManualFileDto,
  ModEntryDto,
  ModInstallPreviewDto,
  ModOriginDto,
  ModPageDto,
  ModpackCatalogsDto,
  ModpackDetailsDto,
  ModpackExportDto,
  ModpackInstallDto,
  ModpackPageDto,
  ModpackSummaryDto,
  ModpackUpdateDto,
  ModpackVersionDto,
  ModSummaryDto,
  ModUpdateDto,
  ModUpdatesDto,
  PackFilesDto,
  PackwizInstallDto,
  PackwizUpdateDto,
  PlannedModDto,
  PremiumNameDto,
  ProgressEvent,
  ProgressStageDto,
  ProgressUnitDto,
  SavedServerDto,
  SavedServerFormDto,
  ServerConfigDto,
  ServerDto,
  ServerEditDto,
  ServerListDto,
  ServerStatusDto,
  SharedReportDto,
  SkinDto,
  VerdictDto,
};

/** Backend error codes plus the one the client raises on its own. */
export type ClientErrorCode = ErrorCode | "ipc_unavailable";

const BACKEND_CODES = {
  cancelled: true,
  invalid_input: true,
  not_found: true,
  already_exists: true,
  no_account: true,
  premium_required: true,
  not_installed: true,
  network: true,
  java_unavailable: true,
  already_running: true,
  server_unreachable: true,
  session_expired: true,
  sign_in_refused: true,
  not_entitled: true,
  app_not_approved: true,
  invalid_skin: true,
  skin_rejected: true,
  cape_not_owned: true,
  too_many_changes: true,
  keychain_unavailable: true,
  microsoft_not_configured: true,
  loader_unavailable: true,
  unverified_file: true,
  rate_limited: true,
  invalid_modpack: true,
  catalog_not_configured: true,
  updates_not_configured: true,
  update_changed: true,
  update_failed: true,
  no_mod_loader: true,
  mod_incompatible: true,
  no_compatible_version: true,
  mod_up_to_date: true,
  too_many_dependencies: true,
  manual_download: true,
  mod_backup_kept: true,
  report_rejected: true,
  loader_mismatch: true,
  internal: true,
} as const satisfies Record<ErrorCode, true>;

/** A failed command. Switch on `code`; `message` is for logs only. */
export class IpcError extends Error {
  readonly code: ClientErrorCode;
  readonly details: string | undefined;
  /**
   * The backend's `cause`: the failure behind this one, when it sent one.
   * Named apart because `Error.cause` already exists and holds any value.
   */
  readonly causeCode: ClientErrorCode | undefined;
  /** With `loader_mismatch`: the loader and the mods that need another version of it. */
  readonly loader: LoaderMismatchDetails | undefined;

  constructor(
    code: ClientErrorCode,
    message: string,
    details?: string,
    causeCode?: ClientErrorCode,
    loader?: LoaderMismatchDetails,
  ) {
    super(message);
    this.name = "IpcError";
    this.code = code;
    this.details = details;
    this.causeCode = causeCode;
    this.loader = loader;
  }
}

function isAppError(value: unknown): value is AppError {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return (
    typeof candidate.code === "string" &&
    Object.hasOwn(BACKEND_CODES, candidate.code) &&
    typeof candidate.message === "string"
  );
}

/** Normalizes anything a command rejects with into an `IpcError`. */
export function toIpcError(error: unknown): IpcError {
  if (error instanceof IpcError) return error;
  if (isAppError(error)) {
    const cause =
      error.cause !== undefined && Object.hasOwn(BACKEND_CODES, error.cause)
        ? error.cause
        : undefined;
    return new IpcError(error.code, error.message, error.details, cause, error.loader);
  }
  return new IpcError("internal", error instanceof Error ? error.message : String(error));
}

type ArgsOf<K extends keyof Commands> =
  Commands[K]["args"] extends Record<string, never> ? [] : [Commands[K]["args"]];

function unavailable(command: string): IpcError {
  return new IpcError("ipc_unavailable", `The desktop backend is not available (${command})`);
}

async function call<K extends keyof Commands>(
  command: K,
  ...args: ArgsOf<K>
): Promise<Commands[K]["result"]> {
  if (!isTauri()) throw unavailable(command);
  try {
    return await invoke<Commands[K]["result"]>(command, args[0]);
  } catch (error) {
    throw toIpcError(error);
  }
}

function channel<T>(onMessage: (message: T) => void): Channel<T> {
  const created = new Channel<T>();
  created.onmessage = onMessage;
  return created;
}

export function getAppInfo(): Promise<AppInfo> {
  return call("get_app_info");
}

/** Whether a newer launcher release is available. */
export function checkAppUpdate(): Promise<AppUpdateStatusDto> {
  return call("check_app_update");
}

/** A long operation started from the UI. */
export interface RunningOperation<T = void> {
  operationId: string;
  /** Resolves with the result; rejects with an `IpcError` (code `cancelled` after `cancel`). */
  done: Promise<T>;
  /** Requests cancellation. Resolves `false` when the operation already finished. */
  cancel: () => Promise<boolean>;
}

function startOperation<T>(
  command: keyof Commands,
  run: (operationId: string) => Promise<T>,
): RunningOperation<T> {
  const operationId = crypto.randomUUID();
  const cancel = () => call("cancel_operation", { operationId });
  if (!isTauri()) {
    return { operationId, done: Promise.reject(unavailable(command)), cancel };
  }
  return { operationId, done: run(operationId), cancel };
}

export interface ProgressDemoOptions {
  steps: number;
  intervalMs: number;
  onProgress: (event: ProgressEvent) => void;
}

export function runProgressDemo({
  steps,
  intervalMs,
  onProgress,
}: ProgressDemoOptions): RunningOperation {
  return startOperation("run_progress_demo", (operationId) =>
    call("run_progress_demo", {
      operationId,
      steps,
      intervalMs,
      onProgress: channel(onProgress),
    }).then(() => undefined),
  );
}

/**
 * Downloads, verifies and installs `version`, then restarts the launcher.
 * Refused (`already_running`) while a game installs or runs.
 */
export function installAppUpdate(
  version: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation {
  return startOperation("install_app_update", (operationId) =>
    call("install_app_update", {
      operationId,
      version,
      onProgress: channel(onProgress),
    }).then(() => undefined),
  );
}

export function listAccounts(): Promise<AccountsDto> {
  return call("list_accounts");
}

export function createOfflineAccount(username: string): Promise<AccountDto> {
  return call("create_offline_account", { username });
}

/** What the Accounts screen may offer in this build. */
export function getAccountPolicy(): Promise<AccountPolicyDto> {
  return call("get_account_policy");
}

/**
 * Signs in with Microsoft. `onCode` receives the code the player types at the
 * shown address; cancel the returned operation to stop waiting.
 */
export function loginMicrosoft(
  onCode: (code: DeviceCodeDto) => void,
): RunningOperation<AccountDto> {
  return startOperation("login_microsoft", (operationId) =>
    call("login_microsoft", { operationId, onCode: channel(onCode) }),
  );
}

/** Removes an account and its stored tokens. */
export function removeAccount(accountId: string): Promise<null> {
  return call("remove_account", { accountId });
}

/** The account's skin as a data URL, or `null` when it has none. */
export function getAccountSkin(accountId: string): Promise<SkinDto | null> {
  return call("get_account_skin", { accountId });
}

/** Uploads a skin (base64 PNG) to a Microsoft account. Sent once, never retried. */
export function changeAccountSkin(
  accountId: string,
  pngBase64: string,
  variant: "classic" | "slim",
): Promise<null> {
  return call("change_account_skin", { accountId, pngBase64, variant });
}

/** The capes a Microsoft account owns, read live from Mojang. */
export function listAccountCapes(accountId: string): Promise<CapeDto[]> {
  return call("list_account_capes", { accountId });
}

/** Reads the account's name and skin again from Mojang and stores them. */
export function refreshAccountProfile(accountId: string): Promise<AccountDto> {
  return call("refresh_account_profile", { accountId });
}

/** Wears an owned cape, or none for `null`. */
export function setAccountCape(accountId: string, capeId: string | null): Promise<null> {
  return call("set_account_cape", { accountId, capeId });
}

/** Whether a premium account owns the name (`unknown` when the lookup failed). */
export function checkPremiumName(username: string): Promise<PremiumNameDto> {
  return call("check_premium_name", { username });
}

export async function setActiveAccount(accountId: string): Promise<void> {
  await call("set_active_account", { accountId });
}

export function listGameVersions(includeSnapshots: boolean): Promise<GameVersionsDto> {
  return call("list_game_versions", { includeSnapshots });
}

export function listInstances(): Promise<InstanceDto[]> {
  return call("list_instances");
}

/** Loaders an instance can be created with in this version of the launcher. */
export type InstanceLoader = "vanilla" | "fabric" | "quilt" | "forge" | "neoforge";

export interface NewInstanceRequest {
  name: string;
  gameVersion: string;
  loader: InstanceLoader;
  /** Required for every loader but vanilla, `null` for vanilla. */
  loaderVersion: string | null;
}

export function createInstance(request: NewInstanceRequest): Promise<InstanceDto> {
  return call("create_instance", { ...request });
}

/** A loader's releases for a game version, newest first. */
export function listLoaderVersions(
  loader: Exclude<InstanceLoader, "vanilla">,
  gameVersion: string,
): Promise<LoaderReleaseDto[]> {
  return call("list_loader_versions", { loader, gameVersion });
}

export function installInstance(
  instanceId: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<InstallSummaryDto> {
  return startOperation("install_instance", (operationId) =>
    call("install_instance", { operationId, instanceId, onProgress: channel(onProgress) }),
  );
}

/**
 * Starts the game; resolves when it exits. Output arrives through `onLog`.
 * With `joinServer` (`host[:port]`) it connects to that server.
 */
export function launchInstance(
  instanceId: string,
  onLog: (line: LogLineDto) => void,
  joinServer: string | null = null,
): Promise<LaunchOutcomeDto> {
  if (!isTauri()) return Promise.reject(unavailable("launch_instance"));
  return call("launch_instance", { instanceId, joinServer, onLog: channel(onLog) });
}

/** The servers the player saved next to CINEPOL. */
export function listSavedServers(): Promise<SavedServerDto[]> {
  return call("list_saved_servers");
}

/** Adds a server (`id: null`) or changes a saved one. */
export function saveServer(form: SavedServerFormDto): Promise<SavedServerDto> {
  return call("save_server", { form });
}

export function removeSavedServer(serverId: string): Promise<null> {
  return call("remove_saved_server", { serverId });
}

/** The live status of any server address. */
export function pingServer(address: string): Promise<ServerStatusDto> {
  return call("ping_server", { address });
}

/**
 * Diagnoses the connection to `address` for `durationSecs` (60, 300 or 600).
 * `onUpdate` receives the diagnosis about once per second; `cancel` stops it
 * early and `done` still resolves with what was measured.
 */
export function diagnoseServer(
  address: string,
  durationSecs: number,
  onUpdate: (diagnostic: DiagnosticDto) => void,
): RunningOperation<DiagnosticDto> {
  return startOperation("diagnose_server", (operationId) =>
    call("diagnose_server", { operationId, address, durationSecs, onUpdate: channel(onUpdate) }),
  );
}

/** Uploads a diagnosis report to pastes.dev and returns its link. */
export function shareDiagnosticReport(content: string): Promise<SharedReportDto> {
  return call("share_diagnostic_report", { content });
}

/** Uploads what a crash left behind, without secrets, and returns its link. */
export function shareCrashReport(
  instanceId: string,
  exitCode: number | null,
  crashReport: string | null,
  jvmCrashLog: string | null,
): Promise<SharedReportDto> {
  return call("share_crash_report", { instanceId, exitCode, crashReport, jvmCrashLog });
}

export function killInstance(instanceId: string): Promise<boolean> {
  return call("kill_instance", { instanceId });
}

/** Opens one of the instance's crash reports with the system's default app. */
export async function openCrashReport(instanceId: string, fileName: string): Promise<void> {
  await call("open_crash_report", { instanceId, fileName });
}

/** Opens the folder with the launcher's log and each game's output. */
export async function openLogsFolder(): Promise<void> {
  await call("open_logs_folder");
}

/** Opens the `hs_err_pid*.log` the JVM wrote in the instance's game folder. */
export async function openJvmCrashLog(instanceId: string, fileName: string): Promise<void> {
  await call("open_jvm_crash_log", { instanceId, fileName });
}

/** Opens the instance's game folder (mods, saves) in the system's file manager. */
export async function openInstanceFolder(instanceId: string): Promise<void> {
  await call("open_instance_folder", { instanceId });
}

/** Deletes an instance and its whole folder, worlds included. */
export async function deleteInstance(instanceId: string): Promise<void> {
  await call("delete_instance", { instanceId });
}

/** Copies an instance, worlds included, under a new name. */
export function duplicateInstance(instanceId: string, name: string): Promise<InstanceDto> {
  return call("duplicate_instance", { instanceId, name });
}

export function getInstanceSettings(instanceId: string): Promise<InstanceSettingsDto> {
  return call("get_instance_settings", { instanceId });
}

/** Saves every editable value at once; rejects with `invalid_input` when one is invalid. */
export function updateInstanceSettings(
  instanceId: string,
  settings: InstanceSettingsDto,
): Promise<InstanceSettingsDto> {
  return call("update_instance_settings", { instanceId, settings });
}

/**
 * Moves the instance to the newest stable loader release its mods accept,
 * given the requirements of a `loader_mismatch` error; the next launch
 * installs it.
 */
export function upgradeLoader(instanceId: string, requirements: string[]): Promise<InstanceDto> {
  return call("upgrade_loader", { instanceId, requirements });
}

/** Asks for a Java executable; `null` when the picker is closed. */
export function pickJavaExecutable(): Promise<string | null> {
  return call("pick_java_executable");
}

/** The modpack catalogs the launcher can search. */
export type ModpackCatalog = "modrinth" | "curseforge";

/** The catalog a summary came from (`ModpackSummaryDto.source`). */
export function asCatalog(source: string): ModpackCatalog {
  return source === "curseforge" ? "curseforge" : "modrinth";
}

export interface ModpackSearch {
  source: ModpackCatalog;
  query: string;
  gameVersion: string | null;
  loader: Exclude<InstanceLoader, "vanilla"> | null;
  /** Zero-based. */
  page: number;
  pageSize: number;
}

/** One page of modpacks from `search.source`. */
export function searchModpacks(search: ModpackSearch): Promise<ModpackPageDto> {
  return call("search_modpacks", { ...search });
}

/** Which catalogs this build can use (CurseForge needs a build-time key). */
export function getModpackCatalogs(): Promise<ModpackCatalogsDto> {
  return call("get_modpack_catalogs");
}

/** A modpack and its versions, newest first. */
export function getModpack(source: ModpackCatalog, project: string): Promise<ModpackDetailsDto> {
  return call("get_modpack", { source, project });
}

/** Installs a modpack version into a new instance, game and loader included. */
export function installModpack(
  source: ModpackCatalog,
  project: string,
  version: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<ModpackInstallDto> {
  return startOperation("install_modpack", (operationId) =>
    call("install_modpack", {
      operationId,
      source,
      project,
      version,
      onProgress: channel(onProgress),
    }),
  );
}

/** Asks for a CurseForge pack zip and installs it; resolves `null` when the picker is closed. */
export function importCurseForgeZip(
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<ModpackInstallDto | null> {
  return startOperation("import_curseforge_zip", (operationId) =>
    call("import_curseforge_zip", { operationId, onProgress: channel(onProgress) }),
  );
}

/** Asks for a `.mrpack` file and installs it; resolves `null` when the picker is closed. */
export function importMrpack(
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<ModpackInstallDto | null> {
  return startOperation("import_mrpack", (operationId) =>
    call("import_mrpack", { operationId, onProgress: channel(onProgress) }),
  );
}

/** Updates a modpack instance to its newest version, keeping the player's changes. */
export function updateModpack(
  instanceId: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<ModpackUpdateDto> {
  return startOperation("update_modpack", (operationId) =>
    call("update_modpack", { operationId, instanceId, onProgress: channel(onProgress) }),
  );
}

/** Asks where to save and exports the instance; resolves `null` when the picker is closed. */
export function exportMrpack(instanceId: string): Promise<ModpackExportDto | null> {
  return call("export_mrpack", { instanceId });
}

export interface ModSearch {
  instanceId: string;
  /** The catalog to search; installs and updates follow each mod's own. */
  source: ModpackCatalog;
  query: string;
  /** Zero-based. */
  page: number;
  pageSize: number;
}

/** One page of mods from a catalog that run on the instance's game version and loader. */
export function searchMods(search: ModSearch): Promise<ModPageDto> {
  return call("search_mods", { ...search });
}

/** What installing a mod would write: the mod first, then the dependencies it brings. */
export function previewModInstall(
  instanceId: string,
  project: string,
): Promise<ModInstallPreviewDto> {
  return call("preview_mod_install", { instanceId, project });
}

/** Installs a mod and its required dependencies into the instance. */
export function installMod(
  instanceId: string,
  project: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<InstalledModDto[]> {
  return startOperation("install_mod", (operationId) =>
    call("install_mod", { operationId, instanceId, project, onProgress: channel(onProgress) }),
  );
}

/** Replaces an installed mod with its newest compatible version. */
export function updateMod(
  instanceId: string,
  project: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<InstalledModDto[]> {
  return startOperation("update_mod", (operationId) =>
    call("update_mod", { operationId, instanceId, project, onProgress: channel(onProgress) }),
  );
}

/** Every jar in the instance's `mods/` folder, sorted by title. */
export function listInstanceMods(instanceId: string): Promise<ModEntryDto[]> {
  return call("list_instance_mods", { instanceId });
}

/** Turns a mod on or off (`ModEntryDto.filename`). */
export async function setModEnabled(
  instanceId: string,
  filename: string,
  enabled: boolean,
): Promise<void> {
  await call("set_mod_enabled", { instanceId, filename, enabled });
}

/** Removes a mod, and with `removeOrphans` the dependencies nothing else needs; resolves the files removed. */
export function removeMod(
  instanceId: string,
  filename: string,
  removeOrphans: boolean,
): Promise<string[]> {
  return call("remove_mod", { instanceId, filename, removeOrphans });
}

/** The installed mods that have a newer compatible version, and those that could not be checked. */
export function checkModUpdates(instanceId: string): Promise<ModUpdatesDto> {
  return call("check_mod_updates", { instanceId });
}

/** Installs the packwiz pack at an https `pack.toml` URL, game and loader included. */
export function installPackwiz(
  url: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<PackwizInstallDto> {
  return startOperation("install_packwiz", (operationId) =>
    call("install_packwiz", { operationId, url, onProgress: channel(onProgress) }),
  );
}

/** Asks for a local `pack.toml` and installs it; resolves `null` when the picker is closed. */
export function importPackwiz(
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<PackwizInstallDto | null> {
  return startOperation("import_packwiz", (operationId) =>
    call("import_packwiz", { operationId, onProgress: channel(onProgress) }),
  );
}

/** Syncs a packwiz instance with its pack, keeping the player's changes. */
export function updatePackwiz(
  instanceId: string,
  onProgress: (event: ProgressEvent) => void,
): RunningOperation<PackwizUpdateDto> {
  return startOperation("update_packwiz", (operationId) =>
    call("update_packwiz", { operationId, instanceId, onProgress: channel(onProgress) }),
  );
}

/** Installs pending manual downloads found in the Downloads folder. */
export function checkManualDownloads(instanceId: string): Promise<ManualDownloadsDto> {
  return call("check_manual_downloads", { instanceId });
}

/** An instance's multiplayer servers (`servers.dat`). */
export function listServers(instanceId: string): Promise<ServerListDto> {
  return call("list_servers", { instanceId });
}

/** Applies one change to the server list; refused while the game runs. */
export function editServerList(instanceId: string, change: ServerEditDto): Promise<ServerListDto> {
  return call("edit_server_list", { instanceId, change });
}

/** Subscribes to an app-wide event; resolves to the unsubscribe function. */
export async function onEvent<E extends keyof Events>(
  event: E,
  handler: (payload: Events[E]) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<Events[E]>(event, ({ payload }) => handler(payload));
}

export function getServerConfig(): Promise<ServerConfigDto> {
  return call("get_server_config");
}

export interface PlayOnCinepolOptions {
  onProgress: (event: ProgressEvent) => void;
  onLog: (line: LogLineDto) => void;
  /** A community server's address; the main server when left out. */
  server?: string;
}

/** Prepares, installs and launches the CINEPOL instance; `cancel` stops either phase. */
export function playOnCinepol({
  onProgress,
  onLog,
  server,
}: PlayOnCinepolOptions): RunningOperation<LaunchOutcomeDto> {
  return startOperation("play_on_cinepol", (operationId) =>
    call("play_on_cinepol", {
      operationId,
      onProgress: channel(onProgress),
      onLog: channel(onLog),
      server: server ?? null,
    }),
  );
}

/** Opens a community link in the system browser (the capability limits the domains). */
export async function openExternal(url: string): Promise<void> {
  if (!isTauri()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  try {
    await openUrl(url);
  } catch (error) {
    throw toIpcError(error);
  }
}
