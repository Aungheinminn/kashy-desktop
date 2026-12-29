import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { t } from "../i18n";

const appWindow = getCurrentWindow();

export function TitleBar() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    const update = () => void appWindow.isMaximized().then(setMaximized);
    update();
    addEventListener("resize", update);
    return () => removeEventListener("resize", update);
  }, []);
  return (
    <div className="bar" data-tauri-drag-region>
      <svg width="20" height="20" viewBox="20 20 68 68" aria-hidden="true" data-tauri-drag-region>
        <rect x="20" y="20" width="68" height="68" rx="16" fill="#000" /><rect x="28" y="38" width="52" height="32" rx="5" fill="#F2F2F2" />
        <g fill="none" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round"><path stroke="#2E7D32" d="M44 63V45M37.5 51.5 44 45l6.5 6.5" /><path stroke="#C62828" d="M64 45v18M57.5 56.5 64 63l6.5-6.5" /></g>
      </svg>
      <span className="g" data-tauri-drag-region>Kashy</span>
      <span className="cap">
        <button type="button" tabIndex={-1} aria-label={t("minimize")} onClick={() => void appWindow.minimize()}><svg width="10" height="10" stroke="currentColor"><path d="M0 5.5h10" /></svg></button>
        <button type="button" tabIndex={-1} aria-label={t(maximized ? "restore_window" : "maximize")} onClick={() => void appWindow.toggleMaximize()}>
          <svg width="10" height="10" fill="none" stroke="currentColor">{maximized ? <path d="M2.5 2.5v-2h7v7h-2M.5 2.5h7v7h-7z" /> : <rect x=".5" y=".5" width="9" height="9" rx="1.5" />}</svg>
        </button>
        <button type="button" tabIndex={-1} aria-label={t("close")} onClick={() => void appWindow.close()}><svg width="10" height="10" stroke="currentColor"><path d="M0 0l10 10M10 0L0 10" /></svg></button>
      </span>
    </div>
  );
}
