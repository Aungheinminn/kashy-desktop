import { expect, it } from "vitest";
import { agoName, dayName, fromField, inPeriod, isLatest, periodName, stepPeriod, timeName, toField } from "./dates";

const at = new Date(2026, 11, 28, 18, 40, 12).getTime();

it("steps by month or by year", () => {
  expect([stepPeriod("2026-12", 1), stepPeriod("2026-01", -1), stepPeriod("2026", -1)]).toEqual(["2027-01", "2025-12", "2025"]);
  const now = new Date(2026, 11, 29);
  expect([isLatest("2026-12", now), isLatest("2026-11", now), isLatest("2026", now), isLatest("2025", now)]).toEqual([true, false, true, false]);
});

it("knows what is in a period", () => {
  expect(["", "2026", "2026-12", "2026-11"].map((p) => inPeriod(at, p))).toEqual([true, true, true, false]);
});

it("keeps the exact time of an entry that wasn't moved", () => {
  expect(toField(at)).toBe("2026-12-28T18:40");
  expect(fromField("2026-12-28T18:40", at)).toBe(at);
  expect(fromField("2026-12-28T18:41", at)).toBe(new Date(2026, 11, 28, 18, 41).getTime());
});

it("names dates", () => {
  expect([dayName(at), timeName(at), periodName("2026-12", "long"), periodName("2026-12", "short"), periodName("2026", "long")]).toEqual(["28 Dec", "6:40 PM", "December 2026", "Dec 2026", "2026"]);
});

it("says how long ago a sync was", () => {
  const ago = (y: number, m: number, d: number, h: number, min: number) => agoName(new Date(y, m, d, h, min).getTime(), at);
  expect([ago(2026, 11, 28, 18, 40), ago(2026, 11, 28, 18, 35), ago(2026, 11, 28, 9, 5), ago(2026, 11, 27, 23, 0), ago(2026, 10, 2, 9, 0), ago(2025, 10, 2, 9, 0)])
    .toEqual(["just now", "5 min ago", "today at 9:05 AM", "yesterday at 11:00 PM", "2 Nov at 9:00 AM", "2 Nov 2025 at 9:00 AM"]);
});
