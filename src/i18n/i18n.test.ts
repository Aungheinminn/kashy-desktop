import { expect, it } from "vitest";
import en from "./en.json";
import ja from "./ja.json";
import my from "./my.json";

const placeholders = (text: string) => [...text.matchAll(/%(?:\d\$)?[sd]/g)].map((m) => m[0]).sort();

it.each([["Burmese", my], ["Japanese", ja]])("every text is in %s, with the same values filled in", (_, texts) => {
  expect(Object.keys(texts).sort()).toEqual(Object.keys(en).sort());
  for (const [key, text] of Object.entries(texts)) expect([key, placeholders(text)]).toEqual([key, placeholders((en as Record<string, string>)[key])]);
});
