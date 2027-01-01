// CodeCheck accessibility regression checks for the Hermet website, in Chromium against hermet dev.
// Verifies:
//  - dark-mode and light-mode flagged error token contrast >= 4.5:1 (WCAG 2.2 SC 1.4.3)
//  - initial and dynamic aria-current="step" + data-current sync across all demo roles (SC 1.3.1)
//  - non-color active step cues (4px vs 2px top border and visible active badge) with zero layout shift (SC 1.4.1)
//  - non-color indicator visibility under forced-colors: active and prefers-reduced-motion: reduce
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/code-check-a11y.mjs http://127.0.0.1:8787
import { chromium } from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/code-check-a11y.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const parseRgba = (cssColor) => {
  const m = cssColor.match(/rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)/);
  if (!m) throw new Error(`unexpected color format: ${cssColor}`);
  return { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]), a: m[4] === undefined ? 1 : Number(m[4]) };
};

const compositeOver = (fg, bg) => ({
  r: fg.r * fg.a + bg.r * (1 - fg.a),
  g: fg.g * fg.a + bg.g * (1 - fg.a),
  b: fg.b * fg.a + bg.b * (1 - fg.a),
  a: 1,
});

const relativeLuminance = ({ r, g, b }) => {
  const toLinear = (c) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
};

const contrastRatio = (fg, bg) => {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
};

const readWorkflowSteps = (page) =>
  page.evaluate(() =>
    Array.from(document.querySelectorAll("x-code-check .hm-workflow li")).map((li) => {
      const s = getComputedStyle(li);
      const before = getComputedStyle(li, "::before");
      const r = li.getBoundingClientRect();
      const bRect = li.querySelector("b").getBoundingClientRect();
      return {
        role: li.dataset.role,
        dataCurrent: li.hasAttribute("data-current"),
        ariaCurrent: li.getAttribute("aria-current"),
        borderTopWidth: s.borderTopWidth,
        paddingTop: s.paddingTop,
        beforeContent: before.content,
        beforeVisibility: before.visibility,
        top: Math.round(r.top * 100) / 100,
        height: Math.round(r.height * 100) / 100,
        headingTop: Math.round(bRect.top * 100) / 100,
      };
    }),
  );

const verifyErrorContrast = async (page, label) => {
  const colors = await page.evaluate(() => {
    const el = document.querySelector("x-code-check");
    el.show("bad");
    el.flag(true);
    el.report(true, false);

    const token = el.querySelector('.hm-code-switch__editor > [data-tone="error"] .hm-code-switch__token');
    const editorPane = el.querySelector("[data-editor]");
    const statusIcon = el.querySelector('[data-result="error"] .hm-status--error');
    const outputPane = statusIcon.closest(".hm-window");

    return {
      tokenColor: getComputedStyle(token).color,
      tokenBg: getComputedStyle(token).backgroundColor,
      editorBg: getComputedStyle(editorPane).backgroundColor,
      statusColor: getComputedStyle(statusIcon).color,
      outputBg: getComputedStyle(outputPane).backgroundColor,
    };
  });

  const effectiveTokenBg = compositeOver(parseRgba(colors.tokenBg), parseRgba(colors.editorBg));
  const tokenRatio = contrastRatio(parseRgba(colors.tokenColor), effectiveTokenBg);
  check(`${label}: flagged error token contrast >= 4.5:1`, tokenRatio >= 4.5, {
    ratio: Number(tokenRatio.toFixed(2)),
    tokenColor: colors.tokenColor,
    tokenBg: colors.tokenBg,
    editorBg: colors.editorBg,
  });

  const statusRatio = contrastRatio(parseRgba(colors.statusColor), parseRgba(colors.outputBg));
  check(`${label}: error status icon contrast >= 4.5:1`, statusRatio >= 4.5, {
    ratio: Number(statusRatio.toFixed(2)),
    statusColor: colors.statusColor,
    outputBg: colors.outputBg,
  });
};

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    // 1. Dark mode + reduced motion (prevents autoplay from racing initial state)
    const darkContext = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "dark",
      reducedMotion: "reduce",
    });
    const page = await darkContext.newPage();
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
    page.on("pageerror", (e) => errors.push(String(e)));

    try {
      const res = await page.goto(`${base}/`);
      check("dark /: answers 200", res !== null && res.status() === 200, res && res.status());
      await page.locator("x-code-check").scrollIntoViewIfNeeded();
      await page.waitForFunction(() => customElements.get("x-code-check") !== undefined);

      // Verify initial active step semantics and non-color indicator
      const initialSteps = await readWorkflowSteps(page);
      const initialCi = initialSteps.find((s) => s.role === "ci");
      const initialInactive = initialSteps.filter((s) => s.role !== "ci");
      check(
        'dark /: initial active step is "ci" with data-current and aria-current="step"',
        initialSteps.length === 3 &&
          Boolean(initialCi) &&
          initialCi.dataCurrent &&
          initialCi.ariaCurrent === "step" &&
          initialInactive.every((s) => !s.dataCurrent && s.ariaCurrent === null),
        initialSteps,
      );
      check(
        "dark /: initial non-color indicators (4px active border + visible badge vs 2px inactive)",
        Boolean(initialCi) &&
          initialCi.borderTopWidth === "4px" &&
          initialCi.beforeVisibility === "visible" &&
          initialCi.beforeContent !== "none" &&
          initialInactive.every((s) => s.borderTopWidth === "2px" && s.beforeVisibility === "hidden"),
        initialSteps,
      );

      // Verify aria-current="step" sync and zero layout shift across all roles
      for (const role of ["human", "ai", "ci"]) {
        await page.evaluate((r) => document.querySelector("x-code-check").role(r), role);
        const steps = await readWorkflowSteps(page);
        const active = steps.find((s) => s.role === role);
        const inactive = steps.filter((s) => s.role !== role);
        check(
          `dark /: role("${role}") syncs data-current and aria-current="step"`,
          Boolean(active) &&
            active.dataCurrent &&
            active.ariaCurrent === "step" &&
            inactive.every((s) => !s.dataCurrent && s.ariaCurrent === null),
          steps.map(({ role: r, dataCurrent, ariaCurrent }) => ({ role: r, dataCurrent, ariaCurrent })),
        );
        check(
          `dark /: role("${role}") updates non-color cues (4px border + visible badge)`,
          Boolean(active) &&
            active.borderTopWidth === "4px" &&
            active.beforeVisibility === "visible" &&
            inactive.every((s) => s.borderTopWidth === "2px" && s.beforeVisibility === "hidden"),
          steps.map(({ role: r, borderTopWidth, beforeVisibility }) => ({ role: r, borderTopWidth, beforeVisibility })),
        );
        const zeroShift = steps.every((s, i) =>
          s.top === initialSteps[i].top &&
          s.height === initialSteps[i].height &&
          s.headingTop === initialSteps[i].headingTop,
        );
        check(
          `dark /: role("${role}") causes zero layout shift`,
          zeroShift,
          { initial: initialSteps.map((s) => ({ r: s.role, top: s.top, h: s.height, b: s.headingTop })), current: steps.map((s) => ({ r: s.role, top: s.top, h: s.height, b: s.headingTop })) },
        );
      }

      // Verify dark-mode error token contrast
      await verifyErrorContrast(page, "dark /");

      // Verify forced-colors mode keeps non-color active indicator visible
      await page.emulateMedia({ forcedColors: "active" });
      await page.evaluate(() => document.querySelector("x-code-check").role("ai"));
      const forcedSteps = await readWorkflowSteps(page);
      const forcedAi = forcedSteps.find((s) => s.role === "ai");
      const forcedInactive = forcedSteps.filter((s) => s.role !== "ai");
      check(
        "forced-colors /: active step retains 4px border and visible badge",
        Boolean(forcedAi) &&
          forcedAi.borderTopWidth === "4px" &&
          forcedAi.beforeVisibility === "visible" &&
          forcedInactive.every((s) => s.borderTopWidth === "2px" && s.beforeVisibility === "hidden"),
        forcedSteps,
      );

      check("dark /: raised no error", errors.length === 0, errors);
    } finally {
      await darkContext.close();
    }

    // 2. Light mode check
    const lightContext = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "light",
      reducedMotion: "reduce",
    });
    const lightPage = await lightContext.newPage();
    const lightErrors = [];
    lightPage.on("console", (m) => { if (m.type() === "error") lightErrors.push(m.text()); });
    lightPage.on("pageerror", (e) => lightErrors.push(String(e)));

    try {
      const res = await lightPage.goto(`${base}/`);
      check("light /: answers 200", res !== null && res.status() === 200, res && res.status());
      await lightPage.locator("x-code-check").scrollIntoViewIfNeeded();
      await lightPage.waitForFunction(() => customElements.get("x-code-check") !== undefined);
      await verifyErrorContrast(lightPage, "light /");

      await lightPage.evaluate(() => document.querySelector("x-code-check").role("human"));
      const lightSteps = await readWorkflowSteps(lightPage);
      const lightHuman = lightSteps.find((s) => s.role === "human");
      const lightInactive = lightSteps.filter((s) => s.role !== "human");
      check(
        "light /: active step shows 4px border and visible badge",
        Boolean(lightHuman) &&
          lightHuman.ariaCurrent === "step" &&
          lightHuman.borderTopWidth === "4px" &&
          lightHuman.beforeVisibility === "visible" &&
          lightInactive.every((s) => s.ariaCurrent === null && s.borderTopWidth === "2px" && s.beforeVisibility === "hidden"),
        lightSteps,
      );
      check("light /: raised no error", lightErrors.length === 0, lightErrors);
    } finally {
      await lightContext.close();
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
