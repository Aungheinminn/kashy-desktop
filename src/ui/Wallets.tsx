import { useState } from "react";
import { api, type Currency, type Wallet } from "../api";
import { t, tn } from "../i18n";
import { convert, formatMoney } from "../money";
import { balances, change, closeDialog, go, live, openDialog, ratesOf, selectWallet, styleOf, toast, totalCurrencyOf, useStore } from "../store";
import { useTotal } from "./Home";
import { Confirm, Icon, Segments, Sheet } from "./parts";

const EMOJI = ["💵", "🏦", "🐷", "💳", "📱", "🏠", "🎁", "✈️"];
export const CURRENCIES: Currency[] = ["MMK", "USD", "JPY"];

function WalletSheet({ wallet }: { wallet: Wallet | null }) {
  const [name, setName] = useState(wallet?.name ?? "");
  const [emoji, setEmoji] = useState(wallet?.emoji ?? EMOJI[0]);
  const [currency, setCurrency] = useState<Currency>("MMK");
  const last = useStore((s) => s.wallets.length === 1);
  const save = async () => {
    if (!name.trim()) return;
    closeDialog();
    if (wallet) {
      if ((await change(async () => { await api.updateWallet(wallet.id, name, emoji); return true; }))) toast(t("wallet_updated"));
      return;
    }
    const id = await change(() => api.createWallet(name, emoji, currency));
    if (id !== undefined) selectWallet(id);
  };
  const askDelete = () => {
    const entries = live(useStore.getState()).filter((e) => e.walletId === wallet!.id).length;
    openDialog(<Confirm title={t("delete_wallet_title", wallet!.name)} message={entries ? tn("delete_wallet_entries", entries) : t("cant_undo")} action={t("delete")}
      onYes={() => void change(async () => { await api.deleteWallet(wallet!.id); return true; }).then((ok) => ok && toast(t("wallet_deleted")))} />);
  };
  return (
    <Sheet title={t(wallet ? "edit_wallet" : "new_wallet")}>
      <form style={{ display: "contents" }} onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <label className="fld">{t("wallet_name")}<input id="wallet-name" data-first autoComplete="off" maxLength={60} value={name} onChange={(e) => setName(e.target.value)} /></label>
        <div className="fld">{t("icon")}<div className="emo">{[...new Set([wallet?.emoji || EMOJI[0], ...EMOJI])].map((x) => <button key={x} type="button" className={x === emoji ? "on" : ""} aria-pressed={x === emoji} onClick={() => setEmoji(x)}>{x}</button>)}</div></div>
        {wallet ? <p className="s m">{t("currency_locked")}</p> : <div className="fld">{t("currency")}<Segments label={t("currency")} options={CURRENCIES.map((c) => [c, c])} value={currency} onPick={setCurrency} /></div>}
        <div style={{ display: "grid", gap: 8 }}>
          <button type="submit" className="btn f" disabled={!name.trim()}>{t(wallet ? "save" : "create_wallet")}</button>
          {wallet && !last && <button type="button" className="btn l ex" onClick={askDelete}>{t("delete_wallet")}</button>}
        </div>
      </form>
    </Sheet>
  );
}
export const openWallet = (wallet: Wallet | null) => openDialog(<WalletSheet wallet={wallet} />);

export function Head({ title, children }: { title: string; children?: React.ReactNode }) {
  const from = useStore((s) => s.from);
  return <div className="ph"><button type="button" className="ib" aria-label={t("back")} onClick={() => go(from)}><Icon name="back" /></button><h1>{title}</h1>{children}</div>;
}

export function Wallets() {
  const s = useStore();
  const [all, rates, to, style, total] = [balances(s), ratesOf(s), totalCurrencyOf(s), styleOf(s), useTotal()];
  const entries = live(s);
  return (
    <div className="page"><div className="slim">
      <Head title={t("wallets")}><button type="button" className="btn f" style={{ minHeight: 40 }} onClick={() => openWallet(null)}><Icon name="plus" size={18} />{t("new_wallet")}</button></Head>
      <div className="bal"><span className="s m">{t("total")}</span><span className="big">{total}</span></div>
      <div className="card">
        {s.wallets.map((w) => {
          const balance = all.get(w.id) ?? 0;
          const converted = convert(balance, w.currency, to, rates);
          return (
            <button key={w.id} type="button" className="row" onClick={() => openWallet(w)}>
              <span className="ic">{w.emoji}</span>
              <span className="g"><span className="b t" style={{ display: "block" }}>{w.name}</span><span className="s m">{tn("entry_count", entries.filter((e) => e.walletId === w.id).length)}</span></span>
              <span style={{ textAlign: "right" }}><span className="b" style={{ display: "block" }}>{formatMoney(balance, w.currency, style)}</span>
                {w.currency !== to && <span className="s m">{converted === null ? t("not_included_rate", w.currency) : `≈ ${formatMoney(converted, to, style)}`}</span>}</span>
            </button>
          );
        })}
      </div>
      <p className="s m" style={{ padding: "12px 8px" }}>{t("tap_wallet_hint")} {t("rates_hint")}</p>
    </div></div>
  );
}
