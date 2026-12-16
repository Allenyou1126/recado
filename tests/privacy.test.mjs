import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync, spawnSync } from "node:child_process";
import { fixture } from "./fixture.mjs";
import { databases } from "./mmdb.mjs";

const ua =
  "Mozilla/5.0 (Linux; Android 14.1; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.6723.91 Mobile Safari/537.36";
const visible = { publicLocation: true, publicDevice: true };
const privateLocation = { country: "中国", region: "浙江", city: "Hangzhou", isp: "Example ISP" };
const clear = { action: "clear", device: false, location: true };
const fill = { action: "backfill", device: true, location: true };

test("unreadable, wrong type or unsupported MMDB format fails on startup", (t) => {
  const valid = databases(t),
    invalid = databases(t, 3);
  for (const path of [
    valid.RECADO_GEOIP_DATABASE + ".missing",
    valid.RECADO_ISP_DATABASE,
    invalid.RECADO_GEOIP_DATABASE,
  ]) {
    const p = spawnSync(process.env.RECADO_TEST_BIN, ["serve"], {
      env: { RECADO_GEOIP_DATABASE: path },
      encoding: "utf8",
    });
    assert.equal(p.status, 1);
    assert.ok(p.stderr.includes(path), p.stderr);
  }
});

function fixtureSql(sql) {
  return execFileSync(
    "docker",
    [
      "exec",
      process.env.RECADO_TEST_CONTAINER,
      "psql",
      "-U",
      "postgres",
      "-d",
      new URL(process.env.DATABASE_URL).pathname.slice(1),
      "-v",
      "ON_ERROR_STOP=1",
      "-Atc",
      sql,
    ],
    { encoding: "utf8" },
  ).trim();
}

test("stale final batch causes no writes even inside the maintenance transaction", async (t) => {
  const s = await setup(t);
  fixtureSql(
    `INSERT INTO comments(site_id,page_id,author_name,content,user_agent) SELECT '${s.id}','p','reader',i::text,'ua' FROM generate_series(1,260) i`,
  );
  const body = { ...clear, device: true, location: false };
  const run = (payload) => s.api(s.path + "/privacy", "POST", payload);
  const preview = await (await run(body)).json();
  assert.equal(preview.affected, 260);
  const suffix = s.id.replaceAll("-", "");
  fixtureSql(
    `CREATE SEQUENCE changes_${suffix}; CREATE FUNCTION observe_${suffix}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM nextval('changes_${suffix}'); RETURN NEW; END $$; CREATE TRIGGER observe_${suffix} BEFORE UPDATE ON comments FOR EACH ROW WHEN (OLD.site_id='${s.id}') EXECUTE FUNCTION observe_${suffix}(); INSERT INTO comments(site_id,page_id,author_name,content,user_agent) VALUES ('${s.id}','p','reader','new','ua');`,
  );
  assert.equal((await run({ ...body, token: preview.token, confirmation: "Privacy" })).status, 409);
  assert.equal(fixtureSql(`SELECT is_called FROM changes_${suffix}`), "f");
  const fresh = await (await run(body)).json();
  assert.equal(
    (await (await run({ ...body, token: fresh.token, confirmation: "Privacy" })).json()).affected,
    261,
  );
  assert.equal(
    fixtureSql(`SELECT count(*) FROM comments WHERE site_id='${s.id}' AND user_agent IS NOT NULL`),
    "0",
  );
});

test("owner previews before clearing; permission, confirmation and stale targets are enforced", async (t) => {
  const s = await setup(t);
  await s.configure(visible);
  const root = await s.post("untouched");
  const endpoint = s.path + "/privacy";
  const run = (body, api = s.api) => api(endpoint, "POST", body);
  const invite = await (await s.api(s.path + "/invites", "POST")).json();
  const { api: mod } = await s.login("bob");
  await mod("admin/invites/accept", "POST", { token: invite.token });
  assert.equal((await run(clear, mod)).status, 403);
  assert.equal((await s.api(endpoint, "POST", clear, { "x-csrf-token": "bad" })).status, 403);
  assert.equal((await run({ ...clear, location: false })).status, 422);
  const preview = await (await run(clear)).json();
  assert.equal(preview.collecting, true);
  assert.equal(preview.affected, 1);
  assert.equal(preview.committed, false);
  assert.equal((await s.items())[0].ip, "8.8.8.8");
  const apply = { ...clear, token: preview.token, confirmation: "Privacy" };
  assert.equal((await run({ ...apply, confirmation: "wrong" })).status, 422);
  assert.equal((await run({ ...apply, device: true })).status, 409);
  const other = await (await s.api("admin/sites", "POST", { name: "Privacy" })).json();
  assert.equal((await s.api(`admin/sites/${other.id}/privacy`, "POST", apply)).status, 409);
  await s.post("new record");
  assert.equal((await run(apply)).status, 409);
  assert.ok((await s.items()).every((c) => c.ip));
  const fresh = await (await run(clear)).json();
  const response = await Promise.all([1, 2].map(() => run({ ...apply, token: fresh.token })));
  assert.deepEqual(response.map((r) => r.status).sort(), [200, 409]);
  assert.equal((await (await run(clear)).json()).affected, 0);
  assert.equal((await s.get("/" + root.id)).location, undefined);
  assert.ok((await s.items()).every((c) => !c.ip && !c.location && c.userAgent === ua && c.device));
  const exported = await (await s.api(s.path + "/export", "POST", { includeNetwork: true })).json();
  assert.ok(exported.comments.every((c) => !c.ip && c.userAgent === ua));
  assert.equal((await (await run(fill)).json()).missingIp, 2);
});

test("backfill only adds missing fields, does not overwrite historical city or restore erased data", async (t) => {
  const s = await setup(t);
  await s.configure(visible);
  const c = await s.post("existing");
  const sql = `UPDATE comments SET device=NULL, location='{"country":"旧国家","city":"旧城"}' WHERE id='${c.id}'`;
  execFileSync("docker", [
    "exec",
    process.env.RECADO_TEST_CONTAINER,
    "psql",
    "-U",
    "postgres",
    "-d",
    new URL(process.env.DATABASE_URL).pathname.slice(1),
    "-v",
    "ON_ERROR_STOP=1",
    "-c",
    sql,
  ]);
  const run = async (body) => await (await s.api(s.path + "/privacy", "POST", body)).json();
  await s.configure({ saveDevice: false });
  const first = await run(fill);
  assert.equal(first.devices, 0);
  assert.equal(first.locations, 1);
  assert.equal((await s.items())[0].location.isp, undefined);
  await s.configure({ saveDevice: true });
  const preview = await run(fill);
  assert.equal(preview.devices, 1);
  assert.equal(preview.affected, 1);
  assert.equal((await run({ ...fill, token: preview.token })).committed, true);
  const [row] = await s.items();
  assert.equal(row.device.browser.name, "Chrome");
  assert.deepEqual(row.location, { ...privateLocation, country: "旧国家", city: "旧城" });
  assert.equal((await run(fill)).affected, 0);
});
async function setup(t, env = databases(t)) {
  const f = await fixture(t, {
    RECADO_GEOIP_DATABASE: undefined,
    RECADO_ISP_DATABASE: undefined,
    RECADO_XDB_ENABLED: "false",
    RECADO_XDB_V4: undefined,
    RECADO_XDB_V6: undefined,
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

test("XDB defaults, independent MMDB overrides and historical cleanup", async (t) => {
  const { RECADO_GEOIP_DATABASE, RECADO_ISP_DATABASE } = databases(t);
  const paths = {
    RECADO_XDB_ENABLED: undefined,
    RECADO_XDB_V4: process.env.RECADO_TEST_XDB_V4,
    RECADO_XDB_V6: process.env.RECADO_TEST_XDB_V6,
  };
  if (!process.env.RECADO_TEST_BUNDLED_XDB && !(paths.RECADO_XDB_V4 && paths.RECADO_XDB_V6)) {
    return t.skip("requires the pinned XDB pair or a Nix build");
  }
  for (const overrides of [{}, { RECADO_GEOIP_DATABASE }, { RECADO_ISP_DATABASE }]) {
    const s = await setup(t, { ...paths, ...overrides });
    await s.configure(visible);
    for (const ip of ["223.5.5.5", "2400:3200::1", "::ffff:223.5.5.5"]) {
      const c = await s.post(`sample ${ip}`, ip);
      assert.equal(c.location, overrides.RECADO_GEOIP_DATABASE ? "中国 · 浙江" : "中国 · 浙江省");
      assert.doesNotMatch(JSON.stringify(c), /阿里|杭州市|Example ISP|Hangzhou/);
      const saved = (await s.items()).find((r) => r.id === c.id);
      assert.equal(saved.location.city, overrides.RECADO_GEOIP_DATABASE ? "Hangzhou" : "杭州市");
      assert.equal(saved.location.isp, overrides.RECADO_ISP_DATABASE ? "Example ISP" : "阿里");
    }
    assert.equal((await s.post("local", "10.0.0.1")).location, undefined);
    await s.configure({ saveLocation: false });
    assert.equal((await s.post("disabled", "223.5.5.5")).location, undefined);
    assert.equal((await s.items())[0].ip, null);
    await s.configure({ saveLocation: true });
    fixtureSql(`UPDATE comments SET location=NULL WHERE site_id='${s.id}'`);
    const run = async (body) => (await s.api(s.path + "/privacy", "POST", body)).json();
    const preview = await run(fill);
    assert.ok(preview.geoAvailable && preview.ispAvailable);
    assert.equal(preview.locations, 3);
    assert.equal((await run({ ...fill, token: preview.token })).committed, true);
    assert.equal((await s.items()).filter((c) => c.location?.isp).length, 3);
    const before = await run(clear);
    assert.equal(
      (await run({ ...clear, token: before.token, confirmation: "Privacy" })).committed,
      true,
    );
    assert.ok((await s.items()).every((c) => !c.ip && !c.location));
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
