import { listen } from "@tauri-apps/api/event";
import type { ReactNode } from "react";
import { create } from "zustand";
import { type Account, api, type Currency, type DriveReply, type EntryType, type RestoreMode, type Snapshot, type Wallet } from "./api";
import { inPeriod, monthOf, type Period } from "./dates";
import { type Lang, setLang, t } from "./i18n";
import type { AmountStyle, Grouping, Kyat, Rates } from "./money";

export type Page = "home" | "wallets" | "deleted" | "settings";
export type Theme = "SYSTEM" | "LIGHT" | "DARK";
export type Language = "SYSTEM" | "ENGLISH" | "BURMESE" | "JAPANESE";
export type SyncStatus = "idle" | "syncing" | "synced" | "failed";
interface Toast { text: string; action?: { label: string; run: () => void } }

interface State extends Snapshot {
  ready: boolean;
  /** Why the data couldn't be opened. */
  broken: string | null;
  page: Page;
  /** Where Back goes from Wallets and Recently deleted. */
  from: Page;
  period: Period;
  type: "ALL" | EntryType;
  query: string;
  picked: number[];
  dialog: ReactNode;
  toast: Toast | null;
  account: Account | null;
  signingIn: boolean;
  /** A backup or restore is running; "browser" while Google asks the person. */
  driveBusy: "browser" | "working" | null;
  sync: SyncStatus;
  update: string | null;
}

export const useStore = create<State>(() => ({
  ready: false, broken: null, wallets: [], entries: [], settings: {}, page: "home", from: "home", period: monthOf(Date.now()), type: "ALL", query: "", picked: [],
  dialog: null, toast: null, account: null, signingIn: false, driveBusy: null, sync: "idle", update: null,
}));
const { getState: get, setState: set } = useStore;

const choice = <T extends string>(value: unknown, all: readonly T[]): T => (all.includes(value as T) ? (value as T) : all[0]);
const LANGUAGES = ["SYSTEM", "ENGLISH", "BURMESE", "JAPANESE"] as const;
export const themeOf = (s: State) => choice<Theme>(s.settings.theme, ["SYSTEM", "LIGHT", "DARK"]);
export const languageOf = (s: State) => choice<Language>(s.settings.language, LANGUAGES);
export const totalCurrencyOf = (s: State) => choice<Currency>(s.settings.totalCurrency, ["MMK", "USD", "JPY"]);
export type AutoBackup = "OFF" | "DAILY" | "EVERY_3_DAYS" | "WEEKLY";
export const autoBackupOf = (s: State) => choice<AutoBackup>(s.settings.autoBackup, ["DAILY", "OFF", "EVERY_3_DAYS", "WEEKLY"]);
export const driveStatusOf = (s: State) => ({
  lastBackupAt: typeof s.settings.lastBackupAt === "number" ? s.settings.lastBackupAt : null,
  paused: s.settings.autoBackupPaused === true,
});
export const syncOnOf = (s: State) => s.settings.syncOn !== false;
/** Whether the home screen's totals are covered. Stays on this PC. */
export const amountsHiddenOf = (s: State) => s.settings.amountsHidden === true;
export const styleOf = (s: State): AmountStyle => ({
  kyat: choice<Kyat>(s.settings.kyatLabel, ["MMK", "KS", "KYAT"]),
  grouping: choice<Grouping>(s.settings.digitGrouping, ["COMMA", "SPACE", "PERIOD"]),
  myanmarDigits: s.settings.myanmarDigits === true,
  short: s.settings.shortAmounts !== false,
});
export function ratesOf(s: State): Rates {
  const rate = (value: unknown) => { const n = Number(value); return n > 0 ? n : undefined; };
  return { MMK: 1, USD: rate(s.settings.rateUSD), JPY: rate(s.settings.rateJPY) };
}
export const walletOf = (s: State): Wallet => s.wallets.find((w) => w.id === s.settings.walletId) ?? s.wallets[0];
export const live = (s: State) => s.entries.filter((e) => e.deletedAt === null);
/** Whether this PC syncs: signed in, approved on the server, and not switched off here. */
export const canSync = (s: State) => s.account?.access === "approved" && syncOnOf(s);

export function shownEntries(s: State) {
  const wallet = walletOf(s).id;
  const words = s.query.trim().toLowerCase();
  const digits = words.replaceAll(",", "");
  return live(s).filter((e) => e.walletId === wallet && inPeriod(e.timestamp, s.period) && (s.type === "ALL" || e.type === s.type) &&
    (!words || e.note.toLowerCase().includes(words) || (/^[\d.]+$/.test(digits) && String(e.amount / 100).includes(digits))));
}
export function balances(s: State): Map<number, number> {
  const all = new Map<number, number>();
  for (const e of live(s)) all.set(e.walletId, (all.get(e.walletId) ?? 0) + (e.type === "IN" ? e.amount : -e.amount));
  return all;
}

const systemLanguage = (): Lang => { const tag = navigator.language.slice(0, 2); return tag === "my" || tag === "ja" ? tag : "en"; };
function applyLook() {
  const s = get();
  const lang: Lang = ({ SYSTEM: systemLanguage(), ENGLISH: "en", BURMESE: "my", JAPANESE: "ja" } as const)[languageOf(s)];
  setLang(lang);
  document.documentElement.lang = lang;
  const theme = themeOf(s);
  if (theme === "SYSTEM") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme.toLowerCase();
}

export async function reload() {
  const next = await api.snapshot();
  const here = new Set(next.entries.filter((e) => e.deletedAt === null).map((e) => e.id));
  set((s) => ({ ...next, picked: s.picked.filter((id) => here.has(id)) }));
  applyLook();
  set({ ready: true });
}

/** Runs a change and shows the result, or says that it failed. */
export async function change<T>(run: () => Promise<T>): Promise<T | undefined> {
  try {
    const result = await run();
    await reload();
    void refreshAccount();
    return result;
  } catch (e) {
    console.error(e);
    toast(t("something_failed"));
  }
}
export const setSetting = (key: string, value: unknown) => change(() => api.setSetting(key, value));

let hide: ReturnType<typeof setTimeout>;
export function toast(text: string, label?: string, run?: () => void) {
  clearTimeout(hide);
  set({ toast: { text, action: label && run ? { label, run } : undefined } });
  hide = setTimeout(() => set({ toast: null }), 5000);
}
export const closeToast = () => set({ toast: null });
export const openDialog = (dialog: ReactNode) => set({ dialog, toast: null });
export const closeDialog = () => set({ dialog: null });
export const go = (page: Page) => set((s) => ({ page, picked: [], from: page === "home" || page === "settings" || s.page === "home" ? "home" : "settings" }));
export function selectWallet(id: number) {
  set({ page: "home", picked: [] });
  void setSetting("walletId", id);
}

export async function deleteEntries(ids: number[]) {
  await change(() => api.deleteEntries(ids));
  set({ picked: [] });
  toast(ids.length === 1 ? t("entry_deleted") : t("entries_deleted_other", ids.length), t("undo"), () => void change(() => api.restoreEntries(ids)));
}

export const refreshAccount = async () => set({ account: await api.account() });

const RETRY_DELAYS_MS = [2_000, 5_000];
const SYNCED_SHOWN_MS = 2_000;
let syncing: Promise<void> | null = null;
let shown: ReturnType<typeof setTimeout>;

/** A sync the person can see tries a passing problem again; Retry and the quiet ones make a single attempt. */
export function sync({ retries = true, visible = true } = {}): Promise<void> {
  if (!canSync(get())) return Promise.resolve();
  syncing ??= attempt(retries ? RETRY_DELAYS_MS : [], visible).finally(() => { syncing = null; });
  return syncing;
}

async function attempt(delays: number[], visible: boolean) {
  const show = (status: SyncStatus) => { if (visible) { clearTimeout(shown); set({ sync: status }); } };
  show("syncing");
  let outcome = await api.sync().catch(() => "failed" as const);
  for (const delay of delays) {
    if (outcome !== "retry") break;
    await new Promise((done) => setTimeout(done, delay));
    if (!canSync(get())) { outcome = "stopped"; break; }
    outcome = await api.sync().catch(() => "failed" as const);
  }
  await reload();
  await refreshAccount();
  if (outcome === "done") {
    show("synced");
    if (visible) shown = setTimeout(() => set({ sync: "idle" }), SYNCED_SHOWN_MS);
  } else show(outcome === "retry" || outcome === "failed" ? "failed" : "idle");
}

/** Syncs, or finds out whether an account that can't yet has been approved. */
async function onOpened() {
  if (!get().account?.signedIn) return;
  if (get().account?.access !== "approved") {
    await api.refreshAccount().catch(console.error);
    await refreshAccount();
  }
  await sync();
}

const FOCUS_SYNC_MS = 60_000;
/** Going back and forth between windows shouldn't sync each time. */
function onFocus() {
  checkUpdateQuietly();
  if (Date.now() - (get().account?.sync.lastSyncAt ?? 0) > FOCUS_SYNC_MS) void onOpened();
}

export const browserPage = () => ({ title: "Kashy", done: t("browser_done"), cancelled: t("browser_cancelled") });

/** Backs up, or restores in the given way. Null when it was called off or the account signed out meanwhile. */
export async function drive(restore: RestoreMode | null): Promise<DriveReply | "otherAccount" | null> {
  if (!get().account?.signedIn || get().driveBusy) return null;
  set({ driveBusy: "working" });
  try {
    const access = await api.driveAccess(browserPage()).catch(() => "failed" as const);
    if (access === "cancelled" || access === "signedOut") return null;
    if (access === "otherAccount") return access;
    if (access !== "ok") return { kind: "failed", reason: access === "offline" ? "offline" : "access" };
    set({ driveBusy: "working" });
    const reply = await api.driveTask(restore).catch((): DriveReply => ({ kind: "failed", reason: "other" }));
    return reply.kind === "failed" && reply.reason === "signedOut" ? null : reply;
  } finally {
    set({ driveBusy: null });
    await reload();
    await refreshAccount();
  }
}

const AUTO_BACKUP_DAYS: Record<AutoBackup, number> = { OFF: 0, DAILY: 1, EVERY_3_DAYS: 3, WEEKLY: 7 };
const AUTO_CHECK_MS = 10 * 60_000;
const DAY_MS = 86_400_000;

/** Runs while the app is open, once the last backup is old enough. One that needs the person waits for Settings. */
async function autoBackup() {
  const s = get();
  const days = AUTO_BACKUP_DAYS[autoBackupOf(s)];
  const { lastBackupAt, paused } = driveStatusOf(s);
  if (!days || !s.account?.signedIn || s.driveBusy || paused || (lastBackupAt !== null && Date.now() - lastBackupAt < days * DAY_MS)) return;
  await api.driveAuto().catch(console.error);
  await reload();
  await refreshAccount();
}

const UPDATE_CHECK_MS = 60 * 60_000;
let updateCheckedAt = 0;

export async function checkUpdate(): Promise<boolean> {
  const found = await api.checkUpdate();
  updateCheckedAt = Date.now();
  set({ update: found?.version ?? null });
  return found !== null;
}

/** Notenest added or changed entries. */
async function onInbox() {
  await reload();
  await refreshAccount();
  await sync({ retries: false, visible: false });
}

/** On opening and on coming back, since the window can stay open for days. One that failed is tried again next time. */
function checkUpdateQuietly() {
  if (Date.now() - updateCheckedAt > UPDATE_CHECK_MS) checkUpdate().catch((e) => console.warn("Couldn't check for updates", e));
}

export async function start() {
  void listen("inbox-applied", () => void onInbox().catch(console.error));
  try {
    await reload();
    await refreshAccount();
  } catch (e) {
    set({ broken: String(e) });
    return;
  }
  addEventListener("languagechange", () => void reload());
  addEventListener("focus", onFocus);
  addEventListener("blur", () => void sync({ retries: false, visible: false }));
  checkUpdateQuietly();
  void listen("drive-browser", () => { if (get().driveBusy) set({ driveBusy: "browser" }); });
  // The first check waits a little, so starting the app stays quick.
  setTimeout(() => void autoBackup(), 60_000);
  setInterval(() => void autoBackup(), AUTO_CHECK_MS);
  await onOpened();
}
