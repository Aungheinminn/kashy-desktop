import { type ReactNode, useEffect, useRef, useState } from "react";
import { closeDialog } from "../store";
import { t } from "../i18n";

const PATHS = {
  plus: "M12 5v14M5 12h14", x: "M6 6l12 12M18 6 6 18", back: "M19 12H5M11 6l-6 6 6 6", l: "M14 6l-6 6 6 6", r: "M10 6l6 6-6 6", down: "M7 10l5 5 5-5",
  cal: "M5 6h14v14H5zM5 10h14M9 3v4M15 3v4", find: "M16 16l4 4M17 11a6 6 0 1 1-12 0 6 6 0 0 1 12 0z", note: "M6 4h12v16H6zM9.5 9h5M9.5 13h5", trash: "M5 7h14M10 4h4M7 7l1 13h8l1-13", ok: "M6 12.5l4 4 8-9",
  all: "M4 12l4 4 7-9M12 15l1 1 7-9", hist: "M4 12a8 8 0 1 0 3-6.2M4 4v4h4M12 8v4l3 2",
  eye: "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  eyeOff: "M10 5.7a9 9 0 0 1 2-.2c6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-2.7 3.5M6.5 7.2A16.5 16.5 0 0 0 2.5 12S6 18.5 12 18.5a9 9 0 0 0 4.5-1.2M9.9 9.9a3 3 0 0 0 4.2 4.2M4 4l16 16",
  gear: "M4 7h9M17 7h3M4 17h3M11 17h9M17 7a2 2 0 1 1-4 0 2 2 0 0 1 4 0zM11 17a2 2 0 1 1-4 0 2 2 0 0 1 4 0z",
};
export const Icon = ({ name, size = 20 }: { name: keyof typeof PATHS; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={PATHS[name]} /></svg>
);
export const FromNote = ({ title }: { title: string }) => title && <span className="s m from"><Icon name="note" size={14} /><span className="t">{title}</span></span>;
export const Chevron = () => <span className="m"><Icon name="r" /></span>;

export function Segments<T extends string>({ options, value, onPick, look, label }: { options: [T, string][]; value: T; onPick: (v: T) => void; look?: (v: T) => string; label: string }) {
  return (
    <div className="seg" role="group" aria-label={label}>
      {options.map(([v, text]) => <button key={v} type="button" className={look?.(v)} aria-pressed={v === value} onClick={() => onPick(v)}>{text}</button>)}
    </div>
  );
}

export const Section = ({ title, children }: { title: string; children: ReactNode }) => <section><h2 className="sh">{title}</h2><div className="card">{children}</div></section>;

export function Row({ lead, title, sub, end, onClick, off, role, checked }: { lead?: ReactNode; title: ReactNode; sub?: ReactNode; end?: ReactNode; onClick?: () => void; off?: boolean; role?: "switch"; checked?: boolean }) {
  const inside = <>{lead}<span className="g">{title}{sub && <span className="s m" style={{ display: "block" }}>{sub}</span>}</span>{end}</>;
  const className = `row${off ? " dim" : ""}`;
  return onClick ? <button type="button" className={className} disabled={off} onClick={onClick} role={role} aria-checked={checked}>{inside}</button> : <div className={className}>{inside}</div>;
}
export const Toggle = ({ title, sub, on, onChange, off }: { title: string; sub?: ReactNode; on: boolean; onChange: (on: boolean) => void; off?: boolean }) => (
  <Row title={title} sub={sub} off={off} role="switch" checked={on} onClick={() => onChange(!on)} end={<span className="sw" />} />
);

/** A pop-up. Focus goes in and stays in, and goes back to where it was when it closes. */
export function Sheet({ title, children, onClose = closeDialog, sticky }: { title: string; children: ReactNode; onClose?: () => void; sticky?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(() => {});
  close.current = () => { if (!sticky) onClose(); };
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const inside = () => [...box.current!.querySelectorAll<HTMLElement>("button, input, textarea")].filter((e) => !(e as HTMLButtonElement).disabled);
    if (!box.current!.contains(document.activeElement)) (box.current!.querySelector<HTMLElement>("[data-first]") ?? inside()[0])?.focus();
    const keys = (e: KeyboardEvent) => {
      if (e.key === "Escape") close.current();
      if (e.key !== "Tab") return;
      const all = inside();
      const [from, to] = e.shiftKey ? [all[0], all.at(-1)] : [all.at(-1), all[0]];
      if (document.activeElement === from) { e.preventDefault(); to?.focus(); }
    };
    addEventListener("keydown", keys);
    return () => { removeEventListener("keydown", keys); if (before?.isConnected) before.focus(); };
  }, []);
  return (
    <div id="layer" onMouseDown={(e) => { if (e.target === e.currentTarget) close.current(); }}>
      <div className="sheet" role="dialog" aria-modal="true" aria-label={title} ref={box}>
        <div className="hd"><h2>{title}</h2><button type="button" className="ib" aria-label={t("close")} disabled={sticky} onClick={onClose}><Icon name="x" /></button></div>
        {children}
      </div>
    </div>
  );
}

/** Draws again every so often, so "5 min ago" moves on by itself. */
export function useTick(ms: number) {
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), ms);
    return () => clearInterval(timer);
  }, [ms]);
}

/** `wait` is how many seconds pass before the action can be chosen. */
export function Confirm({ title, message, action, onYes, wait = 0 }: { title: string; message: string; action: string; onYes: () => void; wait?: number }) {
  const [left, setLeft] = useState(wait);
  useEffect(() => {
    if (!wait) return;
    const timer = setInterval(() => setLeft((n) => Math.max(0, n - 1)), 1000);
    return () => clearInterval(timer);
  }, [wait]);
  return (
    <Sheet title={title}>
      <p className="m">{message}</p>
      <div className="two">
        <button type="button" className="btn l" data-first onClick={closeDialog}>{t("cancel")}</button>
        <button type="button" className="btn d" disabled={left > 0} onClick={() => { closeDialog(); onYes(); }}>{left > 0 ? t("delete_countdown", left) : action}</button>
      </div>
    </Sheet>
  );
}
