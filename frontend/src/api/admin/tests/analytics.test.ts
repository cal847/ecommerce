import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { json, pair, resetAuthState, stubFetch } from "../../test-utils";
import { tokenStore } from "../../auth/tokens";
import {
  alignStart, bucketCount, getLowStock, getRevenue, getTopProducts, nairobiToday, periodLabel, resolveRange, resolveSeries,
} from "../analytics";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const today = "2026-03-20";
const query = (fetchMock: ReturnType<typeof stubFetch>) => Object.fromEntries(new URL(String(fetchMock.mock.calls[0][0])).searchParams);

describe("date helpers", () => {
  it("rounds down to the start of the bucket, with weeks starting on Monday", () => {
    expect(alignStart("day", "2026-03-11")).toBe("2026-03-11");
    expect(alignStart("week", "2026-03-11")).toBe("2026-03-09"); // a Wednesday
    expect(alignStart("week", "2026-03-09")).toBe("2026-03-09");
    expect(alignStart("week", "2026-03-15")).toBe("2026-03-09"); // a Sunday belongs to the week before
    expect(alignStart("month", "2026-03-11")).toBe("2026-03-01");
    expect(alignStart("year", "2026-03-11")).toBe("2026-01-01");
  });

  it("counts buckets", () => {
    expect(bucketCount("day", "2026-03-01", "2026-03-10")).toBe(10);
    expect(bucketCount("week", "2026-03-09", "2026-03-15")).toBe(1);
    expect(bucketCount("week", "2026-03-09", "2026-03-16")).toBe(2);
    expect(bucketCount("month", "2025-11-01", "2026-02-10")).toBe(4);
    expect(bucketCount("year", "2025-01-01", "2026-06-01")).toBe(2);
  });

  it("works out today in Nairobi, three hours ahead of UTC", () => {
    expect(nairobiToday(new Date("2026-12-30T22:00:00Z"))).toBe("2026-12-31");
    expect(nairobiToday(new Date("2026-12-30T20:59:00Z"))).toBe("2026-12-30");
  });

  it("labels chart points", () => {
    expect(periodLabel("2026-03-11", "day")).toBe("11 Mar");
    expect(periodLabel("2026-03-09", "week")).toBe("Wk 9 Mar");
    expect(periodLabel("2026-03-01", "month")).toBe("Mar 2026");
    expect(periodLabel("2026-01-01", "year")).toBe("2026");
  });
});

describe("ranges, like the server", () => {
  it("fills in defaults, clamps the end to today and rounds the start down", () => {
    expect(resolveSeries("day", undefined, undefined, today)).toEqual({ from: "2026-02-19", to: today });
    expect(resolveSeries("day", "2026-03-01", "2026-04-01", today)).toEqual({ from: "2026-03-01", to: today });
    expect(resolveSeries("week", "2026-03-11", "2026-03-15", today).from).toBe("2026-03-09");
    expect(resolveRange(undefined, undefined, today)).toEqual({ from: "2026-02-19", to: today });
  });

  it("refuses what the server refuses", () => {
    expect(() => resolveSeries("day", "2026-03-10", "2026-03-01", today)).toThrow();
    expect(() => resolveSeries("day", "2025-01-01", undefined, today)).toThrow(); // over 366 days
    expect(() => resolveSeries("day", "2026-04-01", undefined, today)).toThrow(); // entirely in the future
    expect(() => resolveSeries("month", "2020-01-01", undefined, today)).toThrow(); // over 60 months
    expect(() => resolveRange("2024-01-01", undefined, today)).toThrow();
    expect(() => resolveRange("2026-02-30", undefined, today)).toThrow(); // not a real date
    expect(() => resolveRange("31/03/2026", undefined, today)).toThrow();
  });
});

describe("calls", () => {
  it("sends the revenue filters and fails early on a bad range", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await getRevenue({ granularity: "week", from: "2026-03-11", to: "2026-03-15" });
    expect(query(fetchMock)).toEqual({ granularity: "week", from: "2026-03-11", to: "2026-03-15" });

    await expect(getRevenue({ granularity: "day", from: "2020-01-01", to: "2026-03-01" })).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("sends the top-products options", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await getTopProducts({ from: "2026-03-01", to: "2026-03-15", by: "variant", sort: "units", limit: 5 });
    expect(query(fetchMock)).toEqual({ from: "2026-03-01", to: "2026-03-15", by: "variant", sort: "units", limit: "5" });
  });

  it("checks the low-stock threshold before calling", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    for (const t of [-1, 1.5, 100_001]) await expect(getLowStock({ threshold: t })).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();
    await getLowStock({ threshold: 0 });
    expect(query(fetchMock)).toEqual({ threshold: "0" });
  });
});