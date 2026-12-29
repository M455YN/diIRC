import { describe, expect, it } from "vitest";
import { findBookmarkHit } from "./bookmark-jump";

const hit = (offset: number, timestamp: string, sender = "bob", content = "ok") => ({ offset, timestamp, sender, content });
const bookmark = {
  messageId: "3f2a",
  serverId: "s",
  path: "/servers/s/channels/c",
  chatLabel: "general",
  nick: "Bob",
  content: "ok",
  timestamp: "",
  createdAt: new Date("2026-12-29T18:00:00").getTime(),
};

describe("findBookmarkHit", () => {
  const hits = [hit(300, "2026-12-29 19:00:00"), hit(200, "2026-12-29 17:00:00"), hit(150, "2026-12-29 16:59:00", "ala"), hit(100, "2026-12-01 10:00:00")];

  it("trusts the offset of a message that came from the log", () => {
    expect(findBookmarkHit({ ...bookmark, messageId: "log-s-c-100" }, hits)?.offset).toBe(100);
  });
  it("finds a live message by when it was sent, or by when it was bookmarked", () => {
    const sentAt = new Date("2026-12-01T10:00:01").toISOString();
    expect(findBookmarkHit({ ...bookmark, sentAt }, hits)?.offset).toBe(100);
    expect(findBookmarkHit(bookmark, hits)?.offset).toBe(200);
  });
  it("compares whole texts and knows lines", () => {
    expect(findBookmarkHit({ ...bookmark, content: "o" }, hits)).toBeUndefined();
    const long = hit(5, "2026-12-01 10:00:00", "bob", `a\u0085${"b".repeat(400)}`);
    expect(findBookmarkHit({ ...bookmark, content: `a\n${"b".repeat(298)}` }, [long])?.offset).toBe(5);
  });
});
