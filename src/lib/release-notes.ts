/**
 * The notes of a release describe two programs: what comes first is for both, then follow parts under
 * `# Wersja natywna` and `# Wersja Tauri`. Leaves out the part of the native client.
 * `native/src/changelog.rs` does the same the other way round.
 */
export const tauriNotes = (text: string): string => {
  let isOurs = true;
  const lines = text.split("\n").filter((line) => {
    if (/^# /.test(line)) isOurs = !/natywn|native/i.test(line);
    return isOurs;
  });
  return lines.join("\n").trim();
};
