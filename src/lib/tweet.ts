/** Tweets behind links to X, Nitter and similar sites. Keep in step with `native/src/media.rs`. */

export interface Tweet {
  name: string;
  handle: string;
  text: string;
  avatar?: string;
  /** A photo, several joined into one, or a frame of the video. */
  image?: string;
  isVideo: boolean;
  /** Milliseconds since 1970. */
  time: number;
  likes: number;
  replies: number;
}

const HOSTS = ["x.com", "twitter.com", "xcancel.com", "fxtwitter.com", "vxtwitter.com", "fixupx.com", "fixvx.com"];

export function tweetId(link: string): string | null {
  let url: URL;
  try {
    url = new URL(link);
  } catch {
    return null;
  }
  const host = url.hostname.replace(/^(www|m|mobile)\./, "");
  if (!HOSTS.includes(host) && !host.split(".").includes("nitter")) return null;
  return url.pathname.match(/^\/(?:i\/web|\w+)\/status\/(\d{1,20})(?:\/|$)/)?.[1] ?? null;
}

export function parseTweet(json: any): Tweet | null {
  const tweet = json?.tweet;
  if (typeof tweet?.text !== "string" || !tweet.author?.screen_name) return null;
  const video = tweet.media?.videos?.[0]?.thumbnail_url;
  return {
    name: tweet.author.name || tweet.author.screen_name,
    handle: tweet.author.screen_name,
    text: tweet.text,
    avatar: tweet.author.avatar_url || undefined,
    image: video || tweet.media?.mosaic?.formats?.jpeg || tweet.media?.photos?.[0]?.url,
    isVideo: !!video,
    time: (tweet.created_timestamp ?? 0) * 1000,
    likes: tweet.likes ?? 0,
    replies: tweet.replies ?? 0,
  };
}

// The message list mounts its rows again while scrolling, so tweets are kept.
const MAX_CACHE = 80;
const cache = new Map<string, Tweet | null>();

export const cachedTweet = (id: string) => cache.get(id);

/** Null when the tweet does not exist or is not public. */
export async function fetchTweet(id: string, signal?: AbortSignal): Promise<Tweet | null> {
  // X itself shows tweets only to signed-in users; this public service describes them for previews.
  const response = await fetch(`https://api.fxtwitter.com/status/${id}`, { signal });
  // For a missing tweet it may answer with a web page instead of JSON.
  const tweet = parseTweet(await response.json().catch(() => null));
  signal?.throwIfAborted();
  cache.set(id, tweet);
  if (cache.size > MAX_CACHE) cache.delete(cache.keys().next().value as string);
  return tweet;
}
