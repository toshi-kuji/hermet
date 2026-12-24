// Accessibility regression checks for the home page demo controls and timeline in Chromium against hermet dev.
// Covers both prefers-reduced-motion: reduce and normal motion on /:
//  - under reduced motion, all three demo play buttons start idle with distinct "Play <demo>" labels
//  - the Server Islands response timeline exposes role="group" and its accessible name
//  - the Server Islands demo mounts an empty polite status region ([data-status])
//  - clicking a play button transitions aria-label through Pause, Resume, Pause, and "Play <demo> again" and announces loading/completion
//  - clicking visitor buttons announces loading/completion, refreshes on repeat clicks, and cancels stale timers on rapid switches
//  - omitting data-label on [data-play] falls back to "demo" rather than "undefined"
//  - under normal motion, scrolling a demo into view auto-plays silently and transitions through Pause, Resume, and Play again
//  - island arrival bars show expected visible fill ratios at rest, keep the 8px dot when waiting, and settle after playback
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
  page.evaluate(() =>
    Array.from(document.querySelectorAll("x-island-demo .hm-arrival")).map((row) => {
      const track = row.querySelector(".hm-arrival__track");
      const bar = row.querySelector(".hm-arrival__bar");
      const trackRect = track.getBoundingClientRect();
      const barRect = bar.getBoundingClientRect();
      const visibleLeft = Math.max(barRect.left, trackRect.left);
      const visibleRight = Math.min(barRect.right, trackRect.right);
      const visibleWidth = Math.max(0, visibleRight - visibleLeft);
      return {
        row: row.dataset.row ?? "shared",
        time: row.querySelector(".hm-arrival__time").textContent.trim(),
        visibleWidth: Number(visibleWidth.toFixed(1)),
        visibleRatio: Number((visibleWidth / trackRect.width).toFixed(3)),
      };
    }),
  );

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
        await page.evaluate(() => customElements.whenDefined("x-headline"));

        const reducedHero = await page.evaluate(() => {
          const box = document.querySelector(".hm-island-illustration");
          const svg = box?.querySelector(":scope > svg");
          const btn = box?.querySelector("[data-illustration-toggle]");
          return {
            boxAriaHidden: box?.getAttribute("aria-hidden") ?? null,
            svgAriaHidden: svg?.getAttribute("aria-hidden") ?? null,
            btnDisplay: btn ? getComputedStyle(btn).display : null,
            btnHasAriaPressed: btn ? btn.hasAttribute("aria-pressed") : null,
            btnAriaLabel: btn?.getAttribute("aria-label") ?? null,
          };
        });
        const reducedHeroAccessibleCount = await page.getByRole("button", { name: /hero illustration/i }).count();
        check(
          "reduced-motion /: hero illustration toggle stays hidden (not exposed as a button), omits aria-pressed, and aria-hidden is on the SVG",
          reducedHero.boxAriaHidden === null &&
            reducedHero.svgAriaHidden === "true" &&
            reducedHero.btnDisplay === "none" &&
            reducedHero.btnHasAriaPressed === false &&
            reducedHero.btnAriaLabel === "Pause hero illustration" &&
            reducedHeroAccessibleCount === 0,
          { ...reducedHero, reducedHeroAccessibleCount },
        );
        await page.locator("#cache x-stage").scrollIntoViewIfNeeded();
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

        // Static SSR / reduced-motion bar state: 8px Shared HTML dot, ~40% header, ~90% cart
        const staticBars = await readBars(page);
        check(
          "reduced-motion /: static bars show 8px Shared HTML dot and 40%/90% island fills",
          staticBars.length === 3 &&
            staticBars[0].row === "shared" &&
            staticBars[0].visibleWidth >= 7.5 &&
            staticBars[0].visibleWidth <= 8.5 &&
            staticBars[1].row === "header" &&
            Math.abs(staticBars[1].visibleRatio - 0.4) < 0.02 &&
            staticBars[2].row === "cart" &&
            Math.abs(staticBars[2].visibleRatio - 0.9) < 0.02,
          staticBars,
        );

        // Verify the Server Islands demo mounts an empty polite status live region
        const statusAttr = await page.evaluate(() => {
          const el = document.querySelector("x-island-demo [data-status]");
          return el
            ? {
                role: el.getAttribute("role"),
                ariaLive: el.getAttribute("aria-live"),
                ariaAtomic: el.getAttribute("aria-atomic"),
                hasSr: el.classList.contains("sr"),
                text: el.textContent,
              }
            : null;
        });
        check(
          "reduced-motion /: island demo mounts empty polite status region with .sr",
          statusAttr !== null &&
            statusAttr.role === "status" &&
            statusAttr.ariaLive === "polite" &&
            statusAttr.ariaAtomic === "true" &&
            statusAttr.hasSr &&
            statusAttr.text === "",
          statusAttr,
        );

        // Click the Server Islands demo play button: Play -> Pause -> Resume -> Pause -> Play again
        const islandPlay = page.locator("x-island-demo [data-play]");
        const readStatus = () => page.evaluate(() => document.querySelector("x-island-demo [data-status]").textContent);

        await islandPlay.click();
        const playing = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        const manualLoading = await readStatus();
        check(
          "reduced-motion /: clicking play sets Pause label",
          playing.state === "playing" && playing.ariaLabel === "Pause Server Islands demo",
          playing,
        );
        check(
          "reduced-motion /: manual play announces Member loading status",
          manualLoading === "Loading Server Islands for Member.",
          manualLoading,
        );

        const playingBars = await readBars(page);
        check(
          "reduced-motion /: starting playback resets island bars while keeping at least the 8px dot visible",
          playingBars.length === 3 &&
            playingBars[1].visibleWidth >= 7.5 &&
            playingBars[1].visibleRatio < 0.35 &&
            playingBars[2].visibleWidth >= 7.5 &&
            playingBars[2].visibleRatio < 0.85,
          playingBars,
        );

        await islandPlay.click();
        const paused = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        const pausedStatus = await readStatus();
        check(
          "reduced-motion /: clicking while playing sets Resume label",
          paused.state === "paused" && paused.ariaLabel === "Resume Server Islands demo",
          paused,
        );
        check(
          "reduced-motion /: pausing mid-run does not announce completion early",
          pausedStatus === "Loading Server Islands for Member.",
          pausedStatus,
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
        const manualDone = await readStatus();
        check(
          "reduced-motion /: after playback finishes, label becomes 'Play Server Islands demo again'",
          finished.state === "idle" && finished.ariaLabel === "Play Server Islands demo again",
          finished,
        );
        check(
          "reduced-motion /: manual play announces Member completion summary",
          manualDone === "Member loaded: Hi, mika, mika's cart (2 items).",
          manualDone,
        );

        const finishedBars = await readBars(page);
        check(
          "reduced-motion /: after playback island bars settle near 40% and 90%",
          finishedBars.length === 3 &&
            finishedBars[0].visibleWidth >= 7.5 &&
            finishedBars[0].visibleWidth <= 8.5 &&
            finishedBars[1].visibleRatio >= 0.38 &&
            finishedBars[1].visibleRatio <= 0.55 &&
            finishedBars[2].visibleRatio >= 0.88 &&
            finishedBars[2].visibleRatio <= 1.0 &&
            finishedBars[1].visibleWidth < finishedBars[2].visibleWidth,
          finishedBars,
        );

        // Clicking a visitor button calls stage.start() and updates label to Pause -> Play again
        await page.locator('x-island-demo [data-as="vip"]').click();
        const visitorPlaying = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        check(
          "reduced-motion /: clicking visitor button starts playback with Pause label",
          visitorPlaying.state === "playing" && visitorPlaying.ariaLabel === "Pause Server Islands demo",
          visitorPlaying,
        );
        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-status]").textContent === "Loading Server Islands for VIP.",
          { timeout: 2000 },
        );
        check("reduced-motion /: clicking VIP announces VIP loading status", true);

        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const visitorFinished = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        const vipDone = await readStatus();
        check(
          "reduced-motion /: visitor playback finishes with 'Play Server Islands demo again'",
          visitorFinished.state === "idle" && visitorFinished.ariaLabel === "Play Server Islands demo again",
          visitorFinished,
        );
        const visitorBars = await readBars(page);
        check(
          "reduced-motion /: visitor playback settles island bars near 40% and 90%",
          visitorBars.length === 3 &&
            visitorBars[1].visibleRatio >= 0.38 &&
            visitorBars[1].visibleRatio <= 0.55 &&
            visitorBars[2].visibleRatio >= 0.88 &&
            visitorBars[2].visibleRatio <= 1.0 &&
            visitorBars[1].visibleWidth < visitorBars[2].visibleWidth,
          visitorBars,
        );

        check(
          "reduced-motion /: VIP playback announces VIP completion summary",
          vipDone === "VIP loaded: Hi, ren, ren's cart (5 items).",
          vipDone,
        );

        // Rapid persona switch: Guest -> VIP cancels stale Guest loading timer and never announces Guest completion
        await page.evaluate(() => {
          window.__statusLog = [];
          const el = document.querySelector("x-island-demo [data-status]");
          window.__statusObserver = new MutationObserver(() => {
            if (el.textContent) window.__statusLog.push(el.textContent);
          });
          window.__statusObserver.observe(el, { childList: true, characterData: true, subtree: true });
        });
        await page.locator('x-island-demo [data-as="guest"]').click();
        await page.locator('x-island-demo [data-as="vip"]').click();
        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const rapidLog = await page.evaluate(() => {
          window.__statusObserver.disconnect();
          return window.__statusLog;
        });
        check(
          "reduced-motion /: rapid Guest -> VIP switch cancels stale Guest timers and only announces VIP",
          rapidLog.length === 2 &&
            rapidLog[0] === "Loading Server Islands for VIP." &&
            rapidLog[1] === "VIP loaded: Hi, ren, ren's cart (5 items).",
          rapidLog,
        );

        // Clicking Guest to completion verifies Guest copy (Log in, 0 items)
        await page.locator('x-island-demo [data-as="guest"]').click();
        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const guestDone = await readStatus();
        check(
          "reduced-motion /: Guest playback announces Guest completion summary",
          guestDone === "Guest loaded: Log in, Guest cart (0 items).",
          guestDone,
        );

        // Fallback when data-label is omitted on [data-play]
        await page.locator("#rust x-stage").scrollIntoViewIfNeeded();
        await page.evaluate(() => customElements.whenDefined("x-terminal"));
        await page.waitForFunction(() => document.querySelector("#rust x-terminal")?.dataset.ready === "1");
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
        await page.evaluate(() => customElements.whenDefined("x-headline"));

        // Hero illustration pause/play button: visible, 36x36, keyboard-focusable, normal button with changing Pause/Play label (no aria-pressed)
        const heroToggle = page.locator("[data-illustration-toggle]");
        const readHeroToggle = async () => {
          const dom = await page.evaluate(() => {
            const box = document.querySelector(".hm-island-illustration");
            const btn = box?.querySelector("[data-illustration-toggle]");
            const islands = Array.from(box?.querySelectorAll(".hm-island-illustration__island") ?? []);
            const rect = btn?.getBoundingClientRect();
            return {
              hidden: btn ? btn.hidden : null,
              display: btn ? getComputedStyle(btn).display : null,
              width: rect ? Math.round(rect.width) : null,
              height: rect ? Math.round(rect.height) : null,
              state: btn?.dataset.state ?? null,
              hasAriaPressed: btn ? btn.hasAttribute("aria-pressed") : null,
              ariaLabel: btn?.getAttribute("aria-label") ?? null,
              pausedAttr: box ? box.hasAttribute("data-paused") : null,
              playStates: islands.map((el) => getComputedStyle(el).animationPlayState),
              focused: Boolean(btn && document.activeElement === btn),
            };
          });
          const ariaSnapshot = (await heroToggle.ariaSnapshot()).trim();
          return { ...dom, ariaSnapshot };
        };

        const heroBefore = await readHeroToggle();
        check(
          "normal-motion /: hero toggle is visible (36x36), exposes normal Pause button without aria-pressed, and illustration starts running",
          heroBefore.hidden === false &&
            heroBefore.display !== "none" &&
            heroBefore.width === 36 &&
            heroBefore.height === 36 &&
            heroBefore.state === "playing" &&
            heroBefore.hasAriaPressed === false &&
            heroBefore.ariaLabel === "Pause hero illustration" &&
            heroBefore.ariaSnapshot === '- button "Pause hero illustration"' &&
            heroBefore.pausedAttr === false &&
            heroBefore.playStates.length === 3 &&
            heroBefore.playStates.every((s) => s === "running"),
          heroBefore,
        );

        await heroToggle.focus();
        const heroFocused = await readHeroToggle();
        check("normal-motion /: hero toggle is keyboard-focusable", heroFocused.focused === true, { focused: heroFocused.focused });

        await page.keyboard.press("Space");
        const heroPaused = await readHeroToggle();
        check(
          "normal-motion /: pressing Space pauses hero illustration and exposes normal Play button without aria-pressed",
          heroPaused.state === "paused" &&
            heroPaused.hasAriaPressed === false &&
            heroPaused.ariaLabel === "Play hero illustration" &&
            heroPaused.ariaSnapshot === '- button "Play hero illustration"' &&
            heroPaused.pausedAttr === true &&
            heroPaused.playStates.length === 3 &&
            heroPaused.playStates.every((s) => s === "paused"),
          heroPaused,
        );

        await page.keyboard.press("Enter");
        const heroResumed = await readHeroToggle();
        check(
          "normal-motion /: pressing Enter resumes hero illustration and restores normal Pause button without aria-pressed",
          heroResumed.state === "playing" &&
            heroResumed.hasAriaPressed === false &&
            heroResumed.ariaLabel === "Pause hero illustration" &&
            heroResumed.ariaSnapshot === '- button "Pause hero illustration"' &&
            heroResumed.pausedAttr === false &&
            heroResumed.playStates.length === 3 &&
            heroResumed.playStates.every((s) => s === "running"),
          heroResumed,
        );
        const islandStage = page.locator("#cache x-stage");
        await islandStage.scrollIntoViewIfNeeded();
        await page.evaluate(() => customElements.whenDefined("x-stage"));
        await page.evaluate(() => customElements.whenDefined("x-island-demo"));
        await page.waitForFunction(
          () => document.querySelector("#cache x-stage [data-play]").dataset.state === "playing",
          { timeout: 5000 },
        );
        const islandPlay = page.locator("#cache x-stage [data-play]");
        const readStatus = () => page.evaluate(() => document.querySelector("x-island-demo [data-status]").textContent);
        const autoPlaying = await islandPlay.evaluate((b) => ({ state: b.dataset.state, ariaLabel: b.getAttribute("aria-label") }));
        const autoPlayingStatus = await readStatus();
        check(
          "normal-motion /: scrolling demo into view auto-plays with Pause label",
          autoPlaying.state === "playing" && autoPlaying.ariaLabel === "Pause Server Islands demo",
          autoPlaying,
        );
        check(
          "normal-motion /: scroll auto-play keeps status region silent while playing",
          autoPlayingStatus === "",
          autoPlayingStatus,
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
        const autoFinishedStatus = await readStatus();
        check(
          "normal-motion /: completing auto-played demo sets 'Play Server Islands demo again'",
          finished.state === "idle" && finished.ariaLabel === "Play Server Islands demo again",
          finished,
        );
        check(
          "normal-motion /: scroll auto-play keeps status region silent after completion",
          autoFinishedStatus === "",
          autoFinishedStatus,
        );

        // Manual replay after auto-play announces loading and completion
        await islandPlay.click();
        const replayLoading = await readStatus();
        check(
          "normal-motion /: manual replay after auto-play announces loading status",
          replayLoading === "Loading Server Islands for Member.",
          replayLoading,
        );
        await page.waitForFunction(
          () => document.querySelector("#cache x-stage [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const replayDone = await readStatus();
        check(
          "normal-motion /: manual replay after auto-play announces completion summary",
          replayDone === "Member loaded: Hi, mika, mika's cart (2 items).",
          replayDone,
        );

        check("normal-motion /: raised no error", errors.length === 0, errors);
      } finally {
        await context.close();
      }
    }

    // 3. Normal motion: manual start before half visible, then scrolling into view clears the status region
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
        check("normal-motion hand-start /: answers 200", res !== null && res.status() === 200, res && res.status());
        // Enter the lazy loader's 200px margin without triggering the stage's autoplay observer.
        await page.locator("#cache x-stage").evaluate(stage => {
          window.scrollBy({ top: stage.getBoundingClientRect().top - innerHeight - 80, behavior: "instant" });
        });
        await page.waitForFunction(() => {
          const stage = document.querySelector("#cache x-stage");
          return stage.dataset.ready && stage.querySelector("x-island-demo").dataset.ready;
        }, null, { timeout: 5000 });

        const readStatus = () => page.evaluate(() => document.querySelector("x-island-demo [data-status]").textContent);
        const beforeStart = await page.evaluate(() => document.querySelector("#cache x-stage [data-play]").dataset.state);
        check("normal-motion hand-start /: demo starts idle before scrolling into view", beforeStart === "idle", beforeStart);

        // Start manually without scrolling into view
        await page.evaluate(() => document.querySelector("#cache x-stage [data-play]").click());
        const handLoading = await readStatus();
        check(
          "normal-motion hand-start /: manual start before half visible announces loading status",
          handLoading === "Loading Server Islands for Member.",
          handLoading,
        );

        // Scroll into view so IntersectionObserver restarts the demo automatically
        await page.locator("#cache x-stage").scrollIntoViewIfNeeded();
        await page.waitForFunction(
          () => document.querySelector("x-island-demo [data-status]").textContent === "",
          { timeout: 5000 },
        );
        check("normal-motion hand-start /: scroll auto-restart clears prior loading status", true);

        await page.waitForFunction(
          () => document.querySelector("#cache x-stage [data-play]").dataset.state === "idle",
          { timeout: 10000 },
        );
        const afterAutoRestart = await readStatus();
        check(
          "normal-motion hand-start /: status region remains empty after auto-restarted run finishes",
          afterAutoRestart === "",
          afterAutoRestart,
        );

        check("normal-motion hand-start /: raised no error", errors.length === 0, errors);
      } finally {
        await context.close();
      }
    }

    // 4. No-JS: hero illustration pause toggle stays hidden so visitors do not see an inert button
    {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        javaScriptEnabled: false,
      });
      const page = await context.newPage();
      try {
        const res = await page.goto(`${base}/`, { waitUntil: "load" });
        check("no-js /: answers 200", res !== null && res.status() === 200, res && res.status());
        const noJsHero = await page.evaluate(() => {
          const btn = document.querySelector("[data-illustration-toggle]");
          return {
            exists: Boolean(btn),
            hidden: btn ? btn.hasAttribute("hidden") : null,
            display: btn ? getComputedStyle(btn).display : null,
          };
        });
        check(
          "no-js /: hero illustration toggle stays hidden without JavaScript",
          noJsHero.exists && noJsHero.hidden === true && noJsHero.display === "none",
          noJsHero,
        );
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
