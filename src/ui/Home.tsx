import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import type { Entry, EntryType } from "../api";
import { agoName, dayName, dayOf, isLatest, monthName, monthOf, periodName, stepPeriod, timeName } from "../dates";
import { t } from "../i18n";
import { convert, formatEntry, formatMoney, formatTotal } from "../money";
import { balances, canSync, closeDialog, deleteEntries, go, openDialog, ratesOf, selectWallet, shownEntries, styleOf, sync, totalCurrencyOf, useStore, walletOf } from "../store";
import { openEntry } from "./EntrySheet";
import { Chevron, FromNote, Icon, Segments, Sheet, useTick } from "./parts";
import { askUpdate } from "./Update";
import { openWallet } from "./Wallets";

export const Arrow = ({ type }: { type: EntryType }) => <span className={`ic ${type === "IN" ? "in" : "ex"}`} aria-hidden="true">{type === "IN" ? "↓" : "↑"}</span>;
export const nameOf = (e: Entry) => e.note || t(e.type === "IN" ? "cash_in" : "cash_out");

/** Every wallet in the totals currency, leaving out those without a rate. */
export function useTotal(): string {
  const s = useStore();
  const [all, rates, to] = [balances(s), ratesOf(s), totalCurrencyOf(s)];
  const parts = s.wallets.map((w) => convert(all.get(w.id) ?? 0, w.currency, to, rates));
  const missing = parts.filter((p) => p === null).length;
  const sum = parts.reduce<number>((n, p) => n + (p ?? 0), 0);
  return (s.wallets.some((w) => w.currency !== to) ? "≈ " : "") + formatTotal(sum, to, styleOf(s)) + (missing ? ` · ${t(missing === 1 ? "not_included_one" : "not_included_other", missing)}` : "");
}

function SyncLine() {
  const s = useStore();
  useTick(30_000);
  const on = canSync(s);
  const a = s.account;
  const text = !a?.signedIn ? t("saved_on_pc") : a.access === "requested" ? t("waiting_approval") : !on ? t("sync_off") : s.sync === "syncing" ? t("syncing") : s.sync === "failed" ? t("sync_failed") : s.sync === "synced" ? t("synced")
    : a.sync.hasChanges || !a.sync.lastSyncAt ? t("sync_changes_waiting") : t("sync_last", agoName(a.sync.lastSyncAt));
  return (
    <div className="stat" role="status">
      <span className={`dot${on && s.sync !== "failed" ? "" : " off"}`} /><span className="g">{text}</span>
      {on ? <button type="button" className="lk" title={`${t("sync_now")} (F5)`} disabled={s.sync === "syncing"} onClick={() => void sync({ retries: s.sync !== "failed" })}>{t(s.sync === "failed" ? "retry" : "sync_now")}</button>
        : <button type="button" className="lk" onClick={() => go("settings")}>{t(a?.signedIn ? "settings" : "sign_in")}</button>}
    </div>
  );
}

function Left() {
  const s = useStore();
  const [full, setFull] = useState(false);
  const [menu, setMenu] = useState(false);
  const pill = useRef<HTMLDivElement>(null);
  const wallet = walletOf(s);
  const style = styleOf(s);
  const all = balances(s);
  const total = useTotal();
  const { totalIn, totalOut } = useMemo(() => {
    const sum = (type: EntryType) => shownEntries(s).reduce((n, e) => n + (e.type === type ? e.amount : 0), 0);
    return { totalIn: sum("IN"), totalOut: sum("OUT") };
  }, [s.entries, s.settings, s.period, s.type, s.query]);
  useEffect(() => {
    if (!menu) return;
    const close = (e: Event) => { if (e instanceof KeyboardEvent ? e.key === "Escape" : !pill.current?.contains(e.target as Node)) setMenu(false); };
    addEventListener("mousedown", close);
    addEventListener("keydown", close);
    return () => { removeEventListener("mousedown", close); removeEventListener("keydown", close); };
  }, [menu]);

  const show = full ? formatMoney : formatTotal;
  const net = totalIn - totalOut;
  const plain = !s.period && s.type === "ALL" && !s.query.trim();
  const big = show(net, wallet.currency, style);
  const cut = wallet.currency === "MMK" ? big.lastIndexOf(" ") : -1;
  const label = plain ? t("balance") : t("period_type", s.period ? periodName(s.period, "long") : t("all_time"), t(s.type === "ALL" ? "all" : s.type === "IN" ? "cash_in" : "cash_out"));
  return (
    <div className="left">
      <div className="top" style={{ position: "relative" }}>
        <div ref={pill}>
          <button type="button" className="pill" style={{ padding: "0 10px 0 6px" }} aria-expanded={menu} aria-label={`${wallet.name}, ${t("switch_wallet")}`} onClick={() => setMenu(!menu)}>
            <span className="ic" style={{ width: 30, height: 30, fontSize: 15 }}>{wallet.emoji}</span>{wallet.name}<Icon name="down" />
          </button>
          {menu && (
            <div className="menu">
              {s.wallets.map((w) => (
                <button key={w.id} type="button" className={`row${w.id === wallet.id ? " on" : ""}`} onClick={() => { setMenu(false); selectWallet(w.id); }}>
                  <span className="ic" style={{ width: 32, height: 32, fontSize: 16 }}>{w.emoji}</span><span className="g t">{w.name}</span><span className="m">{w.currency}</span>
                </button>
              ))}
              <button type="button" className="row" onClick={() => { setMenu(false); openWallet(null); }}><span className="ic" style={{ width: 32, height: 32 }}><Icon name="plus" size={18} /></span>{t("new_wallet")}</button>
              <button type="button" className="row" onClick={() => go("wallets")}><span className="g">{t("all_wallets")}</span></button>
            </div>
          )}
        </div>
        <button type="button" className="ib" aria-label={t("settings")} onClick={() => go("settings")}><Icon name="gear" /></button>
      </div>
      {s.update && <div className="card" style={{ marginTop: 14, flex: "none" }}><button type="button" className="row" onClick={() => askUpdate(s.update!)}><span className="g b pri">{t("update_to", s.update)}</span><Chevron /></button></div>}
      <div className="bal">
        <h1 className="s m">{label}</h1>
        <button type="button" className={`big${net < 0 ? " ex" : ""}`} onClick={() => setFull(!full)}>{cut > 0 ? <>{big.slice(0, cut)}{" "}<small>{big.slice(cut + 1)}</small></> : big}</button>
        {!plain && <span className="s m">{t("wallet_balance", show(all.get(wallet.id) ?? 0, wallet.currency, style))}</span>}
      </div>
      <div className="two">
        <div className="tot"><span className="s m">{t("cash_in")}</span><b className="in">{totalIn ? "+" : ""}{show(totalIn, wallet.currency, style)}</b></div>
        <div className="tot"><span className="s m">{t("cash_out")}</span><b className="ex">{totalOut ? "−" : ""}{show(totalOut, wallet.currency, style)}</b></div>
      </div>
      <div className="wl">
        <div className="lab"><span>{t("wallets")}</span><button type="button" className="lk" onClick={() => go("wallets")}>{t("all")} {total}</button></div>
        <div className="card">
          {s.wallets.map((w) => (
            <button key={w.id} type="button" className={`row${w.id === wallet.id ? " on" : ""}`} aria-pressed={w.id === wallet.id} onClick={() => selectWallet(w.id)}>
              <span className="ic" style={w.id === wallet.id ? { background: "var(--card)" } : undefined}>{w.emoji}</span><span className="g t b">{w.name}</span><span>{formatTotal(all.get(w.id) ?? 0, w.currency, style)}</span>
            </button>
          ))}
        </div>
      </div>
      <SyncLine />
    </div>
  );
}

function MonthSheet({ period }: { period: string }) {
  const [year, setYear] = useState(Number(period.slice(0, 4)) || new Date().getFullYear());
  const pick = (next: string) => { useStore.setState({ period: next, picked: [] }); closeDialog(); };
  return (
    <Sheet title={t("choose_period")}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "center", gap: 8 }}>
        <button type="button" className="ib" aria-label={t("previous_year")} onClick={() => setYear(year - 1)}><Icon name="l" /></button>
        <span className="b" style={{ fontSize: 18 }}>{year}</span>
        <button type="button" className="ib" aria-label={t("next_year")} disabled={isLatest(String(year))} onClick={() => setYear(year + 1)}><Icon name="r" /></button>
      </div>
      <div className="mg">
        {Array.from({ length: 12 }, (_, m) => {
          const value = `${year}-${String(m + 1).padStart(2, "0")}`;
          return <button key={m} type="button" className={value === period ? "on" : ""} disabled={value > monthOf(Date.now())} onClick={() => pick(value)}>{monthName(m, "short")}</button>;
        })}
      </div>
      <div className="two">
        <button type="button" className="btn l" onClick={() => pick(String(year))}>{t("all_of_year", String(year))}</button>
        <button type="button" className="btn l" onClick={() => pick("")}>{t("all_time")}</button>
      </div>
    </Sheet>
  );
}

function Tools({ entries }: { entries: Entry[] }) {
  const { period, type, query, picked } = useStore();
  const set = useStore.setState;
  if (picked.length) {
    return (
      <div className="tools">
        <button type="button" className="ib" aria-label={t("clear_selection")} onClick={() => set({ picked: [] })}><Icon name="x" /></button>
        <span className="g b">{t("selected_count_other", picked.length)}</span>
        <button type="button" className="ib" aria-label={t("select_all")} onClick={() => set({ picked: picked.length === entries.length ? [] : entries.map((e) => e.id) })}><Icon name="all" /></button>
        <button type="button" className="ib ex" aria-label={t("delete")} onClick={() => void deleteEntries(picked)}><Icon name="trash" /></button>
      </div>
    );
  }
  const months = () => openDialog(<MonthSheet period={period} />);
  const year = period.length === 4;
  return (
    <div className="tools">
      {period ? (
        <div className="period">
          <button type="button" className="ib" aria-label={t(year ? "previous_year" : "previous_month")} onClick={() => set({ period: stepPeriod(period, -1) })}><Icon name="l" /></button>
          <button type="button" className="lb" onClick={months}><Icon name="cal" size={16} />{periodName(period, "short")}</button>
          <button type="button" className="ib" aria-label={t(year ? "next_year" : "next_month")} disabled={isLatest(period)} onClick={() => set({ period: stepPeriod(period, 1) })}><Icon name="r" /></button>
          <button type="button" className="ib" aria-label={t("show_all_months")} onClick={() => set({ period: "" })}><Icon name="x" size={16} /></button>
        </div>
      ) : <button type="button" className="pill" onClick={months}><Icon name="cal" size={16} />{t("all_time")}</button>}
      <Segments label={t("type")} options={[["ALL", t("all")], ["IN", t("cash_in")], ["OUT", t("cash_out")]]} value={type} onPick={(v) => set({ type: v })} />
      <label className="find"><Icon name="find" size={18} /><input id="search" type="search" placeholder={t("search")} aria-label={t("search_entries")} value={query} onChange={(e) => set({ query: e.target.value })} onKeyDown={(e) => { if (e.key === "Escape") set({ query: "" }); }} /></label>
    </div>
  );
}

/** Drawn at once; the rest follow as the list is scrolled, so years of entries don't slow the window down. */
const PAGE = 150;

function List({ entries }: { entries: Entry[] }) {
  const s = useStore();
  const [limit, setLimit] = useState(PAGE);
  const wallet = walletOf(s);
  const style = styleOf(s);
  const picking = s.picked.length > 0;
  useEffect(() => setLimit(PAGE), [wallet.id, s.period, s.type, s.query]);
  if (!entries.length) {
    const text = s.query.trim() || s.type !== "ALL" ? "empty_filtered" : !s.period ? "empty_all" : s.period.length === 4 ? "empty_year" : "empty_month";
    return <div className="scroll"><p className="none">{t(text)}</p></div>;
  }
  const toggle = (id: number) => useStore.setState({ picked: s.picked.includes(id) ? s.picked.filter((x) => x !== id) : [...s.picked, id] });
  const days: Entry[][] = [];
  for (const e of entries.slice(0, limit)) {
    const last = days.at(-1);
    if (last && dayOf(last[0].timestamp) === dayOf(e.timestamp)) last.push(e);
    else days.push([e]);
  }
  return (
    <div className="scroll" onScroll={(e) => { const box = e.currentTarget; if (limit < entries.length && box.scrollHeight - box.scrollTop - box.clientHeight < 800) setLimit(limit + PAGE); }}>
      {days.map((day, i) => {
        const month = monthOf(day[0].timestamp);
        return (
          <Fragment key={dayOf(day[0].timestamp)}>
            {(i === 0 || monthOf(days[i - 1][0].timestamp) !== month) && <h2 className="mon">{periodName(month, "long")}</h2>}
            <div className="card day">
              {day.map((e, n) => {
                const on = s.picked.includes(e.id);
                const time = timeName(e.timestamp);
                return (
                  <button key={e.id} type="button" className={`row${on ? " on" : ""}`} aria-pressed={picking ? on : undefined}
                    onClick={(ev) => (picking || ev.ctrlKey ? toggle(e.id) : openEntry(e, wallet))} onContextMenu={(ev) => { ev.preventDefault(); toggle(e.id); }}>
                    {picking && <span className="ck"><Icon name="ok" size={14} /></span>}
                    <Arrow type={e.type} />
                    <span className="g"><span className="t" style={{ display: "block" }}>{nameOf(e)}</span><FromNote title={e.noteTitle} /><span className="s m wtime">{dayName(e.timestamp)}, {time}</span></span>
                    <span className="when s m">{n === 0 && `${dayName(e.timestamp)}, `}{time}</span>
                    <span className={`amt ${e.type === "IN" ? "in" : "ex"}`}>{formatEntry(e.amount, e.type, wallet.currency, style)}</span>
                  </button>
                );
              })}
            </div>
          </Fragment>
        );
      })}
    </div>
  );
}

export function Home() {
  const s = useStore();
  const entries = useMemo(() => shownEntries(s), [s.entries, s.settings, s.period, s.type, s.query]);
  return (
    <div className="home">
      <Left />
      <div className="right">
        <Tools entries={entries} />
        <List entries={entries} />
        {!s.picked.length && <button type="button" className="fab" onClick={() => openEntry(null, walletOf(s))}><Icon name="plus" size={24} />{t("add_entry")}</button>}
      </div>
    </div>
  );
}
