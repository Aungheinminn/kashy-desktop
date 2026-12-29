import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect } from "react";
import { t } from "./i18n";
import { canSync, closeToast, sync, useStore, walletOf } from "./store";
import { Deleted } from "./ui/Deleted";
import { openEntry } from "./ui/EntrySheet";
import { Home } from "./ui/Home";
import { Settings } from "./ui/Settings";
import { TitleBar } from "./ui/TitleBar";
import { Wallets } from "./ui/Wallets";

const PAGES = { home: Home, wallets: Wallets, deleted: Deleted, settings: Settings };

function keys(e: KeyboardEvent) {
  const s = useStore.getState();
  if (e.key === "F5" || (e.ctrlKey && e.key === "r")) e.preventDefault();
  if (e.key === "F5") void sync();
  if (!s.ready || s.dialog) return;
  if (e.ctrlKey && e.key === "n") {
    e.preventDefault();
    useStore.setState({ page: "home", picked: [] });
    openEntry(null, walletOf(s));
  } else if (e.ctrlKey && e.key === "f") {
    e.preventDefault();
    useStore.setState({ page: "home", picked: [] });
    requestAnimationFrame(() => document.getElementById("search")?.focus());
  } else if (e.key === "Escape" && s.picked.length) {
    useStore.setState({ picked: [] });
  }
}

/** How long closing may take, so a slow connection never keeps the app alive for long. */
const LAST_SYNC_MS = 8_000;

/** Sends what is still waiting after the window has gone. */
function syncOnClose() {
  const appWindow = getCurrentWindow();
  const closing = appWindow.onCloseRequested(async (e) => {
    const s = useStore.getState();
    if (!canSync(s) || !s.account!.sync.hasChanges) return;
    e.preventDefault();
    await appWindow.hide();
    await Promise.race([sync({ retries: false, visible: false }), new Promise((done) => setTimeout(done, LAST_SYNC_MS))]);
    await appWindow.destroy();
  });
  return () => void closing.then((stop) => stop());
}

export function App() {
  const { ready, broken, page, dialog, toast } = useStore();
  useEffect(() => {
    addEventListener("keydown", keys);
    return () => removeEventListener("keydown", keys);
  }, []);
  useEffect(syncOnClose, []);
  const Page = PAGES[page];
  return (
    <div className="win">
      <TitleBar />
      <main id="view">{broken ? <div className="crash"><p className="b">{t("cant_open_data")}</p><p className="s m">{broken}</p></div> : ready && <Page />}</main>
      {dialog}
      <div role="status">
        {toast && <div className="snack"><span>{toast.text}</span>{toast.action && <button type="button" onClick={() => { closeToast(); toast.action!.run(); }}>{toast.action.label}</button>}</div>}
      </div>
    </div>
  );
}
