import { invoke } from "@tauri-apps/api/core";
import { useAppearanceStyleStore } from "@/hooks/use-appearance-style";
import { useAvatarStore } from "@/hooks/use-avatar-store";
import { useBookmarkStore, type MessageBookmark } from "@/hooks/use-bookmark-store";
import { useLanguageStore } from "@/hooks/use-language-store";
import { useNotesStore, type GeneralNote } from "@/hooks/use-notes-store";
import { useReactionStore, type MessageReactions } from "@/hooks/use-reaction-store";
import { hashDataUrl } from "@/lib/avatars";
import { formatMessageDate, getServerSelfMember, useMockStore } from "@/lib/mock-store";
import { buildExport, importedServer } from "@/lib/settings-transfer";
import { isTauriEnvironment } from "@/lib/update-service";
import type { NotificationOverride, Server } from "@/types";

/*
 * Changing between this client and the native one (native/src/handover.rs). Both write to the same chat logs;
 * everything else goes through two files in the app data folder:
 *
 *   to-native.json  all we know, written when the native client is started from here
 *   to-tauri.json   what changed there since then, a JSON merge patch (RFC 7386), so what only we know stays
 */

type Json = Record<string, any>;

const isChannel = (name: string) => /^[#&]/.test(name);
/** Channels are stored with or without the `#`. */
const channelKey = (name: string) => (isChannel(name) ? name : `#${name}`).toLowerCase();
const isObject = (value: unknown): value is Json => typeof value === "object" && value !== null && !Array.isArray(value);

export function mergePatch(target: unknown, patch: unknown): any {
  if (!isObject(patch)) return patch;
  const out: Json = isObject(target) ? { ...target } : {};
  for (const [key, value] of Object.entries(patch)) {
    if (value === null) delete out[key];
    else out[key] = mergePatch(out[key], value);
  }
  return out;
}

const conversationId = (server: Server, memberId: string) =>
  [getServerSelfMember(server, useMockStore.getState().currentProfile.id).id, memberId].sort().join("-");

const pad = (n: number) => String(n).padStart(2, "0");
/** Local time as in the logs, `YYYY-MM-DD HH:MM:SS`. */
const logTime = (iso: string) => {
  const d = new Date(iso);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
};

interface NativeBookmark {
  server: string;
  chat: string;
  nick: string;
  time: string;
  text: string;
}

/** The same in both clients (`Bookmark::key`). */
const bookmarkKey = (b: NativeBookmark) => [b.server, b.chat.toLowerCase(), b.time, b.nick.toLowerCase()].join("|");

/** The person of a private conversation, also when this client has not met them yet. */
function memberOf(serverId: string, nick: string) {
  const find = () =>
    useMockStore.getState().servers.find((s) => s.id === serverId)?.members.find((m) => m.profile.name.toLowerCase() === nick.toLowerCase());
  if (!find()) {
    const { historicalConversations } = useMockStore.getState();
    useMockStore.getState().syncActiveConversationsWithDisk(serverId, [nick]);
    // That was only for the member; the list of old conversations is made from the logs later.
    useMockStore.setState({ historicalConversations });
  }
  return find();
}

/** Null when the person is gone or the bookmark is so old that it does not know when its message was sent. */
function toNativeBookmark(bookmark: MessageBookmark): NativeBookmark | null {
  const server = useMockStore.getState().servers.find((s) => s.id === bookmark.serverId);
  const [, , , kind, rawId] = bookmark.path.split("/");
  const id = decodeURIComponent(rawId ?? "");
  // The label is the name of the channel, also after leaving it.
  const channel = kind === "channels" ? (server?.channels.find((c) => c.id === id)?.name ?? bookmark.chatLabel) : undefined;
  const chat = channel ? (isChannel(channel) ? channel : `#${channel}`) : server?.members.find((m) => m.id === id)?.profile.name;
  if (!chat || !bookmark.sentAt || Number.isNaN(Date.parse(bookmark.sentAt))) return null;
  // The cut after 300 characters can go through the middle of an emoji, which is not valid text elsewhere.
  const text = bookmark.content.replace(/[\ud800-\udbff]$/, "").replace(/\n/g, "\u0085");
  return { server: bookmark.serverId, chat, nick: bookmark.nick, time: logTime(bookmark.sentAt), text };
}

const mapValues = <T, R>(object: Record<string, T>, change: (value: T) => R): Record<string, R> =>
  Object.fromEntries(Object.entries(object).map(([key, value]) => [key, change(value)]));

/** Reactions with `nick -> true` instead of lists, so a patch can add and remove single ones. */
const reactionMap = (byChat: Record<string, Record<string, MessageReactions>>) =>
  mapValues(byChat, (chat) => mapValues(chat, (message) => mapValues(message, (nicks) => Object.fromEntries(nicks.map((nick) => [nick, true])))));

export async function buildHandover(): Promise<string> {
  const file: Json = JSON.parse(await buildExport({ settings: true, servers: true, includePasswords: true }));
  const state = useMockStore.getState();
  const byServer = <T,>(value: (server: Server) => T) => Object.fromEntries(state.servers.map((server) => [server.id, value(server)]));
  file.personal = {
    ignoredUsers: state.ignoredUsers,
    highlightWords: state.highlightWords,
    private: byServer((server) =>
      (state.activeConversations[server.id] ?? []).flatMap((id) => server.members.find((m) => m.id === id)?.profile.name ?? []),
    ),
    chatRules: byServer((server) => ({
      ...Object.fromEntries(server.channels.filter((c) => c.notificationSettings).map((c) => [channelKey(c.name), c.notificationSettings])),
      ...Object.fromEntries(
        server.members
          .map((m) => [m.profile.name.toLowerCase(), state.conversationNotificationSettings[conversationId(server, m.id)]] as const)
          .filter(([, rules]) => rules),
      ),
    })),
    bookmarks: useBookmarkStore.getState().bookmarks.map(toNativeBookmark).filter(Boolean),
    notes: useNotesStore.getState().notes,
    reactions: reactionMap(useReactionStore.getState().byChat),
    avatars: mapValues(useAvatarStore.getState().own, (avatar) => avatar.dataUrl),
    disconnected: Object.keys(state.manuallyDisconnectedServers).filter((id) => state.manuallyDisconnectedServers[id]),
  };
  return JSON.stringify(file);
}

/** The same server, added here by hand before the clients met. */
const twinOf = (fields: Json) =>
  useMockStore.getState().servers.find((s) => s.host === fields.host && s.port === fields.port && s.name === fields.name);

/** Servers that both clients had under different ids get ours everywhere, and one history. */
export async function joinTwins(changes: Json): Promise<Json> {
  for (const [id, change] of Object.entries<Json | null>(changes.servers ?? {})) {
    const known = useMockStore.getState().servers.some((s) => s.id === id);
    const twin = change && !known ? twinOf(change) : undefined;
    if (!change || !twin) continue;
    try {
      await invoke("handover_same_server", { old: id, new: twin.id });
    } catch (error) {
      console.error("The histories of a server were not joined:", error);
      continue;
    }
    // Its settings here are as good as those there, so only what was open is added.
    const { channels, private: privateChats, chatRules } = change;
    changes = { ...changes, servers: { ...changes.servers, [id]: { channels, private: privateChats, chatRules } } };
    // An id is a whole text or the beginning of a key, as in `rename` of the native client.
    const text = ['"', "|", "/"].reduce((json, end) => json.split(`"${id}${end}`).join(`"${twin.id}${end}`), JSON.stringify(changes));
    changes = JSON.parse(text);
  }
  return changes;
}

function patchServer(id: string, change: Json) {
  const store = useMockStore.getState();
  const { channels = {}, private: privateChats = {}, chatRules = {}, avatar, disconnected, id: _id, ...fields } = change;
  const known = store.servers.find((s) => s.id === id);
  if (!known) {
    // A change of a server that was removed here in the meantime has no address.
    if (typeof fields.host !== "string" || typeof fields.name !== "string") return;
    // Only when `joinTwins` failed; the native client tries again the next time it starts from here.
    if (twinOf(fields)) return;
    useMockStore.setState({ servers: [...store.servers, importedServer({ ...fields, channels: [] }, id, store.currentProfile)] });
  }

  useMockStore.setState((state) => ({
    servers: state.servers.map((server) => {
      if (server.id !== id) return server;
      const next: Server = mergePatch(server, fields);
      if (fields.nicknames) {
        const self = getServerSelfMember(server, state.currentProfile.id);
        next.members = server.members.map((m) => (m === self ? { ...m, profile: { ...m.profile, name: fields.nicknames[0] } } : m));
      }
      if (fields.onConnectCommands) {
        // The native client joins channels with a key through commands.
        const joins = new Set(server.channels.filter((c) => c.key).map((c) => `/join ${isChannel(c.name) ? c.name : `#${c.name}`} ${c.key}`));
        next.onConnectCommands = fields.onConnectCommands.filter((line: string) => !joins.has(line));
      }
      const wanted = new Map(Object.entries(channels).map(([name, value]) => [channelKey(name), { name, value }]));
      next.channels = server.channels.filter((c) => wanted.get(channelKey(c.name))?.value !== null);
      const added = [...wanted.values()].filter(({ name, value }) => value !== null && !next.channels.some((c) => channelKey(c.name) === channelKey(name)));
      if (added.length) {
        const imported = importedServer({ nicknames: ["-"], channels: added.map(({ name }) => ({ name })) }, id, state.currentProfile).channels;
        next.channels = [...next.channels, ...imported];
      }
      next.channels = next.channels.map((c) =>
        channelKey(c.name) in chatRules ? { ...c, notificationSettings: mergePatch(c.notificationSettings, chatRules[channelKey(c.name)]) ?? undefined } : c,
      );
      return next;
    }),
    serverMotdPolicies: fields.motdPolicy ? { ...state.serverMotdPolicies, [id]: fields.motdPolicy } : state.serverMotdPolicies,
    serverMediaCollapsePolicies: fields.autoCollapseImages
      ? { ...state.serverMediaCollapsePolicies, [id]: fields.autoCollapseImages }
      : state.serverMediaCollapsePolicies,
    manuallyDisconnectedServers:
      typeof disconnected === "boolean" ? { ...state.manuallyDisconnectedServers, [id]: disconnected } : state.manuallyDisconnectedServers,
  }));

  if (avatar !== undefined) useAvatarStore.getState().setOwn(id, avatar ? { dataUrl: avatar, hash: hashDataUrl(avatar) } : null);

  const people = new Set([...Object.keys(privateChats), ...Object.keys(chatRules).filter((name) => !isChannel(name))]);
  for (const name of people) {
    const member = memberOf(id, name);
    const server = useMockStore.getState().servers.find((s) => s.id === id);
    if (!member || !server) continue;
    if (privateChats[name] === null) useMockStore.getState().closeConversation(id, member.id);
    else if (name in privateChats) useMockStore.getState().openConversation(id, member.id);
    if (name in chatRules) {
      useMockStore.setState((state) => {
        const settings = { ...state.conversationNotificationSettings };
        const key = conversationId(server, member.id);
        const rules: NotificationOverride | null = mergePatch(settings[key], chatRules[name]);
        if (rules) settings[key] = rules;
        else delete settings[key];
        return { conversationNotificationSettings: settings };
      });
    }
  }
}

export function applyChanges(changes: Json) {
  if (isObject(changes.settings)) {
    const store = useMockStore.getState() as Json;
    const known = Object.entries(changes.settings).filter(([key, value]) => key in store && typeof store[key] !== "function" && value !== null);
    useMockStore.setState(Object.fromEntries(known.map(([key, value]) => [key, mergePatch(store[key], value)])));
  }

  const { extraStorage } = changes;
  if (isObject(extraStorage)) {
    const language = extraStorage["app-language"];
    if (language) useLanguageStore.setState({ language: JSON.parse(language).state.language });
    // The native client has only one style, so it says nothing about ours.
    const look = extraStorage["diirc-appearance-style"];
    if (look) useAppearanceStyleStore.setState({ layout: JSON.parse(look).state.layout });
    if (extraStorage.theme) localStorage.setItem("theme", extraStorage.theme);
  }

  for (const [id, change] of Object.entries<Json | null>(changes.servers ?? {})) {
    if (change) patchServer(id, change);
    else useMockStore.getState().deleteServer(id);
  }

  if (isObject(changes.reactions)) {
    const map = mergePatch(reactionMap(useReactionStore.getState().byChat), changes.reactions);
    const lists = mapValues<Json, any>(map, (chat) => mapValues<Json, any>(chat, (message) => mapValues<Json, string[]>(message, Object.keys)));
    useReactionStore.setState({ byChat: lists });
  }

  if (isObject(changes.notes)) {
    const old = Object.fromEntries(useNotesStore.getState().notes.map((note) => [note.id, note]));
    // A change of a note that was removed here in the meantime does not have all its parts.
    const notes = Object.values<GeneralNote>(mergePatch(old, changes.notes)).filter((note) => note.id);
    useNotesStore.setState({ notes });
  }

  if (isObject(changes.bookmarks)) {
    const store = useMockStore.getState();
    const old = useBookmarkStore.getState().bookmarks;
    const keyOf = (bookmark: MessageBookmark) => {
      const native = toNativeBookmark(bookmark);
      return native && bookmarkKey(native);
    };
    const keys = new Set(old.map(keyOf));
    const kept = old.filter((bookmark) => changes.bookmarks[keyOf(bookmark) ?? ""] !== null);
    const added = Object.entries<NativeBookmark | null>(changes.bookmarks).flatMap(([key, b]): MessageBookmark[] => {
      const server = store.servers.find((s) => s.id === b?.server);
      if (!b?.chat || !b.time || !server || keys.has(key)) return [];
      // A channel that was left keeps its bookmarks under its name.
      const channel = isChannel(b.chat) ? (server.channels.find((c) => channelKey(c.name) === channelKey(b.chat)) ?? { id: "left", name: b.chat }) : undefined;
      const member = channel ? undefined : memberOf(server.id, b.chat);
      if (!channel && !member) return [];
      const sentAt = new Date(b.time.replace(" ", "T")).toISOString();
      return [
        {
          messageId: `native-${key}`,
          serverId: server.id,
          path: `/servers/${server.id}/${channel ? `channels/${channel.id}` : `conversations/${member!.id}`}`,
          chatLabel: channel ? channel.name : "Private message",
          nick: b.nick,
          content: b.text.replace(/\u0085/g, "\n").slice(0, 300),
          timestamp: formatMessageDate(sentAt, store.dateFormatPreset, store.customDateFormat),
          sentAt,
          createdAt: Date.now(),
        },
      ];
    });
    useBookmarkStore.setState({ bookmarks: [...added.reverse(), ...kept] });
  }
}

/** The main store is written with a delay; this makes it happen now. */
const flushStores = () => window.dispatchEvent(new Event("pagehide"));

/** Takes over what was done in the native client. Runs before the app connects anywhere. */
export async function receiveHandover(): Promise<void> {
  if (!isTauriEnvironment()) return;
  try {
    const text = await invoke<string | null>("handover_read");
    if (!text) return;
    const file = JSON.parse(text);
    if (file?.format !== "luna-irc-patch") throw new Error("unknown format");
    applyChanges(await joinTwins(file.changes));
    flushStores();
    await invoke("handover_done");
  } catch (error) {
    // The file stays, so nothing is lost; the next start tries again.
    console.error("Failed to take over from the native client:", error);
  }
}

/** Set once the user has decided about the native client, here or in the settings. */
const DECIDED = "native-offer-answered";
export const declineNative = () => localStorage.setItem(DECIDED, "1");
/** Whether to ask. A new user, who has no server yet, first gets to know this client. */
export const offersNative = () => isTauriEnvironment() && useMockStore.getState().servers.length > 0 && !localStorage.getItem(DECIDED);

/** Closes this client and starts the native one. Rejects with "not_found" when it was never started on this computer. */
export async function switchToNative(): Promise<void> {
  localStorage.setItem(DECIDED, "1");
  const content = await buildHandover();
  flushStores();
  await invoke("switch_to_native", { content });
}
