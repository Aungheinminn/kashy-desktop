import en from "./en.json";
import ja from "./ja.json";
import my from "./my.json";

export type Lang = "en" | "my" | "ja";
export type Key = keyof typeof en;
type Plural = { [K in Key]: K extends `${infer P}_other` ? P : never }[Key];

const TEXTS: Record<Lang, Partial<Record<string, string>>> = { en, my, ja };
let current: Lang = "en";
export const setLang = (lang: Lang) => { current = lang; };
export const lang = () => current;

export function t(key: Key, ...args: (string | number)[]): string {
  let next = 0;
  return (TEXTS[current][key] ?? en[key]).replace(/%(?:(\d)\$)?[sd]/g, (_, n?: string) => String(args[n ? Number(n) - 1 : next++] ?? "")).replaceAll("%%", "%");
}

export const tn = (key: Plural, count: number): string => t(`${key}_${count === 1 ? "one" : "other"}` as Key, count);
