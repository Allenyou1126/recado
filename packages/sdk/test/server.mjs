import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture } from "../../../tests/fixture.mjs";
import { createClient, RecadoError } from "@allenyou/recado-sdk";

test("built SDK ↔ real Axum and PostgreSQL, including pending and tombstone projections", async (t) => {
  const { login, base } = await fixture(t);
  const { api } = await login("alice");
  const site = await (await api("admin/sites", "POST", { name: "SDK test" })).json();
  const comments = createClient({ siteId: site.id, endpoint: base, format: "mdast" }).comments;
  const draft = {
    pageId: "hello/世界?&",
    content: "**你好**",
    author: { name: "示例", email: "demo@example.org" },
  };
  assert.deepEqual(await comments.create(draft), { status: "pending" });
  const admin = `admin/sites/${site.id}/comments`;
  const {
    items: [{ id }],
  } = await (await api(admin + "?status=pending")).json();
  assert.equal((await api(`${admin}/${id}`, "PATCH", { status: "published" })).status, 204);
  assert.equal((await comments.get({ id })).content.children[0].children[0].type, "strong");
  assert.equal((await comments.get({ id, format: "hast" })).content.children[0].tagName, "p");
  assert.equal((await comments.get({ id, format: "markdown" })).content, "**你好**");
  assert.equal(
    (await comments.get({ id, format: "html" })).content,
    "<p><strong>你好</strong></p>",
  );
  const reply = await comments.create({ ...draft, content: "answer", replyToId: id });
  assert.equal(reply.rootId, id);
  assert.equal((await comments.latest()).items[0].id, reply.id);
  assert.equal((await comments.replies({ id })).items[0].id, reply.id);
  assert.equal((await comments.count({ pageIds: [draft.pageId] })).items[0].totalCount, 2);
  assert.equal((await api(`${admin}/${id}`, "DELETE")).status, 204);
  const [root] = (await comments.list({ pageId: draft.pageId })).items;
  assert.equal(root.deleted, true);
  assert.equal(root.replies.items[0].id, reply.id);
  await assert.rejects(
    comments.create({ ...draft, replyToId: id }),
    (e) => e instanceof RecadoError && e.status === 404,
  );
});
