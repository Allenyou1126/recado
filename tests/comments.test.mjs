import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture } from "./fixture.mjs";

const writer = { name: " 张三 ", email: "zhang@example.org", website: "https://blog.example.org" };
async function setup(t, settings = {}, env = {}) {
  const f = await fixture(t, env);
  const { api } = await f.login("alice");
  const add = async (name) => {
    const { id } = await (await api("admin/sites", "POST", { name })).json();
    const admin = `admin/sites/${id}`;
    assert.equal(
      (await api(admin, "PUT", { name, settings: { moderation: "direct", ...settings } })).status,
      200,
    );
    const path = `/api/v1/sites/${id}/comments`;
    const call = (suffix = "", body, headers = {}) =>
      f.req(path + suffix, {
        method: body === undefined ? "GET" : "POST",
        headers: { "content-type": "application/json", ...headers },
        body: JSON.stringify(body),
      });
    const create = (content, extra = {}, headers) =>
      call("", { content, pageId: "同页/1", author: writer, ...extra }, headers);
    const get = async (suffix) => {
      const resp = await call(suffix);
      assert.equal(resp.status, 200, await resp.clone().text());
      return resp.json();
    };
    const count = async () => {
      const resp = await call("/count", { pageIds: ["同页/1", "other"] });
      assert.equal(resp.status, 200);
      return (await resp.json()).items;
    };
    const change = async (id, action, method = "PATCH") =>
      api(`${admin}/comments/${id}`, method, action);
    return { api, admin, call, get, create, count, change, path, id };
  };
  return { ...f, add, ...(await add("测试站")) };
}

test("shared visibility: replies, nested cursors, tombstones, newest and counts", async (t) => {
  const s = await setup(t);
  const other = await s.add("另一个站");
  const r = await s.create("**abc**", { url: "https://blog.example.org/a" });
  assert.equal(r.status, 201, await r.clone().text());
  const a = await r.json();
  assert.equal(a.content, "<p><strong>abc</strong></p>");
  assert.equal(a.author.name, "张三");
  assert.match(a.author.avatar, /^https:\/\/www.gravatar.com\/avatar\//);
  assert.doesNotMatch(JSON.stringify(a), /zhang@|userAgent|127\.0\.0\.1|normalizedEmail|status/);
  const b = await (await s.create("b", { replyToId: a.id })).json();
  const c = await (await s.create("c", { replyToId: b.id })).json();
  assert.equal(c.rootId, a.id);
  assert.equal(c.replyToId, b.id);
  assert.equal((await s.create("cross", { pageId: "other", replyToId: b.id })).status, 404);
  assert.equal((await other.create("cross", { replyToId: b.id })).status, 404);
  assert.equal((await other.call("/" + a.id)).status, 404);
  assert.equal((await other.count())[0].totalCount, 0);
  const [root] = (await s.get("?pageId=同页/1&replyLimit=1&format=markdown")).items;
  assert.equal(root.content, "**abc**");
  assert.equal(root.replies.items[0].id, b.id);
  const replies = await s.get(`/${a.id}/replies?cursor=${root.replies.nextCursor}`);
  assert.deepEqual(
    replies.items.map((x) => x.id),
    [c.id],
  );
  assert.equal(replies.nextCursor, null);
  assert.equal((await s.get("/latest")).items[0].id, c.id);
  assert.equal((await s.get("/latest?includeReplies=false")).items.length, 1);
  assert.deepEqual(await s.count(), [
    { pageId: "同页/1", rootCount: 1, totalCount: 3 },
    { pageId: "other", rootCount: 0, totalCount: 0 },
  ]);
  assert.equal((await s.change(b.id, {}, "DELETE")).status, 204);
  assert.equal((await s.get("/" + c.id)).replyToUnavailable, true);
  assert.equal((await s.change(a.id, {}, "DELETE")).status, 204);
  const placeholder = (await s.get("?pageId=同页/1")).items[0];
  assert.equal(placeholder.deleted, true);
  assert.equal(placeholder.author, undefined);
  assert.equal(placeholder.content, undefined);
  assert.equal(placeholder.url, undefined);
  assert.deepEqual((await s.count())[0], { pageId: "同页/1", rootCount: 0, totalCount: 1 });
  assert.equal((await s.create("again", { replyToId: a.id })).status, 404);
  assert.equal((await s.change(a.id, { action: "restore" })).status, 204);
  assert.equal((await s.change(a.id, { status: "hidden" })).status, 204);
  assert.equal((await s.change(a.id, {}, "DELETE")).status, 204);
  assert.equal((await s.get("/latest")).items.length, 0);
  assert.equal((await s.count())[0].totalCount, 0);
  assert.equal((await s.call("/" + c.id)).status, 404);
  assert.equal((await s.call(`/${a.id}/replies`)).status, 404);
});

test("first approval, dynamic labels, private search, edit and review rules", async (t) => {
  const s = await setup(t, { moderation: "first", avatarBase: "https://avatar.example.org/" });
  const pending = await s.create("首评");
  assert.equal(pending.status, 202);
  assert.deepEqual(await pending.json(), { status: "pending" });
  assert.equal((await s.count())[0].totalCount, 0);
  const queue = async (q) => (await s.api(s.admin + "/comments?" + q)).json();
  const [item] = (await queue("q=首&status=pending")).items;
  assert.equal(item.author.email, writer.email);
  assert.equal(item.ip, "127.0.0.1");
  assert.ok(item.userAgent);
  assert.equal((await s.change(item.id, { status: "published" })).status, 204);
  const second = await s.create("second");
  assert.equal(second.status, 201);
  const next = await second.json();
  assert.equal(next.author.label, null);
  const address = await s.api("admin/me/emails", "POST", { email: writer.email });
  assert.equal(address.status, 201);
  assert.equal((await s.get("/" + item.id)).author.label, "博主");
  assert.equal(
    (
      await s.change(item.id, {
        content: "**改**",
        author: { name: "另一个人", email: "other@example.org" },
      })
    ).status,
    204,
  );
  const edited = await s.get("/" + item.id + "?format=mdast");
  assert.equal(edited.author.label, null);
  assert.ok(edited.editedAt);
  assert.equal(edited.content.children[0].children[0].type, "strong");
  assert.match(edited.author.avatar, /^https:\/\/avatar.example.org\//);
  assert.equal((await queue("q=other%40example.org")).items[0].notifyOnReply, false);
  const firstPage = await s.get("?pageId=同页/1&limit=1&replyLimit=0&format=hast");
  assert.equal(firstPage.items[0].content.children[0].tagName, "p");
  assert.equal(firstPage.items[0].replies, undefined);
  assert.equal(
    (await s.get("?pageId=同页/1&limit=1&cursor=" + firstPage.nextCursor)).items[0].id,
    item.id,
  );
  assert.equal((await s.create("second")).status, 409);
  const rules = s.admin + "/rules";
  assert.equal(
    (await s.api(rules, "POST", { kind: "regex", pattern: "[", action: "review" })).status,
    422,
  );
  assert.equal(
    (await s.api(rules, "POST", { kind: "keyword", pattern: "复核", action: "review" })).status,
    201,
  );
  assert.equal((await s.create("复核！")).status, 202);
  assert.equal(
    (await s.api(rules, "POST", { kind: "email", pattern: "ZHANG@example.org", action: "reject" }))
      .status,
    201,
  );
  assert.equal((await s.create("拒绝")).status, 403);
});

test("allowlist does not trust suffixes, root, wrong ports, null or forged proxy headers", async (t) => {
  const s = await setup(t, { allowedOrigins: ["https://*.example.org", "http://localhost:8000"] });
  for (const origin of [
    "null",
    "https://example.org",
    "https://notexample.org",
    "https://blog.example.org:8443",
    "http://localhost:8100",
  ]) {
    const denied = await s.call("/latest", undefined, { origin });
    assert.equal(denied.status, 403, origin);
    assert.equal(denied.headers.has("access-control-allow-origin"), false);
  }
  const origin = "https://blog.example.org";
  const preflight = await s.req(s.path, {
    method: "OPTIONS",
    headers: {
      origin,
      "access-control-request-method": "POST",
      "access-control-request-headers": "content-type",
    },
  });
  assert.equal(preflight.status, 204);
  assert.equal(preflight.headers.get("access-control-allow-origin"), origin);
  const invalid = await s.create(" ", {}, { origin });
  assert.equal(invalid.status, 422);
  assert.equal(invalid.headers.get("access-control-allow-origin"), origin);
  assert.equal((await s.create("x".repeat(140000))).status, 413);
  assert.equal((await s.create("honeypot", { honeypot: "bot" })).status, 403);
  assert.equal((await s.create("valid", {}, { "x-forwarded-for": "192.0.2.1" })).status, 201);
  assert.equal((await (await s.api(s.admin + "/comments")).json()).items[0].ip, "127.0.0.1");
  assert.equal((await s.create("fifth")).status, 201);
  assert.equal((await s.create("sixth")).status, 429);
  const other = await s.add("second");
  assert.equal((await other.create("other")).status, 201);
  assert.equal((await s.call("?pageId=x&cursor=bad")).status, 422);
});

test("trusted client address is taken from the closest untrusted hop; concurrent duplicate blocked", async (t) => {
  const s = await setup(t, {}, { RECADO_TRUSTED_PROXIES: "127.0.0.1/32,10.0.0.0/8" });
  const headers = { "x-forwarded-for": "192.0.2.99, 192.0.2.7, 10.0.0.1" };
  const pair = await Promise.all([s.create("same", {}, headers), s.create("same", {}, headers)]);
  assert.deepEqual(pair.map((r) => r.status).sort(), [201, 409]);
  const data = await (await s.api(s.admin + "/comments")).json();
  assert.equal(data.items[0].ip, "192.0.2.7");
});

test("anonymous visitors, moderation and literal search stay site-scoped", async (t) => {
  const s = await setup(t, { requireEmail: false }, { RECADO_WRITE_PER_MINUTE: "12" });
  const guest = { author: { name: "无邮箱" } };
  const comment = await (await s.create("100%_true", guest)).json();
  assert.equal(comment.author.avatar, null);
  assert.equal(comment.author.label, null);
  assert.equal((await s.create("other", guest)).status, 201);
  const items = await (await s.api(s.admin + "/comments?q=%25_")).json();
  assert.equal(items.items.length, 1);
  assert.equal(items.items[0].notifyOnReply, false);
  const other = await s.add("另站");
  assert.equal((await other.change(comment.id, { status: "spam" })).status, 404);
  assert.equal((await s.call("/" + comment.id)).status, 200);
  assert.equal((await s.create("binary\u0000body", guest)).status, 422);
  assert.equal((await s.call("/count", { pageIds: Array(101).fill("a") })).status, 422);
  assert.equal((await s.call("?pageId=x&replyLimit=21")).status, 422);
  const ip = await s.api(s.admin + "/rules", "POST", {
    kind: "ip",
    pattern: "127.0.0.1",
    action: "reject",
  });
  assert.equal(ip.status, 201);
  assert.equal((await s.create("blocked", guest)).status, 403);
  assert.equal((await s.api(s.admin + "/rules/" + (await ip.json()).id, "DELETE")).status, 204);
  assert.equal((await s.create("not blocked", guest)).status, 201);
});
