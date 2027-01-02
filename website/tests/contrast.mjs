// Contrast regression checks for the Hermet website, in Chromium against hermet dev.
// Verifies WCAG 2.2 SC 1.4.11 (>= 3:1 non-text) and SC 1.4.3 (>= 4.5:1 text) across:
//  - dark mode (prefers-color-scheme: dark)
//  - system light mode (prefers-color-scheme: light)
//  - both manual overrides, including after reload and navigation
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/contrast.mjs http://127.0.0.1:8787
import { chromium } from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/contrast.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const parseRgb = (raw) => {
  const s = String(raw || "").trim();
  const hex = s.match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  const rgb = s.match(/rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/i);
  if (rgb) return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3])];
  return null;
};

const parseTwoColors = (raw) => {
  const matches = String(raw || "").match(/rgba?\([^)]+\)|#[0-9a-f]{6}/gi);
  if (!matches || matches.length < 2) return null;
  const a = parseRgb(matches[0]);
  const b = parseRgb(matches[1]);
  return a && b ? [a, b] : null;
};

const luminance = ([r, g, b]) => {
  const lin = (c) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
};

const contrastRatio = (c1, c2) => {
  if (!c1 || !c2) return 0;
  const l1 = luminance(c1);
  const l2 = luminance(c2);
  const hi = Math.max(l1, l2);
  const lo = Math.min(l1, l2);
  return Math.round(((hi + 0.05) / (lo + 0.05)) * 100) / 100;
};

const TOKEN_NAMES = [
  "--accent",
  "--illustration-accent",
  "--drawing",
  "--accent-ink",
  "--on-accent",
  "--island-live",
  "--live-mark",
  "--warning-mark",
  "--on-warning-mark",
  "--scrollbar-thumb",
  "--scrollbar-thumb-hover",
  "--raised",
  "--canvas",
  "--surface",
  "--window-body",
  "--window-edge",
];

const readTokens = (page) =>
  page.evaluate((names) => {
    const s = getComputedStyle(document.documentElement);
    const out = {};
    for (const name of names) out[name] = s.getPropertyValue(name).trim();
    return out;
  }, TOKEN_NAMES);

const activateTheme = async (page, mode) => {
  if (mode.toggleTo) {
    await page.waitForFunction(() => Boolean(document.querySelector("x-theme-toggle[data-ready]")));
    await page.click("x-theme-toggle button");
    await page.waitForFunction((theme) => document.documentElement.dataset.theme === theme, mode.toggleTo);
    await page.reload();
    await page.waitForFunction((theme) => document.documentElement.dataset.theme === theme, mode.toggleTo);
  }
};

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  const tokensByMode = {};

  const modes = [
    { name: "system-dark", colorScheme: "dark", isLight: false },
    { name: "system-light", colorScheme: "light", isLight: true },
    { name: "toggled-light", colorScheme: "dark", isLight: true, toggleTo: "light" },
    { name: "toggled-dark", colorScheme: "light", isLight: false, toggleTo: "dark" },
  ];

  try {
    for (const mode of modes) {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        colorScheme: mode.colorScheme,
      });

      try {
        // 1. Home page checks
        const home = await context.newPage();
        const homeErrors = [];
        home.on("console", (m) => { if (m.type() === "error") homeErrors.push(m.text()); });
        home.on("pageerror", (e) => homeErrors.push(String(e)));

        const homeRes = await home.goto(`${base}/`);
        check(`${mode.name} /: answers 200`, homeRes !== null && homeRes.status() === 200, homeRes && homeRes.status());
        await activateTheme(home, mode);

        const tokens = await readTokens(home);
        tokensByMode[mode.name] = tokens;

        // Focus skip link via Tab to verify :focus contrast
        await home.keyboard.press("Tab");

        const homeColors = await home.evaluate(() => {
          const arrivalBar = document.querySelector(".hm-arrival--island .hm-arrival__bar");
          const arrivalTrack = document.querySelector(".hm-arrival--island .hm-arrival__track");
          const termIdle = document.querySelector("x-terminal [data-idle]");
          const scanPane = document.querySelector(".hm-code-switch__pane");
          if (scanPane) scanPane.setAttribute("data-scan", "");
          const onAccent = document.querySelector(".hm-on-accent");
          const primaryBtn = document.querySelector(".hm-button:not(.hm-button--secondary):not(.hm-on-accent .hm-button)");
          const desk = document.querySelector(".hm-island-illustration--bookstore");
          const captions = document.querySelectorAll("x-headline strong + p, x-headline strong");
          const skipLink = document.querySelector("a.hm-skip-link:focus");

          const scanBg = scanPane ? getComputedStyle(scanPane, "::after").backgroundColor : null;
          if (scanPane) scanPane.removeAttribute("data-scan");

          return {
            drawingFilter: getComputedStyle(desk).filter,
            captionColors: Array.from(captions, (el) => getComputedStyle(el).color),
            arrivalBarBg: arrivalBar ? getComputedStyle(arrivalBar).backgroundColor : null,
            arrivalTrackBg: arrivalTrack ? getComputedStyle(arrivalTrack).backgroundColor : null,
            termCursorBg: termIdle ? getComputedStyle(termIdle, "::after").backgroundColor : null,
            scanBarBg: scanBg,
            onAccentColor: onAccent ? getComputedStyle(onAccent).color : null,
            onAccentBg: onAccent ? getComputedStyle(onAccent).backgroundColor : null,
            primaryBtnColor: primaryBtn ? getComputedStyle(primaryBtn).color : null,
            primaryBtnBg: primaryBtn ? getComputedStyle(primaryBtn).backgroundColor : null,
            skipLinkColor: skipLink ? getComputedStyle(skipLink).color : null,
            skipLinkBg: skipLink ? getComputedStyle(skipLink).backgroundColor : null,
          };
        });

        const raisedRgb = parseRgb(tokens["--raised"]);
        const canvasRgb = parseRgb(tokens["--canvas"]);
        const windowBodyRgb = parseRgb(tokens["--window-body"]);

        check(
          `${mode.name} /: the bookstore drawing follows the active theme`,
          mode.isLight ? homeColors.drawingFilter === "none" : homeColors.drawingFilter.includes("invert("),
          homeColors.drawingFilter,
        );
        const ratios = homeColors.captionColors.map((color) => contrastRatio(parseRgb(color), canvasRgb));
        check(
          `${mode.name} /: both bookstore captions have at least 4.5:1 text contrast`,
          ratios.length === 4 && ratios.every((ratio) => ratio >= 4.5),
          ratios,
        );

        const arrivalVsRaised = contrastRatio(parseRgb(homeColors.arrivalBarBg), parseRgb(homeColors.arrivalTrackBg) || raisedRgb);
        const arrivalVsCanvas = contrastRatio(parseRgb(homeColors.arrivalBarBg), canvasRgb);
        const minArrivalRaised = mode.isLight ? 5.20 : 7.50;
        const minArrivalCanvas = mode.isLight ? 5.65 : 8.50;
        check(
          `${mode.name} /: .hm-arrival--island .hm-arrival__bar vs --raised >= ${minArrivalRaised}:1`,
          arrivalVsRaised >= minArrivalRaised,
          { ratio: arrivalVsRaised, bar: homeColors.arrivalBarBg, track: homeColors.arrivalTrackBg },
        );
        check(
          `${mode.name} /: .hm-arrival--island .hm-arrival__bar vs --canvas >= ${minArrivalCanvas}:1`,
          arrivalVsCanvas >= minArrivalCanvas,
          { ratio: arrivalVsCanvas, bar: homeColors.arrivalBarBg, canvas: tokens["--canvas"] },
        );

        const termVsWindow = contrastRatio(parseRgb(homeColors.termCursorBg), windowBodyRgb);
        const scanVsWindow = contrastRatio(parseRgb(homeColors.scanBarBg), windowBodyRgb);
        const minLiveWindow = mode.isLight ? 6.00 : 6.80;
        check(
          `${mode.name} /: terminal cursor (--live-mark) vs --window-body >= ${minLiveWindow}:1`,
          termVsWindow >= minLiveWindow,
          { ratio: termVsWindow, cursor: homeColors.termCursorBg, windowBody: tokens["--window-body"] },
        );
        check(
          `${mode.name} /: code scan bar (--live-mark) vs --window-body >= ${minLiveWindow}:1`,
          scanVsWindow >= minLiveWindow,
          { ratio: scanVsWindow, scan: homeColors.scanBarBg, windowBody: tokens["--window-body"] },
        );

        const onAccentRatio = contrastRatio(parseRgb(homeColors.onAccentColor), parseRgb(homeColors.onAccentBg));
        const primaryBtnRatio = contrastRatio(parseRgb(homeColors.primaryBtnColor), parseRgb(homeColors.primaryBtnBg));
        const skipLinkRatio = contrastRatio(parseRgb(homeColors.skipLinkColor), parseRgb(homeColors.skipLinkBg));
        check(`${mode.name} /: .hm-on-accent text contrast >= 8.85:1`, onAccentRatio >= 8.85, { ratio: onAccentRatio });
        check(`${mode.name} /: .hm-button text contrast >= 8.85:1`, primaryBtnRatio >= 8.85, { ratio: primaryBtnRatio });
        check(`${mode.name} /: .hm-skip-link:focus text contrast >= 8.85:1`, skipLinkRatio >= 8.85, { ratio: skipLinkRatio });
        check(`${mode.name} /: raised no error`, homeErrors.length === 0, homeErrors);

        await home.close();

        // 2. Guide page checks (/guide/pages has both .doc-note[data-kind="warn"] and .doc-table)
        const guide = await context.newPage();
        const guideErrors = [];
        guide.on("console", (m) => { if (m.type() === "error") guideErrors.push(m.text()); });
        guide.on("pageerror", (e) => guideErrors.push(String(e)));

        const guideRes = await guide.goto(`${base}/guide/pages`);
        check(`${mode.name} /guide/pages: answers 200`, guideRes !== null && guideRes.status() === 200, guideRes && guideRes.status());
        // A manual choice persists across navigations within the same context.
        if (mode.toggleTo) {
          await guide.waitForFunction((theme) => document.documentElement.dataset.theme === theme, mode.toggleTo);
        }

        const guideTokens = await readTokens(guide);
        const guideData = await guide.evaluate(() => {
          const warnHeading = document.querySelector('.doc-note[data-kind="warn"] > b');
          const warnBefore = warnHeading ? getComputedStyle(warnHeading, "::before") : null;
          const docTable = document.querySelector(".doc-table");
          const tableStyle = docTable ? getComputedStyle(docTable) : null;
          return {
            warnBg: warnBefore ? warnBefore.backgroundColor : null,
            warnColor: warnBefore ? warnBefore.color : null,
            tableRole: docTable ? docTable.getAttribute("role") : null,
            tableTabindex: docTable ? docTable.getAttribute("tabindex") : null,
            scrollbarColor: tableStyle ? tableStyle.scrollbarColor : null,
          };
        });

        const surfaceRgb = parseRgb(guideTokens["--surface"]);
        const guideRaisedRgb = parseRgb(guideTokens["--raised"]);

        const warnBgVsSurface = contrastRatio(parseRgb(guideData.warnBg), surfaceRgb);
        const warnGlyphVsBg = contrastRatio(parseRgb(guideData.warnColor), parseRgb(guideData.warnBg));
        const minWarnBg = mode.isLight ? 6.00 : 8.20;
        const minWarnGlyph = mode.isLight ? 6.00 : 8.85;
        check(
          `${mode.name} /guide/pages: warning badge bg vs --surface >= ${minWarnBg}:1`,
          warnBgVsSurface >= minWarnBg,
          { ratio: warnBgVsSurface, bg: guideData.warnBg, surface: guideTokens["--surface"] },
        );
        check(
          `${mode.name} /guide/pages: warning badge "!" glyph vs badge bg >= ${minWarnGlyph}:1`,
          warnGlyphVsBg >= minWarnGlyph,
          { ratio: warnGlyphVsBg, color: guideData.warnColor, bg: guideData.warnBg },
        );

        const sbPair = parseTwoColors(guideData.scrollbarColor);
        const thumbRgb = sbPair ? sbPair[0] : parseRgb(guideTokens["--scrollbar-thumb"]);
        const trackRgb = sbPair ? sbPair[1] : guideRaisedRgb;
        const thumbVsTrack = contrastRatio(thumbRgb, trackRgb);
        const thumbHoverVsRaised = contrastRatio(parseRgb(guideTokens["--scrollbar-thumb-hover"]), guideRaisedRgb);
        const minThumb = mode.isLight ? 4.24 : 3.92;
        const minThumbHover = mode.isLight ? 5.20 : 7.52;
        check(
          `${mode.name} /guide/pages: .doc-table scrollbar thumb vs --raised >= ${minThumb}:1`,
          thumbVsTrack >= minThumb,
          { ratio: thumbVsTrack, scrollbarColor: guideData.scrollbarColor, token: guideTokens["--scrollbar-thumb"] },
        );
        check(
          `${mode.name} /guide/pages: .doc-table scrollbar thumb hover vs --raised >= ${minThumbHover}:1`,
          thumbHoverVsRaised >= minThumbHover,
          { ratio: thumbHoverVsRaised, hover: guideTokens["--scrollbar-thumb-hover"], raised: guideTokens["--raised"] },
        );
        check(
          `${mode.name} /guide/pages: .doc-table preserves role="region" and tabindex="0"`,
          guideData.tableRole === "region" && guideData.tableTabindex === "0",
          { role: guideData.tableRole, tabindex: guideData.tableTabindex },
        );
        check(`${mode.name} /guide/pages: raised no error`, guideErrors.length === 0, guideErrors);

        await guide.close();
      } finally {
        await context.close();
      }
    }

    for (const theme of ["light", "dark"]) {
      const system = tokensByMode[`system-${theme}`];
      const toggled = tokensByMode[`toggled-${theme}`];
      check(`system-${theme} and toggled-${theme} resolve identical tokens`,
        JSON.stringify(system) === JSON.stringify(toggled), { system, toggled });
    }
  } finally {
    await browser.close();
  }

  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
