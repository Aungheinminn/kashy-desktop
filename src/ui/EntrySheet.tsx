import { useState } from "react";
import { api, type Entry, type EntryType, type Wallet } from "../api";
import { dateName, fromField, toField } from "../dates";
import { t, tn } from "../i18n";
import { formatMoney, KYAT_TEXT, parseAmount, toInput } from "../money";
import { change, closeDialog, deleteEntries, openDialog, styleOf, toast, useStore } from "../store";
import { Chevron, Icon, Segments, Sheet } from "./parts";

function EntrySheet({ entry, wallet }: { entry: Entry | null; wallet: Wallet }) {
  const style = styleOf(useStore.getState());
  const [opened] = useState(() => entry?.timestamp ?? Date.now());
  const [type, setType] = useState<EntryType>(entry?.type ?? "OUT");
  const [amount, setAmount] = useState(entry ? toInput(entry.amount, wallet.currency) : "");
  const [note, setNote] = useState(entry?.note ?? "");
  const [at, setAt] = useState(toField(opened));
  const [history, setHistory] = useState(false);
  const minor = parseAmount(amount, wallet.currency);
  const unit = wallet.currency === "MMK" ? KYAT_TEXT[style.kyat] : wallet.currency;
  const ready = minor !== null && at !== "";

  const save = async () => {
    if (minor === null || !at) return;
    closeDialog();
    const saved = await change(() => api.saveEntry({ id: entry?.id ?? null, walletId: wallet.id, type, amount: minor, note, timestamp: fromField(at, opened) }));
    if (saved !== undefined) toast(t(!saved ? "entry_gone" : entry ? "entry_updated" : "entry_added"));
  };

  if (entry && history) {
    const earlier = [...entry.history].reverse();
    const rows = [
      { amount: entry.amount, label: t("history_current") },
      ...earlier.map((c, i) => ({ amount: c.amount, label: `${t(i === earlier.length - 1 ? "history_original" : "history_earlier")}, ${dateName(i === earlier.length - 1 ? entry.timestamp : earlier[i + 1].changedAt)}` })),
    ];
    return (
      <Sheet key="history" title={t("amount_history")} onClose={() => setHistory(false)}>
        <p className="m" style={{ marginTop: -12 }}>{t("choose_amount")}</p>
        <div style={{ margin: "0 -24px" }}>
          {rows.map((r, i) => (
            <button key={i} type="button" className="row" style={{ paddingInline: 24 }} onClick={() => { setAmount(toInput(r.amount, wallet.currency)); setHistory(false); }}>
              <span className="g"><span className="b" style={{ display: "block" }}>{formatMoney(r.amount, wallet.currency, style)}</span><span className="s m">{r.label}</span></span><Chevron />
            </button>
          ))}
        </div>
      </Sheet>
    );
  }
  return (
    <Sheet key="form" title={t(entry ? "edit_entry" : "new_entry")}>
      <form style={{ display: "contents" }} onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <Segments label={t("type")} options={[["IN", t("cash_in")], ["OUT", t("cash_out")]]} value={type} onPick={setType} look={(v) => (v === "IN" ? "in" : "ex")} />
        <div>
          <label className="amount"><input id="amount" data-first inputMode="decimal" autoComplete="off" placeholder="0" aria-label={t("amount")} value={amount} onChange={(e) => setAmount(e.target.value)} /></label>
          <p className="s m" style={{ textAlign: "center" }}>{unit}, {wallet.name}</p>
        </div>
        <p className="err" role="alert">{amount && minor === null ? (wallet.currency === "USD" ? t("amount_like") : t("whole_numbers_only", unit)) : ""}</p>
        {entry && entry.history.length > 0 && (
          <button type="button" className="was" onClick={() => setHistory(true)}>
            <Icon name="hist" /><span className="m">{t("amount_was")}</span><s className="g">{formatMoney(entry.history.at(-1)!.amount, wallet.currency, style)}</s>
            <span className="badge">{tn("amount_edit_count", entry.history.length)}</span><Icon name="r" />
          </button>
        )}
        <label className="fld">{t("note")}<textarea id="note" rows={2} value={note} onChange={(e) => setNote(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && e.ctrlKey) void save(); }} /></label>
        <label className="fld">{t("date")}<input id="date" type="datetime-local" max={toField(Date.now()).slice(0, 10) + "T23:59"} value={at} onChange={(e) => setAt(e.target.value)} /></label>
        {entry?.noteTitle && <p className="m from"><Icon name="note" size={18} /><span className="g t">{t("from_note", entry.noteTitle)}</span></p>}
        <div style={{ display: "grid", gap: 8 }}>
          <button type="submit" className="btn f" disabled={!ready}>{t("save")}</button>
          {entry && <button type="button" className="btn l ex" onClick={() => { closeDialog(); void deleteEntries([entry.id]); }}>{t("delete")}</button>}
        </div>
      </form>
    </Sheet>
  );
}

export const openEntry = (entry: Entry | null, wallet: Wallet) => openDialog(<EntrySheet entry={entry} wallet={wallet} />);
