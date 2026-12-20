// Accessibility regression checks for the home page demo controls and timeline in Chromium against hermet dev.
// Covers both prefers-reduced-motion: reduce and normal motion on /:
//  - under reduced motion, all three demo play buttons start idle with distinct "Play <demo>" labels
//  - the Server Islands response timeline exposes role="group" and its accessible name
//  - clicking a play button transitions aria-label through Pause, Resume, Pause, and "Play <demo> again"
//  - clicking a visitor button in the Server Islands demo starts playback and ends with "Play <demo> again"
//  - omitting data-label on [data-play] falls back to "demo" rather than "undefined"
//  - under normal motion, scrolling a demo into view auto-plays and transitions through Pause, Resume, and Play again
//  - island arrival bars animate via transform: scaleX(...) without inline style.width and avoid per-frame layouts
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/demo-controls.cjs http://127.0.0.1:8787
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/demo-controls.cjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const EXPECTED_DEMOS = [
  "Server Islands demo",
  "CLI workflow demo",
  "Compiler check demo",
];

const readButtons = (page) =>
  page.evaluate(() =>
    Array.from(document.querySelectorAll("x-stage [data-play]")).map((btn) => ({
      state: btn.dataset.state,
      label: btn.dataset.label ?? null,
      ariaLabel: btn.getAttribute("aria-label"),
    })),
  );

const readBars = (page) =>
  page.evaluate(() => {
    const shared = document.querySelector('x-island-demo .hm-arrival__bar[data-at="0"]');
    const sharedStyle = shared ? getComputedStyle(shared) : null;
    return {
      shared: shared
        ? {
            inlineWidth: shared.style.width,
            computedTransform: sharedStyle.transform,
            computedWidth: sharedStyle.width,
          }
        : null,
      islands: Array.from(document.querySelectorAll("x-island-demo [data-bar]")).map((bar) => ({
        row: bar.closest("[data-row]")?.dataset.row ?? null,
        inlineWidth: bar.style.width,
        inlineTransform: bar.style.transform,
        computedTransform: getComputedStyle(bar).transform,
      })),
    };
  });

const pickMetrics = (list) => Object.fromEntries(list.map((m) => [m.name, m.value]));
const SCALE_X_RE = /^scaleX\((0(\.\d+)?|1)\)$/;

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    // 1. Reduced motion: demos stay idle until requested
    {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        reducedMotion: "reduce",
      });
      const page = await context.newPage();
      const errors = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));

      try {
        const res = await page.goto(`${base}/`, { waitUntil: "networkidle" });
        check("reduced-motion /: answers 200", res !== null && res.status() === 200, res && res.status());
        await page.evaluate(() => customElements.whenDefined("x-stage"));
        await page.evaluate(() => customElements.whenDefined("x-island-demo"));

        const initial = await readButtons(page);
        check(
          "reduced-motion /: all three play buttons start idle with distinct 'Play <demo>' labels",
          initial.length === EXPECTED_DEMOS.length &&
            initial.every((b, i) =>
              b.state === "idle" &&
              b.label === EXPECTED_DEMOS[i] &&
              b.ariaLabel === `Play ${EXPECTED_DEMOS[i]}`,
            ),
          initial,
        );

        const timelineAttr = await page.evaluate(() => {
          const el = document.querySelector('x-island-demo [aria-label="When each part of the response arrived"]');
          return el ? { role: el.getAttribute("role"), ariaLabel: el.getAttribute("aria-label") } : null;
        });
        check(
          "reduced-motion /: island demo timeline has role='group' and aria-label",
          timelineAttr !== null &&
            timelineAttr.role === "group" &&
            timelineAttr.ariaLabel === "When each part of the response arrived",
          timelineAttr,
        );

        // Verify Chromium's accessibility tree exposes the group role and name on the timeline
        const cdp = await context.newCDPSession(page);
        const { nodes } = await cdp.send("Accessibility.getFullAXTree");
        const timelineAx = nodes.find(
          (n) => n.name && n.name.value === "When each part of the response arrived",
        );
        check(
          "reduced-motion /: AX tree exposes timeline with role 'group' and its accessible name",
          Boolean(timelineAx && timelineAx.role && timelineAx.role.value === "group"),
          timelineAx ? { role: timelineAx.role && timelineAx.role.value, name: timelineAx.name && timelineAx.name.value } : null,
        );

        // Static SSR / reduced-motion bar state uses scaleX without inline style.width
        const staticBars = await readBars(page);
        check(
          "reduced-motion /: static island bars use scaleX(0.4)/(0.9) and Shared HTML bar stays 8px",
          staticBars.shared !== null &&
            staticBars.shared.inlineWidth === "" &&
            staticBars.shared.computedTransform === "none" &&
            staticBars.shared.computedWidth === "8px" &&
            staticBars.islands.length === 2 &&
            staticBars.islands.every((b) => b.inlineWidth === "") &&
            staticBars.islands[0].computedTransform === "matrix(0.4, 0, 0, 1, 0, 0)" &&
            staticBars.islands[1].computedTransform === "matrix(0.9, 0, 0, 1, 0, 0)",
          staticBars,
        );

        // Click the Server Islands demo play button: Play -> Pause -> Resume -> Pause -> Play again
        const islandPlay = page.locator("x-island-demo [data-play]");
        await islandPlay.click();
        const playing = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: clicking play sets Pause label",
          playing.state === "playing" && playing.ariaLabel === "Pause Server Islands demo",
          playing,
        );

        const playingBars = await readBars(page);
        check(
          "reduced-motion /: during playback island bars use scaleX transform without inline style.width",
          playingBars.islands.length === 2 &&
            playingBars.islands.every((b) => b.inlineWidth === "" && SCALE_X_RE.test(b.inlineTransform)),
          playingBars.islands,
        );

        await islandPlay.click();
        const paused = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: clicking while playing sets Resume label",
          paused.state === "paused" && paused.ariaLabel === "Resume Server Islands demo",
          paused,
        );

        await islandPlay.click();
        const resumed = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: clicking while paused returns to Pause label",
          resumed.state === "playing" && resumed.ariaLabel === "Pause Server Islands demo",
          resumed,
        );

        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const finished = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: after playback finishes, label becomes 'Play Server Islands demo again'",
          finished.state === "idle" && finished.ariaLabel === "Play Server Islands demo again",
          finished,
        );

        const finishedBars = await readBars(page);
        check(
          "reduced-motion /: after playback island bars keep scaleX transform without inline style.width",
          finishedBars.islands.length === 2 &&
            finishedBars.islands.every((b) => b.inlineWidth === "" && SCALE_X_RE.test(b.inlineTransform)),
          finishedBars.islands,
        );

        // Clicking a visitor button calls stage.start() and updates label to Pause -> Play again
        // Measure CDP LayoutCount, RecalcStyleCount, and ScriptDuration across a full 2.3s playback
        await cdp.send("Performance.enable");
        const perfBefore = pickMetrics((await cdp.send("Performance.getMetrics")).metrics);
        await page.locator('x-island-demo [data-as="vip"]').click();
        const visitorPlaying = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: clicking visitor button starts playback with Pause label",
          visitorPlaying.state === "playing" && visitorPlaying.ariaLabel === "Pause Server Islands demo",
          visitorPlaying,
        );
        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const perfAfter = pickMetrics((await cdp.send("Performance.getMetrics")).metrics);
        const perfDelta = {
          layoutCount: perfAfter.LayoutCount - perfBefore.LayoutCount,
          layoutDurationMs: Number(((perfAfter.LayoutDuration - perfBefore.LayoutDuration) * 1000).toFixed(2)),
          recalcStyleCount: perfAfter.RecalcStyleCount - perfBefore.RecalcStyleCount,
          recalcStyleDurationMs: Number(((perfAfter.RecalcStyleDuration - perfBefore.RecalcStyleDuration) * 1000).toFixed(2)),
          scriptDurationMs: Number(((perfAfter.ScriptDuration - perfBefore.ScriptDuration) * 1000).toFixed(2)),
        };
        check(
          "reduced-motion /: full island demo playback avoids per-frame layouts (LayoutCount <= 15)",
          perfDelta.layoutCount <= 15,
          perfDelta,
        );
        const visitorFinished = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: visitor playback finishes with 'Play Server Islands demo again'",
          visitorFinished.state === "idle" && visitorFinished.ariaLabel === "Play Server Islands demo again",
          visitorFinished,
        );
        const visitorBars = await readBars(page);
        check(
          "reduced-motion /: visitor playback restarts and completes bars with scaleX without inline style.width",
          visitorBars.islands.length === 2 &&
            visitorBars.islands.every((b) => b.inlineWidth === "" && SCALE_X_RE.test(b.inlineTransform)),
          visitorBars.islands,
        );

        // Fallback when data-label is omitted on [data-play]
        const terminalPlay = page.locator("#rust x-stage [data-play]");
        await terminalPlay.evaluate((b) => b.removeAttribute("data-label"));
        await terminalPlay.click();
        const fallbackPlaying = await terminalPlay.evaluate((b) => b.getAttribute("aria-label"));
        await terminalPlay.click();
        const fallbackPaused = await terminalPlay.evaluate((b) => b.getAttribute("aria-label"));
        check(
          "reduced-motion /: missing data-label falls back to 'demo' without 'undefined'",
          fallbackPlaying === "Pause demo" && fallbackPaused === "Resume demo",
          { fallbackPlaying, fallbackPaused },
        );

        check("reduced-motion /: raised no error", errors.length === 0, errors);
      } finally {
        await context.close();
      }
    }

    // 2. Normal motion: IntersectionObserver auto-plays when scrolled into view
    {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        reducedMotion: "no-preference",
      });
      const page = await context.newPage();
      const errors = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));

      try {
        const res = await page.goto(`${base}/`, { waitUntil: "networkidle" });
        check("normal-motion /: answers 200", res !== null && res.status() === 200, res && res.status());
        await page.evaluate(() => customElements.whenDefined("x-stage"));
        await page.evaluate(() => customElements.whenDefined("x-island-demo"));

        const islandStage = page.locator("#cache x-stage");
        await islandStage.scrollIntoViewIfNeeded();
        await page.waitForFunction(
          () => document.querySelector("#cache x-stage [data-play]").dataset.state === "playing",
          { timeout: 5000 },
        );
        const islandPlay = page.locator("#cache x-stage [data-play]");
        const autoPlaying = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "normal-motion /: scrolling demo into view auto-plays with Pause label",
          autoPlaying.state === "playing" && autoPlaying.ariaLabel === "Pause Server Islands demo",
          autoPlaying,
        );

        await islandPlay.click();
        const paused = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "normal-motion /: pausing auto-played demo sets Resume label",
          paused.state === "paused" && paused.ariaLabel === "Resume Server Islands demo",
          paused,
        );

        await islandPlay.click();
        await page.waitForFunction(
          () => document.querySelector("#cache x-stage [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const finished = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "normal-motion /: completing auto-played demo sets 'Play Server Islands demo again'",
          finished.state === "idle" && finished.ariaLabel === "Play Server Islands demo again",
          finished,
        );

        check("normal-motion /: raised no error", errors.length === 0, errors);
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
