import { useState, useEffect, useMemo, useRef, memo } from "react";
import { useTranslation } from "react-i18next";
import { Member, Profile } from "@/types";
import { Reply, AlertTriangle, Pencil, Trash2, Bookmark, Copy, Forward } from "lucide-react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { useLocation, useNavigate, useParams } from "react-router-dom";

import { UserAvatar } from "@/components/user-avatar";
import { UserHoverCard, getMemberDisplayName } from "@/components/user-hover-card";
import { ActionTooltip } from "@/components/action-tooltip";
import { cn } from "@/lib/utils";
import { useMockStore, getServerActiveNick } from "@/lib/mock-store";
import { focusChatMessage, useReplyStore } from "@/hooks/use-reply-store";
import { useEditStore } from "@/hooks/use-edit-store";
import { useBookmarkStore } from "@/hooks/use-bookmark-store";
import { useAppearanceStyleStore } from "@/hooks/use-appearance-style";
import { nickColor } from "@/lib/nick-color";
import { translateSystemMessage } from "@/lib/system-message-i18n";
import { useMessageCaps } from "@/hooks/use-message-caps";
import { ChatItemAttachment } from "./chat-item-attachment";
import { LinkPreview } from "./link-preview";

import { isMediaUrl, subscribeImageCache } from "@/lib/image-utils";
import { openLink, copyToClipboard } from "@/lib/system-utils";
import { useReactionStore } from "@/hooks/use-reaction-store";
import { useModal } from "@/hooks/use-modal-store";
import { QUICK_REACTIONS, reactionChatKey, reactionMessageKey, sendReaction } from "@/lib/reactions";
import { useIsMobileShell } from "@/hooks/use-mobile-platform";
import { MarkdownRenderer } from "@/lib/markdown/markdown-renderer";
import { extractUrlsFromMarkdownText, stripTrailingPunct, hasMarkdownSyntax } from "@/lib/markdown/markdown-utils";
import { isBrokenHeader, stripSteganography } from "@/lib/markdown/multiline-steganography";
import { checkIsMention } from "@/lib/notification-service";
import { getOnlyEmojiCount, getEmojiSizeProps } from "@/lib/emoji-utils";
import { isIgnored } from "@/lib/ignore";

interface ChatItemProps {
  id: string;
  content: string;
  member: Member & {
    profile: Profile;
  };
  timestamp: string;
  /** ISO time the message was sent. */
  sentAt?: string;
  compactTime?: string;
  fileUrl: string | null;
  deleted: boolean;
  currentMember: Member;
  channelId?: string;
  conversationId?: string;
  compact?: boolean;
  isSystem?: boolean;
  ircMsgid?: string;
  edited?: boolean;
  messageOffset?: number;
  replyTo?: {
    messageId: string;
    nick: string;
    preview: string;
    msgid?: string;
  };
  onContentSizeChange?: () => void;
}


const ChatItemInner = ({
  id,
  content,
  member,
  timestamp,
  sentAt,
  compactTime,
  fileUrl,
  deleted,
  currentMember,
  channelId,
  conversationId,
  compact: grouped = false,
  isSystem = false,
  ircMsgid,
  edited = false,
  messageOffset,
  replyTo,
  onContentSizeChange,
}: ChatItemProps) => {
  const { t } = useTranslation();
  const params = useParams();
  const navigate = useNavigate();
  const isMobile = useIsMobileShell();

  const messageLayout = useAppearanceStyleStore((state) => state.layout);
  const ircLayout = messageLayout === "irc" && !isMobile;
  const enableLinkPreviews = useMockStore((state) => state.enableLinkPreviews);
  const enableMarkdown = useMockStore((state) => state.enableMarkdown ?? true);
  const jumbojiSize = useMockStore((state) => state.jumbojiSize ?? 42);
  const setPendingReply = useReplyStore((state) => state.setPending);
  const indexMsgid = useReplyStore((state) => state.indexMsgid);
  const storedReplyMeta = useReplyStore((state) => state.metaByMessageId[id]);
  const replyMeta = storedReplyMeta || replyTo;

  const chatId = channelId || conversationId;
  // The message a reply is being written to stays highlighted, so it is clear what the reply applies to.
  const isReplyTarget = useReplyStore(
    (state) => !!chatId && state.pendingByChatId[chatId]?.messageId === id
  );

  const handleReply = (e: React.MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
    if (!chatId || deleted || isSystem) return;
    if (ircMsgid) {
      indexMsgid(ircMsgid, {
        messageId: id,
        nick: member.profile.name,
        preview: content,
      });
    }
    setPendingReply(chatId, {
      messageId: id,
      nick: member.profile.name,
      preview: content,
      msgid: ircMsgid,
      parentOffset: messageOffset,
    });
    window.dispatchEvent(
      new CustomEvent("focus_chat_input", { detail: { chatId } })
    );
  };

  const [, setCacheTick] = useState(0);
  useEffect(() => {
    return subscribeImageCache(() => {
      setCacheTick((prev) => prev + 1);
    });
  }, []);

  const onMemberClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();

    const activeServers = useMockStore.getState().servers;
    const serverId = params?.serverId || activeServers[0]?.id;
    if (!serverId) return;

    const server = activeServers.find((s) => s.id === serverId) || activeServers[0];
    if (!server) return;

    let targetMember = server.members.find(
      (m) => m.id === member.id || m.profile.name.toLowerCase() === member.profile.name.toLowerCase()
    );

    if (!targetMember) {
      targetMember = useMockStore.getState().addServerMember(server.id, member.profile.name);
    }

    if (!targetMember) return;

    useMockStore.getState().openConversation(server.id, targetMember.id);
    navigate(`/servers/${server.id}/conversations/${targetMember.id}`);
  };

  const servers = useMockStore((state) => state.servers);
  const currentProfile = useMockStore((state) => state.currentProfile);
  const activeServer = servers.find((s) => s.id === params?.serverId) || servers[0];
  // Live messages carry a nick-only snapshot; the server roster has the realname/host from NAMES/WHOIS.
  const knownMember = useMemo(
    () => activeServer?.members.find((m) => m.profile.name.toLowerCase() === member.profile.name.toLowerCase()) || member,
    [activeServer, member]
  );
  const displayName = getMemberDisplayName(knownMember, activeServer);

  const location = useLocation();
  const isBookmarked = useBookmarkStore((state) => state.bookmarks.some((b) => b.messageId === id));
  const toggleBookmark = useBookmarkStore((state) => state.toggle);
  // Right-click can drop the selection by the time a menu item runs, so remember it when the menu opens.
  const selectedTextRef = useRef("");
  const handleBookmark = () => {
    const channel = channelId ? activeServer?.channels.find((c) => c.id === channelId) : undefined;
    toggleBookmark({
      messageId: id,
      serverId: activeServer?.id ?? "",
      path: location.pathname,
      chatLabel: channel ? channel.name : "Private message",
      nick: displayName,
      content: content.slice(0, 300),
      timestamp,
      sentAt,
      createdAt: Date.now(),
    });
  };
  const openModal = useModal((state) => state.onOpen);
  const experimentalForward = useMockStore((state) => state.experimentalForward);

  const myNicks = useMemo(() => {
    return Array.from(
      new Set(
        [
          ...(activeServer?.nicknames || []),
          currentMember?.profile?.name,
          currentProfile?.name,
        ].filter(Boolean) as string[]
      )
    );
  }, [activeServer?.nicknames, currentMember?.profile?.name, currentProfile?.name]);

  const channelMembersMap = useMockStore((state) => state.channelMembers);

  const allMemberNicks = useMemo(() => {
    if (channelId) {
      const channelNicks = channelMembersMap[channelId];
      if (channelNicks && channelNicks.length > 0) {
        return channelNicks.filter(Boolean);
      }
    }
    return (activeServer?.members || []).map((m) => m.profile.name).filter(Boolean);
  }, [channelId, channelMembersMap, activeServer?.members]);

  const isSelf = useMemo(() => {
    if (!member) return false;
    const senderName = member.profile?.name?.toLowerCase();
    const isCurrentMemberId = member.id === currentMember?.id || member.profileId === currentMember?.profileId;
    if (isCurrentMemberId) return true;
    return myNicks.some((n) => n.toLowerCase() === senderName);
  }, [member, currentMember, myNicks]);

  const highlightWords = useMockStore((state) => state.highlightWords);
  const enableHighlights = useMockStore((state) => state.enableHighlights);
  const isMention = useMemo(() => {
    if (isSystem || deleted || isSelf || !content) return false;
    return checkIsMention(content, enableHighlights ? [...myNicks, ...highlightWords] : myNicks);
  }, [content, isSystem, deleted, isSelf, myNicks, highlightWords, enableHighlights]);

  const ignoredUsers = useMockStore((state) => state.ignoredUsers);
  // shortcut: resets when the row is virtualized away; keep revealed ids in a store if that annoys.
  const [revealed, setRevealed] = useState(false);
  // A revealed message needs its own header, or it reads as part of whatever is above it.
  const compact = grouped && !revealed;

  const messageCaps = useMessageCaps(activeServer?.id);
  const canEdit = isSelf && !deleted && !isSystem && !!ircMsgid && messageCaps.edit && !fileUrl;
  const canDelete = isSelf && !deleted && !isSystem && !!ircMsgid && messageCaps.redact;

  // IRC target the message was sent to: channel name, or the peer's nick for a DM.
  const messageTarget = useMemo(() => {
    if (channelId) return activeServer?.channels.find((c) => c.id === channelId)?.name ?? null;
    if (conversationId) {
      return activeServer?.members.find((m) => m.id === conversationId)?.profile.name ?? null;
    }
    return null;
  }, [activeServer, channelId, conversationId]);

  // Reactions are keyed by chat and by author + text, so every Luna client resolves the same message.
  const reactionTarget = channelId && messageTarget && !messageTarget.startsWith("#") ? `#${messageTarget}` : messageTarget;
  const reactionChat = activeServer && reactionTarget ? reactionChatKey(activeServer.id, reactionTarget) : "";
  const reactionKey = reactionMessageKey(member.profile.name, content);
  const reactions = useReactionStore((state) => state.byChat[reactionChat]?.[reactionKey]);
  const ownNick = activeServer ? getServerActiveNick(activeServer) : "";
  const toggleReaction = (emoji: string) => {
    if (!activeServer || !reactionTarget || !ownNick) return;
    void sendReaction({
      serverId: activeServer.id,
      target: reactionTarget,
      ownNick,
      author: member.profile.name,
      content,
      emoji,
      add: !reactions?.[emoji]?.includes(ownNick),
    });
  };

  const handleEdit = (e: React.MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
    if (!chatId || !ircMsgid) return;
    useEditStore.getState().setPending(chatId, { messageId: id, msgid: ircMsgid, original: content });
    window.dispatchEvent(
      new CustomEvent("restore_unsent_message", { detail: { id: chatId, content } })
    );
  };

  const handleDelete = async (e: React.MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
    if (!activeServer || !ircMsgid || !messageTarget) return;
    const confirmed = await ask(t("chat.item.deleteConfirm"), {
      title: t("chat.item.deleteTitle"),
      kind: "warning",
    }).catch(() => false);
    if (!confirmed) return;
    try {
      await invoke("redact_message", {
        serverId: activeServer.id,
        channel: messageTarget,
        msgid: ircMsgid,
        reason: null,
      });
      useMockStore.getState().applyMessageRedaction(ircMsgid);
    } catch (err) {
      console.error("Failed to delete message:", err);
    }
  };

  const hasBrokenHeader = isBrokenHeader(content);
  const cleanContent = stripSteganography(content).replace(/\u0085/g, "\n");

  const urlRegex = /((?:https?|ircs?):\/\/[^\s]+)/g;

  const isAction = typeof cleanContent === "string" && /^\x01ACTION ([\s\S]*)\x01?$/i.test(cleanContent.trim());
  const actionText = isAction
    ? cleanContent.trim().replace(/^\x01ACTION /i, "").replace(/\x01$/, "").trim()
    : cleanContent;

  // Check if there is any visible text remaining after hiding image URLs
  const textToEvaluate = isAction ? actionText : cleanContent;

  // Markdown vs legacy rendering — only when markdown chars present and block is not broken
  const shouldUseMarkdown = enableMarkdown && !deleted && !isSystem && !isAction && !hasBrokenHeader && hasMarkdownSyntax(textToEvaluate);

  // Detect messages containing only emojis for Discord-style Jumboji enlarged rendering
  const emojiCount = !deleted && !isSystem && !isAction && !fileUrl ? getOnlyEmojiCount(cleanContent) : 0;
  const isOnlyEmoji = jumbojiSize > 0 && emojiCount > 0 && emojiCount <= 16;
  const emojiSizeProps = getEmojiSizeProps(emojiCount, jumbojiSize);

  const parseMentions = (text: string, keyPrefix: string | number) => {
    if (!text) return text;
    const myNicksLower = new Set(myNicks.map((n) => n.toLowerCase()));
    const allNicksLower = new Set(allMemberNicks.map((n) => n.toLowerCase()));

    const escapedMyNicks = myNicks
      .filter(Boolean)
      .map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));

    const regexPattern =
      `((?<![A-Za-z0-9._%+-])@[a-zA-Z0-9_\\-\\[\\]\\\`^{}|]+)` +
      (escapedMyNicks.length > 0
        ? `|(\\b(?:${escapedMyNicks.join("|")})(?:[:,]?(?=\\s|$)|\\b))`
        : "");

    if (!regexPattern) return text;

    const regex = new RegExp(regexPattern, "gi");
    let match: RegExpExecArray | null;
    let lastIndex = 0;
    const elements: (string | React.ReactNode)[] = [];

    while ((match = regex.exec(text)) !== null) {
      if (match.index > lastIndex) {
        elements.push(text.slice(lastIndex, match.index));
      }

      const matchedStr = match[0];
      const cleanNick = matchedStr.replace(/^@/, "").replace(/[:,]$/, "").toLowerCase();
      const isMyMention = myNicksLower.has(cleanNick);
      // Only highlight @nicks that exist on this channel/server — never bare emails.
      const isMemberMention = isMyMention || allNicksLower.has(cleanNick);

      if (isMemberMention) {
        elements.push(
          <span
            key={`mention-${keyPrefix}-${match.index}`}
            className={cn(
              "inline-flex items-center px-1.5 py-0.5 rounded text-xs font-semibold transition-colors mx-0.5 select-none",
              isMyMention
                ? "bg-amber-500/25 dark:bg-amber-500/35 text-amber-900 dark:text-amber-200 border border-amber-500/30"
                : "bg-indigo-500/15 dark:bg-indigo-500/25 text-indigo-700 dark:text-indigo-300 border border-indigo-500/20"
            )}
          >
            {matchedStr}
          </span>
        );
      } else {
        elements.push(matchedStr);
      }

      lastIndex = match.index + matchedStr.length;
    }

    if (lastIndex < text.length) {
      elements.push(text.slice(lastIndex));
    }

    return elements.length > 0 ? elements : text;
  };

  const renderContentWithLinks = (text: string) => {
    if (deleted) return text;
    const parts = text.split(urlRegex);
    return parts.map((part, index) => {
      if (part.match(urlRegex)) {
        if (enableLinkPreviews && isMediaUrl(part)) {
          // Hide raw media (image or video) URL text because it will be rendered as a media card below
          return null;
        }
        return (
          <button
            key={index}
            type="button"
            onClick={() => openLink(part)}
            className="text-indigo-500 dark:text-indigo-400 hover:underline break-all inline text-left p-0 bg-transparent border-none font-normal"
          >
            {part}
          </button>
        );
      }
      return parseMentions(part, index);
    });
  };

  let renderedElements: any = null;
  let hasVisibleText = false;
  let extractedUrls: string[] = [];

  if (shouldUseMarkdown) {
    // Extract URLs excluding code blocks/inline code
    const markdownUrls = enableLinkPreviews && !fileUrl ? extractUrlsFromMarkdownText(textToEvaluate) : [];
    extractedUrls = markdownUrls;
    // Determine visible text after stripping media URLs (if previews enabled)
    const trimmed = textToEvaluate.trim();
    if (trimmed.length === 0) {
      hasVisibleText = false;
    } else if (enableLinkPreviews && extractedUrls.length === 1 && trimmed === extractedUrls[0] && isMediaUrl(extractedUrls[0])) {
      // Single media URL only — hide markdown text (preview will show)
      hasVisibleText = false;
    } else if (enableLinkPreviews) {
      // Check if remaining text after removing media URLs is non-empty
      let stripped = textToEvaluate;
      extractedUrls.forEach((u) => {
        if (isMediaUrl(u)) stripped = stripped.split(u).join(" ");
      });
      // Also strip code blocks for visibility check? Keep as visible
      hasVisibleText = stripped.trim().length > 0;
      // If stripped is empty but there were non-media URLs, still visible (markdown links)
      if (!hasVisibleText && extractedUrls.some((u) => !isMediaUrl(u))) {
        hasVisibleText = true;
      }
      // If no media urls, default to true if trimmed not empty
      if (extractedUrls.length === 0) hasVisibleText = trimmed.length > 0;
    } else {
      hasVisibleText = trimmed.length > 0;
    }
    // For markdown we don't need renderedElements array, but keep flag
    renderedElements = hasVisibleText ? true : null;
  } else {
    renderedElements = renderContentWithLinks(textToEvaluate);
    hasVisibleText = Array.isArray(renderedElements)
      ? renderedElements.some((item) => item !== null && typeof item === "string" ? item.trim().length > 0 : item !== null)
      : Boolean(renderedElements);
    extractedUrls = enableLinkPreviews && !deleted && !fileUrl
      ? Array.from(new Set(textToEvaluate.match(urlRegex) || []))
      : [];
    if (extractedUrls.length > 0) {
      extractedUrls = Array.from(new Set(extractedUrls.map((u: string) => stripTrailingPunct(u))));
    }
  }

  if (!revealed && !isSelf && !isSystem && isIgnored(ignoredUsers ?? [], member.profile.name, knownMember.profile.host)) {
    return (
      <div className="flex items-center gap-x-2 px-4 py-1 w-full text-xs italic text-zinc-500 dark:text-zinc-400">
        <span className="truncate">{t("chat.item.ignoredMessage", { nick: displayName })}</span>
        <button type="button" onClick={() => setRevealed(true)} className="shrink-0 not-italic font-semibold text-indigo-500 hover:underline">
          {t("chat.item.showAnyway")}
        </button>
      </div>
    );
  }

  if (isSystem) {
    return (
      <div className="relative group flex items-center px-4 py-1 transition w-full">
        <div className="w-10 flex justify-center shrink-0">
          <ActionTooltip label={timestamp}>
            <span className="text-[10px] text-zinc-400 dark:text-zinc-500 font-mono select-none">
              {compactTime}
            </span>
          </ActionTooltip>
        </div>
        <p className="text-sm text-zinc-500 italic ml-2">
          {translateSystemMessage(content)}
        </p>
      </div>
    );
  }

  // Mobile: iOS-style bubbles (no reactions / hover chrome)
  if (isMobile) {
    const timeLabel = compactTime || timestamp;
    const bubbleBody = (
      <>
        {fileUrl && (
          <ChatItemAttachment
            fileUrl={fileUrl}
            content={content}
            onContentSizeChange={onContentSizeChange}
          />
        )}
        {!fileUrl && (hasVisibleText || deleted) && (
          hasBrokenHeader ? (
            <div className="inline-flex items-center gap-x-2 rounded-xl bg-rose-500/15 px-2.5 py-1 text-xs font-medium text-rose-600">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span>{textToEvaluate}</span>
            </div>
          ) : isAction ? (
            <p className="text-[15px] font-normal italic leading-snug">
              * {displayName} {actionText}
            </p>
          ) : shouldUseMarkdown && !isOnlyEmoji ? (
            <div
              className={cn(
                "text-[15px] font-normal leading-snug",
                deleted && "italic opacity-70"
              )}
            >
              <MarkdownRenderer
                content={cleanContent}
                onContentSizeChange={onContentSizeChange}
                compact={compact}
                myNicks={myNicks}
                allMemberNicks={allMemberNicks}
              />
            </div>
          ) : (
            <p
              style={isOnlyEmoji ? emojiSizeProps.style : undefined}
              className={cn(
                "whitespace-pre-wrap break-words text-[15px] font-normal leading-snug",
                isOnlyEmoji && emojiSizeProps.className,
                deleted && "italic opacity-70 text-[13px]"
              )}
            >
              {renderContentWithLinks(cleanContent)}
            </p>
          )
        )}
        {edited && !deleted && (
          <span className="text-[10px] text-zinc-400 dark:text-zinc-500 select-none" title="This message was edited">
            (edited)
          </span>
        )}
        {!fileUrl &&
          extractedUrls.map((url) => (
            <LinkPreview
              key={url}
              url={url}
              onContentSizeChange={onContentSizeChange}
            />
          ))}
      </>
    );

    return (
      <div
        className={cn(
          "flex w-full px-3 py-0.5",
          isSelf ? "justify-end" : "justify-start",
          isMention && !isSelf && "rounded-xl bg-amber-500/10"
        )}
        onDoubleClick={handleReply}
      >
        <div
          className={cn(
            "flex max-w-[82%] flex-col",
            isSelf ? "items-end" : "items-start"
          )}
        >
          {(replyMeta?.nick || replyMeta?.preview) && (
            <button
              type="button"
              onClick={() => {
                if (replyMeta?.messageId) focusChatMessage(replyMeta.messageId);
              }}
              className="mb-1 max-w-full truncate rounded-lg bg-secondary/80 px-2 py-1 text-left text-[11px] text-muted-foreground"
            >
              <span className="font-medium text-blue-500">{replyMeta.nick}</span>
              {": "}
              {replyMeta.preview}
            </button>
          )}

          {!isSelf && !compact && channelId && (
            <button
              type="button"
              onClick={onMemberClick}
              className="mb-0.5 px-1 text-[12px] font-medium text-muted-foreground"
            >
              {displayName}
            </button>
          )}

          <div className="flex items-end gap-1.5">
            {!isSelf && (
              <span className="mb-1 shrink-0 text-[10px] text-muted-foreground">
                {timeLabel}
              </span>
            )}
            <div
              className={cn(
                "rounded-[20px] px-3.5 py-2",
                isSelf
                  ? "rounded-br-md bg-blue-500 text-white"
                  : "rounded-bl-md bg-secondary text-foreground",
                isOnlyEmoji && "bg-transparent px-1 py-0.5 shadow-none"
              )}
            >
              <div
                className={cn(
                  isSelf &&
                    !isOnlyEmoji &&
                    "[&_*]:text-white [&_a]:text-blue-100 [&_a]:underline"
                )}
              >
                {bubbleBody}
              </div>
            </div>
            {isSelf && (
              <span className="mb-1 shrink-0 text-[10px] text-muted-foreground">
                {timeLabel}
              </span>
            )}
          </div>
        </div>
      </div>
    );
  }

  return (
    // Non-modal: a modal menu locks the page and leaves it unclickable when an item opens a dialog.
    <ContextMenu modal={false}>
    <ContextMenuTrigger
      asChild
      disabled={isMobile} // long-press would fight text selection on touch
      onContextMenu={() => {
        selectedTextRef.current = window.getSelection()?.toString() ?? "";
      }}
    >
    <div className={cn(
      "relative group flex items-center px-4 transition w-full border-l-[3px]",
      ircLayout ? "py-[1px] px-3" : compact ? "py-[2px]" : "pt-2.5 pb-[2px]",
      isMention
        ? "bg-amber-500/10 hover:bg-amber-500/15 dark:bg-amber-500/15 dark:hover:bg-amber-500/20 border-amber-500"
        : isReplyTarget
          ? "bg-indigo-500/10 dark:bg-indigo-500/15 border-indigo-500"
          : "border-transparent hover:bg-zinc-200/60 dark:hover:bg-zinc-700/40"
    )}>
      <div className="group flex gap-x-2 items-start w-full min-w-0">
        {ircLayout ? (
          <div className="flex shrink-0 items-baseline gap-x-1.5 font-mono text-[13px] leading-snug">
            <span className="select-none text-zinc-400 dark:text-zinc-500">
              [{compactTime ?? timestamp}]
            </span>
            {!isAction && (
              <UserHoverCard member={member} server={activeServer} side="right">
                <span
                  onClick={onMemberClick}
                  style={{ color: nickColor(member.profile.name) }}
                  className="cursor-pointer font-semibold hover:underline"
                >
                  &lt;{displayName}&gt;
                </span>
              </UserHoverCard>
            )}
          </div>
        ) : !compact ? (
          <UserHoverCard member={member} server={activeServer} side="right">
            <div onClick={onMemberClick} className="cursor-pointer hover:drop-shadow-md transition shrink-0">
              <UserAvatar src={member.profile.imageUrl} name={displayName} serverId={activeServer?.id} nick={member.profile.name} className="h-10 w-10 md:h-10 md:w-10" />
            </div>
          </UserHoverCard>
        ) : compact ? (
          <div className="w-10 h-5 flex items-center justify-center shrink-0">
            <span className="text-[10px] text-zinc-400 dark:text-zinc-500 hidden group-hover:block select-none font-mono">
              {compactTime}
            </span>
          </div>
        ) : null}
        <div className="flex flex-col w-full min-w-0">
          {(replyMeta?.nick || replyMeta?.preview) && (
            <button
              type="button"
              onClick={() => {
                if (replyMeta?.messageId) {
                  focusChatMessage(replyMeta.messageId);
                }
              }}
              className="mb-1 flex items-start gap-x-2 max-w-full text-left group/reply"
            >
              <div className="w-0.5 self-stretch rounded-full bg-indigo-500/80 shrink-0" />
              <div className="min-w-0 flex flex-col">
                <span className="text-xs font-semibold text-indigo-500 dark:text-indigo-400 truncate">
                  {replyMeta.nick}
                </span>
                <span className="text-xs italic text-zinc-500 dark:text-zinc-400 truncate group-hover/reply:text-zinc-700 dark:group-hover/reply:text-zinc-300 transition">
                  {replyMeta.preview}
                </span>
              </div>
            </button>
          )}
          {!compact && !ircLayout && (
            <div className="flex items-center gap-x-2">
              {!isAction && (
                <div className="flex items-center">
                  <UserHoverCard member={member} server={activeServer} side="right">
                    <p onClick={onMemberClick} className="font-semibold text-sm hover:underline cursor-pointer text-zinc-800 dark:text-zinc-100">
                      {displayName}
                    </p>
                  </UserHoverCard>
                </div>
              )}
              <span className="text-xs text-zinc-500 dark:text-zinc-400">
                {timestamp}
              </span>
            </div>
          )}

          {fileUrl && (
            <ChatItemAttachment
              fileUrl={fileUrl}
              content={content}
              onContentSizeChange={onContentSizeChange}
            />
          )}

          {!fileUrl && (
            <div className="space-y-1 min-w-0 w-full">
              {(hasVisibleText || deleted) && (
                hasBrokenHeader ? (
                  <div className="flex items-center gap-x-2 my-0.5">
                    <ActionTooltip label={t("chat.item.incompleteCode")}>
                      <div className="inline-flex items-center gap-x-2 px-2.5 py-1 rounded bg-rose-500/15 dark:bg-rose-500/20 border border-rose-500/30 text-rose-700 dark:text-rose-300 font-mono text-xs font-semibold cursor-help select-none">
                        <AlertTriangle className="w-4 h-4 text-rose-500 shrink-0" />
                        <span>{textToEvaluate}</span>
                      </div>
                    </ActionTooltip>
                  </div>
                ) : isAction ? (
                  <p className="text-sm text-zinc-600 dark:text-zinc-300 italic">
                    <span className="font-bold text-indigo-500 dark:text-indigo-400 not-italic mr-1.5">*</span>
                    <UserHoverCard member={member} server={activeServer} side="right">
                      <span onClick={onMemberClick} className="font-semibold not-italic hover:underline cursor-pointer text-zinc-800 dark:text-zinc-100 mr-1.5">
                        {displayName}
                      </span>
                    </UserHoverCard>
                    <span>{renderContentWithLinks(actionText)}</span>
                  </p>
                ) : shouldUseMarkdown && !isOnlyEmoji ? (
                  <div className={cn(
                    "text-sm text-zinc-600 dark:text-zinc-300 min-w-0 w-full",
                    deleted && "italic text-zinc-500 dark:text-zinc-400 text-xs mt-1"
                  )}>
                    <MarkdownRenderer
                      content={cleanContent}
                      onContentSizeChange={onContentSizeChange}
                      compact={compact}
                      myNicks={myNicks}
                      allMemberNicks={allMemberNicks}
                    />
                  </div>
                ) : (
                  <p
                    style={isOnlyEmoji ? emojiSizeProps.style : undefined}
                    className={cn(
                      "text-sm text-zinc-600 dark:text-zinc-300 whitespace-pre-wrap break-words",
                      isOnlyEmoji && emojiSizeProps.className,
                      deleted && "italic text-zinc-500 dark:text-zinc-400 text-xs mt-1"
                    )}
                  >
                    {renderContentWithLinks(cleanContent)}
                  </p>
                )
              )}
              {edited && !deleted && (
                <span className="text-[10px] text-zinc-400 dark:text-zinc-500 select-none" title="This message was edited">
                  (edited)
                </span>
              )}
              {extractedUrls.map((url) => (
                <LinkPreview
                  key={url}
                  url={url}
                  onContentSizeChange={onContentSizeChange}
                />
              ))}
            </div>
          )}
          {reactions && Object.keys(reactions).length > 0 && (
            <div className="flex flex-wrap gap-1 pt-1">
              {Object.entries(reactions).map(([emoji, nicks]) => (
                <button
                  key={emoji}
                  type="button"
                  title={nicks.join(", ")}
                  onClick={() => toggleReaction(emoji)}
                  className={cn(
                    "inline-flex items-center gap-x-1 rounded-full border px-2 py-0.5 text-xs transition",
                    nicks.includes(ownNick)
                      ? "border-indigo-500 bg-indigo-500/15 text-indigo-600 dark:text-indigo-300"
                      : "border-zinc-300 dark:border-zinc-600 bg-zinc-100 dark:bg-zinc-800 text-zinc-600 dark:text-zinc-300 hover:border-zinc-400"
                  )}
                >
                  <span>{emoji}</span>
                  <span>{nicks.length}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
      {!deleted && !isSystem && (
        <div className="hidden group-hover:flex items-center gap-x-2 absolute p-1 -top-2 right-5 bg-white dark:bg-zinc-800 border rounded-sm">
          {canEdit && (
            <ActionTooltip label={t("chat.item.edit")}>
              <button
                type="button"
                onClick={handleEdit}
                className="p-0.5 rounded-sm hover:bg-zinc-100 dark:hover:bg-zinc-700 transition"
              >
                <Pencil className="cursor-pointer w-4 h-4 text-zinc-500 hover:text-zinc-600 dark:hover:text-zinc-300 transition" />
              </button>
            </ActionTooltip>
          )}
          {canDelete && (
            <ActionTooltip label={t("chat.item.delete")}>
              <button
                type="button"
                onClick={handleDelete}
                className="p-0.5 rounded-sm hover:bg-zinc-100 dark:hover:bg-zinc-700 transition"
              >
                <Trash2 className="cursor-pointer w-4 h-4 text-zinc-500 hover:text-rose-500 transition" />
              </button>
            </ActionTooltip>
          )}
          <ActionTooltip label={isBookmarked ? t("chat.item.removeBookmark") : t("chat.item.bookmark")}>
            <button
              type="button"
              onClick={handleBookmark}
              className="p-0.5 rounded-sm hover:bg-zinc-100 dark:hover:bg-zinc-700 transition"
            >
              <Bookmark
                className={cn(
                  "cursor-pointer w-4 h-4 transition",
                  isBookmarked
                    ? "fill-amber-500 text-amber-500"
                    : "text-zinc-500 hover:text-zinc-600 dark:hover:text-zinc-300"
                )}
              />
            </button>
          </ActionTooltip>
          <ActionTooltip label={t("chat.item.answer")}>
            <button
              type="button"
              onClick={handleReply}
              className="p-0.5 rounded-sm hover:bg-zinc-100 dark:hover:bg-zinc-700 transition"
            >
              <Reply
                className="cursor-pointer w-4 h-4 text-zinc-500 hover:text-zinc-600 dark:hover:text-zinc-300 transition"
              />
            </button>
          </ActionTooltip>
        </div>
      )}
    </div>
    </ContextMenuTrigger>
    {!deleted && (
      <ContextMenuContent className="w-56 select-none">
        {!isSystem && !conversationId && (
          <div className="flex justify-between px-1 pb-1">
            {QUICK_REACTIONS.map((emoji) => (
              <ContextMenuItem
                key={emoji}
                onSelect={() => toggleReaction(emoji)}
                className={cn("justify-center px-1.5 text-base", reactions?.[emoji]?.includes(ownNick) && "bg-indigo-500/20")}
              >
                {emoji}
              </ContextMenuItem>
            ))}
          </div>
        )}
        {!isSystem && (
          <ContextMenuItem onClick={handleReply} className="gap-x-2">
            <Reply className="w-4 h-4 text-zinc-400" />
            <span>{t("chat.item.answer")}</span>
          </ContextMenuItem>
        )}
        {!isSystem && (
          <ContextMenuItem onClick={handleBookmark} className="gap-x-2">
            <Bookmark className={cn("w-4 h-4", isBookmarked ? "fill-amber-500 text-amber-500" : "text-zinc-400")} />
            <span>{isBookmarked ? t("chat.item.removeBookmark") : t("chat.item.bookmark")}</span>
          </ContextMenuItem>
        )}
        {experimentalForward && !isSystem && channelId && activeServer && (
          <ContextMenuItem
            onSelect={() =>
              openModal("forwardMessage", {
                serverId: activeServer.id,
                forward: `↪ ${displayName}${messageTarget ? ` (${messageTarget.startsWith("#") ? messageTarget : `#${messageTarget}`})` : ""}: ${selectedTextRef.current || cleanContent}`,
              })
            }
            className="gap-x-2"
          >
            <Forward className="w-4 h-4 text-zinc-400" />
            <span>{t("chat.item.forward")}</span>
          </ContextMenuItem>
        )}
        <ContextMenuItem
          onClick={() => void copyToClipboard(selectedTextRef.current || cleanContent)}
          className="gap-x-2"
        >
          <Copy className="w-4 h-4 text-zinc-400" />
          <span>{t("chat.item.copyText")}</span>
        </ContextMenuItem>
      </ContextMenuContent>
    )}
    </ContextMenu>
  );
};

export const ChatItem = memo(ChatItemInner, (prev, next) =>
  prev.id === next.id &&
  prev.content === next.content &&
  prev.deleted === next.deleted &&
  prev.fileUrl === next.fileUrl &&
  prev.isSystem === next.isSystem &&
  prev.compact === next.compact &&
  prev.timestamp === next.timestamp &&
  prev.compactTime === next.compactTime &&
  prev.ircMsgid === next.ircMsgid &&
  prev.edited === next.edited &&
  prev.messageOffset === next.messageOffset &&
  prev.replyTo?.messageId === next.replyTo?.messageId &&
  prev.replyTo?.nick === next.replyTo?.nick &&
  prev.replyTo?.preview === next.replyTo?.preview &&
  prev.member?.id === next.member?.id &&
  prev.currentMember?.id === next.currentMember?.id &&
  prev.onContentSizeChange === next.onContentSizeChange
);
