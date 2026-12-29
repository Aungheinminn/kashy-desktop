import { api } from "../api";
import { t, tn } from "../i18n";
import { formatEntry } from "../money";
import { change, openDialog, styleOf, toast, useStore } from "../store";
import { Arrow, nameOf } from "./Home";
import { Confirm } from "./parts";
import { Head } from "./Wallets";

const DAY = 86_400_000;
const daysLeft = (at: number) => Math.min(30, Math.max(1, Math.ceil((at + 30 * DAY - Date.now()) / DAY)));

export function Deleted() {
  const s = useStore();
  const style = styleOf(s);
  const entries = s.entries.filter((e) => e.deletedAt !== null).sort((a, b) => b.deletedAt! - a.deletedAt!);
  const forever = (id: number) => openDialog(<Confirm title={t("delete_forever_title")} message={t("cant_undo")} action={t("delete")} onYes={() => void change(() => api.deleteForever(id))} />);
  const empty = () => openDialog(<Confirm title={tn("empty_recently_deleted_title", entries.length)} message={t("cant_undo")} action={t("delete")} onYes={() => void change(api.emptyDeleted)} />);
  return (
    <div className="page"><div className="slim">
      <Head title={t("recently_deleted")}>{entries.length > 0 && <button type="button" className="lk ex" onClick={empty}>{t("empty_recently_deleted")}</button>}</Head>
      {entries.length === 0 ? <p className="none" style={{ whiteSpace: "pre-line" }}>{t("recently_deleted_empty", 30)}</p> : (
        <>
          <p className="m" style={{ padding: "0 8px 14px" }}>{t("deleted_hint", 30)}</p>
          <div className="card">
            {entries.map((e) => {
              const wallet = s.wallets.find((w) => w.id === e.walletId)!;
              return (
                <div key={e.id} className="row">
                  <Arrow type={e.type} />
                  <span className="g"><span className="t" style={{ display: "block" }}>{nameOf(e)}</span><span className="s m">{wallet.name}, {tn("days_left", daysLeft(e.deletedAt!))}</span></span>
                  <span className={`b ${e.type === "IN" ? "in" : "ex"}`}>{formatEntry(e.amount, e.type, wallet.currency, style)}</span>
                  <button type="button" className="lk" onClick={() => void change(async () => { await api.restoreEntries([e.id]); return true; }).then((ok) => ok && toast(t("entry_restored")))}>{t("restore")}</button>
                  <button type="button" className="lk ex" onClick={() => forever(e.id)}>{t("delete_forever")}</button>
                </div>
              );
            })}
          </div>
        </>
      )}
    </div></div>
  );
}
