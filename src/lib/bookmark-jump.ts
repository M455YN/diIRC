import { invoke } from "@tauri-apps/api/core";
import type { MessageBookmark } from "@/hooks/use-bookmark-store";
import { useSearchStore, type SearchHit } from "@/hooks/use-search-store";
import { useMockStore } from "@/lib/mock-store";

const MAX_WAIT_MS = 5000;

/** Log lines keep line breaks of one message as U+0085. */
const plain = (content: string) => content.replace(/\u0085/g, "\n");

/** Picks the log line a bookmark was made from. `hits` are sorted from the newest. */
export const findBookmarkHit = (bookmark: MessageBookmark, hits: SearchHit[]): SearchHit | undefined => {
  const same = hits.filter((hit) => plain(hit.content).slice(0, 300) === bookmark.content);
  const exact = same.find((hit) => bookmark.messageId.startsWith("log-") && bookmark.messageId.endsWith(`-${hit.offset}`));
  if (exact) return exact;
  // The nick can be a display name, so it only decides when it matches somebody.
  const bySender = same.filter((hit) => hit.sender.toLowerCase() === bookmark.nick.toLowerCase());
  const candidates = bySender.length > 0 ? bySender : same;
  const time = (hit: SearchHit) => new Date(hit.timestamp.replace(" ", "T")).getTime();
  // Older bookmarks do not know when the message was sent, only that it was before them.
  if (!bookmark.sentAt) return candidates.find((hit) => time(hit) <= bookmark.createdAt);
  const sent = new Date(bookmark.sentAt).getTime();
  return [...candidates].sort((a, b) => Math.abs(time(a) - sent) - Math.abs(time(b) - sent))[0];
};

/** Shows a bookmarked message after its chat was opened. Resolves to false when it is not in the log. */
export const jumpToBookmark = async (bookmark: MessageBookmark): Promise<boolean> => {
  const [, , , kind, id] = bookmark.path.split("/");
  const type = kind === "channels" ? "channel" : "conversation";
  const chatId = decodeURIComponent(id ?? "");
  const openWindow = () => {
    const { historyWindow } = useMockStore.getState();
    const isOpen = historyWindow.type === type && historyWindow.chatId === chatId && historyWindow.serverId === bookmark.serverId;
    return isOpen && historyWindow.ready ? historyWindow : null;
  };
  const deadline = Date.now() + MAX_WAIT_MS;
  while (!openWindow()) {
    if (Date.now() > deadline) return false;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }

  const state = useMockStore.getState();
  const loaded = (type === "channel" ? state.messages[chatId] : state.directMessages[chatId]) ?? [];
  if (loaded.some((message) => message.id === bookmark.messageId)) {
    useSearchStore.setState({ pendingJumpMessageId: bookmark.messageId });
    return true;
  }

  const target = openWindow()?.target;
  if (!target) return false;
  const firstLine = bookmark.content.split("\n")[0];
  // shortcut: looks at the newest 1000 lines with this text, page with beforeOffset if that is ever too few.
  const hits = await invoke<SearchHit[]>("search_log", {
    serverId: bookmark.serverId,
    channel: target,
    criteria: { phrases: firstLine ? [firstLine] : [], limit: 1000 },
  });
  const hit = findBookmarkHit(bookmark, hits);
  if (!hit) return false;
  await useSearchStore.getState().jumpToHit(hit, { type, chatId, serverId: bookmark.serverId, target });
  return useSearchStore.getState().pendingJumpMessageId !== null;
};
