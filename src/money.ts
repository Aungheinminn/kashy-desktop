import type { Currency, EntryType } from "./api";

export type Kyat = "MMK" | "KS" | "KYAT";
export type Grouping = "COMMA" | "SPACE" | "PERIOD";
export interface AmountStyle { kyat: Kyat; grouping: Grouping; myanmarDigits: boolean; short: boolean }

export const KYAT_TEXT: Record<Kyat, string> = { MMK: "MMK", KS: "Ks", KYAT: "ကျပ်" };
export const decimals = (c: Currency) => (c === "USD" ? 2 : 0);

/** Applies the grouping and digit settings to a number already formatted with US separators. */
function styled(us: string, s: AmountStyle): string {
  const grouped = s.grouping === "COMMA" ? us : s.grouping === "SPACE" ? us.replaceAll(",", "\u202F") : us.replace(/[.,]/g, (c) => (c === "," ? "." : ","));
  return s.myanmarDigits ? grouped.replace(/\d/g, (d) => String.fromCharCode(0x1040 + Number(d))) : grouped;
}

const withUnit = (n: string, c: Currency, s: AmountStyle) => (c === "MMK" ? `${n} ${KYAT_TEXT[s.kyat]}` : (c === "USD" ? "$" : "¥") + n);
const sign = (minor: number) => (minor < 0 ? "−" : "");

function number(minor: number, c: Currency): string {
  const digits = decimals(c);
  return (Math.abs(minor) / 100).toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

/** Stands in for an amount while amounts are hidden. The same for all, so its length says nothing about the amount. */
export const HIDDEN_AMOUNT = "******";

/** `minor` is in hundredths; negative values get a typographic minus. */
export const formatMoney = (minor: number, c: Currency, s: AmountStyle) => sign(minor) + withUnit(styled(number(minor, c), s), c, s);
export const formatEntry = (minor: number, type: EntryType, c: Currency, s: AmountStyle) => (type === "IN" ? "+" : "−") + formatMoney(minor, c, s);
export const formatRate = (rate: number, s: AmountStyle) => styled(rate.toLocaleString("en-US", { maximumFractionDigits: 4 }), s);

/** Totals shorten from 1 million, so everyday amounts stay exact. */
export function formatTotal(minor: number, c: Currency, s: AmountStyle): string {
  const major = Math.abs(minor) / 100;
  if (!s.short || major < 1e6) return formatMoney(minor, c, s);
  const millions = Math.round(major / 1e4) / 100;
  const text = millions < 1000 ? `${styled(String(millions), s)}M` : `${styled(String(Math.round(major / 1e7) / 100), s)}B`;
  return sign(minor) + withUnit(text, c, s);
}

/** Hundredths, or null unless the text is positive and fits the currency's decimals. */
export function parseAmount(text: string, c: Currency): number | null {
  const clean = text.trim().replaceAll(",", "");
  if (!(decimals(c) ? /^\d{1,13}(\.\d{0,2})?$/ : /^\d{1,13}$/).test(clean)) return null;
  const minor = Math.round(Number(clean) * 100);
  return minor > 0 ? minor : null;
}

export const toInput = (minor: number, c: Currency) => (minor / 100).toFixed(decimals(c));

/** Kyat for one of each currency. A currency without a rate is missing. */
export type Rates = Partial<Record<Currency, number>>;

/** `minor` in another currency, or null when a rate for it is missing. */
export function convert(minor: number, from: Currency, to: Currency, rates: Rates): number | null {
  if (from === to) return minor;
  const [a, b] = [rates[from], rates[to]];
  return a && b ? Math.round((minor * a) / b) : null;
}
