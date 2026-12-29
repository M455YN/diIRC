import { describe, expect, it } from "vitest";
import { parseTweet, tweetId } from "@/lib/tweet";

describe("tweetId", () => {
  it.each([
    "https://x.com/SpaceX/status/1732824684683784516?s=20",
    "https://mobile.twitter.com/SpaceX/status/1732824684683784516/photo/1",
    "https://nitter.net/SpaceX/status/1732824684683784516#m",
    "https://nitter.poast.org/SpaceX/status/1732824684683784516",
    "https://xcancel.com/i/web/status/1732824684683784516",
  ])("recognises %s", (link) => expect(tweetId(link)).toBe("1732824684683784516"));

  it.each(["https://x.com/SpaceX", "https://x.com/a/status/12x", "https://evil.pl/a/status/12", "https://x.com/a/b/status/12", "x"])(
    "ignores %s",
    (link) => expect(tweetId(link)).toBeNull(),
  );
});

describe("parseTweet", () => {
  const tweet = {
    text: "Cześć",
    author: { name: "Ala", screen_name: "ala" },
    likes: 5,
    created_timestamp: 1701972573,
    media: { photos: [{ url: "https://a/1.jpg" }], mosaic: { formats: { jpeg: "https://a/m.jpg" } } },
  };

  it("prefers a video frame, then joined photos", () => {
    expect(parseTweet({ tweet })).toMatchObject({ handle: "ala", image: "https://a/m.jpg", isVideo: false, likes: 5, replies: 0 });
    const video = { ...tweet, media: { ...tweet.media, videos: [{ thumbnail_url: "https://a/v.jpg" }] } };
    expect(parseTweet({ tweet: video })).toMatchObject({ image: "https://a/v.jpg", isVideo: true });
  });

  it("returns null for a missing tweet", () => {
    expect(parseTweet({ code: 404, tweet: null })).toBeNull();
    expect(parseTweet(null)).toBeNull();
  });
});
