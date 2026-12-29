import { getVersion } from "@tauri-apps/api/app";
import { useEffect, useState } from "react";
import { api, type Currency, type ImportPreview, type RestoreMode, type SignInResult } from "../api";
import { agoName, dayOf } from "../dates";
import { type Key, t, tn } from "../i18n";
import { formatMoney, formatRate, formatTotal, type Grouping, type Kyat, KYAT_TEXT } from "../money";
import {
  type AutoBackup, autoBackupOf, browserPage, canSync, checkUpdate, closeDialog, drive, driveStatusOf, go, type Language, languageOf, openDialog, ratesOf, refreshAccount, reload, setSetting, styleOf, sync, syncOnOf, type Theme, themeOf, toast,
  totalCurrencyOf, useStore,
} from "../store";
import { Chevron, Confirm, Row, Section, Segments, Sheet, Toggle, useTick } from "./parts";
import { askUpdate } from "./Update";
import { CURRENCIES, Head } from "./Wallets";

const FAILED: Partial<Record<SignInResult, Key>> = { googleFailed: "sign_in_google_failed", serverFailed: "sign_in_failed", otherAccount: "sync_request_other_account", notSetUp: "sign_in_not_set_up" };

/** Goes through Google in the browser, then shows the account as it is after. */
async function throughGoogle(ask: typeof api.signIn) {
  useStore.setState({ signingIn: true });
  const result = await ask(browserPage()).catch((e): SignInResult => { console.error(e); return "googleFailed"; });
  useStore.setState({ signingIn: false });
  await refreshAccount();
  const problem = result === "serverFailed" && ask === api.requestSync ? "sync_request_failed" : FAILED[result];
  if (problem) toast(t(problem), t("retry"), () => void throughGoogle(ask));
  if (result === "ok") await sync();
}

async function signOut() {
  await api.signOut();
  useStore.setState({ sync: "idle" });
  await refreshAccount();
}
async function deleteAccount() {
  const gone = await api.deleteAccount().catch(() => false);
  await refreshAccount();
  if (gone) toast(t("account_deleted"));
  else toast(t("delete_account_failed"), t("retry"), () => void deleteAccount());
}

function AccountRows() {
  const s = useStore();
  useTick(30_000);
  const a = s.account;
  if (s.signingIn) {
    return (
      <div className="cell" style={{ display: "grid", gap: 12 }}>
        <p className="b">{t("browser_title")}</p><p className="m">{t("browser_text")}</p>
        <button type="button" className="btn l" onClick={() => void api.cancelSignIn()}>{t("cancel")}</button>
      </div>
    );
  }
  if (!a?.signedIn) {
    return (
      <div className="cell" style={{ display: "grid", gap: 14 }}>
        <p>{t("sign_in_hint_pc")}</p>
        <button type="button" className="btn f" onClick={() => (a?.configured ? void throughGoogle(api.signIn) : toast(t("sign_in_not_set_up")))}>{t("sign_in_with_google")}</button>
      </div>
    );
  }
  const title = t("sync_section");
  const on = syncOnOf(s);
  const last = a.sync.lastSyncAt;
  return (
    <>
      <Row lead={<span className="ic av" aria-hidden="true">{[...(a.name ?? a.email ?? "")][0]?.toUpperCase()}</span>} title={<span className="b">{a.name ?? a.email}</span>} sub={a.name && a.email}
        end={<button type="button" className="lk" onClick={() => openDialog(<Confirm title={t("sign_out_title")} message={t("sign_out_message")} action={t("sign_out")} onYes={() => void signOut()} />)}>{t("sign_out")}</button>} />
      {a.canAsk && a.access === "none" && <Row title={title} sub={t("sync_request_hint")} end={<button type="button" className="lk" onClick={() => void throughGoogle(api.requestSync)}>{t("sync_request")}</button>} />}
      {a.access === "requested" && <Row title={title} sub={t("sync_requested_hint")} />}
      {a.access === "blocked" && <Row title={title} sub={t("sync_blocked")} />}
      {a.access === "approved" && (
        <Toggle title={title} on={on} sub={!on ? t("sync_off") : s.sync === "syncing" ? t("syncing") : s.sync === "failed" ? t("sync_failed") : a.sync.hasChanges || !last ? t("sync_changes_waiting") : t("sync_last", agoName(last))}
          onChange={(next) => void setSetting("syncOn", next).then(() => (next ? sync() : api.stopSync()))} />
      )}
      {canSync(s) && <Row title={t("sync_now")} off={s.sync === "syncing"} onClick={() => void sync()} end={s.sync === "syncing" ? <span className="spin" /> : <Chevron />} />}
      {a.hasServerAccount && <Row title={<span className="ex">{t("delete_account")}</span>} sub={t("delete_account_hint")} end={<Chevron />}
        onClick={() => openDialog(<Confirm title={t("delete_account_title")} message={t("delete_account_message")} action={t("delete")} wait={5} onYes={() => void deleteAccount()} />)} />}
    </>
  );
}

async function runDrive(restore: RestoreMode | null) {
  const reply = await drive(restore);
  if (!reply) return;
  if (reply === "otherAccount") return toast(t("sync_request_other_account"));
  switch (reply.kind) {
    case "backedUp":
      return toast(reply.sheetFailed ? t("drive_sheet_failed") : reply.added + reply.updated ? t("drive_backed_up_merged", reply.added, reply.updated) : t(reply.upToDate ? "drive_up_to_date" : "drive_backed_up"));
    case "restored": return toast(t("drive_restored", reply.added, reply.updated));
    case "replaced": return toast(t("drive_replaced"));
    case "noBackup": return toast(t("drive_no_backup"));
    default: return toast(t(({ access: "drive_connect_failed", offline: "drive_offline", unreadable: "drive_unreadable" } as const)[reply.reason as "access"] ?? "something_failed"), t("retry"), () => void runDrive(restore));
  }
}

function RestoreSheet() {
  const [replacing, setReplacing] = useState(false);
  const run = (mode: RestoreMode) => { closeDialog(); void runDrive(mode); };
  return (
    <Sheet title={t("drive_restore")}>
      <p className={replacing ? "ex" : "m"}>{t(replacing ? "restore_replace_warning" : "restore_message")}</p>
      <div className="two">
        {replacing ? <button type="button" className="btn l" onClick={closeDialog}>{t("cancel")}</button> : <button type="button" className="btn f" data-first onClick={() => run("merge")}>{t("restore_merge")}</button>}
        {/* Replacing takes a second click, after the warning. */}
        <button type="button" className="btn d" onClick={() => (replacing ? run("replace") : setReplacing(true))}>{t("restore_replace")}</button>
      </div>
    </Sheet>
  );
}

function DriveRows() {
  const s = useStore();
  const a = s.account;
  const { lastBackupAt, paused } = driveStatusOf(s);
  const every = autoBackupOf(s);
  const off = !a?.signedIn || s.driveBusy !== null;
  const stopped = paused && every !== "OFF";
  return (
    <>
      <Row title={t("drive_back_up")} off={off} onClick={() => void runDrive(null)} end={s.driveBusy ? <span className="spin" /> : <Chevron />}
        sub={!a?.signedIn ? t("drive_signed_out") : s.driveBusy === "browser" ? t("browser_title") : s.driveBusy ? t("drive_working") : lastBackupAt ? t("drive_last_backup", agoName(lastBackupAt)) : t("drive_uploads_to", a.email ?? "")} />
      {s.driveBusy === "browser" && <Row title={<span className="pri b">{t("cancel")}</span>} onClick={() => void api.cancelSignIn()} />}
      <Row title={t("drive_restore")} off={off} onClick={() => openDialog(<RestoreSheet />)} end={<Chevron />} />
      {a?.signedIn && (
        <div className="cell">{t("auto_backup")}
          <Segments<AutoBackup> label={t("auto_backup")} value={every} onPick={(v) => void setSetting("autoBackup", v)}
            options={[["OFF", t("auto_backup_off")], ["DAILY", t("auto_backup_daily")], ["EVERY_3_DAYS", t("auto_backup_every_3_days")], ["WEEKLY", t("auto_backup_weekly")]]} />
          <p className={`s ${stopped ? "ex" : "m"}`} style={{ marginTop: 10 }}>{t(stopped ? "auto_backup_paused" : "auto_backup_hint")}</p>
        </div>
      )}
    </>
  );
}

function ExportSheet() {
  const save = async (csv: boolean) => {
    closeDialog();
    try {
      const count = await api.exportData(csv, dayOf(Date.now()));
      if (count !== null) toast(tn("exported_entries", count));
    } catch (e) {
      console.error(e);
      toast(t("export_failed"));
    }
  };
  return (
    <Sheet title={t("export_as")}>
      <div className="card" style={{ background: "var(--bg)" }}>
        <Row title={t("export_json")} sub={t("export_json_hint")} onClick={() => void save(false)} end={<Chevron />} />
        <Row title={t("export_csv")} sub={t("export_csv_hint")} onClick={() => void save(true)} end={<Chevron />} />
      </div>
    </Sheet>
  );
}

function ImportSheet({ file }: { file: ImportPreview }) {
  const [replace, setReplace] = useState(false);
  const run = async () => {
    closeDialog();
    try {
      const added = await api.importData(replace);
      await reload();
      void refreshAccount();
      toast(tn("imported_entries", added));
    } catch (e) {
      console.error(e);
      toast(t("import_failed"));
    }
  };
  return (
    <Sheet title={t("import_data")}>
      <p className="m" style={{ marginTop: -12 }}>{file.name}<br />{tn("wallet_count", file.wallets)}, {tn("entry_count", file.entries)}</p>
      <Segments label={t("how_to_import")} options={[["add", t("import_add")], ["replace", t("import_replace")]]} value={replace ? "replace" : "add"} onPick={(v) => setReplace(v === "replace")} />
      <p className={replace ? "ex" : "m"}>{replace ? `${t("import_replace_hint")} ${t("import_replace_warning")}` : t("import_add_hint")}</p>
      <button type="button" className={`btn ${replace ? "d" : "f"}`} onClick={() => void run()}>{t(replace ? "replace_and_import" : "import_action")}</button>
    </Sheet>
  );
}
async function chooseImport() {
  try {
    const file = await api.chooseImport();
    if (file) openDialog(<ImportSheet file={file} />);
  } catch (e) {
    console.warn(e);
    toast(t("import_failed"));
  }
}

function RateSheet({ currency, rate }: { currency: Currency; rate?: number }) {
  const [text, setText] = useState(rate ? String(rate) : "");
  const clean = text.trim().replaceAll(",", "");
  const ready = /^\d{1,9}(\.\d{1,6})?$/.test(clean) && Number(clean) > 0;
  return (
    <Sheet title={t("exchange_rate")}>
      <form style={{ display: "contents" }} onSubmit={(e) => { e.preventDefault(); if (!ready) return; closeDialog(); void setSetting(`rate${currency}`, clean); }}>
        <label className="fld">{t("rate_unit", currency)} … MMK<input id="rate" data-first inputMode="decimal" autoComplete="off" value={text} onChange={(e) => setText(e.target.value)} /></label>
        <button type="submit" className="btn f" disabled={!ready}>{t("save")}</button>
      </form>
    </Sheet>
  );
}

const Pick = <T extends string>({ title, options, value, onPick }: { title: string; options: [T, string][]; value: T; onPick: (v: T) => void }) => (
  <div className="cell">{title}<Segments label={title} options={options} value={value} onPick={onPick} /></div>
);

export function Settings() {
  const s = useStore();
  const style = styleOf(s);
  const rates = ratesOf(s);
  const [version, setVersion] = useState("");
  const [checking, setChecking] = useState(false);
  useEffect(() => { void getVersion().then(setVersion); }, []);
  const deleted = s.entries.filter((e) => e.deletedAt !== null).length;
  const check = async () => {
    setChecking(true);
    await checkUpdate().then((found) => { if (!found) toast(t("up_to_date")); }).catch(() => toast(t("update_check_failed")));
    setChecking(false);
  };
  return (
    <div className="page"><div>
      <Head title={t("settings")} />
      <div className="cols">
        <Section title={t("account")}><AccountRows /></Section>
        <Section title={t("google_drive")}><DriveRows /></Section>
        <Section title={t("data")}>
          <Row title={t("export_data")} sub={t("export_data_hint")} onClick={() => openDialog(<ExportSheet />)} end={<Chevron />} />
          <Row title={t("import_data")} sub={t("import_data_hint")} onClick={() => void chooseImport()} end={<Chevron />} />
          <Row title={t("recently_deleted")} sub={deleted ? tn("entry_count", deleted) : t("recently_deleted_row_hint", 30)} onClick={() => go("deleted")} end={<Chevron />} />
          <Row title={t("wallets")} sub={tn("wallet_count", s.wallets.length)} onClick={() => go("wallets")} end={<Chevron />} />
        </Section>
        <Section title={t("appearance")}>
          <Pick<Theme> title={t("theme")} options={[["SYSTEM", t("theme_system")], ["LIGHT", t("theme_light")], ["DARK", t("theme_dark")]]} value={themeOf(s)} onPick={(v) => void setSetting("theme", v)} />
          <Pick<Language> title={t("language")} options={[["SYSTEM", t("theme_system")], ["ENGLISH", "English"], ["BURMESE", "မြန်မာ"], ["JAPANESE", "日本語"]]} value={languageOf(s)} onPick={(v) => void setSetting("language", v)} />
        </Section>
        <Section title={t("amounts")}>
          <div className="cell" style={{ display: "flex", justifyContent: "space-between" }}><span className="m">{t("preview")}</span><span className="b">{formatTotal(125_000_000, "MMK", style)}</span></div>
          <Pick<Kyat> title={t("kyat_shown_as")} options={(Object.keys(KYAT_TEXT) as Kyat[]).map((k) => [k, KYAT_TEXT[k]])} value={style.kyat} onPick={(v) => void setSetting("kyatLabel", v)} />
          <Pick<Grouping> title={t("digit_grouping")} options={[["COMMA", "1,000,000"], ["SPACE", "1\u202F000\u202F000"], ["PERIOD", "1.000.000"]]} value={style.grouping} onPick={(v) => void setSetting("digitGrouping", v)} />
          <Toggle title={t("short_amounts")} sub={t("short_amounts_hint")} on={style.short} onChange={(v) => void setSetting("shortAmounts", v)} />
          <Toggle title={t("myanmar_digits")} sub={t("myanmar_digits_hint")} on={style.myanmarDigits} onChange={(v) => void setSetting("myanmarDigits", v)} />
        </Section>
        <Section title={t("currency")}>
          <Pick<Currency> title={t("show_totals_in")} options={CURRENCIES.map((c) => [c, c])} value={totalCurrencyOf(s)} onPick={(v) => void setSetting("totalCurrency", v)} />
          {(["USD", "JPY"] as const).map((c) => (
            <Row key={c} title={t(c === "USD" ? "currency_usd" : "currency_jpy")} sub={t("rate_unit", c)} onClick={() => openDialog(<RateSheet currency={c} rate={rates[c]} />)}
              end={rates[c] ? <span className="b">{formatRate(rates[c], style)} {formatMoney(0, "MMK", style).split(" ")[1]}</span> : <span className="m">{t("not_set")}</span>} />
          ))}
        </Section>
        <Section title={t("about")}>
          <Row title={t("version")} end={<span className="m">{version}</span>} />
          <Row title={s.update ? t("update_to", s.update) : t("check_updates")} off={checking} onClick={() => (s.update ? askUpdate(s.update) : void check())} end={checking ? <span className="spin" /> : <Chevron />} />
        </Section>
      </div>
    </div></div>
  );
}
