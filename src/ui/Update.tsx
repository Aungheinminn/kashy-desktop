import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api } from "../api";
import { t } from "../i18n";
import { closeDialog, openDialog, toast } from "../store";
import { Sheet } from "./parts";

function UpdateSheet({ version }: { version: string }) {
  /** Null until the person says yes. */
  const [percent, setPercent] = useState<number | null>(null);
  useEffect(() => {
    const progress = listen<number>("update-progress", (e) => setPercent(e.payload));
    return () => void progress.then((stop) => stop());
  }, []);
  const install = () => {
    setPercent(0);
    api.installUpdate().catch((e) => {
      console.error(e);
      closeDialog();
      toast(t("update_failed"));
    });
  };
  const busy = percent !== null;
  return (
    <Sheet title={t("update_title", version)} sticky={busy}>
      <p className="m">{t("update_message")}</p>
      {busy && <div role="status"><progress max={100} value={percent} /><p className="s m">{t("update_downloading", percent)}</p></div>}
      <div className="two">
        <button type="button" className="btn l" disabled={busy} onClick={closeDialog}>{t("update_later")}</button>
        <button type="button" className="btn f" data-first disabled={busy} onClick={install}>{t("update_now")}</button>
      </div>
    </Sheet>
  );
}
export const askUpdate = (version: string) => openDialog(<UpdateSheet version={version} />);
