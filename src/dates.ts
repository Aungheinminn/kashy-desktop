import { lang, t, tn } from "./i18n";

/** "" is all time, "2026" a year and "2026-12" a month. */
export type Period = string;

const pad = (n: number) => String(n).padStart(2, "0");
export const monthOf = (at: number | Date) => { const d = new Date(at); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}`; };
export const dayOf = (at: number | Date) => `${monthOf(at)}-${pad(new Date(at).getDate())}`;
export const inPeriod = (at: number, period: Period) => monthOf(at).startsWith(period);

export function stepPeriod(period: Period, by: number): Period {
  if (period.length === 4) return String(Number(period) + by);
  const [y, m] = period.split("-").map(Number);
  return monthOf(new Date(y, m - 1 + by, 1));
}
/** Whether there is nothing after `period` yet. */
export const isLatest = (period: Period, now = new Date()) => period >= (period.length === 4 ? String(now.getFullYear()) : monthOf(now));

/** What a date field holds, in this PC's time. */
export const toField = (at: number) => { const d = new Date(at); return `${dayOf(at)}T${pad(d.getHours())}:${pad(d.getMinutes())}`; };
/** Keeps the seconds of `before` when the minute didn't change, so opening and saving an entry doesn't move it. */
export function fromField(text: string, before: number): number {
  return text === toField(before) ? before : new Date(text).getTime();
}

const format = (at: number | Date, options: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(lang() === "en" ? "en-GB" : lang(), { numberingSystem: "latn", ...options }).format(at);
export const monthName = (month: number, style: "long" | "short") => format(new Date(2026, month, 1), { month: style });
export function periodName(period: Period, style: "long" | "short"): string {
  const [y, m] = period.split("-").map(Number);
  return period.length === 4 ? period : format(new Date(y, m - 1, 1), { month: style, year: "numeric" });
}
export const dayName = (at: number) => format(at, { day: "numeric", month: "short" });
export const timeName = (at: number) => format(at, { hour: "numeric", minute: "2-digit", hour12: true }).replace(/\b(am|pm)\b/, (x) => x.toUpperCase());
export const dateName = (at: number) => `${format(at, { day: "numeric", month: "short", year: "numeric" })}, ${timeName(at)}`;

/** "just now", minutes within the hour, then today, yesterday or a date, with the time. */
export function agoName(at: number, now = Date.now()): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return t("sync_just_now");
  if (minutes < 60) return tn("sync_minutes_ago", minutes);
  const yesterday = new Date(now);
  yesterday.setDate(yesterday.getDate() - 1);
  if (dayOf(at) === dayOf(now)) return t("sync_today_at", timeName(at));
  if (dayOf(at) === dayOf(yesterday)) return t("sync_yesterday_at", timeName(at));
  const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear();
  return t("sync_date_at", format(at, { day: "numeric", month: "short", year: sameYear ? undefined : "numeric" }), timeName(at));
}
