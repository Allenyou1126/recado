import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const cli = fileURLToPath(new URL("../cli.mjs", import.meta.url));
const record = (objectId, extra = {}) => ({
  objectId,
  insertedAt: "2026-02-01T13:00:00+08:00",
  status: "approved",
  nick: "访客",
  mail: "a@example.org",
  link: "https://example.org",
  comment: "一条 **评论**",
  url: "/old/",
  ip: "192.0.2.10",
  ua: "private-agent",
  ...extra,
});
function run(rows, ...args) {
  return spawnSync(process.execPath, [cli, "--source", "blog", ...args], {
    input: JSON.stringify({
      type: "waline",
      version: 1,
      time: 30,
      tables: ["Comment", "Users", "Counter"],
      data: { Comment: rows, Users: [{ password: "secret" }], Counter: [] },
    }),
    encoding: "utf8",
  });
}

test("out-of-order Waline rows, nested references and optional visitor fields", () => {
  const rows = [
    record(3, { pid: "2", rid: "1", comment: "[@小张](#2): hello", status: "waiting" }),
    record(2, { pid: 1, rid: 1 }),
    record(1),
    record(4, { status: "spam" }),
  ];
  const result = run(rows, "--map", fileURLToPath(new URL("map.json", import.meta.url)));
  assert.equal(result.status, 0, result.stderr);
  const data = JSON.parse(result.stdout);
  assert.equal(data.format, "recado");
  assert.equal(data.version, 1);
  assert.deepEqual(data.source, { name: "waline", instance: "blog" });
  assert.deepEqual(
    data.comments.map((c) => [c.id, c.rootId, c.replyToId, c.status]),
    [
      ["3", "1", "2", "pending"],
      ["2", "1", "1", "published"],
      ["1", null, null, "published"],
      ["4", null, null, "spam"],
    ],
  );
  const first = data.comments[0];
  assert.equal(first.content, "@小张: hello");
  assert.equal(first.pageId, "post-1");
  assert.equal(first.url, null);
  assert.equal(first.createdAt, "2026-02-01T05:00:00.000Z");
  assert.deepEqual(first.author, {
    name: "访客",
    email: "a@example.org",
    website: "https://example.org",
  });
  assert.ok(data.comments.every((c) => c.notifyOnReply === false));
  assert.doesNotMatch(result.stdout, /secret|private-agent|192\.0\.2/);
  const extra = JSON.parse(run(rows, "--include-network").stdout).comments[0];
  assert.equal(extra.ip, "192.0.2.10");
  assert.equal(extra.userAgent, "private-agent");
  assert.equal(extra.pageId, "/old/");
});

test("strict mode writes no partial output; tolerant mode skips broken subtrees without leaking PII", () => {
  const rows = [
    record(1),
    record(2, { pid: 3 }),
    record(3, { pid: 2 }),
    record(4, { pid: 1, url: "/other" }),
    record(5, { pid: 6 }),
    record(7, { pid: 5 }),
    record(8, { status: "unknown" }),
    record(9, { insertedAt: "yesterday" }),
    record(10),
    record("10"),
    record(11, { pid: 1, rid: 9 }),
    record(12, { comment: "<p>rendered?</p>" }),
  ];
  const strict = run(rows);
  assert.equal(strict.status, 1);
  assert.equal(strict.stdout, "");
  assert.match(strict.stderr, /cycle/);
  assert.match(strict.stderr, /missing-parent/);
  assert.match(strict.stderr, /cross-page/);
  const tolerant = run(rows, "--tolerant");
  assert.equal(tolerant.status, 0, tolerant.stderr);
  assert.deepEqual(
    JSON.parse(tolerant.stdout).comments.map((c) => c.id),
    ["1"],
  );
  assert.doesNotMatch(tolerant.stderr, /example.org|private-agent/);
  assert.equal(JSON.parse(tolerant.stderr).skipped, 11);
});

test("retains raw Markdown and absolute URLs; does not trust rendered fallback", () => {
  const result = run([
    record("x", { url: "https://example.org/post", orig: "**yes**", comment: "<b>yes</b>" }),
  ]);
  assert.equal(result.status, 0, result.stderr);
  const [first] = JSON.parse(result.stdout).comments;
  assert.equal(first.content, "**yes**");
  assert.equal(first.url, "https://example.org/post");
});

test("a mapped page cannot silently absorb a different unchanged page", () => {
  const result = run(
    [record(1), record(2, { url: "post-1" })],
    "--map",
    fileURLToPath(new URL("map.json", import.meta.url)),
  );
  assert.equal(result.status, 1);
  assert.match(result.stderr, /page-mapping-conflict/);
  assert.equal(result.stdout, "");
});
