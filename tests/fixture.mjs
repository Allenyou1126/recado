import { spawn } from "node:child_process";
import { createServer } from "node:net";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { startProvider } from "./provider.mjs";
import assert from "node:assert/strict";

export async function fixture(t, options = {}, providerOptions = {}) {
  const idp = await startProvider(providerOptions);
  t.after(() => idp.close());
  const socket = createServer().listen(0, "127.0.0.1");
  await once(socket, "listening");
  const addr = `127.0.0.1:${socket.address().port}`;
  socket.close();
  await once(socket, "close");
  const base = "http://" + addr;
  const server = spawn(process.env.RECADO_TEST_BIN, ["serve"], {
    stdio: ["ignore", "pipe", "inherit"],
    env: {
      ...process.env,
      RECADO_BIND: addr,
      RECADO_ORIGIN: base,
      RECADO_ISSUER: idp.issuer,
      RECADO_CLIENT_ID: "recado-test",
      RECADO_CLIENT_SECRET: "fixture",
      RECADO_PKCE: undefined,
      RECADO_TRUSTED_AUDIENCES: undefined,
      RECADO_ALLOW_ADDITIONAL_AUDIENCES: undefined,
      RECADO_CREATE_CLAIM: "groups",
      RECADO_CREATE_VALUE: "creators",
      ...options,
    },
  });
  t.after(() => server.kill());
  const lines = createInterface({ input: server.stdout });
  const timer = setTimeout(() => server.kill(), 15000);
  let listening = false;
  for await (const line of lines) {
    if (line.startsWith("Listening on ")) {
      listening = true;
      break;
    }
  }
  clearTimeout(timer);
  assert.ok(listening, "Recado did not start");
  const req = (path, init = {}) => fetch(new URL(path, base), { redirect: "manual", ...init });
  async function authorization(person, bad = "") {
    const start = await req("/api/v1/auth/login");
    assert.equal(start.status, 303);
    const cookie = start.headers.get("set-cookie").split(";")[0];
    const login = new URL(start.headers.get("location"));
    login.searchParams.set("person", person);
    login.searchParams.set("bad", bad);
    const grant = await req(login);
    assert.equal(grant.status, 302);
    return { url: new URL(grant.headers.get("location")), cookie };
  }
  async function login(person) {
    const { url, cookie } = await authorization(person);
    const callback = await req(url, { headers: { cookie } });
    assert.equal(callback.status, 303, await callback.text());
    const cookies = callback.headers.getSetCookie();
    assert.deepEqual(cookies.map((c) => c.split("=")[0]).sort(), [
      "recado_login",
      "recado_session",
    ]);
    const set = cookies.find((c) => c.startsWith("recado_session="));
    assert.match(set, /HttpOnly/i);
    assert.match(set, /SameSite=Lax/i);
    const sessionCookie = set.split(";")[0];
    const session = await (
      await req("/api/v1/auth/session", { headers: { cookie: sessionCookie } })
    ).json();
    assert.equal(session.name, person);
    assert.ok(session.csrfToken);
    assert.doesNotMatch(JSON.stringify(session), /never-send-to-browser|id_token/);
    const api = async (path, method = "GET", body, headers = {}) =>
      req("/api/v1/" + path, {
        method,
        body: JSON.stringify(body),
        headers: {
          cookie: sessionCookie,
          origin: base,
          "content-type": "application/json",
          "x-csrf-token": session.csrfToken,
          ...headers,
        },
      });
    return { session, api };
  }
  return { base, req, login, authorization, issuer: idp.issuer, idp };
}
