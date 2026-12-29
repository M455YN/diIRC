import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Heart, MessageCircle, Play } from "lucide-react";
import { ImageContextMenu } from "@/components/image-context-menu";
import { SmartImage } from "@/components/chat/smart-image";
import { useIntersectionObserver } from "@/hooks/use-intersection-observer";
import { useModal } from "@/hooks/use-modal-store";
import { openLink } from "@/lib/system-utils";
import { cachedTweet, fetchTweet, type Tweet } from "@/lib/tweet";

interface TweetEmbedProps {
  id: string;
  url: string;
  onContentSizeChange?: () => void;
}

/** A tweet, much like X shows it on other sites. Nothing is loaded until it comes close to the visible part. */
export const TweetEmbed: React.FC<TweetEmbedProps> = ({ id, url, onContentSizeChange }) => {
  const { t: tr, i18n } = useTranslation();
  const { onOpen } = useModal();
  const { ref, isVisible } = useIntersectionObserver();
  // Undefined while loading, null when there is nothing to show.
  const [tweet, setTweet] = useState<Tweet | null | undefined>(() => cachedTweet(id));

  useEffect(() => {
    if (!isVisible || tweet !== undefined) return;
    const controller = new AbortController();
    fetchTweet(id, controller.signal)
      .then(setTweet)
      .catch(() => {
        if (!controller.signal.aborted) setTweet(null);
      });
    return () => controller.abort();
  }, [id, isVisible, tweet]);

  useEffect(() => onContentSizeChange?.(), [tweet, onContentSizeChange]);

  if (tweet === null) return null;
  if (!tweet) {
    return (
      <div ref={ref} className="mt-2 max-w-md rounded-xl border border-zinc-200 dark:border-zinc-700 bg-zinc-100 dark:bg-[#2b2d31] p-3.5 animate-pulse">
        <div className="flex items-center gap-x-2.5">
          <div className="h-10 w-10 rounded-full bg-zinc-300 dark:bg-zinc-700/60" />
          <div className="h-3 w-1/3 rounded bg-zinc-300 dark:bg-zinc-700/60" />
        </div>
      </div>
    );
  }

  const count = (value: number) => new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 }).format(value);
  const image = tweet.image && (
    <SmartImage
      src={tweet.image}
      alt={tweet.isVideo ? "" : tr("cb.embedded")}
      className="max-h-[320px] max-w-full object-contain block"
      loading="lazy"
      onImageLoad={onContentSizeChange}
      onImageError={onContentSizeChange}
    />
  );

  return (
    <div ref={ref} className="mt-2 max-w-md rounded-xl border border-zinc-200 dark:border-zinc-700 bg-zinc-100 dark:bg-[#2b2d31] p-3.5 flex flex-col gap-y-2.5 shadow-sm">
      <button type="button" onClick={() => openLink(url)} className="flex flex-col gap-y-2.5 text-left">
        <span className="flex w-full items-start gap-x-2.5">
          {tweet.avatar && <img src={tweet.avatar} alt="" referrerPolicy="no-referrer" className="h-10 w-10 shrink-0 rounded-full object-cover" />}
          <span className="min-w-0 flex-1">
            <span className="block truncate text-sm font-bold text-zinc-900 dark:text-zinc-100">{tweet.name}</span>
            <span className="block truncate text-xs text-zinc-500 dark:text-zinc-400">@{tweet.handle}</span>
          </span>
          <svg viewBox="0 0 24 24" aria-label="X" className="h-[18px] w-[18px] shrink-0 fill-zinc-900 dark:fill-zinc-100">
            <path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z" />
          </svg>
        </span>
        {tweet.text && <span className="whitespace-pre-wrap break-words text-sm text-zinc-800 dark:text-zinc-200">{tweet.text}</span>}
      </button>

      {image &&
        (tweet.isVideo ? (
          // X refuses to send its videos to other sites, so the tweet opens instead.
          <button type="button" onClick={() => openLink(url)} aria-label={tr("cb.clickToPlay")} className="relative w-fit max-w-full overflow-hidden rounded-lg">
            {image}
            <span className="absolute inset-0 z-20 flex items-center justify-center">
              <span className="flex h-[52px] w-[52px] items-center justify-center rounded-full border-[3px] border-white bg-[#1d9bf0]">
                <Play className="ml-0.5 h-5 w-5 fill-white text-white" />
              </span>
            </span>
          </button>
        ) : (
          <ImageContextMenu url={tweet.image!}>
            <button type="button" onClick={() => onOpen("imagePreview", { url: tweet.image })} className="block w-fit max-w-full cursor-zoom-in overflow-hidden rounded-lg">
              {image}
            </button>
          </ImageContextMenu>
        ))}

      <div className="flex items-center gap-x-3.5 text-xs text-zinc-500 dark:text-zinc-400">
        <span className="flex-1">{new Date(tweet.time).toLocaleString(i18n.language, { dateStyle: "medium", timeStyle: "short" })}</span>
        <span className="flex items-center gap-x-1.5 font-medium"><Heart className="h-3.5 w-3.5 text-rose-500" />{count(tweet.likes)}</span>
        <span className="flex items-center gap-x-1.5 font-medium"><MessageCircle className="h-3.5 w-3.5 text-[#1d9bf0]" />{count(tweet.replies)}</span>
      </div>
    </div>
  );
};
