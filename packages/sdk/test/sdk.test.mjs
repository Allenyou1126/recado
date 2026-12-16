import { test } from "node:test";
import assert from "node:assert/strict";
import { createClient, RecadoError } from "@allenyou/recado-sdk";

test("encodes explicit input without leaking browser state, credentials or signals", async () => {
  const requests = [];
  const client = createClient({
    siteId: "sample",
    endpoint: "https://example.org/prefix/",
    format: "mdast",
    fetch: async (url, init) => {
      requests.push(new Request(url, init));
      return Response.json({ items: [], nextCursor: null });
    },
  });
  await client.comments.list({
    pageId: "/路径/1?a=b#c",
    limit: 3,
    replies: { limit: 0, sort: "newest" },
  });
  await client.comments.create({
    pageId: "x",
    content: "**ok**",
    format: "html",
    author: { name: "A" },
    signal: new AbortController().signal,
  });
  await client.comments.count({ pageIds: ["hi", "hi/"] });
  await client.comments.replies({ id: "123", cursor: "Ab_-", limit: 3 });
  const [list, create, batch, replies] = requests;
  const url = new URL(list.url);
  assert.equal(url.pathname, "/prefix/api/v1/sites/sample/comments");
  assert.deepEqual(Object.fromEntries(url.searchParams), {
    pageId: "/路径/1?a=b#c",
    limit: "3",
    replyLimit: "0",
    replySort: "newest",
    format: "mdast",
  });
  assert.equal(create.method, "POST");
  assert.equal(create.credentials, "omit");
  assert.equal(create.referrerPolicy, "no-referrer");
  assert.equal(new URL(create.url).searchParams.get("format"), "html");
  assert.deepEqual(await create.json(), { pageId: "x", author: { name: "A" }, content: "**ok**" });
  assert.deepEqual(await batch.json(), { pageIds: ["hi", "hi/"] });
  assert.match(replies.url, /comments\/123\/replies\?/);
  assert.equal(new URL(replies.url).searchParams.get("cursor"), "Ab_-");
});
test("no silent retries, typed HTTP errors and cancellation", async () => {
  let count = 0;
  const config = { endpoint: "http://localhost/", siteId: "abc" };
  const c = createClient({
    ...config,
    fetch: async () => {
      count++;
      return Response.json(
        { status: 429, title: "Slow down", code: "RATE_LIMITED", type: "urn:error" },
        { status: 429 },
      );
    },
  });
  await assert.rejects(
    c.comments.get({ id: "a" }),
    (e) => e instanceof RecadoError && e.status === 429 && e.code === "RATE_LIMITED",
  );
  assert.equal(count, 1);
  const wait = createClient({
    ...config,
    timeout: 10,
    fetch: async (_, init) => {
      init.signal.throwIfAborted();
      return new Promise((_, reject) => {
        const timer = setTimeout(() => reject(new Error("did not abort")), 300);
        init.signal.addEventListener("abort", () => {
          clearTimeout(timer);
          reject(init.signal.reason);
        });
      });
    },
  });
  await assert.rejects(wait.comments.latest(), { name: "TimeoutError" });
  await assert.rejects(wait.comments.latest({ signal: AbortSignal.abort() }), {
    name: "AbortError",
  });
});
