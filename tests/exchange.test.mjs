import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture } from "./fixture.mjs";

test("Owner can preview and replay a site export; Moderator cannot export, import or manage integrations", async (t) => {
  const { login, req } = await fixture(t);
  const { api } = await login("alice");
  const { api: moderator } = await login("bob");
  const create = async (name) => (await (await api("admin/sites", "POST", { name })).json()).id;
  const first = await create("First");
  const second = await create("Second");
  const source = `admin/sites/${first}`;
  const target = `admin/sites/${second}`;
  const invite = await (await api(source + "/invites", "POST")).json();
  assert.equal(
    (await moderator("admin/invites/accept", "POST", { token: invite.token })).status,
    200,
  );
  assert.equal(
    (await api(source, "PUT", { name: "First", settings: { moderation: "direct" } })).status,
    200,
  );
  assert.equal(
    (
      await req(`/api/v1/sites/${first}/comments`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          pageId: "home",
          author: { name: "guest", email: "guest@example.org" },
          content: "test markdown",
        }),
      })
    ).status,
    201,
  );
  const exported = await api(source + "/export", "POST", {});
  assert.equal(exported.status, 200);
  assert.match(exported.headers.get("content-disposition"), /attachment/);
  assert.equal(exported.headers.get("cache-control"), "no-store");
  const document = await exported.json();
  assert.equal(document.source.instance, first);
  assert.equal(document.comments.length, 1);
  assert.equal(document.comments[0].ip, undefined);
  assert.equal(document.comments[0].author.email, "guest@example.org");
  const preview = await api(target + "/import", "POST", { document });
  assert.equal(preview.status, 200);
  const report = await preview.json();
  assert.equal(report.committed, false);
  assert.equal(report.added, 1);
  assert.equal((await (await api(target + "/comments")).json()).items.length, 0);
  assert.equal(
    (await api(target + "/import", "POST", { document, confirmSiteId: first })).status,
    422,
  );
  for (const route of ["/webhooks", "/anti-spam", "/smtp", "/failures"])
    assert.equal((await moderator(source + route)).status, 403);
  assert.equal((await moderator(source + "/export", "POST", {})).status, 403);
  assert.equal(
    (await moderator(source + "/import", "POST", { document, confirmSiteId: first })).status,
    403,
  );
  assert.equal(
    (
      await api(
        target + "/import",
        "POST",
        { document, confirmSiteId: second },
        { "x-csrf-token": "invalid" },
      )
    ).status,
    403,
  );
  const commit = async (doc) =>
    (await api(target + "/import", "POST", { document: doc, confirmSiteId: second })).json();
  const saved = await commit(document);
  assert.equal(saved.added, 1);
  assert.equal(saved.committed, true);
  const again = await commit(document);
  assert.equal(again.skipped, 1);
  assert.equal(again.added, 0);
  const rows = await (await api(target + "/comments")).json();
  assert.equal(rows.items[0].notifyOnReply, false);
  document.comments[0].author.website = "javascript:invalid";
  const invalid = await commit(document);
  assert.equal(invalid.committed, false);
  assert.equal(invalid.errors.length, 1);
});
