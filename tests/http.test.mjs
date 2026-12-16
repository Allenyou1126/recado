import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { fixture } from "./fixture.mjs";
import { startProvider } from "./provider.mjs";

for (const [mode, env, provider] of [
  ["public S256", { RECADO_CLIENT_SECRET: undefined }, { publicClient: true }],
  ["Basic with S256", { RECADO_PKCE: "true" }, {}],
  ["Basic only", { RECADO_PKCE: "false" }, { pkce: false }],
]) {
  test(`OIDC ${mode} completes a code exchange and rejects a bad nonce`, async (t) => {
    const { login, authorization, req } = await fixture(t, env, provider);
    assert.equal((await login("alice")).session.canCreate, true);
    const { url, cookie } = await authorization("alice", "nonce");
    assert.equal((await req(url, { headers: { cookie } })).status, 401);
  });
}

const client = "recado-test";
const project = "fixture-project";
const trusted = `other-app,${project}`;
for (const [name, allow, aud, azp, accepted, allowAdditional] of [
  ["trusted project and matching azp", trusted, [project, client], client, true],
  ["several trusted audiences", trusted, [client, project, "other-app"], client, true],
  ["no configured trust", undefined, [client, project], client, false],
  ["one untrusted audience", trusted, [client, project, "unknown"], client, false],
  ["missing client audience", trusted, [project, "other-app"], client, false],
  ["missing azp", trusted, [client, project], undefined, false],
  ["wrong azp", trusted, [client, project], project, false],
  ["wrong azp for a single audience", undefined, client, project, false],
  ["additional audiences enabled", undefined, [project, client, "new-app"], client, true, "true"],
  ["additional audiences with existing list", trusted, [client, "new-app"], client, true, "true"],
  ["additional audiences disabled", trusted, [client, "new-app"], client, false, "false"],
  ["additional audiences still need client", undefined, [project, "new-app"], client, false, "true"],
  ["additional audiences still need azp", undefined, [client, project], undefined, false, "true"],
  ["additional audiences reject other azp", undefined, [client, project], project, false, "true"],
]) {
  test(`OIDC public PKCE: ${name}`, async (t) => {
    const { login, authorization, req } = await fixture(
      t,
      {
        RECADO_CLIENT_SECRET: undefined,
        RECADO_TRUSTED_AUDIENCES: allow,
        RECADO_ALLOW_ADDITIONAL_AUDIENCES: allowAdditional,
      },
      { publicClient: true, aud, azp },
    );
    if (accepted) {
      await login("alice");
      return;
    }
    const { url, cookie } = await authorization("alice");
    const response = await req(url, { headers: { cookie } });
    assert.equal(response.status, 401);
    assert.equal((await response.json()).code, "OIDC_VERIFICATION_FAILED");
    assert.equal(response.headers.has("set-cookie"), false);
  });
}

test("OIDC fails closed on invalid client and audience configuration", async (t) => {
  const idp = await startProvider();
  t.after(() => idp.close());
  for (const [secret, pkce, message, audiences, allowAdditional] of [
    [undefined, "false", /RECADO_PKCE.*RECADO_CLIENT_SECRET/],
    ["fixture", "typo", /RECADO_PKCE.*true.*false/],
    ["  ", "true", /empty RECADO_CLIENT_SECRET/],
    [undefined, "true", /RECADO_TRUSTED_AUDIENCES/, "project,,app"],
    [undefined, "true", /RECADO_TRUSTED_AUDIENCES/, "*"],
    [undefined, "true", /RECADO_ALLOW_ADDITIONAL_AUDIENCES/, undefined, "yes"],
  ]) {
    await assert.rejects(
      promisify(execFile)(process.env.RECADO_TEST_BIN, ["serve"], {
        timeout: 5000,
        env: {
          ...process.env,
          RECADO_BIND: "127.0.0.1:0",
          RECADO_ORIGIN: "http://localhost:3000",
          RECADO_ISSUER: idp.issuer,
          RECADO_CLIENT_ID: "recado-test",
          RECADO_CLIENT_SECRET: secret,
          RECADO_PKCE: pkce,
          RECADO_TRUSTED_AUDIENCES: audiences,
          RECADO_ALLOW_ADDITIONAL_AUDIENCES: allowAdditional,
          RECADO_CREATE_CLAIM: "groups",
          RECADO_CREATE_VALUE: "creators",
        },
      }),
      { code: 1, stderr: message },
    );
  }
});

test("OIDC key rotation keeps existing sessions and refreshes once for new logins", async (t) => {
  const { login, idp } = await fixture(t);
  const first = await login("alice");
  assert.equal(idp.keyRequests, 1);
  idp.rotate();
  const others = await Promise.all([login("alice"), login("alice")]);
  assert.equal((await first.api("auth/session")).status, 200);
  for (const other of others) assert.equal(other.session.id, first.session.id);
  assert.equal((await login("alice")).session.id, first.session.id);
  assert.equal(idp.keyRequests, 2);
});

test("OIDC key rotation still rejects invalid signatures after refresh", async (t) => {
  const { login, idp, req, authorization } = await fixture(t, {
    RECADO_CLIENT_SECRET: undefined,
    RECADO_TRUSTED_AUDIENCES: project,
  }, { publicClient: true, aud: [client, project], azp: client });
  idp.rotate();
  for (let i = 0; i < 2; i++) {
    const { url, cookie } = await authorization("alice", "signature");
    const result = await req(url, { headers: { cookie } });
    assert.equal(result.status, 401);
    assert.equal(result.headers.has("set-cookie"), false);
  }
  assert.equal(idp.keyRequests, 2);
  assert.equal((await login("alice")).session.name, "alice");
});

test("OIDC key rotation fails closed and limits refreshes during a JWKS outage", async (t) => {
  const { login, idp, req, authorization } = await fixture(t);
  const first = await login("alice");
  idp.rotate();
  idp.disableKeys();
  for (let i = 0; i < 2; i++) {
    const { url, cookie } = await authorization("alice");
    const result = await req(url, { headers: { cookie } });
    assert.equal(result.status, 401);
    assert.equal((await result.json()).code, "OIDC_VERIFICATION_FAILED");
    assert.equal(result.headers.has("set-cookie"), false);
  }
  assert.equal(idp.keyRequests, 2);
  assert.equal((await first.api("auth/session")).status, 200);
});

test("OIDC verifies the signed identity, browser correlation, CSRF and revocation", async (t) => {
  const { req, login, authorization } = await fixture(t);
  const { url, cookie } = await authorization("alice");
  assert.equal((await req(url)).status, 400);
  const wrong = new URL(url);
  wrong.searchParams.set("state", "wrong");
  assert.equal((await req(wrong, { headers: { cookie } })).status, 400);
  for (const bad of ["nonce", "issuer", "expiry", "audience", "signature"]) {
    const attempt = await authorization("alice", bad);
    const response = await req(attempt.url, { headers: { cookie: attempt.cookie } });
    assert.equal(response.status, 401, bad);
    assert.doesNotMatch(response.headers.get("set-cookie") ?? "", /recado_session=/);
  }
  const { session, api } = await login("alice");
  assert.equal(session.canCreate, true);
  assert.equal((await api("auth/logout", "POST", {}, { "x-csrf-token": "wrong" })).status, 403);
  assert.equal(
    (await api("auth/logout", "POST", {}, { origin: "https://unrelated.example" })).status,
    403,
  );
  assert.equal((await api("auth/logout", "POST", {})).status, 204);
  assert.equal((await api("auth/session")).status, 401);
});

test("site membership follows one-use invites and atomic ownership transfers, not email", async (t) => {
  const { login, req } = await fixture(t);
  const alice = await login("alice");
  const bob = await login("bob");
  assert.equal(bob.session.canCreate, false);
  assert.equal((await req("/api/v1/admin/sites")).status, 401);
  const sites = "admin/sites";
  const malformed = await alice.api(sites, "POST", {});
  assert.equal(malformed.status, 422);
  assert.equal(malformed.headers.get("content-type"), "application/problem+json");
  assert.equal((await malformed.json()).code, "INVALID_INPUT");
  assert.equal((await bob.api(sites, "POST", { name: "Bad" })).status, 403);
  const add = async (name) => {
    const r = await alice.api(sites, "POST", { name });
    assert.equal(r.status, 201);
    return `${sites}/${(await r.json()).id}`;
  };
  const blog = await add("Blog");
  const other = await add("Other");
  assert.equal(
    (await alice.api(blog, "PUT", { name: "Blog", settings: { allowedOrigins: ["*"] } })).status,
    422,
  );
  assert.equal(
    (
      await alice.api(blog, "PUT", {
        name: "Blog",
        settings: { allowedOrigins: ["https://*.example.org"] },
      })
    ).status,
    200,
  );
  assert.equal(
    (await bob.api("admin/me/emails", "POST", { email: "nobody@@example.org" })).status,
    422,
  );
  const email = await bob.api("admin/me/emails", "POST", { email: "visitor@example.org" });
  assert.equal(email.status, 201);
  assert.equal(
    (await alice.api("admin/me/emails", "POST", { email: "Visitor@example.org" })).status,
    409,
  );
  assert.equal((await bob.api(blog)).status, 403);
  const invite = async () => (await alice.api(blog + "/invites", "POST", {})).json();
  const obsolete = await invite();
  assert.equal((await alice.api(blog + "/invites/" + obsolete.id, "DELETE")).status, 204);
  const accept = (token) => bob.api("admin/invites/accept", "POST", { token });
  assert.equal((await accept(obsolete.token)).status, 404);
  const { token } = await invite();
  const results = await Promise.all([accept(token), accept(token)]);
  assert.deepEqual(results.map((r) => r.status).sort(), [200, 404]);
  assert.equal((await bob.api(blog)).status, 200);
  assert.equal((await bob.api(other)).status, 403);
  assert.equal((await bob.api(blog, "DELETE", { confirmation: "Blog" })).status, 403);
  const member = blog + "/members/" + bob.session.id;
  assert.equal((await alice.api(member, "PATCH", { label: "朋友" })).status, 204);
  assert.equal(
    (
      await bob.api(blog + "/notifications", "PUT", {
        enabled: true,
        emailId: (await email.json()).id,
      })
    ).status,
    204,
  );
  assert.equal(
    (await alice.api(blog + "/transfer", "POST", { userId: bob.session.id })).status,
    204,
  );
  assert.equal((await alice.api(blog, "DELETE", { confirmation: "Blog" })).status, 403);
  assert.equal((await bob.api(blog, "DELETE", { confirmation: "Other" })).status, 422);
  const dangling = await (await bob.api(blog + "/invites", "POST", {})).json();
  assert.ok(dangling.token);
  assert.equal((await bob.api(blog, "DELETE", { confirmation: "Blog" })).status, 204);
  assert.equal((await accept(dangling.token)).status, 404);
  assert.equal((await alice.api(blog)).status, 403);
  assert.equal((await alice.api(other)).status, 200);
});
