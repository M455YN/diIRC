// `URL` and `URLSearchParams`, which QuickJS lacks and extensions expect of a browser. The reading and writing itself
// is done by the `url` crate (see engine.rs), which follows the same standard as browsers.
{
  const { __url: parse, __query: read, __form: write } = globalThis;
  for (const name of ["__url", "__query", "__form"]) delete globalThis[name];
  const text = (value) => `${value}`.toWellFormed();
  let load, watch;

  class URLSearchParams {
    #list = [];
    #changed = () => {};
    static {
      load = (params, query) => (params.#list = read(query));
      watch = (params, run) => (params.#changed = run);
    }
    constructor(init = "") {
      if (init === null || typeof init !== "object") {
        this.#list = read(text(init).replace(/^\?/, ""));
        return;
      }
      for (const pair of init[Symbol.iterator] ? init : Object.entries(init)) {
        const [name, value, ...more] = pair;
        if (value === undefined || more.length) throw new TypeError("Each query pair must be a [name, value] pair");
        this.#list.push([text(name), text(value)]);
      }
    }
    get size() { return this.#list.length; }
    append(name, value) {
      this.#list.push([text(name), text(value)]);
      this.#changed();
    }
    delete(name, value) {
      const has = this.#match(name, value);
      this.#list = this.#list.filter((pair) => !has(pair));
      this.#changed();
    }
    get(name) { return this.#list.find(this.#match(name))?.[1] ?? null; }
    getAll(name) { return this.#list.filter(this.#match(name)).map(([, value]) => value); }
    has(name, value) { return this.#list.some(this.#match(name, value)); }
    set(name, value) {
      const has = this.#match(name);
      const at = this.#list.findIndex(has);
      if (at < 0) return this.append(name, value);
      this.#list[at][1] = text(value);
      this.#list = this.#list.filter((pair, index) => index <= at || !has(pair));
      this.#changed();
    }
    sort() {
      this.#list.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
      this.#changed();
    }
    forEach(run, self) { for (const [name, value] of this) run.call(self, value, name, this); }
    *entries() { for (const [name, value] of this.#list) yield [name, value]; }
    *keys() { for (const [name] of this.#list) yield name; }
    *values() { for (const [, value] of this.#list) yield value; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return write(this.#list); }
    #match(name, value) {
      name = text(name);
      if (value !== undefined) value = text(value);
      return (pair) => pair[0] === name && (value === undefined || pair[1] === value);
    }
  }

  const PARTS = ["href", "origin", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"];
  class URL {
    #parts;
    #params = new URLSearchParams();
    constructor(url, base) {
      this.#parts = parse(text(url), base === undefined ? null : text(base), null, "");
      if (!this.#parts) throw new TypeError("Invalid URL");
      load(this.#params, this.search.slice(1));
      watch(this.#params, () => this.#set("search", this.#params.toString()));
    }
    static canParse(url, base) { return URL.parse(url, base) !== null; }
    static parse(url, base) {
      try {
        return new URL(url, base);
      } catch {
        return null;
      }
    }
    static {
      PARTS.forEach((name, index) => {
        const set = function (value) {
          this.#set(name, text(value));
          if (name === "href" || name === "search") load(this.#params, this.search.slice(1));
        };
        Object.defineProperty(this.prototype, name, {
          get() { return this.#parts[index]; },
          set: name === "origin" ? undefined : set,
          enumerable: true,
          configurable: true,
        });
      });
    }
    get searchParams() { return this.#params; }
    toString() { return this.href; }
    toJSON() { return this.href; }
    #set(name, value) {
      const parts = parse(this.href, null, name, value);
      if (parts) this.#parts = parts;
      else if (name === "href") throw new TypeError("Invalid URL");
    }
  }

  Object.assign(globalThis, { URL, URLSearchParams });
}
