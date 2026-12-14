import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:tls";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { setTimeout as delay } from "node:timers/promises";
import { fixture } from "./fixture.mjs";
import { certificates } from "./local-tls.mjs";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

async function until(read) {
  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    const value = await read();
    if (value) return value;
    await delay(80);
  }
  assert.fail("Timed out waiting for delivery state");
}
async function smtp(t) {
  const tls = certificates(t);
  const state = { messages: [], reject: false };
  const srv = createServer(tls, (s) => {
    let input = "",
      data = false,
      body = "",
      recipient;
    const reply = (line) => s.write(line + "\r\n");
    s.on("error", () => {});
    s.setEncoding("utf8");
    reply("220 fixture ESMTP");
    s.on("data", (chunk) => {
      input += chunk;
      while (input.includes("\r\n")) {
        const n = input.indexOf("\r\n");
        const line = input.slice(0, n);
        input = input.slice(n + 2);
        if (data) {
          if (line === ".") {
            data = false;
            state.messages.push({ recipient, body });
            reply("250 stored");
          } else body += line + "\n";
          continue;
        }
        if (line.startsWith("EHLO")) reply("250-localhost\r\n250 AUTH PLAIN");
        else if (line.startsWith("AUTH PLAIN ")) reply("235 OK");
        else if (line.startsWith("RCPT TO:")) {
          recipient = line;
          reply(state.reject ? "550 refused" : "250 OK");
        } else if (line === "DATA") {
          data = true;
          reply("354 ready");
        } else if (line === "QUIT") {
          reply("221 bye");
          s.end();
        } else reply("250 OK");
      }
    });
  });
  srv.listen(0, "127.0.0.1");
  await once(srv, "listening");
  t.after(() => srv.close());
  return { state, port: srv.address().port, ca: tls.caFile };
}
function decode(body) {
  const [headers, ...rest] = body.split("\n\n");
  const encoded = rest.join("\n\n");
  if (/Content-Transfer-Encoding: base64/i.test(headers))
    return Buffer.from(encoded, "base64").toString();
  return encoded
    .replace(/=\n/g, "")
    .replace(/=([\dA-F]{2})/g, (_, hex) => String.fromCharCode(parseInt(hex, 16)));
}
test("TLS SMTP, redacted config, review, unsubscribe, permanent failure and manual retry", async (t) => {
  const { state, port, ca } = await smtp(t);
  writeFileSync(
    join(dirname(ca), "reply.txt"),
    "CUSTOM {{site}} {{author}}: {{content}} / {{original}}",
  );
  const { login, req, base } = await fixture(t, {
    RECADO_TEMPLATE_DIR: dirname(ca),
    RECADO_MASTER_KEY: randomBytes(32).toString("base64"),
    RECADO_OUTBOUND_ALLOW: `127.0.0.1:${port}`,
    RECADO_SMTP_CA: ca,
  });
  const { api } = await login("alice");
  const site = await (await api("admin/sites", "POST", { name: "Garden" })).json();
  const path = `admin/sites/${site.id}`;
  const config = {
    host: "127.0.0.1",
    port,
    from: "blog@example.org",
    username: "test",
    password: "fixture-password",
    starttls: false,
  };
  assert.equal((await api(path + "/smtp", "PUT", { ...config, port: port + 1 })).status, 422);
  assert.equal((await api(path + "/smtp", "PUT", config)).status, 204);
  const shown = await (await api(path + "/smtp")).json();
  assert.equal(shown.configured, true);
  assert.doesNotMatch(JSON.stringify(shown), /fixture-password/);
  await api(path, "PUT", { name: "Garden", settings: { moderation: "direct" } });
  const post = async (email, content, replyToId) => {
    const r = await req(`/api/v1/sites/${site.id}/comments`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        pageId: "foo",
        author: { name: "A", email },
        content,
        replyToId,
        url: "https://untrusted.example.org/",
      }),
    });
    assert.equal(r.status, 201);
    return (await r.json()).id;
  };
  const root = await post("a@example.org", "original");
  const reply = await post("b@example.org", "answer", root);
  const first = await until(() => state.messages[0]);
  assert.match(first.recipient, /a@example.org/);
  const body = decode(first.body);
  assert.match(body, /CUSTOM Garden A: answer \/ original/);
  assert.match(body, /original/);
  assert.match(body, /answer/);
  assert.doesNotMatch(body, /untrusted/);
  const link = body.match(/https?:\/\/[^\s]+\/unsubscribe\/[\w-]+\/[\w-]+/)?.[0];
  assert.ok(link?.startsWith(`${base}/unsubscribe/${site.id}/`));
  const confirmation = await req(link);
  assert.equal(confirmation.status, 200);
  assert.match(await confirmation.text(), /仅退订这条评论/);
  assert.equal((await req(link + "a")).status, 400);
  const unsub = await req(link, { method: "POST", body: new URLSearchParams({ scope: "site" }) });
  assert.equal(unsub.status, 200);
  await post("c@example.org", "after unsubscribe", root);
  state.reject = true;
  await post("d@example.org", "should fail", reply);
  const failed = await until(async () => (await (await api(path + "/failures")).json()).items[0]);
  assert.equal(failed.channel, "email");
  assert.doesNotMatch(JSON.stringify(failed), /example.org|should fail|fixture-password/);
  state.reject = false;
  assert.equal((await api(`${path}/failures/${failed.id}/retry`, "POST")).status, 204);
  const second = await until(() => state.messages[1]);
  assert.match(second.recipient, /b@example.org/);
  assert.equal(state.messages.length, 2);
  assert.equal((await api(path + "/smtp", "DELETE")).status, 204);
});
