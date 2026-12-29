import { expect, it } from "vitest";
import { type AmountStyle, convert, formatEntry, formatMoney, formatTotal, parseAmount, toInput } from "./money";

const plain: AmountStyle = { kyat: "MMK", grouping: "COMMA", myanmarDigits: false, short: true };

it("writes amounts the way the Android app does", () => {
  expect(formatMoney(125_000_000, "MMK", plain)).toBe("1,250,000 MMK");
  expect(formatMoney(-125_050, "USD", plain)).toBe("−$1,250.50");
  expect(formatMoney(125_000, "JPY", plain)).toBe("¥1,250");
  expect(formatEntry(4_500_000, "IN", "MMK", plain)).toBe("+45,000 MMK");
  expect(formatMoney(125_000_000, "MMK", { ...plain, kyat: "KS", grouping: "PERIOD" })).toBe("1.250.000 Ks");
  expect(formatMoney(125_050, "USD", { ...plain, grouping: "PERIOD" })).toBe("$1.250,50");
  expect(formatMoney(125_000_000, "MMK", { ...plain, kyat: "KYAT", grouping: "SPACE", myanmarDigits: true })).toBe("၁\u202F၂၅၀\u202F၀၀၀ ကျပ်");
});

it("shortens totals from one million", () => {
  expect(formatTotal(54_850_000, "MMK", plain)).toBe("548,500 MMK");
  expect(formatTotal(125_000_000, "MMK", plain)).toBe("1.25M MMK");
  expect(formatTotal(-250_000_000_000, "MMK", plain)).toBe("−2.5B MMK");
  expect(formatTotal(99_999_999_900, "MMK", plain)).toBe("1B MMK");
  expect(formatTotal(125_000_000, "MMK", { ...plain, short: false })).toBe("1,250,000 MMK");
});

it("reads typed amounts", () => {
  expect(parseAmount("12,500", "MMK")).toBe(1_250_000);
  expect(parseAmount("12.5", "MMK")).toBeNull();
  expect(parseAmount("12.5", "USD")).toBe(1_250);
  expect(parseAmount("0.07", "USD")).toBe(7);
  for (const wrong of ["", "0", "-1", "12.505", "abc"]) expect(parseAmount(wrong, "USD")).toBeNull();
  expect(toInput(1_250, "USD")).toBe("12.50");
});

it("converts only with the rates it has", () => {
  const rates = { MMK: 1, USD: 4400 };
  expect(convert(100, "USD", "MMK", rates)).toBe(440_000);
  expect(convert(440_000, "MMK", "USD", rates)).toBe(100);
  expect(convert(100, "JPY", "MMK", rates)).toBeNull();
  expect(convert(100, "JPY", "JPY", {})).toBe(100);
});
