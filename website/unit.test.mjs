import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import test from "node:test";
import {
  CLIP,
  TAKES,
  captionAt,
  chooseSelected,
  countInAt,
  createState,
  currentTake,
  formatFilmTime,
  levelAt,
  markTime,
  paceFill,
  selectTake,
  slotFraction,
  starFor,
  wordStates,
} from "./public/demo.js";
import worker from "./worker.mjs";

test("paceFill matches takewise-core character fill bounds", () => {
  const text = CLIP.text;
  assert.equal(paceFill(text, 25.0, 29.1, 24.9), 0);
  assert.equal(paceFill(text, 25.0, 29.1, 25.0), 0);
  assert.equal(paceFill(text, 25.0, 29.1, 29.1), [...text].length);
  assert.equal(paceFill(text, 25.0, 29.1, 31.0), [...text].length);
  const mid = paceFill(text, 25.0, 29.1, 27.05);
  assert.ok(mid > 20 && mid < [...text].length);
});

test("Take 1 flags missing home and Take 2 matches all words", () => {
  const [take1, take2] = TAKES;
  assert.equal(take1.verdict, "retake");
  assert.equal(take2.verdict, "keep");
  assert.equal(take2.proposed, true);

  // Before speech starts, all words are pending.
  assert.ok(wordStates(take1, 1.5).every((s) => s === "pending"));
  assert.equal(countInAt(0.5, true), 3);
  assert.equal(countInAt(1.5, true), 2);
  assert.equal(countInAt(2.5, true), 1);
  assert.equal(countInAt(3.1, true), null);
  assert.equal(countInAt(1.0, false), null);

  // At 6.4s Take 1 has missed "home." while Take 2 starts speaking it.
  const states1 = wordStates(take1, 6.4);
  assert.equal(states1.at(-1), "missing");
  assert.equal(levelAt(take1, 6.4), 0);

  const states2 = wordStates(take2, 6.6);
  assert.equal(states2.at(-1), "active");
  assert.ok(levelAt(take2, 6.2) > 40);
  assert.equal(wordStates(take2, 7.2).at(-1), "matched");

  assert.match(captionAt(take1, 6.7), /missing “home”/);
  assert.match(captionAt(take2, 6.7), /ready to bring the crew home\./);
  assert.equal(formatFilmTime(3.0), "0:25.0");
  assert.equal(slotFraction(5.05), 0.5);
});

test("state transitions track compare and keeper selection accurately", () => {
  const state = createState();
  assert.equal(currentTake(state).id, 1);
  assert.equal(starFor(state, TAKES[0]), "");
  assert.equal(starFor(state, TAKES[1]), "☆");

  // Re-selecting the same take is not a comparison.
  assert.deepEqual(selectTake(state, 1), { changed: false, event: null });
  assert.equal(state.compared, false);

  // Reaching missedAt marks discovery.
  markTime(state, 6.4);
  assert.equal(state.discoveredMissing, true);

  // Choosing Take 1 honors flag-don't-decide but does not count as keeper.
  const chosenRetake = chooseSelected(state);
  assert.equal(chosenRetake.isKeeper, false);
  assert.equal(chosenRetake.event, null);
  assert.equal(starFor(state, TAKES[0]), "★");

  // Switching to Take 2 counts compare and resets clip time.
  assert.deepEqual(selectTake(state, 2), { changed: true, event: "compare" });
  assert.equal(state.time, 0);
  assert.equal(state.compared, true);

  // Choosing Take 2 counts keep and fills its star.
  const chosenKeeper = chooseSelected(state);
  assert.equal(chosenKeeper.isKeeper, true);
  assert.equal(chosenKeeper.event, "keep");
  assert.equal(state.kept, true);
  assert.equal(starFor(state, TAKES[1]), "★");
});

test("only fixed, empty, same-origin POSTs reach the private counters", async () => {
  const origin = "https://takewise.nheer.io";
  const calls = [];
  const env = {
    COUNTERS: { record: async (action) => calls.push(action) > 0 },
    EVENT_LIMIT: { limit: async () => ({ success: true }) },
  };
  const send = async (action, headers = {}, options = {}) =>
    (
      await worker.fetch(
        new Request(origin + "/_events/" + action, {
          method: "POST",
          headers: { Origin: origin, "Sec-Fetch-Site": "same-origin", "X-Site-Event": "1", ...headers },
          ...options,
        }),
        env,
      )
    ).status;

  for (const headers of [
    { DNT: "1" },
    { "Sec-GPC": "1" },
    { Origin: "https://example.org" },
    { "Sec-Fetch-Site": "same-site" },
    { "User-Agent": "HeadlessChrome" },
    { "User-Agent": "Googlebot/2.1" },
    { "X-Site-Event": "0" },
  ]) {
    assert.equal(await send("view", headers), 204);
  }
  assert.equal(await send("play", {}, { body: "private text" }), 204);
  assert.equal(await send("view?take=1"), 404);
  for (const action of ["other", "play/1", "", "constructor", "install"]) {
    assert.equal(await send(action), 404);
  }
  assert.equal(await send("view", {}, { method: "GET" }), 405);
  assert.deepEqual(calls, []);

  const actions = ["view", "play", "compare", "keep", "download", "github", "video"];
  for (const action of actions) assert.equal(await send(action), 204);
  assert.deepEqual(calls, actions);

  env.EVENT_LIMIT.limit = async () => ({ success: false });
  assert.equal(await send("view"), 204);
  assert.deepEqual(calls, actions);

  env.EVENT_LIMIT.limit = async () => {
    throw Error("unavailable");
  };
  assert.equal(await send("view"), 503);
});

test("the production configuration needs a Worker name and keeps it out of Git", () => {
  const configure = (name) =>
    spawnSync(process.execPath, [new URL("config.mjs", import.meta.url).pathname], {
      env: { ...process.env, COUNTER_SERVICE: name },
    }).status;

  assert.notEqual(configure(""), 0);
  assert.notEqual(configure("https://example.org"), 0);
  assert.notEqual(configure("UPPERCASE"), 0);
  assert.equal(configure("example-counters"), 0);

  const file = new URL(".wrangler/production.json", import.meta.url);
  const config = JSON.parse(readFileSync(file, "utf8"));
  rmSync(file);

  assert.equal(config.name, "takewise");
  assert.deepEqual(config.services, [
    { binding: "COUNTERS", service: "example-counters", entrypoint: "TakewiseMetrics" },
  ]);
  assert.equal(config.main, "../worker.mjs");
  assert.equal(config.assets.directory, "../../build/website");
  assert.equal(config.assets.not_found_handling, "404-page");
  assert.deepEqual(config.assets.run_worker_first, ["/_events/*"]);
  assert.equal(config.ratelimits[0].namespace_id, "16122052");
  assert.equal(config.ratelimits[0].simple.limit, 120);
  assert.equal(config.ratelimits[0].simple.period, 60);
  assert.equal(config.workers_dev, false);
  assert.equal(config.preview_urls, false);
  assert.deepEqual(config.routes, [{ pattern: "takewise.nheer.io", custom_domain: true }]);
});
