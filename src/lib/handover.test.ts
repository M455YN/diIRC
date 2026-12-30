import { beforeEach, describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
  // The stores look for it when they are made.
  const kept = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null) }));

import { invoke } from "@tauri-apps/api/core";
import { applyChanges, buildHandover, declineNative, joinTwins, mergePatch, offersNative } from "./handover";
import { useMockStore } from "@/lib/mock-store";
import { importedServer } from "@/lib/settings-transfer";
import { useBookmarkStore } from "@/hooks/use-bookmark-store";
import { useNotesStore } from "@/hooks/use-notes-store";
import { useReactionStore } from "@/hooks/use-reaction-store";

const state = () => useMockStore.getState();
const server = () => state().servers.find((s) => s.id === "s1")!;

beforeEach(() => {
  const raw = {
    name: "Dom", host: "h", port: 6697, nicknames: ["me"], password: "pw", imageUrl: "https://example.org/a.png",
    onConnectCommands: ["/mode me +x"], channels: [{ name: "#a" }, { name: "#k", key: "tajne" }],
  };
  useMockStore.setState({
    servers: [importedServer(raw, "s1", state().currentProfile)],
    activeConversations: {}, historicalConversations: { s1: ["old"] }, conversationNotificationSettings: {}, manuallyDisconnectedServers: {},
  });
  useReactionStore.setState({ byChat: { "s1|#a": { "bob|1f": { "👍": ["ala", "me"] } } } });
  useBookmarkStore.setState({ bookmarks: [] });
});

describe("handover", () => {
  it("changes only what a patch names", () => {
    expect(mergePatch({ a: 1, b: { c: 2, d: 3 } }, { b: { c: null, e: [1] } })).toEqual({ a: 1, b: { d: 3, e: [1] } });
  });

  it("brings over private chats, servers and channels, and keeps what the native client does not know", () => {
    const [channelA] = server().channels;
    applyChanges({
      settings: { quitMessage: "pa", ignoredUsers: ["troll"], notificationSettings: { popupEnabled: false }, nonsense: 1 },
      servers: {
        s1: {
          nicknames: ["ja"], channels: { "#b": true }, private: { Ala: true }, disconnected: true,
          chatRules: { "#a": { sound: "disabled" }, ala: { popup: "disabled" } },
          onConnectCommands: ["/mode ja +x", "/join #k tajne"],
        },
        s2: { name: "Nowy", host: "n", port: 1, nicknames: ["ja"], channels: { "#x": true, "##y": true }, private: {} },
        s3: { nicknames: ["x"] },
        s4: { name: "Dom", host: "h", port: 6697, nicknames: ["ja"], channels: {} },
      },
    });
    expect(state().servers.map((s) => s.id)).toEqual(["s1", "s2"]);
    expect(server()).toMatchObject({ password: "pw", imageUrl: "https://example.org/a.png", nicknames: ["ja"], onConnectCommands: ["/mode ja +x"] });
    expect(server().channels.map((c) => [c.name, c.key])).toEqual([["a", undefined], ["k", "tajne"], ["b", undefined]]);
    expect(server().channels[0]).toEqual({ ...channelA, notificationSettings: { sound: "disabled" } });
    expect(state().servers[1].channels.map((c) => [c.name, c.serverId])).toEqual([["x", "s2"], ["##y", "s2"]]);
    expect(state().activeConversations.s1).toEqual(["s1:irc-ala"]);
    expect(state().historicalConversations.s1).toEqual(["old"]);
    expect(Object.values(state().conversationNotificationSettings)).toEqual([{ popup: "disabled" }]);
    expect(state().manuallyDisconnectedServers.s1).toBe(true);
    expect(state()).toMatchObject({ quitMessage: "pa", ignoredUsers: ["troll"] });
    expect(state().notificationSettings).toMatchObject({ popupEnabled: false, soundEnabled: true });

    applyChanges({ servers: { s1: { channels: { "#a": null }, private: { Ala: null } }, s2: null } });
    expect(state().servers.map((s) => s.id)).toEqual(["s1"]);
    expect(server().channels.map((c) => c.name)).toEqual(["k", "b"]);
    expect(state().activeConversations.s1).toEqual([]);
  });

  it("joins a server that both clients had under different ids", async () => {
    const changes = {
      servers: { n1: { name: "Dom", host: "h", port: 6697, nicknames: ["ja"], password: "", channels: { "#new": true }, private: { Ala: true } } },
      reactions: { "n1|#a": { "bob|1f": { "🎉": { me: true } } } },
    };
    applyChanges(await joinTwins(changes));
    expect(invoke).toHaveBeenCalledWith("handover_same_server", { old: "n1", new: "s1" });
    expect(state().servers.map((s) => s.id)).toEqual(["s1"]);
    expect(server()).toMatchObject({ password: "pw", nicknames: ["me"] });
    expect(server().channels.map((c) => c.name)).toEqual(["a", "k", "new"]);
    expect(state().activeConversations.s1).toEqual(["s1:irc-ala"]);
    expect(useReactionStore.getState().byChat["s1|#a"]["bob|1f"]).toEqual({ "👍": ["ala", "me"], "🎉": ["me"] });

    // Without the native client nothing is mixed up.
    vi.mocked(invoke).mockRejectedValueOnce("not_found");
    expect(await joinTwins(changes)).toEqual(changes);
  });

  it("adds, changes and removes notes", async () => {
    const note = (id: string, title: string) => ({ id, title, body: "tekst", updatedAt: 1 });
    useNotesStore.setState({ notes: [note("a", "A"), note("b", "B")] });
    applyChanges({ notes: { a: null, b: { title: "B2", updatedAt: 2 }, c: note("c", "C"), gone: { title: "x" } } });
    const expected = [{ ...note("b", "B2"), updatedAt: 2 }, note("c", "C")];
    expect(useNotesStore.getState().notes).toEqual(expected);
    expect(JSON.parse(await buildHandover()).personal.notes).toEqual(expected);
  });

  it("adds and removes single reactions and bookmarks", async () => {
    const mark = { server: "s1", chat: "#a", nick: "Bob", time: "2026-12-29 10:00:00", text: "raz\u0085dwa" };
    const left = { ...mark, chat: "#gone", time: "2026-12-29 11:00:00" };
    const [key, leftKey] = ["s1|#a|2026-12-29 10:00:00|bob", "s1|#gone|2026-12-29 11:00:00|bob"];
    applyChanges({
      reactions: { "s1|#a": { "bob|1f": { "👍": { me: null }, "🎉": { me: true } } }, "s1|ala": { "ala|2": { "😮": { me: true } } } },
      bookmarks: { [key]: mark, [leftKey]: left },
    });
    expect(useReactionStore.getState().byChat).toEqual({
      "s1|#a": { "bob|1f": { "👍": ["ala"], "🎉": ["me"] } },
      "s1|ala": { "ala|2": { "😮": ["me"] } },
    });
    const { bookmarks } = useBookmarkStore.getState();
    expect(bookmarks).toHaveLength(2);
    expect(bookmarks.find((b) => b.chatLabel === "a")).toMatchObject({ path: `/servers/s1/channels/${server().channels[0].id}`, content: "raz\ndwa" });

    // What goes back is the same as what came, so the native client finds nothing removed.
    const { personal } = JSON.parse(await buildHandover());
    expect(personal.bookmarks).toEqual(expect.arrayContaining([mark, left]));
    applyChanges({ bookmarks: { [key]: null } });
    expect(useBookmarkStore.getState().bookmarks.map((b) => b.chatLabel)).toEqual(["#gone"]);
  });

  it("hands over everything with passwords and open private chats", async () => {
    applyChanges({ servers: { s1: { private: { Ala: true }, chatRules: { "#a": { sound: "disabled" }, ala: { popup: "disabled" } } } } });
    const file = JSON.parse(await buildHandover());
    expect(file).toMatchObject({ format: "luna-irc-export", includesPasswords: true });
    expect(file.servers[0]).toMatchObject({ id: "s1", password: "pw", channels: [{ name: "a" }, { name: "k", key: "tajne" }] });
    expect(file.personal).toMatchObject({
      private: { s1: ["Ala"] },
      chatRules: { s1: { "#a": { sound: "disabled" }, ala: { popup: "disabled" } } },
      reactions: { "s1|#a": { "bob|1f": { "👍": { ala: true, me: true } } } },
    });
  });

  it("asks about the native client once, and only those who already use this one", () => {
    expect(offersNative(), "in a browser").toBe(false);
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    expect(offersNative()).toBe(true);
    const { servers } = state();
    useMockStore.setState({ servers: [] });
    expect(offersNative()).toBe(false);
    useMockStore.setState({ servers });
    declineNative();
    expect(offersNative()).toBe(false);
  });
});
