import { describe, expect, it } from "vitest";
import { isIgnored } from "./ignore";

describe("isIgnored", () => {
  it("matches nick, host and full masks like the backend", () => {
    expect(isIgnored(["Spammer"], "spammer")).toBe(true);
    expect(isIgnored(["Spammer"], "spammer2", "u@h")).toBe(false);
    expect(isIgnored(["@box.evil.net"], "anyone", "me@box.evil.net")).toBe(true);
    expect(isIgnored(["*@*.evil.net"], "anyone", "me@box.evil.net")).toBe(true);
    expect(isIgnored(["bob!*@10.0.?.*"], "Bob", "x@10.1.3.7")).toBe(false);
    expect(isIgnored(["@evil.net"], "bob")).toBe(false);
    expect(isIgnored([""], "bob")).toBe(false);
  });
});
