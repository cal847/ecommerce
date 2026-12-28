import { expect, it } from "vitest";
import { formatKsh, toCents } from "./money";

it("formats cents as shillings", () => {
  expect(formatKsh(12000)).toBe("Ksh 120");
  expect(formatKsh(1250000)).toBe("Ksh 12,500");
  expect(formatKsh(12050)).toBe("Ksh 120.50");
  expect(toCents(60)).toBe(6000);
});