// Run after 'mise run site'. Pass --live to check the deployed site, or
// --shots DIR to save screenshots of the local one.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { chromium, webkit } = require("playwright");

const origin = "https://takewise.nheer.io";
const root = path.join(__dirname, "../build/website");
const live = process.argv.includes("--live");
const shots = process.argv.includes("--shots") ? process.argv[process.argv.indexOf("--shots") + 1] : null;

const types = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".webp": "image/webp",
  ".svg": "image/svg+xml",
  ".mp4": "video/mp4",
  ".webm": "video/webm",
  ".mp3": "audio/mpeg",
  ".ogg": "audio/ogg",
  ".vtt": "text/vtt; charset=utf-8",
};

function serveLocal(route, policy) {
  const req = route.request();
  const name = new URL(req.url()).pathname;
  const file = path.join(root, name === "/" ? "index.html" : name);
  if (!fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    const missing = path.join(root, "404.html");
    return route.fulfill({
      status: 404,
      body: fs.readFileSync(missing),
      headers: {
        "content-type": types[".html"],
        "content-security-policy": policy,
      },
    });
  }
  const buf = fs.readFileSync(file);
  const contentType = types[path.extname(file)] || "application/octet-stream";
  const range = req.headers().range;
  if (range) {
    const match = /^bytes=(\d+)-(\d*)$/.exec(range);
    if (match) {
      const start = Number(match[1]);
      const end = match[2] ? Math.min(Number(match[2]), buf.length - 1) : buf.length - 1;
      return route.fulfill({
        status: 206,
        body: buf.subarray(start, end + 1),
        headers: {
          "content-type": contentType,
          "content-range": `bytes ${start}-${end}/${buf.length}`,
          "accept-ranges": "bytes",
          "content-security-policy": policy,
        },
      });
    }
  }
  return route.fulfill({
    status: 200,
    body: buf,
    headers: {
      "content-type": contentType,
      "accept-ranges": "bytes",
      "content-security-policy": policy,
    },
  });
}

async function open(browser, options = {}, address = "/") {
  const context = await browser.newContext({ reducedMotion: "reduce", ...options });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", (e) => page.errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && page.errors.push(m.text()));
  page.on("request", (r) => {
    const url = new URL(r.url());
    assert.equal(url.origin, origin, `Unexpected external request: ${r.url()}`);
    assert.ok(!url.pathname.startsWith("/_events/"), "Browser tests must never send live counts");
  });
  if (!live) {
    const policy = fs.readFileSync(path.join(root, "_headers"), "utf8").match(/Content-Security-Policy: (.*)/)[1];
    await page.route(origin + "/**", (route) => serveLocal(route, policy));
  }
  if (options.before) await page.addInitScript(options.before, options.argument);
  const response = await page.goto(origin + address);
  assert.equal(response.status(), 200);
  if (live) {
    assert.match(response.headers()["content-security-policy"] ?? "", /object-src 'none'/);
    assert.equal(response.headers()["x-frame-options"], undefined);
    assert.equal(response.headers()["x-content-type-options"], "nosniff");
    assert.equal(response.headers()["referrer-policy"], "no-referrer");
  }
  return page;
}

async function close(page) {
  assert.deepEqual(page.errors, []);
  await page.context().close();
}

const shot = async (page, name, options) =>
  shots && !name.startsWith("safari") && page.screenshot({ path: path.join(shots, name + ".png"), ...options });

async function playbackDesktop(browser) {
  const page = await open(browser, { viewport: { width: 1440, height: 900 } }, "/#demo");
  await shot(page, "desktop-1-initial");

  // Initial state: Take 1 selected, Take 2 suggested with hollow star.
  assert.equal(await page.innerText("#verdict-badge"), "retake");
  assert.match(await page.innerText("#verdict-reason"), /missing “home”/);
  assert.equal(await page.locator('.take-row[data-take="2"] .star').innerText(), "☆");

  // Start playback of Take 1 and verify time advances, captions show and count-in appears.
  await page.click("#play-btn");
  await page.waitForFunction(() => Number(document.getElementById("scrubber").value) > 0.25, { timeout: 6000 });
  assert.equal(await page.locator("#captions").isVisible(), true);
  assert.equal(await page.locator('[data-step="play"]').evaluate((e) => e.classList.contains("done")), true);

  // Scrub past 6.4s on Take 1 to inspect the missed word "home.".
  await page.locator("#scrubber").fill("6.6");
  await page.locator("#scrubber").dispatchEvent("input");
  assert.equal(await page.locator('[data-word="home"]').evaluate((e) => e.classList.contains("missing")), true);
  assert.equal(await page.locator("#missing-callout").isVisible(), true);
  assert.match(await page.innerText("#captions"), /missing “home”/);
  await shot(page, "desktop-2-missed-word");

  // Toggle captions off and back on.
  await page.click("#cc-btn");
  assert.equal(await page.locator("#captions").isVisible(), false);
  await page.click("#cc-btn");
  assert.equal(await page.locator("#captions").isVisible(), true);

  // Switch to Take 2 to compare.
  await page.click('.take-row[data-take="2"]');
  assert.equal(await page.innerText("#verdict-badge"), "keep");
  assert.equal(await page.locator('[data-step="compare"]').evaluate((e) => e.classList.contains("done")), true);
  await page.locator("#scrubber").fill("7.2");
  await page.locator("#scrubber").dispatchEvent("input");
  assert.equal(await page.locator('[data-word="home"]').evaluate((e) => e.classList.contains("matched")), true);
  assert.equal(await page.locator("#missing-callout").isHidden(), true);

  // Pick Take 2 as keeper.
  await page.click("#choose-btn");
  assert.equal(await page.locator('.take-row[data-take="2"] .star').innerText(), "★");
  assert.equal(await page.locator('[data-step="keep"]').evaluate((e) => e.classList.contains("done")), true);
  assert.match(await page.innerText("#export-capsule"), /Take 2 ★/);
  assert.match(await page.innerText("#lines-list li.active .line-badge"), /✓ 2/);
  await shot(page, "desktop-3-keeper");

  // Reset restores initial state.
  await page.click("#reset-btn");
  assert.equal(await page.innerText("#verdict-badge"), "retake");
  assert.equal(await page.locator('.take-row[data-take="2"] .star').innerText(), "☆");
  await close(page);
}

async function keyboardWorkflow(browser) {
  const page = await open(browser, { viewport: { width: 1280, height: 800 } }, "/#demo");
  await page.focus("#studio");
  const beforeScroll = await page.evaluate(() => scrollY);
  await page.keyboard.press("Space");
  await page.waitForFunction(() => Number(document.getElementById("scrubber").value) > 0.2, { timeout: 6000 });
  assert.equal(await page.evaluate(() => scrollY), beforeScroll, "Space inside studio does not scroll page");
  await page.keyboard.press("p"); // pause
  await page.keyboard.press("ArrowRight"); // switch to Take 2
  assert.equal(await page.innerText("#verdict-badge"), "keep");
  await page.keyboard.press("c"); // toggle captions
  assert.equal(await page.innerText("#cc-btn"), "CC off");
  await page.keyboard.press("c");
  assert.equal(await page.innerText("#cc-btn"), "CC on");
  await page.keyboard.press("m"); // mute
  assert.equal(await page.innerText("#mute-btn"), "Muted");
  await page.keyboard.press("Enter"); // pick keeper
  assert.equal(await page.locator('.take-row[data-take="2"] .star').innerText(), "★");
  await close(page);
}

async function mobileTouch(browser, name, options) {
  const page = await open(browser, { hasTouch: true, ...options }, "/#demo");
  await page.locator("#play-btn").tap();
  await page.waitForFunction(() => Number(document.getElementById("scrubber").value) > 0.2, { timeout: 6000 });
  await page.locator('.take-row[data-take="2"]').tap();
  assert.equal(await page.innerText("#verdict-badge"), "keep");
  await page.locator("#choose-btn").tap();
  assert.equal(await page.locator('.take-row[data-take="2"] .star').innerText(), "★");
  for (const button of await page.locator(".controls button:visible").all()) {
    assert.ok((await button.boundingBox()).height >= 40, "Touch controls are at least 40px tall");
  }
  await shot(page, name + "-1");
  await close(page);
}

async function layoutAndLinks(browser) {
  const page = await open(browser, { permissions: ["clipboard-read", "clipboard-write"] });
  for (const width of [320, 360, 390, 640, 768, 960, 1024, 1280, 1440, 1920]) {
    await page.setViewportSize({ width, height: 900 });
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth),
      width,
      `No horizontal overflow at ${width}px`,
    );
    assert.deepEqual(
      await page.evaluate(() =>
        [...document.querySelectorAll("h1, h2, h3, p, .studio, .controls, .steps, header, .poster")]
          .filter((e) => !e.matches(".sr") && e.scrollWidth > e.clientWidth + 1)
          .map((e) => e.className || e.textContent.slice(0, 40)),
      ),
      [],
      `Nothing is cut off at ${width}px`,
    );
  }

  // Copy buttons copy exact commands.
  for (const button of await page.locator("[data-copy]").all()) {
    await button.click();
    const command = (await button.locator("xpath=preceding-sibling::pre").textContent()).trim();
    assert.equal(await page.evaluate(() => navigator.clipboard.readText()), command);
  }

  // Required links & canonical URL.
  const links = await page.locator("a").evaluateAll((all) => all.map((a) => a.href));
  for (const expected of [
    "https://youtu.be/6kujiHjqDhg",
    "https://github.com/niklas-heer/takewise",
    "https://github.com/niklas-heer/takewise/releases/latest",
    "https://nheer.io/?v=1",
  ]) {
    assert.ok(links.includes(expected), `Missing required link: ${expected}`);
  }
  assert.ok(links.some((link) => /\/releases\/tag\/v\d+\.\d+\.\d+$/.test(link)));
  assert.equal(await page.locator("link[rel=canonical]").getAttribute("href"), origin + "/");

  // Confirm no iframes/external embeds and honest prerecorded label present.
  assert.equal(await page.locator("iframe").count(), 0);
  assert.match(await page.innerText("body"), /Prerecorded demo/);
  await shot(page, "desktop-full", { fullPage: true });
  await close(page);
}

async function accessibility(browser) {
  const axe = fs.readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
  for (const colorScheme of ["dark", "light"]) {
    for (const width of [390, 1440]) {
      const page = await open(browser, { colorScheme, viewport: { width, height: 900 } });
      await page.evaluate(axe);
      const check = async () =>
        (await page.evaluate(() => window.axe.run())).violations.flatMap((v) =>
          v.nodes.map((n) => `${colorScheme} ${width} ${v.id}: ${n.target} ${n.failureSummary}`),
        );
      assert.deepEqual(await check(), []);
      // Also check after missed word + keeper chosen states.
      await page.locator("#scrubber").fill("6.6");
      await page.locator("#scrubber").dispatchEvent("input");
      assert.deepEqual(await check(), []);
      await page.click('.take-row[data-take="2"]');
      await page.click("#choose-btn");
      assert.deepEqual(await check(), []);
      await close(page);
    }
  }
}

// Emulate a visible visit offline. Every fetch fails, verifying resilience and exact payloads.
async function privacyAndCounters(browser) {
  for (const mode of ["normal", "dnt", "gpc", "automated", "no-clipboard"]) {
    const page = await open(browser, {
      argument: mode,
      before: (mode) => {
        Object.defineProperties(navigator, {
          webdriver: { value: mode === "automated" },
          doNotTrack: { value: mode === "dnt" ? "1" : null },
          globalPrivacyControl: { value: mode === "gpc" },
        });
        if (mode === "no-clipboard") {
          navigator.clipboard.writeText = async () => {
            throw Error("blocked");
          };
        }
        window.events = [];
        window.fetch = async (path, init) => {
          window.events.push([path, init]);
          throw Error("offline");
        };
        document.addEventListener("click", (e) => {
          if (e.target.closest('a[href^="https:"]')) e.preventDefault();
        });
      },
    });
    const names = () => page.evaluate(() => window.events.map(([p]) => p));
    const canCount = mode === "normal" || mode === "no-clipboard";
    const sent = (list) => (canCount ? list.map((name) => "/_events/" + name) : []);

    // Initial visible page only counts view.
    assert.deepEqual(await names(), sent(["view"]));

    // Choosing Take 1 (retake) and re-clicking Take 1 do not count compare or keep.
    await page.click('.take-row[data-take="1"]');
    await page.click("#choose-btn");
    assert.deepEqual(await names(), sent(["view"]));

    // Repeat the full workflow twice to verify count-once-per-load.
    for (let n = 0; n < 2; n++) {
      await page.click("#play-btn");
      await page.click("#play-btn"); // pause
      await page.click('.take-row[data-take="2"]');
      await page.click("#choose-btn");
      await page.click("#reset-btn");
    }

    // Copy buttons and outbound links.
    for (const button of await page.locator("[data-copy]").all()) await button.click();
    if (mode === "no-clipboard") {
      assert.match(await page.evaluate(() => getSelection().toString()), /takewise/);
    }
    for (const kind of ["download", "github", "video"]) {
      for (const link of await page.locator(`a[data-count="${kind}"]`).all()) await link.click();
    }

    const expected = ["view", "play", "compare", "keep", "download", "github", "video"];
    assert.deepEqual(await names(), sent(expected));
    for (const [, init] of await page.evaluate(() => window.events)) {
      assert.deepEqual(init, {
        method: "POST",
        headers: { "X-Site-Event": "1" },
        credentials: "omit",
        referrerPolicy: "no-referrer",
        redirect: "error",
        keepalive: true,
      });
    }
    await close(page);
  }
}

(async () => {
  if (shots) fs.mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch();
  try {
    await playbackDesktop(browser);
    await keyboardWorkflow(browser);
    await mobileTouch(browser, "phone", { viewport: { width: 390, height: 844 }, isMobile: true });
    await layoutAndLinks(browser);
    await accessibility(browser);
    if (live) {
      const page = await open(browser);
      assert.equal((await page.request.get(origin + "/missing-check/")).status(), 404);
      await close(page);
    } else {
      await privacyAndCounters(browser);
    }
  } finally {
    await browser.close();
  }

  if (fs.existsSync(webkit.executablePath())) {
    const safari = await webkit.launch();
    try {
      await mobileTouch(safari, "safari", { viewport: { width: 390, height: 844 }, isMobile: true });
    } finally {
      await safari.close();
    }
  } else {
    console.log("Skipped WebKit: it is not installed.");
  }

  console.log("Playback, keyboard, touch, layout and accessibility passed", live ? origin : "locally");
  console.log(live ? "Live 404 passed. No counts sent." : "Privacy and counter checks passed.");
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
