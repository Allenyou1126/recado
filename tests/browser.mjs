import { test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { databases } from "./mmdb.mjs";
import { mkdir, readFile } from "node:fs/promises";
import { randomBytes } from "node:crypto";

test("comment privacy settings, operator details and confirmed historical cleanup", async (t) => {
  const { base, login, req } = await fixture(t, {
    ...databases(t),
    RECADO_TRUSTED_PROXIES: "127.0.0.1/32",
  });
  const { api } = await login("alice");
  const { id } = await (await api("admin/sites", "POST", { name: "读者来信" })).json();
  const res = await req(`/api/v1/sites/${id}/comments`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-forwarded-for": "8.8.8.8",
      "user-agent":
        "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.6723.91 Mobile Safari/537.36",
    },
    body: JSON.stringify({
      content: "文章里的示例很有用，谢谢分享。",
      pageId: "notes",
      author: { name: "林川", email: "a@example.org" },
    }),
  });
  assert.equal(res.status, 202);
  const browser = await chromium.launch({ executablePath: process.env.RECADO_CHROME || undefined });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(4000);
  await page.goto(`${base}/sites/${id}/settings`);
  await page.getByRole("link", { name: "通过 OIDC 登录" }).click();
  const section = page
    .locator("section")
    .filter({ has: page.getByRole("heading", { name: "评论隐私" }) });
  await section.getByLabel("公开归属地").check();
  await section.getByLabel("保存设备信息").uncheck();
  await section.getByRole("button", { name: "保存隐私设置" }).click();
  await section.getByText("隐私设置已保存").waitFor();
  await page.reload();
  await section.waitFor();
  assert.equal(await section.getByLabel("保存设备信息").isChecked(), false);
  assert.equal(await section.getByLabel("公开归属地").isChecked(), true);
  await mkdir(".local/screens", { recursive: true });
  await section.screenshot({ path: ".local/screens/privacy-settings.png" });
  await page.getByRole("link", { name: "评论管理" }).click();
  await page.getByLabel("查看 林川 的访客资料").click();
  await page.getByText("Example ISP").waitFor();
  await page.getByText("中国 · 浙江 · Hangzhou").waitFor();
  await page.getByText("Chrome 130.0.6723.91", { exact: true }).waitFor();
  await page.locator("article").first().screenshot({ path: ".local/screens/privacy-details.png" });
  await page.getByRole("link", { name: "站点设置" }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await section.getByRole("button", { name: "清理历史信息" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("设备信息").check();
  // A second owner tab changed the saved policy while the dialog was open.
  await api(`admin/sites/${id}`, "PUT", { name: "读者来信", settings: { saveDevice: true } });
  const gate = Promise.withResolvers();
  const started = Promise.withResolvers();
  await page.route(
    `**/admin/sites/${id}/privacy`,
    async (route) => {
      started.resolve();
      await gate.promise;
      await route.continue();
    },
    { times: 1 },
  );
  await dialog.getByRole("button", { name: "预检" }).click();
  await started.promise;
  await page.keyboard.press("Escape");
  gate.resolve();
  await dialog.getByText(/将影响 1 条评论/).waitFor();
  await dialog.getByText(/新评论将继续采集/).waitFor();
  const remove = dialog.getByRole("button", { name: "确认清理" });
  assert.equal(await remove.isDisabled(), true);
  assert.equal(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth), true);
  await page.screenshot({ path: ".local/screens/privacy-confirm.png" });
  await dialog.getByLabel("确认站点名称").fill("读者来信");
  await remove.click();
  await section.getByText("已清理 1 条评论").waitFor();
  const [comment] = (await (await api(`admin/sites/${id}/comments`)).json()).items;
  assert.equal(comment.userAgent, null);
  assert.equal(comment.location.isp, "Example ISP");
});

test("login returns to the requested site and filtered queue, never an external URL", async (t) => {
  const { base, login, req } = await fixture(t);
  const { api } = await login("alice");
  await api("admin/sites", "POST", { name: "首站" });
  const { id } = await (await api("admin/sites", "POST", { name: "指定站点" })).json();
  const path = `/sites/${id}/comments?status=pending&pageId=garden%2Fmint`;
  const browser = await chromium.launch({ executablePath: process.env.RECADO_CHROME || undefined });
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(4000);
  await page.goto(base + path);
  await page.getByRole("link", { name: "通过 OIDC 登录" }).click();
  await page.getByRole("heading", { name: "评论管理" }).waitFor();
  await page.screenshot({ path: ".local/screens/deep-link.png" });
  assert.equal(page.url(), base + path);
  for (const dest of [
    "//example.org",
    "https://example.org",
    "/api/v1/auth/login",
    "/\\example.org",
    "/sites/../../outside",
  ]) {
    const start = await req("/api/v1/auth/login?returnTo=" + encodeURIComponent(dest));
    assert.equal(start.status, 400);
  }
});

test("page counts use public visibility, not the active status filter", async (t) => {
  const { base, login, req } = await fixture(t);
  const { api } = await login("alice");
  const { id } = await (await api("admin/sites", "POST", { name: "统计测试" })).json();
  const browser = await chromium.launch({ executablePath: process.env.RECADO_CHROME || undefined });
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(4000);
  const create = async (content, replyToId) =>
    req(`/api/v1/sites/${id}/comments`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        content,
        pageId: "book",
        replyToId,
        author: { name: "小周", email: "example@example.org" },
      }),
    });
  await create("待审正文");
  await page.goto(base);
  await page.getByRole("link", { name: "通过 OIDC 登录" }).click();
  await page.getByRole("heading", { name: "评论管理" }).waitFor();
  await page.goto(`${base}/sites/${id}/comments?pageId=book&status=pending`);
  await page.getByText("待审正文").waitFor();
  await page.screenshot({ path: ".local/screens/counts.png" });
  await page.getByText("本站此页公开主评论 0 条，共 0 条").waitFor();
  await page.getByRole("button", { name: "通过" }).click();
  await page.getByText("本站此页公开主评论 1 条，共 1 条").waitFor();
  const root = (await (await api(`admin/sites/${id}/comments`)).json()).items[0];
  await create("已发回复", root.id);
  await page.reload();
  await page.getByText("本站此页公开主评论 1 条，共 2 条").waitFor();
  await page.getByRole("link", { name: "已发布" }).click();
  await page
    .locator("article")
    .filter({ hasText: "待审正文" })
    .getByRole("button", { name: "移入回收站" })
    .click();
  await page.getByText("本站此页公开主评论 0 条，共 1 条").waitFor();
});

test("unreadable credentials do not strand site owners or bypass moderation", async (t) => {
  const first = await fixture(t, {
    RECADO_MASTER_KEY: randomBytes(32).toString("base64"),
    RECADO_OUTBOUND_ALLOW: "127.0.0.1:2465",
  });
  const { api } = await first.login("alice");
  const { id } = await (await api("admin/sites", "POST", { name: "密钥恢复" })).json();
  const path = `admin/sites/${id}`;
  assert.equal(
    (
      await api(path + "/smtp", "PUT", {
        host: "127.0.0.1",
        port: 2465,
        from: "a@example.org",
        starttls: false,
      })
    ).status,
    204,
  );
  assert.equal((await api(path + "/anti-spam", "PUT", { turnstileSecret: "fixture" })).status, 204);
  const second = await fixture(t, {
    RECADO_ISSUER: first.issuer,
    RECADO_MASTER_KEY: randomBytes(32).toString("base64"),
  });
  const browser = await chromium.launch({ executablePath: process.env.RECADO_CHROME || undefined });
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(4000);
  await page.goto(second.base);
  await page.getByRole("link", { name: "通过 OIDC 登录" }).click();
  await page.getByRole("heading", { name: "评论管理" }).waitFor();
  await page.goto(`${second.base}/sites/${id}/settings`, { waitUntil: "networkidle" });
  await page.screenshot({ path: ".local/screens/bad-key.png" });
  await page.getByText(/无法解密发件配置/).waitFor();
  await page.getByRole("button", { name: "保存设置" }).waitFor();
  await page.getByRole("button", { name: "关闭发件服务" }).click();
  await page.getByRole("button", { name: "关闭并清除配置" }).click();
  await page.getByText(/还没有配置 SMTP/).waitFor();
  await page.getByRole("link", { name: "外部集成" }).click();
  await page.getByText(/无法解密反垃圾配置/).waitFor();
  const blocked = await second.req(`/api/v1/sites/${id}/comments`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      content: "message",
      pageId: "book",
      author: { name: "测试", email: "example@example.org" },
    }),
  });
  assert.equal(blocked.status, 503);
  await page.getByRole("button", { name: "停用反垃圾服务" }).click();
  await page.getByRole("button", { name: "停用并清除密钥" }).click();
  await page.getByText(/Turnstile 未启用/).waitFor();
});

test("single executable serves deep links, not HTML for missing assets or API paths", async (t) => {
  const { req } = await fixture(t);
  const deep = await req("/sites/123/comments?status=pending");
  assert.equal(deep.status, 200);
  assert.match(deep.headers.get("content-type"), /text\/html/);
  const html = await deep.text();
  const asset = html.match(/(?:href|src)="(\/assets\/[^" ]+\.js)"/)?.[1];
  assert.ok(asset);
  const js = await req(asset);
  assert.match(js.headers.get("content-type"), /javascript/);
  assert.match(js.headers.get("cache-control"), /immutable/);
  for (const path of ["/assets/missing.js", "/api/v1/unknown", "/api/wrong"])
    assert.equal((await req(path)).status, 404);
});

test("keyboard login, create, moderate, search, edit, switch sites and configure rules", async (t) => {
  const { base, req } = await fixture(t, {
    RECADO_MASTER_KEY: randomBytes(32).toString("base64"),
    RECADO_OUTBOUND_ALLOW: "127.0.0.1:2465",
  });
  const recording = process.env.RECADO_RECORD === "1";
  const browser = await chromium.launch({
    executablePath: process.env.RECADO_CHROME || undefined,
    slowMo: recording ? 150 : 0,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1366, height: 900 }, locale: "zh-CN" });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const button = (name) => page.getByRole("button", { name, exact: true });
  const link = (name) => page.getByRole("link", { name, exact: true });
  const label = (name) => page.getByLabel(name, { exact: true });
  const heading = (name) => page.getByRole("heading", { name, exact: true });
  const fits = async () =>
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
  const shot = async (name) => {
    await mkdir(".local/screens", { recursive: true });
    await page.screenshot({ path: `.local/screens/${name}.png` });
  };
  page.setDefaultTimeout(6000);
  try {
    await page.goto(base);
    await link("通过 OIDC 登录").waitFor();
    await page.keyboard.press("Tab");
    assert.equal(
      await page.evaluate(() => document.activeElement.innerText.trim()),
      "通过 OIDC 登录",
    );
    await page.keyboard.press("Enter");
    await heading("创建第一个站点").waitFor();
    await label("站点名称").fill("纸上花园");
    await button("创建站点").click();
    await heading("评论管理").waitFor();
    const site = page.url().split("/")[4];
    for (const [i, content] of [
      "能分享一下文章里提到的种植间距吗？",
      "这篇观察笔记让我想起了阳台上的那两盆薄荷。",
      "接下来会写冬天怎么养护吗？",
    ].entries()) {
      const r = await req(`/api/v1/sites/${site}/comments`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          pageId: i === 1 ? "garden/mint" : "garden/rosemary",
          author: { name: ["林川", "阿鱼", "孟夏"][i], email: `test${i}@example.org` },
          content,
        }),
      });
      assert.equal(r.status, 202);
    }
    await link("待审核").click();
    await page.getByText("孟夏", { exact: true }).first().waitFor();
    await fits();
    await shot("comments");
    await button("通过").first().click();
    await page.getByText("接下来会写冬天怎么养护吗？").waitFor({ state: "hidden" });
    await link("已发布").click();
    await button("编辑").first().click();
    await page.getByRole("textbox", { name: "评论正文", exact: true }).fill("更新后的评论");
    await button("保存修改").click();
    await page.getByText("更新后的评论", { exact: true }).waitFor();
    await label("搜索评论").fill("更新");
    await button("搜索").click();
    await page.waitForURL(/q=/);
    await page.reload();
    await page.getByText("更新后的评论", { exact: true }).waitFor();
    await page.setViewportSize({ width: 390, height: 844 });
    await fits();
    await shot("narrow");
    await link("过滤规则").click();
    await label("匹配内容").fill("192.0.2.10");
    await button("添加规则").click();
    await page.getByText("192.0.2.10/32", { exact: true }).waitFor();
    await link("成员与邀请").click();
    await button("生成邀请链接").click();
    await label("邀请链接").waitFor();
    await link("站点设置").click();
    await label("允许的来源").fill("https://blog.example.org");
    await button("保存设置").click();
    await page.getByText("设置已保存", { exact: true }).waitFor();
    await page.getByText("配置发件服务", { exact: true }).click();
    await label("SMTP 主机").fill("127.0.0.1");
    await label("SMTP 端口").fill("2465");
    await label("发件邮箱").fill("blog@example.org");
    await label("SMTP 用户名").fill("sender");
    await label("SMTP 密码").fill("fixture-password");
    await button("保存发件服务").click();
    await page.getByText("发件服务已保存", { exact: true }).waitFor();
    assert.equal(await label("SMTP 密码").inputValue(), "");
    await page.getByText("投递失败记录", { exact: true }).waitFor();
    await fits();
    await button("删除站点").click();
    await page.getByRole("dialog").waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("complementary").getByRole("link", { name: "个人设置" }).click();
    await label("邮箱地址").fill("alice@example.org");
    await button("绑定邮箱").click();
    await page.getByText("alice@example.org", { exact: true }).waitFor();
    await link("外部集成").click();
    await label("Turnstile 密钥").fill("test-only");
    await button("保存反垃圾设置").click();
    await page.getByText("反垃圾设置已保存", { exact: true }).waitFor();
    assert.equal(await label("Turnstile 密钥").inputValue(), "");
    await label("接收地址").fill("https://127.0.0.1:2465/comments");
    await button("添加 Webhook").click();
    await label("签名密钥").waitFor();
    assert.ok((await label("签名密钥").inputValue()).length > 30);
    await page.reload();
    await page.getByText("https://127.0.0.1:2465/comments", { exact: true }).waitFor();
    assert.equal(await label("签名密钥").count(), 0);
    await page.getByText("修改订阅", { exact: true }).click();
    await page.locator(".hook").getByLabel("启用投递").uncheck();
    await button("保存订阅").click();
    await page.getByText(/已暂停 · 1 项事件/).waitFor();
    await page.getByText("修改订阅", { exact: true }).click();
    await fits();
    await page.locator("main").screenshot({ path: ".local/screens/integrations.png" });
    await link("数据迁移").click();
    const downloaded = page.waitForEvent("download");
    await button("导出 JSON").click();
    const download = await downloaded;
    const buffer = await readFile(await download.path());
    const exported = JSON.parse(buffer);
    assert.equal(exported.comments.length, 3);
    assert.ok(!buffer.toString().includes("test-only"));
    await link("新建站点").click();
    await label("站点名称").fill("资料库");
    await button("创建站点").click();
    await heading("评论管理").waitFor();
    await link("数据迁移").click();
    await label("交换文件").setInputFiles({
      name: "invalid.json",
      mimeType: "application/json",
      buffer: Buffer.from("{"),
    });
    await button("预览导入").click();
    await page
      .getByRole("alert")
      .getByText(/无法读取 JSON/)
      .or(page.getByText(/无法读取 JSON/))
      .first()
      .waitFor();
    assert.equal(await button("导入到本站").count(), 0);
    await label("交换文件").setInputFiles({
      name: "copy.json",
      mimeType: "application/json",
      buffer,
    });
    await button("预览导入").click();
    await page.getByText("预计新增 3 条", { exact: true }).waitFor();
    await label("跳过异常记录及其依赖项").check();
    assert.equal(await button("导入到本站").count(), 0);
    await label("跳过异常记录及其依赖项").uncheck();
    await button("预览导入").click();
    await page.getByText("预计新增 3 条", { exact: true }).waitFor();
    await page.locator("main").screenshot({ path: ".local/screens/exchange.png" });
    await fits();
    await button("导入到本站").click();
    await page.getByRole("dialog").getByRole("button", { name: "确认导入" }).click();
    await page.getByText("已新增 3 条", { exact: true }).waitFor();
    await button("预览导入").click();
    await page.getByText("预计新增 0 条", { exact: true }).waitFor();
    await page.getByText(/重复 3 条/).waitFor();
    await link("评论管理").click();
    await page.getByText("更新后的评论", { exact: true }).waitFor();
    await label("切换站点").selectOption(site);
    await page.waitForURL(`**/sites/${site}/comments`);
    await page.getByText("更新后的评论", { exact: true }).waitFor();
    await fits();
    if (recording) {
      // Record the real queue only, after login and without any credential fields.
      const context = await browser.newContext({
        storageState: await page.context().storageState(),
        viewport: { width: 1366, height: 900 },
        recordVideo: { dir: ".local/video", size: { width: 1366, height: 900 } },
      });
      const review = await context.newPage();
      const video = review.video();
      await review.goto(`${base}/sites/${site}/comments`);
      await review.getByText("更新后的评论", { exact: true }).waitFor();
      await review.getByRole("link", { name: "待审核", exact: true }).click();
      await review.getByRole("button", { name: "编辑", exact: true }).first().click();
      await review
        .getByRole("textbox", { name: "评论正文", exact: true })
        .pressSequentially("（复核）", { delay: 150 });
      await review.getByRole("button", { name: "取消", exact: true }).click();
      await review.getByRole("link", { name: "已发布", exact: true }).click();
      await review.getByText("更新后的评论", { exact: true }).waitFor();
      await review.getByRole("button", { name: "刷新", exact: true }).focus();
      await review.waitForLoadState("networkidle");
      await context.close();
      await video.saveAs(".local/screens/review.webm");
      await video.delete();
      const transfer = await browser.newContext({
        storageState: await page.context().storageState(),
        viewport: { width: 1060, height: 900 },
        recordVideo: { dir: ".local/video", size: { width: 1060, height: 900 } },
      });
      const audit = await transfer.newPage();
      const transferVideo = audit.video();
      await audit.goto(`${base}/sites/${site}/integrations`);
      await audit.getByText("修改订阅", { exact: true }).click();
      await audit.getByRole("button", { name: "保存订阅" }).focus();
      await audit.getByText("修改订阅", { exact: true }).click();
      await audit.getByRole("link", { name: "数据迁移", exact: true }).click();
      const preview = {
        ...exported,
        source: { name: "recado", instance: "demo-archive" },
        site: { name: "测试归档" },
      };
      await audit.getByLabel("交换文件", { exact: true }).setInputFiles({
        name: "sample.json",
        mimeType: "application/json",
        buffer: Buffer.from(JSON.stringify(preview)),
      });
      await audit.getByRole("button", { name: "预览导入" }).click();
      await audit.getByText("预计新增 3 条", { exact: true }).waitFor();
      await audit.getByText("按页面核对新增记录").click();
      await audit.getByRole("button", { name: "导入到本站" }).click();
      await audit.getByRole("dialog").getByRole("button", { name: "确认导入" }).focus();
      await audit.getByRole("dialog").getByRole("button", { name: "取消" }).focus();
      await audit.getByRole("button", { name: "取消", exact: true }).click();
      await audit.waitForLoadState("networkidle");
      await transfer.close();
      await transferVideo.saveAs(".local/screens/transfer.webm");
      await transferVideo.delete();
    }
    assert.deepEqual(errors, []);
  } catch (error) {
    await shot("browser-failure");
    console.error(errors, await page.locator("body").innerText());
    throw error;
  }
});
