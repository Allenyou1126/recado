import { test } from "node:test";
import { createServer } from "node:https";
import { once } from "node:events";
import { createHmac, randomBytes } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import assert from "node:assert/strict";
import { certificates } from "./local-tls.mjs";
import { fixture } from "./fixture.mjs";

async function until(fn) {
  for (let n = 0; n < 90; n++) {
    const result = await fn();
    if (result) return result;
    await delay(80);
  }
  assert.fail("Timed out awaiting local webhook");
}
async function setup(t) {
  const tls = certificates(t);
  const events = [];
  const forms = [];
  const state = { reject: true };
  const server = createServer(tls, async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    if (req.url === "/challenge" || req.url === "/check") {
      const form = Object.fromEntries(new URLSearchParams(raw));
      forms.push(form);
      if (state.beforeVerify) await state.beforeVerify();
      if (form.response === "unavailable" || form.comment_content === "failure") {
        res.writeHead(503);
        return res.end("unavailable");
      }
      if (req.url === "/challenge")
        return res.end(JSON.stringify({ success: form.response === "ok" }));
      return res.end(form.comment_content === "junk" ? "true" : "false");
    }
    events.push({ path: req.url, headers: req.headers, raw, event: JSON.parse(raw) });
    res.statusCode = req.url === "/private" && state.reject ? 400 : 204;
    res.end();
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  const dest = `127.0.0.1:${server.address().port}`;
  const endpoint = "https://" + dest;
  const app = await fixture(t, {
    RECADO_MASTER_KEY: randomBytes(32).toString("base64"),
    RECADO_WRITE_PER_MINUTE: "20",
    RECADO_OUTBOUND_ALLOW: dest,
    RECADO_HTTP_CA: tls.caFile,
    RECADO_TURNSTILE_ENDPOINT: endpoint + "/challenge",
    RECADO_AKISMET_ENDPOINT: endpoint + "/check",
  });
  const { api } = await app.login("alice");
  const site = await (await api("admin/sites", "POST", { name: "Paper" })).json();
  const path = `admin/sites/${site.id}`;
  assert.equal(
    (
      await api(path, "PUT", {
        name: "Paper",
        settings: { moderation: "direct", allowedOrigins: ["https://blog.example.org"] },
      })
    ).status,
    200,
  );
  const submit = (content, turnstileToken) =>
    app.req(`/api/v1/sites/${site.id}/comments`, {
      method: "POST",
      headers: { "content-type": "application/json", "user-agent": state.agent ?? "Test-UA" },
      body: JSON.stringify({
        pageId: "page",
        author: { name: "Reader", email: "a@example.org" },
        content,
        turnstileToken,
      }),
    });
  return { api, path, submit, endpoint, events, state, forms };
}
test("public response cannot expose newly stored device after a concurrent policy change", async (t) => {
  const { api, path, submit, state } = await setup(t);
  const configure = async (saveDevice, publicDevice) =>
    assert.equal(
      (
        await api(path, "PUT", {
          name: "Paper",
          settings: { moderation: "direct", saveDevice, publicDevice },
        })
      ).status,
      200,
    );
  await configure(false, true);
  await api(path + "/anti-spam", "PUT", { turnstileSecret: "fixture" });
  state.agent = "Mozilla/5.0 (X11; Linux x86_64; rv:135.0) Gecko/20100101 Firefox/135.0";
  state.beforeVerify = () => configure(true, false);
  const res = await submit("newly private", "ok");
  assert.equal(res.status, 201);
  assert.equal(
    (await (await api(path + "/comments")).json()).items[0].device.browser.name,
    "Firefox",
  );
  assert.equal((await res.json()).device, undefined);
});

test("sensitive webhook retries cannot recover manually cleared network fields", async (t) => {
  const { api, path, submit, endpoint, events, state } = await setup(t);
  const hook = await api(path + "/webhooks", "POST", {
    url: endpoint + "/private",
    events: ["comment.created"],
    enabled: true,
    sensitive: true,
  });
  assert.equal(hook.status, 201);
  assert.equal((await submit("privacy")).status, 201);
  const failure = await until(async () => (await (await api(path + "/failures")).json()).items[0]);
  assert.equal(events[0].event.data.comment.userAgent, "Test-UA");
  const clear = { action: "clear", device: true, location: true };
  const { token } = await (await api(path + "/privacy", "POST", clear)).json();
  const saved = await api(path + "/privacy", "POST", { ...clear, token, confirmation: "Paper" });
  assert.equal((await saved.json()).committed, true);
  state.reject = false;
  assert.equal((await api(`${path}/failures/${failure.id}/retry`, "POST")).status, 204);
  await until(() => events.length === 2);
  assert.doesNotMatch(events[1].raw, /127\.0\.0\.1|Test-UA/);
  assert.equal(events[1].event.data.comment.author.email, "a@example.org");
});

test("signed events fan out, sensitive fields are per target, retry rechecks permissions and purge contains only ID", async (t) => {
  const { api, path, submit, endpoint, events, state } = await setup(t);
  const hooks = path + "/webhooks";
  const config = {
    url: endpoint + "/public",
    events: ["comment.published", "comment.purged"],
    enabled: true,
    sensitive: false,
  };
  for (const url of [
    "http://127.0.0.1",
    "https://127.0.0.1:2",
    "https://[::1]",
    "https://169.254.169.254",
  ])
    assert.equal((await api(hooks, "POST", { ...config, url })).status, 422);
  const create = async (body) => {
    const r = await api(hooks, "POST", body);
    assert.equal(r.status, 201);
    return r.json();
  };
  const plain = await create(config);
  const privateConfig = {
    ...config,
    url: endpoint + "/private",
    sensitive: true,
    events: ["comment.created", "comment.published"],
  };
  const sensitive = await create(privateConfig);
  assert.notEqual(plain.secret, sensitive.secret);
  const list = await (await api(hooks)).json();
  assert.equal(list.items.length, 2);
  assert.ok(!JSON.stringify(list).includes(plain.secret));
  const response = await submit("**raw**");
  assert.equal(response.status, 201);
  const { id } = await response.json();
  await until(() => events.length === 3);
  const pub = events.find((e) => e.path === "/public");
  const priv = events.find((e) => e.path === "/private" && e.event.type === "comment.published");
  assert.equal(pub.event.id, priv.event.id);
  assert.equal(pub.event.data.comment.content, "**raw**");
  assert.equal(priv.event.data.comment.author.email, "a@example.org");
  assert.equal(priv.event.data.comment.ip, "127.0.0.1");
  assert.equal(priv.event.data.comment.userAgent, "Test-UA");
  assert.doesNotMatch(pub.raw, /a@example.org|127\.0\.0\.1|Test-UA/);
  for (const { raw, headers, event, path: p } of events) {
    const key = p === "/public" ? plain.secret : sensitive.secret;
    assert.equal(
      headers["x-recado-signature"],
      "sha256=" +
        createHmac("sha256", key)
          .update(headers["x-recado-timestamp"] + "." + raw)
          .digest("hex"),
    );
    assert.equal(headers["x-recado-delivery"], event.id);
    assert.equal(headers["x-recado-event"], event.type);
  }
  const failed = await until(async () => {
    const result = await (await api(path + "/failures")).json();
    return result.items.length === 2 && result.items;
  });
  state.reject = false;
  assert.equal(
    (await api(hooks + "/" + sensitive.id, "PUT", { ...privateConfig, sensitive: false })).status,
    204,
  );
  for (const failure of failed)
    assert.equal((await api(`${path}/failures/${failure.id}/retry`, "POST")).status, 204);
  await until(() => events.length === 5);
  for (const retry of events.slice(3)) {
    assert.doesNotMatch(retry.raw, /a@example.org|Test-UA/);
    assert.ok(events.slice(0, 3).some((e) => e.event.id === retry.event.id));
  }
  assert.equal((await api(hooks + "/" + sensitive.id, "DELETE")).status, 204);
  assert.equal((await api(`${path}/comments/${id}`, "DELETE")).status, 204);
  assert.equal((await api(`${path}/comments/${id}`, "PATCH", { action: "purge" })).status, 204);
  const purged = await until(() => events.find((e) => e.event.type === "comment.purged"));
  assert.deepEqual(purged.event.data, { comment: { id } });
});
test("a webhook retry cannot pair the original comment with a different email after editing", async (t) => {
  const { api, path, submit, endpoint, events, state } = await setup(t);
  const config = {
    url: endpoint + "/private",
    sensitive: true,
    enabled: true,
    events: ["comment.published"],
  };
  assert.equal((await api(path + "/webhooks", "POST", config)).status, 201);
  const { id } = await (await submit("original")).json();
  const failed = await until(async () => (await (await api(path + "/failures")).json()).items[0]);
  assert.equal(events[0].event.data.comment.author.email, "a@example.org");
  assert.equal(
    (
      await api(`${path}/comments/${id}`, "PATCH", {
        author: { name: "B", email: "other@example.org" },
        content: "new",
      })
    ).status,
    204,
  );
  state.reject = false;
  assert.equal((await api(`${path}/failures/${failed.id}/retry`, "POST")).status, 204);
  const retry = await until(() => events[1]);
  assert.equal(retry.event.id, events[0].event.id);
  assert.equal(retry.event.data.comment.content, "original");
  assert.doesNotMatch(retry.raw, /other@example.org|Test-UA|127\.0\.0\.1/);
});
test("per-site verification: Turnstile fails closed; Akismet fails to review and can quarantine", async (t) => {
  const { api, path, submit, forms } = await setup(t);
  const route = path + "/anti-spam";
  const keys = {
    turnstileSecret: "test-challenge",
    akismetKey: "test-key",
    blog: "https://blog.example.org/",
  };
  assert.equal((await api(route, "PUT", keys)).status, 204);
  const config = await (await api(route)).json();
  assert.equal(config.turnstile, true);
  assert.equal(config.akismet, true);
  assert.doesNotMatch(JSON.stringify(config), /test-key|test-challenge/);
  assert.equal((await submit("missing")).status, 403);
  assert.equal((await submit("no", "bad")).status, 403);
  assert.equal((await submit("offline", "unavailable")).status, 503);
  assert.equal((await submit("normal", "ok")).status, 201);
  assert.equal((await submit("failure", "ok")).status, 202);
  assert.equal((await submit("junk", "ok")).status, 202);
  assert.equal((await (await api(path + "/comments?status=spam")).json()).items[0].content, "junk");
  assert.equal(
    (await (await api(path + "/comments?status=pending")).json()).items[0].content,
    "failure",
  );
  assert.ok(
    forms.some((form) => form.secret === "test-challenge" && form.remoteip === "127.0.0.1"),
  );
  assert.ok(
    forms.some(
      (form) =>
        form.api_key === "test-key" &&
        form.comment_content === "normal" &&
        form.user_ip === "127.0.0.1",
    ),
  );
  assert.equal((await api(route, "DELETE")).status, 204);
  assert.equal((await submit("unchecked")).status, 201);
});
