import { expect, it } from "vitest";
import { tauriNotes } from "./release-notes";

it("leaves out the part of the native client", () => {
  const notes = "# Luna IRC v1\r\n- both\r\n\r\n# Wersja natywna\r\n## Nowości\r\n- native\r\n\r\n# Wersja Tauri\r\n- ours\r\n";
  expect(tauriNotes(notes).replace(/\r/g, "")).toBe("# Luna IRC v1\n- both\n\n# Wersja Tauri\n- ours");
  expect(tauriNotes("- feat: native client\n## Native\n- x")).toBe("- feat: native client\n## Native\n- x");
});
