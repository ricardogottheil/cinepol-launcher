import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/Button";
import { toast } from "../../components/ui/toastStore";
import { type LoaderMismatchDetails, toIpcError } from "../../ipc/client";
import { useUpgradeLoader } from "./useInstances";

/**
 * Mods need another version of the instance's loader: say which ones and
 * what they need, and offer to move the loader to a version they accept.
 * `onUpgraded` runs once it moved, so the caller can clear the failure and
 * the player can try again.
 */
export function LoaderMismatchNotice({
  details,
  onUpgraded,
}: {
  details: LoaderMismatchDetails;
  onUpgraded?: () => void;
}) {
  const { t } = useTranslation();
  const upgrade = useUpgradeLoader();
  const loader = t(`instances.loaders.${details.loader}`, { defaultValue: details.loader });

  function start() {
    upgrade.mutate(
      {
        instanceId: details.instanceId,
        requirements: details.mods.map((mod) => mod.requirement),
      },
      {
        onSuccess: (instance) => {
          toast("instances.loaderMismatch.upgraded", {
            tone: "success",
            values: { loader, version: instance.loaderVersion ?? "" },
          });
          onUpgraded?.();
        },
      },
    );
  }

  return (
    <div role="alert" className="flex flex-col gap-2 text-[0.875rem]">
      <span className="text-stale">
        {t("instances.loaderMismatch.title", { loader, version: details.current })}
      </span>
      <ul className="m-0 flex list-none flex-col gap-1 p-0 text-silk-dim">
        {details.mods.map((mod) => (
          <li key={`${mod.title} ${mod.requirement}`}>
            {t("instances.loaderMismatch.needs", {
              mod: mod.title,
              loader,
              requirement: mod.requirement,
            })}
          </li>
        ))}
      </ul>
      <span className="flex flex-wrap items-center gap-3">
        <Button disabled={upgrade.isPending} onClick={start}>
          {upgrade.isPending
            ? t("instances.loaderMismatch.upgrading")
            : t("instances.loaderMismatch.upgrade", { loader })}
        </Button>
        {upgrade.isError ? (
          <span className="text-stale">{t(`errors.${toIpcError(upgrade.error).code}`)}</span>
        ) : null}
      </span>
    </div>
  );
}
