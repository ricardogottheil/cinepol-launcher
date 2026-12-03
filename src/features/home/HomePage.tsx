import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import serverBanner from "../../assets/worlds/cinepol-recursos.webp";
import { Button, plateLinkClass } from "../../components/ui/Button";
import { Readout } from "../../components/ui/Readout";
import { SignalControl } from "../../components/ui/SignalControl";
import { SpecSheet } from "../../components/ui/SpecSheet";
import { StatusLamp } from "../../components/ui/StatusLamp";
import { WorldFrame } from "../../components/ui/WorldFrame";
import type { InstanceDto } from "../../ipc/client";
import { useAccounts } from "../accounts/useAccounts";
import { CINEPOL_SESSION, useActivityStore, useInstanceActivity } from "../instances/activityStore";
import { CrashNotice } from "../instances/CrashNotice";
import { splitPlaytime } from "../instances/formatPlaytime";
import { InstallProgress, InstanceStatus, PlayControl } from "../instances/InstanceActivity";
import { LoaderMismatchNotice } from "../instances/LoaderMismatchNotice";
import { ProgressMeter } from "../instances/ProgressMeter";
import { useInstanceSession } from "../instances/useInstanceSession";
import { instancesKey, useInstances } from "../instances/useInstances";
import { bundledConfigDto, useServerConfig } from "../server/useServer";
import { serverLamp } from "../servers/serverLamp";
import { useSavedServers, useServerPing } from "../servers/useSavedServers";
import { PlayWith } from "./PlayWith";

const plateLink = plateLinkClass;

/** One instance: its name opens its page, then what it runs and Play. */
function HomeInstanceRow({ instance }: { instance: InstanceDto }) {
  const { t } = useTranslation();
  const session = useInstanceSession(instance);
  const loader = t(`instances.loaders.${instance.loader}`, { defaultValue: instance.loader });
  const played =
    instance.playtimeSecs > 0
      ? t("instances.playtime", splitPlaytime(instance.playtimeSecs))
      : t("home.instances.neverPlayed");
  return (
    // The hover plate bleeds past the text while the rules stay on the column.
    <li className="relative isolate flex flex-col gap-3 border-b border-hairline py-4 before:absolute before:inset-y-0 before:-inset-x-4 before:-z-10 before:bg-panel before:opacity-0 before:transition-opacity before:duration-[160ms] before:ease-settle hover:before:opacity-100">
      <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <div className="flex min-w-0 flex-col gap-1">
          <Link
            to="/instances/$instanceId"
            params={{ instanceId: instance.id }}
            className="display-md text-silk no-underline"
          >
            {instance.name}
          </Link>
          <span data-readout className="readout-sm text-engrave">
            {[loader, instance.gameVersion, played].join(" · ")}
          </span>
        </div>
        <PlayControl instance={instance} session={session} />
      </div>
      <InstallProgress session={session} />
      <InstanceStatus session={session} pendingFilesHint />
    </li>
  );
}

/** The player's instances, or an empty state. */
function HomeInstances() {
  const { t } = useTranslation();
  const instances = useInstances();
  if (!instances.data || instances.data.length === 0) {
    return (
      <p className="mt-6 mb-0 border-t border-hairline pt-6 text-silk-dim">
        {t("home.instances.empty")}
      </p>
    );
  }
  return (
    <ul className="mt-6 mb-0 list-none border-t border-hairline p-0">
      {instances.data.map((instance) => (
        <HomeInstanceRow key={instance.id} instance={instance} />
      ))}
    </ul>
  );
}

/**
 * The signal control and what follows a press: install progress, the running
 * game and errors. The game log stays on the instance page, never on Home.
 */
function QuickPlay({ recommended }: { recommended: string }) {
  const { t } = useTranslation();
  const { activity, error, lastExit, logs, loaderMismatch } = useInstanceActivity(CINEPOL_SESSION);
  const playCinepol = useActivityStore((state) => state.playCinepol);
  const clearLoaderMismatch = useActivityStore((state) => state.clearLoaderMismatch);
  const mismatch = error === "loader_mismatch" ? loaderMismatch : null;
  const queryClient = useQueryClient();
  const previousKind = useRef(activity.kind);

  // The session creates the CINEPOL instance and updates its playtime: refresh
  // the list once the game starts and once the session ends.
  useEffect(() => {
    const previous = previousKind.current;
    previousKind.current = activity.kind;
    if (previous !== activity.kind && activity.kind !== "installing") {
      void queryClient.invalidateQueries({ queryKey: instancesKey });
    }
  }, [activity.kind, queryClient]);

  // A Play on CINEPOL session installs or runs; only those can be stopped.
  const cancel = "cancel" in activity ? activity.cancel : undefined;

  return (
    <div data-enter-control className="mt-8 flex flex-col gap-4">
      {activity.kind === "idle" ? (
        <div className="flex flex-wrap items-end gap-x-8 gap-y-4">
          <SignalControl
            label={t("home.play")}
            detail={t("home.gameVersion", { version: recommended })}
            onPress={() => void playCinepol()}
          />
          <PlayWith />
        </div>
      ) : (
        <div className="flex flex-col gap-3 rounded-control border border-hairline-lit p-4">
          <div className="flex items-center justify-between gap-4">
            <span className="plate text-silk">
              {activity.kind === "running"
                ? t("home.session.playing")
                : t(
                    `stages.${activity.kind === "installing" ? (activity.stage ?? "metadata") : "metadata"}`,
                  )}
            </span>
            <Button onClick={() => void cancel?.()} disabled={!cancel}>
              {activity.kind === "running" ? t("instances.stop") : t("instances.cancel")}
            </Button>
          </div>
          {activity.kind === "installing" ? (
            <ProgressMeter
              label={t("home.play")}
              done={activity.done}
              total={activity.total}
              unit={activity.unit}
            />
          ) : null}
        </div>
      )}
      <div role="status" className="text-[0.875rem]">
        {mismatch ? (
          <LoaderMismatchNotice
            details={mismatch}
            onUpgraded={() => clearLoaderMismatch(mismatch.instanceId)}
          />
        ) : error ? (
          <>
            <span className="text-stale">{t(`errors.${error}`)}</span>
            {error === "session_expired" ? (
              <Link to="/profile/new" className="ml-3 text-silk underline">
                {t("home.signInAgain")}
              </Link>
            ) : null}
          </>
        ) : lastExit?.crashed ? (
          <CrashNotice outcome={lastExit} lines={logs} />
        ) : null}
      </div>
    </div>
  );
}

/** One server in the Home list: its name and address, then its live reading. */
function HomeServerRow({
  name,
  address,
  showMotd = false,
}: {
  name: string;
  address: string;
  showMotd?: boolean;
}) {
  const { t } = useTranslation();
  const ping = useServerPing(address);
  const status = serverLamp(ping);
  // After a failed refresh the last readings are stale: show none.
  const live = ping.isError ? undefined : ping.data;
  return (
    <li
      data-live-status
      data-status={status}
      className="flex flex-col gap-2 border-b border-hairline py-4"
    >
      <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
        <div className="flex min-w-0 flex-col gap-1">
          <span className="plate break-words text-silk">{name}</span>
          <span data-readout className="readout-sm break-all text-engrave">
            {address}
          </span>
        </div>
        <div className="flex items-start gap-x-6">
          <Readout
            unit={t("home.readouts.online")}
            value={live ? `${live.onlinePlayers} / ${live.maxPlayers}` : null}
            size="sm"
            lead={<StatusLamp status={status} />}
          />
          {live?.latencyMs != null ? (
            <Readout unit={t("home.readouts.latency")} value={`${live.latencyMs} ms`} size="sm" />
          ) : null}
        </div>
      </div>
      {live ? (
        showMotd && live.motd ? (
          <p className="m-0 whitespace-pre-line text-[0.875rem] text-silk-dim">{live.motd}</p>
        ) : null
      ) : (
        <span data-readout className="readout-sm text-engrave">
          {t(`home.status.${status}` as "home.status.unavailable")}
        </span>
      )}
    </li>
  );
}

/** The community servers, then the player's saved ones; `servers` is never empty. */
function HomeServers({
  servers,
}: {
  servers: { key: string; name: string; address: string; main: boolean }[];
}) {
  const { t } = useTranslation();
  const heading = useId();
  return (
    <section aria-labelledby={heading} className="flex flex-col">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h2 id={heading} className="display-md m-0 text-silk">
          {t("home.servers.title")}
        </h2>
        <Link to="/servers" className={plateLink}>
          {t("home.servers.manage")}
        </Link>
      </div>
      <ul aria-labelledby={heading} className="mt-4 mb-0 list-none border-t border-hairline p-0">
        {servers.map((server) => (
          <HomeServerRow
            key={server.key}
            name={server.name}
            address={server.address}
            showMotd={server.main}
          />
        ))}
      </ul>
    </section>
  );
}

/**
 * Launcher home: quick play (joining the community's main server, if any), the
 * servers with their live status, then the player's instances.
 */
export function HomePage() {
  const { t } = useTranslation();
  const accounts = useAccounts();
  const accountName =
    accounts.data?.accounts.find((account) => account.id === accounts.data?.activeId)?.username ??
    null;
  const config = useServerConfig().data ?? bundledConfigDto();
  const saved = useSavedServers().data ?? [];
  const main = config.servers[0];
  const servers = [
    ...config.servers.map((server, index) => ({
      key: `community:${server.address}`,
      main: index === 0,
      ...server,
    })),
    ...saved.map((server) => ({ key: `saved:${server.id}`, main: false, ...server })),
  ];

  return (
    <div className="@container mx-auto flex max-w-[1120px] flex-col px-gutter-lg">
      <section
        aria-labelledby="quick-play-title"
        className="grid grid-cols-12 items-start gap-x-10 gap-y-8 border-b border-hairline py-10"
      >
        <div className={`col-span-12 flex flex-col ${servers.length > 0 ? "@3xl:col-span-7" : ""}`}>
          <h1 id="quick-play-title" className="display-lg m-0 text-silk">
            {t("home.title", { server: config.name })}
          </h1>

          <div className="mt-8 flex flex-wrap items-start gap-x-12 gap-y-6">
            <SpecSheet
              rows={[
                ...(main ? [{ label: t("home.spec.server"), value: main.address }] : []),
                {
                  label: t("home.spec.version"),
                  value: t("home.recommended", { version: config.recommendedVersion }),
                },
                {
                  label: t("home.readouts.versions"),
                  value: `${config.minVersion} – ${config.maxVersion}`,
                },
                { label: t("home.spec.account"), value: accountName ?? t("home.noAccount") },
              ]}
            />
          </div>

          <QuickPlay recommended={config.recommendedVersion} />
          {accountName ? null : (
            <Link to="/profile/new" className={`${plateLink} mt-3 self-start`}>
              {t("home.addAccount")}
            </Link>
          )}
        </div>

        {servers.length > 0 ? (
          <div className="col-span-12 flex flex-col gap-6 @3xl:col-span-5">
            {main ? (
              <WorldFrame
                world="overworld"
                src={serverBanner}
                caption={main.name}
                className="hidden @3xl:block"
              />
            ) : null}
            <HomeServers servers={servers} />
          </div>
        ) : null}
      </section>

      <section aria-labelledby="instances-title" className="py-10">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <h2 id="instances-title" className="display-md m-0 text-silk">
            {t("home.instances.title")}
          </h2>
          <div className="flex gap-3">
            <Link to="/modpacks" className={plateLink}>
              {t("home.instances.import")}
            </Link>
            <Link to="/instances" className={plateLink}>
              {t("home.instances.create")}
            </Link>
          </div>
        </div>
        <HomeInstances />
      </section>
    </div>
  );
}
