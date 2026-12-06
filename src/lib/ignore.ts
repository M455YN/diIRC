// Same mask rules as src-tauri/src/ignore.rs: `nick`, `nick!user@host`, `user@host`, `@host`, `*` and `?`.
export function isIgnored(masks: string[], nick: string, userHost = ""): boolean {
  if (!masks.length) return false;
  const [user, host] = userHost.includes("@") ? userHost.split("@") : ["", userHost];
  const subject = `${nick}!${user}@${host}`;
  return masks.some((raw) => {
    const mask = raw.trim();
    if (!mask) return false;
    const full = mask.includes("!") ? mask : mask.includes("@") ? `*!${mask.startsWith("@") ? "*" : ""}${mask}` : `${mask}!*@*`;
    const body = full.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".");
    return new RegExp(`^${body}$`, "is").test(subject);
  });
}
