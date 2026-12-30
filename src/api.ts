import { invoke } from "@tauri-apps/api/core";

export type Currency = "MMK" | "USD" | "JPY";
export type EntryType = "IN" | "OUT";
/** Amounts are hundredths in every currency, as in the Android app. */
export interface Wallet { id: number; name: string; emoji: string; currency: Currency }
export interface AmountChange { amount: number; changedAt: number }
export interface Entry { id: number; walletId: number; type: EntryType; amount: number; note: string; timestamp: number; history: AmountChange[]; deletedAt: number | null; /** The Notenest note it was added from, or empty. */ noteTitle: string }
export interface NewEntry { id: number | null; walletId: number; type: EntryType; amount: number; note: string; timestamp: number }
export type Settings = Partial<Record<string, unknown>>;
export interface Snapshot { wallets: Wallet[]; entries: Entry[]; settings: Settings }
export interface Account {
  configured: boolean; canAsk: boolean; signedIn: boolean; name: string | null; email: string | null;
  access: "none" | "requested" | "approved" | "blocked"; hasServerAccount: boolean;
  sync: { lastSyncAt: number | null; hasChanges: boolean };
}
export type SignInResult = "ok" | "cancelled" | "googleFailed" | "serverFailed" | "otherAccount" | "notSetUp";
export type SyncOutcome = "done" | "retry" | "failed" | "signedOut" | "off" | "stopped";
export interface PageText { title: string; done: string; cancelled: string }
export type DriveAccess = "ok" | "cancelled" | "failed" | "offline" | "otherAccount" | "signedOut";
export type RestoreMode = "merge" | "replace";
export type DriveReply =
  | { kind: "backedUp"; upToDate: boolean; added: number; updated: number; sheetFailed: boolean }
  | { kind: "restored"; added: number; updated: number }
  | { kind: "replaced" | "noBackup" }
  | { kind: "failed"; reason: "signedOut" | "access" | "offline" | "unreadable" | "other" };
export interface ImportPreview { name: string; wallets: number; entries: number }

export const api = {
  snapshot: () => invoke<Snapshot>("snapshot"),
  /** False when a sync took the entry or its wallet away while the form was open. */
  saveEntry: (entry: NewEntry) => invoke<boolean>("save_entry", { entry }),
  deleteEntries: (ids: number[]) => invoke<void>("delete_entries", { ids }),
  restoreEntries: (ids: number[]) => invoke<void>("restore_entries", { ids }),
  deleteForever: (id: number) => invoke<void>("delete_forever", { id }),
  emptyDeleted: () => invoke<void>("empty_deleted"),
  createWallet: (name: string, emoji: string, currency: Currency) => invoke<number>("create_wallet", { name, emoji, currency }),
  updateWallet: (id: number, name: string, emoji: string) => invoke<void>("update_wallet", { id, name, emoji }),
  deleteWallet: (id: number) => invoke<void>("delete_wallet", { id }),
  setSetting: (key: string, value: unknown) => invoke<void>("set_setting", { key, value }),
  exportData: (csv: boolean, day: string) => invoke<number | null>("export_data", { csv, day }),
  chooseImport: () => invoke<ImportPreview | null>("choose_import"),
  importData: (replace: boolean) => invoke<number>("import_data", { replace }),
  account: () => invoke<Account>("account"),
  signIn: (page: PageText) => invoke<SignInResult>("sign_in", { page }),
  requestSync: (page: PageText) => invoke<SignInResult>("request_sync", { page }),
  cancelSignIn: () => invoke<void>("cancel_sign_in"),
  refreshAccount: () => invoke<void>("refresh_account"),
  signOut: () => invoke<void>("sign_out"),
  deleteAccount: () => invoke<boolean>("delete_account"),
  stopSync: () => invoke<void>("stop_sync"),
  sync: () => invoke<SyncOutcome>("sync"),
  /** Asks in the browser when Google wants the person. */
  driveAccess: (page: PageText) => invoke<DriveAccess>("drive_access", { page }),
  /** Backs up, or restores in the given way. */
  driveTask: (restore: RestoreMode | null) => invoke<DriveReply>("drive_task", { restore }),
  /** One backup nobody asked for. It pauses instead of asking anything. */
  driveAuto: () => invoke<"done" | "retry" | "paused" | "skipped">("drive_auto"),
  checkUpdate: () => invoke<{ version: string } | null>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
};
