// The same checks run in the engine of extensions (see engine.rs) and in Node, which has the real classes:
// node native/src/extensions/url_check.js
const failed = [];
const check = (real, expected) => {
  const [a, b] = [JSON.stringify(real), JSON.stringify(expected)];
  if (a !== b) failed.push(`${a} is not ${b}`);
};
const fails = (run) => {
  try {
    run();
    return false;
  } catch (error) {
    return error instanceof TypeError;
  }
};

for (const [url, base, expected] of [
  ["/paste/view/1", "https://a.pl/paste", "https://a.pl/paste/view/1"],
  ["view/1", "https://a.pl/x/paste?q#h", "https://a.pl/x/view/1"],
  ["../b", "https://a.pl/x/y/z", "https://a.pl/x/b"],
  ["//b.pl/x", "http://a.pl", "http://b.pl/x"],
  ["?a=ż ó", "https://a.pl/x", "https://a.pl/x?a=%C5%BC%20%C3%B3"],
  [" HTTPS://A.PL:443/ą b ", undefined, "https://a.pl/%C4%85%20b"],
  ["https://zażółć.pl", undefined, "https://xn--za-6ja4f8n1l.pl/"],
  ["http://0x7f.1/", undefined, "http://127.0.0.1/"],
  ["mailto:a@b.pl", undefined, "mailto:a@b.pl"],
]) check(new URL(url, base).href, expected);
for (const bad of ["", "/x", "a.pl", "https://", "http://a b/", "http://a.pl:99999"]) check([bad, URL.canParse(bad), fails(() => new URL(bad))], [bad, false, true]);
check(URL.canParse("/x", "https://a.pl"), true);

const url = new URL("https://ala:kot@a.pl:8443/x/y?a=1&b=2&a=3#z");
check(
  [url.origin, url.protocol, url.username, url.password, url.host, url.hostname, url.port, url.pathname, url.search, url.hash],
  ["https://a.pl:8443", "https:", "ala", "kot", "a.pl:8443", "a.pl", "8443", "/x/y", "?a=1&b=2&a=3", "#z"],
);
url.searchParams.set("a", "ż+ &");
check(url.search, "?a=%C5%BC%2B+%26&b=2");
url.search = "?q=1";
check([url.searchParams.get("q"), url.searchParams.get("a"), url.searchParams.size], ["1", null, 1]);
url.searchParams.delete("q");
url.hash = url.username = url.password = url.port = "";
url.pathname = "/ą";
url.port = "abc";
check([`${url}`, JSON.stringify({ url })], ["https://a.pl/%C4%85", '{"url":"https://a.pl/%C4%85"}']);
check([fails(() => (url.href = "zle")), url.href], [true, "https://a.pl/%C4%85"]);
url.href = "http://b.pl/?n=5";
check([url.host, url.searchParams.get("n")], ["b.pl", "5"]);

const params = new URLSearchParams("?b=2&a=1+1&a=%C5%BC&c");
check([...params], [["b", "2"], ["a", "1 1"], ["a", "ż"], ["c", ""]]);
check([params.getAll("a"), params.has("a", "ż"), params.has("a", "x"), params.get("x")], [["1 1", "ż"], true, false, null]);
params.sort();
params.append("d", 4);
params.delete("a", "ż");
check([params.toString(), [...params.keys()], [...params.values()]], ["a=1+1&b=2&c=&d=4", ["a", "b", "c", "d"], ["1 1", "2", "", "4"]]);
const seen = [];
params.forEach((value, name) => seen.push(name + value));
check(seen, ["a1 1", "b2", "c", "d4"]);
check([`${new URLSearchParams({ x: 1, y: "&" })}`, `${new URLSearchParams([["x", "'*~"]])}`, `${new URLSearchParams(params)}`], ["x=1&y=%26", "x=%27*%7E", params.toString()]);
check(fails(() => new URLSearchParams([["x"]])), true);

if (globalThis.luna) luna.http.request(failed);
else console.log(failed.length ? failed : "ok");
