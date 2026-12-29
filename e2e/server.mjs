/** Stands in for Google and kashy-backend, so signing in and syncing can be tried without either. */
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createSecureServer } from "node:https";

const json = (res, status, body) => {
  res.writeHead(status, { "Content-Type": "application/json" });
  res.end(body === undefined ? undefined : JSON.stringify(body));
};

export async function startServer() {
  const state = { access: null, seq: 0, wallets: new Map(), entries: new Map(), deleted: new Map(), settings: null };
  let nonce = "";
  let url = "";

  const put = (map, key, item, at = "changedAt") => {
    if ((map.get(key)?.item[at] ?? -1) < item[at]) map.set(key, { seq: ++state.seq, item });
  };
  const since = (map, from) => [...map.values()].filter((v) => v.seq > from).map((v) => v.item);
  const user = () => ({ id: "u1", syncStatus: state.access });

  function sync(request) {
    for (const d of request.deleted) {
      (d.kind === "wallet" ? state.wallets : state.entries).delete(d.uid);
      put(state.deleted, `${d.kind}:${d.uid}`, d, "deletedAt");
    }
    for (const w of request.wallets) put(state.wallets, w.uid, w);
    for (const e of request.entries) put(state.entries, e.uid, e);
    if (request.settings && request.settings.changedAt > (state.settings?.item.changedAt ?? 0)) state.settings = { seq: ++state.seq, item: request.settings };
    return {
      cursor: state.seq, more: false, wallets: since(state.wallets, request.since), entries: since(state.entries, request.since),
      deleted: since(state.deleted, request.since), settings: state.settings?.seq > request.since ? state.settings.item : null,
    };
  }

  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks).toString();
    const asked = new URL(req.url, url);
    const signedIn = req.headers.authorization === "Bearer session";
    switch (`${req.method} ${asked.pathname}`) {
      case "GET /google/auth": {
        nonce = asked.searchParams.get("nonce");
        const back = new URL(asked.searchParams.get("redirect_uri"));
        back.searchParams.set("state", asked.searchParams.get("state"));
        back.searchParams.set("code", "test-code");
        res.writeHead(302, { Location: back.href });
        return res.end();
      }
      case "POST /google/token": {
        const claims = { aud: "test-client", nonce, name: "Mia Tan", email: "mia@example.com" };
        return json(res, 200, { id_token: `h.${Buffer.from(JSON.stringify(claims)).toString("base64url")}.s` });
      }
      case "POST /api/auth/google": {
        if (JSON.parse(body).mode === "requestSync") state.access ??= "requested";
        if (!state.access) return json(res, 404, { error: "unknown_user" });
        return json(res, 200, { token: "session", expiresAt: new Date(Date.now() + 86_400_000).toISOString(), user: user() });
      }
      case "GET /api/me": return signedIn ? json(res, 200, user()) : json(res, 401, { error: "unauthorized" });
      case "POST /api/sync":
        if (!signedIn) return json(res, 401, { error: "unauthorized" });
        return state.access === "approved" ? json(res, 200, sync(JSON.parse(body))) : json(res, 403, { error: "sync_not_allowed" });
      default: return json(res, 404, { error: "not_found" });
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  url = `http://127.0.0.1:${server.address().port}`;
  return {
    url, state,
    entry: (note) => [...state.entries.values()].map((v) => v.item).find((e) => e.note === note),
    /** As if another device had synced this change. */
    change: (entry, patch) => put(state.entries, patch.uid ?? entry.uid, { ...entry, ...patch, changedAt: Date.now() }),
  };
}

/** Stands in for the release page. It has nothing new until `release` is called. */
export async function startUpdates(certificate, setup) {
  let version = null;
  const server = createSecureServer({ pfx: readFileSync(certificate), passphrase: "test" }, (req, res) => {
    if (req.url === "/setup.exe") {
      const file = readFileSync(setup);
      res.writeHead(200, { "Content-Length": file.length });
      return res.end(file);
    }
    if (!version) return json(res, 204);
    json(res, 200, { version, platforms: { "windows-x86_64": { signature: readFileSync(`${setup}.sig`, "utf8"), url: `https://localhost:${server.address().port}/setup.exe` } } });
  });
  await new Promise((resolve) => server.listen(0, "localhost", resolve));
  return { url: `https://localhost:${server.address().port}/latest.json`, release: (v) => { version = v; } };
}
