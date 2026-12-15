import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { fixture } from "./fixture.mjs";
import { databases } from "./mmdb.mjs";

const ua =
  "Mozilla/5.0 (Linux; Android 14.1; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.6723.91 Mobile Safari/537.36";
const visible = { publicLocation: true, publicDevice: true };
const privateLocation = { country: "中国", region: "浙江", city: "Hangzhou", isp: "Example ISP" };
async function setup(t, env = databases(t)) {
  const f = await fixture(t, {
    RECADO_GEOIP_DATABASE: undefined,
    RECADO_ISP_DATABASE: undefined,
    RECADO_TRUSTED_PROXIES: "127.0.0.1/32",
    RECADO_WRITE_PER_MINUTE: "100",
    RECADO_WRITE_PER_HOUR: "100",
    ...env,
  });
  const { api } = await f.login("alice");
  const { id, settings } = await (await api("admin/sites", "POST", { name: "Privacy" })).json();
  const path = `admin/sites/${id}`;
  const configure = async (flags) => {
    const res = await api(path, "PUT", {
      name: "Privacy",
      settings: { moderation: "direct", requireEmail: false, ...flags },
    });
    assert.equal(res.status, 200, await res.clone().text());
    return (await res.json()).settings;
  };
  const post = async (content, ip = "8.8.8.8", replyToId) => {
    const res = await f.req(`/api/v1/sites/${id}/comments`, {
      method: "POST",
      body: JSON.stringify({ pageId: "home", content, author: { name: "visitor" }, replyToId }),
      headers: { "content-type": "application/json", "user-agent": ua, "x-forwarded-for": ip },
    });
    assert.equal(res.status, 201, await res.clone().text());
    return res.json();
  };
  const items = async () => (await (await api(path + "/comments")).json()).items;
  const get = async (suffix) => await (await f.req(`/api/v1/sites/${id}/comments${suffix}`)).json();
  return { ...f, id, api, settings, path, configure, post, items, get };
}

test("all 16 combinations enforce storage before disclosure, including legacy updates", async (t) => {
  const s = await setup(t);
  assert.equal(s.settings.saveLocation, true);
  assert.equal(s.settings.saveDevice, true);
  assert.equal(s.settings.publicDevice, false);
  assert.equal(s.settings.publicLocation, false);
  for (let i = 0; i < 16; i++) {
    const flags = {
      saveDevice: !!(i & 1),
      saveLocation: !!(i & 2),
      publicDevice: !!(i & 4),
      publicLocation: !!(i & 8),
    };
    await s.configure(flags);
    const old = await s.configure({});
    for (const [k, v] of Object.entries(flags)) assert.equal(old[k], v);
    const c = await s.post(`comment ${i}`);
    const row = (await s.items()).find((r) => r.id === c.id);
    assert.equal(row.ip, flags.saveLocation ? "8.8.8.8" : null);
    assert.equal(row.userAgent, flags.saveDevice ? ua : null);
    assert.deepEqual(row.location, flags.saveLocation ? privateLocation : null);
    assert.equal(row.device?.browser.version, flags.saveDevice ? "130.0.6723.91" : undefined);
    assert.equal(
      c.location,
      flags.saveLocation && flags.publicLocation ? "中国 · 浙江" : undefined,
    );
    assert.equal(
      c.device?.browser.version,
      flags.saveDevice && flags.publicDevice ? "130" : undefined,
    );
    assert.doesNotMatch(JSON.stringify(c), /Hangzhou|Example ISP|8\.8\.8\.8|6723|Pixel/);
  }
});

test("public privacy switches apply to historical comments, previews, detail and latest", async (t) => {
  const s = await setup(t);
  await s.configure(visible);
  const root = await s.post("thread", "2606:4700:4700::1111");
  await s.post("reply", "::ffff:8.8.8.8", root.id);
  for (const show of [true, false]) {
    await s.configure({ publicLocation: show, publicDevice: show });
    const [first] = (await s.get("?pageId=home")).items;
    for (const c of [
      first,
      first.replies.items[0],
      await s.get(`/${root.id}`),
      ...(await s.get("/latest")).items,
      ...(await s.get(`/${root.id}/replies`)).items,
    ]) {
      assert.equal(c.location, show ? "中国 · 浙江" : undefined);
      assert.equal(c.device?.os.version, show ? "14" : undefined);
      assert.doesNotMatch(JSON.stringify(c), /Hangzhou|Example ISP|6723|Pixel/);
    }
  }
});

test("independent city and ISP files, no private network disclosure", async (t) => {
  const { RECADO_GEOIP_DATABASE, RECADO_ISP_DATABASE } = databases(t);
  for (const env of [{ RECADO_GEOIP_DATABASE }, { RECADO_ISP_DATABASE }, {}]) {
    const s = await setup(t, env);
    await s.configure(visible);
    assert.equal(
      (await s.post("test")).location,
      env.RECADO_GEOIP_DATABASE ? "中国 · 浙江" : undefined,
    );
    const [row] = await s.items();
    assert.equal(row.location?.isp, env.RECADO_ISP_DATABASE ? "Example ISP" : undefined);
    assert.equal(row.location?.city, env.RECADO_GEOIP_DATABASE ? "Hangzhou" : undefined);
    assert.equal((await s.post("local", "10.0.0.2")).location, undefined);
    assert.equal((await s.items())[0].location, null);
  }
});

test("imports cannot override site privacy, including CLI and settings restoration", async (t) => {
  const dbs = databases(t),
    s = await setup(t, dbs);
  await s.configure({ saveDevice: false, saveLocation: false });
  const document = {
    format: "recado",
    version: 1,
    exportedAt: new Date().toISOString(),
    source: { name: "waline", instance: "test" },
    site: { name: "source", settings: { saveDevice: true, saveLocation: true, ...visible } },
    unsubscriptions: [],
    comments: [
      {
        id: "1",
        pageId: "test",
        author: { name: "alice" },
        status: "published",
        content: "hello",
        createdAt: new Date().toISOString(),
        ip: "8.8.8.8",
        userAgent: ua,
      },
    ],
  };
  const res = await s.api(s.path + "/import", "POST", {
    document,
    confirmSiteId: s.id,
    options: { includeSettings: true },
  });
  assert.equal((await res.json()).committed, true);
  assert.equal((await s.items())[0].ip, null);
  assert.equal((await s.items())[0].userAgent, null);
  assert.equal((await s.configure({})).saveLocation, false);
  await s.configure({ saveLocation: true });
  document.comments[0].id = "2";
  execFileSync(process.env.RECADO_TEST_BIN, ["import", "--site", s.id, "--include-settings"], {
    env: { ...process.env, ...dbs },
    input: JSON.stringify(document),
  });
  const rows = await s.items();
  assert.equal(rows.length, 2);
  assert.deepEqual(rows.find((c) => c.ip).location, privateLocation);
  assert.ok(rows.every((c) => c.userAgent === null && !c.device));
  assert.equal((await s.configure({})).publicLocation, false);
});
