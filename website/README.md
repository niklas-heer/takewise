# takewise.nheer.io

The Takewise website is a static page with a [prerecorded voiceover demo](https://takewise.nheer.io/#demo) that runs in the browser. Visitors play a short clip over synced script text, compare two sample takes, spot a missed word and pick the keeper. A Cloudflare Worker named `takewise` serves the page.

## Build and test

You need Node.js 22 or newer. `mise run site` builds the page in `build/website`. It reads the version from `crates/takewise/Cargo.toml` and copies the app icon and screenshots from `docs/images`, so Git holds one copy of each image.

The browser tests need Playwright and axe-core. Install them once, then run all site checks:

```sh
npm install --prefix website --no-save --package-lock=false playwright@1.63.0 axe-core@4.10.3
website/node_modules/.bin/playwright install chromium webkit
mise run test:site
```

- `unit.test.mjs` tests the demo model, word sync, Worker privacy rules and generated Wrangler configuration.
- `browser.test.cjs` serves the built files to Chromium under the live Content-Security-Policy header. It tests desktop playback, keyboard controls, mobile touch, ten responsive widths, accessibility with axe-core and the exact requests a visit would send. It also runs mobile touch playback in WebKit when installed. Pass `--shots DIR` to save screenshots.

To preview the built site locally, serve `build/website`, for example with `python3 -m http.server -d build/website`.

## The demo

`public/demo.js` holds the clip timing, prerecorded check results and waveform envelopes extracted from the existing `earth.takewise` sample takes. `public/app.js` wires them to the `<video>`, `<audio>`, captions and keyboard controls.

No microphone, upload or external embed is used. Both sample takes were spoken with macOS `say` and checked ahead of time by Takewise and local `whisper.cpp`.

## Daily totals

The page can report seven fixed actions, each at most once per page load:

| Action | Counted when |
| --- | --- |
| `view` | the page is visible |
| `play` | the sample clip starts playing |
| `compare` | the visitor switches between Take 1 and Take 2 |
| `keep` | the visitor chooses the keeper take |
| `download` | a release download link is clicked, or the Homebrew command is copied |
| `github` | another link to the repository is clicked |
| `video` | a YouTube walkthrough link is clicked |

Each request carries only the action name in its path and an empty body. Cookies, referrers, visitor IDs and demo state are never sent. The page sends nothing for automated browsers, local previews, Do Not Track or Global Privacy Control.

Only `/_events/*` runs the Worker. It verifies the request headers and enforces a limit of 120 requests per 60 seconds (namespace `16122052`). It then forwards the action name through a private service binding (`COUNTERS`) to the `TakewiseMetrics` entrypoint. Everything on the page works the same when counting fails.

## Deploy

1. Deploy the private counter Worker with its `TakewiseMetrics` entrypoint first. Its `record(action)` method accepts one of the seven action names and returns `true` when counted.
2. Confirm the GitHub release for the version in `crates/takewise/Cargo.toml` exists, because the page links to it.
3. Run `mise run test:site`.
4. Verify the Worker bundle locally with a dummy counter service name:

   ```sh
   COUNTER_SERVICE=dry-run-counters node website/config.mjs
   npx --yes wrangler@4.171.0 deploy --dry-run --config website/.wrangler/production.json
   ```

5. Sign in to Cloudflare with Wrangler, set `COUNTER_SERVICE` to the real private counter Worker name and run `mise run deploy-site`. This generates the ignored `website/.wrangler/production.json` file. Wrangler then publishes the `takewise` Worker to `takewise.nheer.io` with `workers_dev` and `preview_urls` disabled.
6. Run `node website/browser.test.cjs --live`. It verifies the live site and 404 page without sending counts.

To roll back a deployment, open the `takewise` Worker in Cloudflare, select the previous working version under **Deployments** and roll back.

## Assets

- `public/media/capsule.webm`, `capsule.mp4` and `capsule-poster.jpg` are trimmed from NASA's public-domain video "Earth Views from the International Space Station" (22.0 s to 30.2 s of the 60 s demo cut).
- `public/media/take-1.*` and `take-2.*` are encoded from the prerecorded `earth.takewise` capsule takes (`takes/capsule/003.wav` and `004.wav`) with matching WebVTT captions (`take-1.vtt`, `take-2.vtt`).
- App icons, screenshots and the YouTube poster are copied from `docs/images` during `mise run site`.
