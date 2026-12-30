import { expect, test } from "vitest";
import { useMockStore } from "./mock-store";

test("links open without a question, also for who had it on by the old default", () => {
  const migrate = useMockStore.persist.getOptions().migrate!;
  expect(migrate({ warnExternalLinks: true, quitMessage: "pa", servers: [] }, 6)).toMatchObject({ warnExternalLinks: false, quitMessage: "pa" });
  expect(migrate({ warnExternalLinks: true, servers: [] }, 5)).toMatchObject({ warnExternalLinks: false });
  expect(useMockStore.getState().warnExternalLinks).toBe(false);
});
