import type { ReactNode } from "react";
import { create } from "zustand";
import { type Account, api, type Currency, type EntryType, type Snapshot, type Wallet } from "./api";
import { inPeriod, monthOf, type Period } from "./dates";
import { type Lang, setLang, t } from "./i18n";
import type { AmountStyle, Grouping, Kyat, Rates } from "./money";

export type Page = "home" | "wallets" | "deleted" | "settings";
export type Theme = "SYSTEM" | "LIGHT" | "DARK";
export type Language = "SYSTEM" | "ENGLISH" | "BURMESE" | "JAPANESE";
interface Toast { text: string; undo?: () => void }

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
  syncing: boolean;
  syncFailed: boolean;
  update: string | null;
}

export const useStore = create<State>(() => ({
  ready: false, broken: null, wallets: [], entries: [], settings: {}, page: "home", from: "home", period: monthOf(Date.now()), type: "ALL", query: "", picked: [],
  dialog: null, toast: null, account: null, signingIn: false, syncing: false, syncFailed: false, update: null,
}));
const { getState: get, setState: set } = useStore;

const choice = <T extends string>(value: unknown, all: readonly T[]): T => (all.includes(value as T) ? (value as T) : all[0]);
const LANGUAGES = ["SYSTEM", "ENGLISH", "BURMESE", "JAPANESE"] as const;
export const themeOf = (s: State) => choice<Theme>(s.settings.theme, ["SYSTEM", "LIGHT", "DARK"]);
export const languageOf = (s: State) => choice<Language>(s.settings.language, LANGUAGES);
export const totalCurrencyOf = (s: State) => choice<Currency>(s.settings.totalCurrency, ["MMK", "USD", "JPY"]);
export const syncOnOf = (s: State) => s.settings.syncOn !== false;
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
export function toast(text: string, undo?: () => void) {
  clearTimeout(hide);
  set({ toast: { text, undo } });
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
  toast(ids.length === 1 ? t("entry_deleted") : t("entries_deleted_other", ids.length), () => void change(() => api.restoreEntries(ids)));
}

export const refreshAccount = async () => set({ account: await api.account() });

const RETRY_DELAYS = [2_000, 5_000];
/** `shown` is a sync the person can see: it tries again when the network fails, and says so when it gives up. */
export async function sync(shown: boolean) {
  if (!canSync(get()) || get().syncing) return;
  set({ syncing: true, syncFailed: false });
  let outcome = await api.sync();
  for (const delay of shown ? RETRY_DELAYS : []) {
    if (outcome !== "retry") break;
    await new Promise((done) => setTimeout(done, delay));
    outcome = await api.sync();
  }
  set({ syncing: false, syncFailed: outcome === "retry" || outcome === "failed" });
  await reload();
  await refreshAccount();
}

/** Opening the window or coming back to it: syncs, or finds out whether an account that can't yet has been approved. */
async function wake(shown: boolean) {
  if (!get().account?.signedIn) return;
  if (get().account?.access !== "approved") {
    await api.refreshAccount().catch(console.error);
    await refreshAccount();
  }
  await sync(shown);
}

export async function checkUpdate(): Promise<boolean> {
  const found = await api.checkUpdate();
  set({ update: found?.version ?? null });
  return found !== null;
}

export async function start() {
  try {
    await reload();
    await refreshAccount();
  } catch (e) {
    set({ broken: String(e) });
    return;
  }
  addEventListener("languagechange", () => void reload());
  addEventListener("focus", () => void wake(false));
  addEventListener("blur", () => void sync(false));
  checkUpdate().catch((e) => console.warn("Couldn't check for updates", e));
  await wake(true);
}
