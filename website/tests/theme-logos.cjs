// Runtime regression checks for lazy-loaded theme logos and book logo dimensions in Playwright against hermet dev.
// Verifies:
//  - cold visits to / and /book/ in dark mode (prefers-color-scheme: dark) fetch only hermet-logo-dark.webp
//  - cold visits to / and /book/ in system light mode (prefers-color-scheme: light) fetch only hermet-logo-light.webp
//  - clicking x-theme-toggle button loads the alternate logo on demand, preserves localStorage on reload, and keeps zero CLS
//  - book header logos carry width="479" height="136" loading="lazy" and keep the 479:136 aspect ratio at desktop (112px) and mobile (85px)
//  - zero console, page, or CSP errors across all scenarios
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/theme-logos.cjs http://127.0.0.1:8787
// Set BROWSER=firefox or BROWSER=webkit to run in Firefox or WebKit instead of Chromium.
const playwright = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/theme-logos.cjs <base URL>"); process.exit(2); }

const browserName = process.env.BROWSER || "chromium";
const browserType = playwright[browserName];
if (!browserType) {
  console.error(`unknown BROWSER=${browserName} (expected chromium, firefox, or webkit)`);
  process.exit(2);
}

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const logoVariant = (url) => {
  const m = url.match(/hermet-logo-(dark|light)\.[0-9a-f]+\.webp$/);
  return m ? m[1] : null;
};

const setupMonitoring = async (page) => {
  const errors = [];
  const logoRequests = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("request", (req) => {
    const variant = logoVariant(req.url());
    if (variant) logoRequests.push(variant);
  });
  await page.addInitScript(() => {
    window.__cspViolations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      window.__cspViolations.push({
        directive: e.violatedDirective,
        effectiveDirective: e.effectiveDirective,
        blockedURI: e.blockedURI,
      });
    });
    window.__cls = 0;
    window.__clsSupported = typeof PerformanceObserver === "function" &&
      Array.isArray(PerformanceObserver.supportedEntryTypes) &&
      PerformanceObserver.supportedEntryTypes.includes("layout-shift");
    if (window.__clsSupported) {
      new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          if (!entry.hadRecentInput) window.__cls += entry.value;
        }
      }).observe({ type: "layout-shift", buffered: true });
    }
  });
  return { errors, logoRequests };
};

const readLogoState = (page, selectors) =>
  page.evaluate(({ darkSel, lightSel }) => {
    const inspect = (sel) => {
      const el = document.querySelector(sel);
      if (!el) return null;
      const rect = el.getBoundingClientRect();
      return {
        display: getComputedStyle(el).display,
        loading: el.getAttribute("loading"),
        widthAttr: el.getAttribute("width"),
        heightAttr: el.getAttribute("height"),
        complete: el.complete,
        naturalWidth: el.naturalWidth,
        naturalHeight: el.naturalHeight,
        rectWidth: rect.width,
        rectHeight: rect.height,
      };
    };
    return {
      dark: inspect(darkSel),
      light: inspect(lightSel),
      dataTheme: document.documentElement.dataset.theme ?? null,
      storedTheme: localStorage.getItem("hermet-theme"),
      clsSupported: window.__clsSupported,
      cls: window.__cls,
      cspViolations: window.__cspViolations || [],
    };
  }, selectors);

const ROUTES = [
  { route: "/", darkSel: 'header img[src*="hermet-logo-dark"]', lightSel: 'header img[src*="hermet-logo-light"]' },
  { route: "/book/", darkSel: ".bk-brand .bk-dark", lightSel: ".bk-brand .bk-light" },
];

const ASPECT = 479 / 136;

(async () => {
  const exePath = process.env.BROWSER_PATH || (browserName === "chromium" ? process.env.CHROMIUM_PATH : undefined);
  const launchOpts = exePath ? { executablePath: exePath } : {};
  const browser = await browserType.launch(launchOpts);

  try {
    // 1. Cold loads in dark and system-light modes fetch only the active logo
    for (const { route, darkSel, lightSel } of ROUTES) {
      for (const colorScheme of ["dark", "light"]) {
        const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme });
        const page = await context.newPage();
        const { errors, logoRequests } = await setupMonitoring(page);

        try {
          const res = await page.goto(`${base}${route}`, { waitUntil: "networkidle" });
          check(`${route} (${colorScheme}): answers 200`, res !== null && res.status() === 200, res && res.status());
          await page.waitForFunction(() => document.querySelector("x-theme-toggle")?.dataset.ready === "1");

          const activeSel = colorScheme === "dark" ? darkSel : lightSel;
          await page.waitForFunction((sel) => {
            const img = document.querySelector(sel);
            return img && img.complete && img.naturalWidth > 0;
          }, activeSel);

          const state = await readLogoState(page, { darkSel, lightSel });
          const active = state[colorScheme];
          const inactive = state[colorScheme === "dark" ? "light" : "dark"];
          const uniqueLogos = [...new Set(logoRequests)];

          check(
            `${route} (${colorScheme}): cold load fetches only hermet-logo-${colorScheme}`,
            uniqueLogos.length === 1 && uniqueLogos[0] === colorScheme && logoRequests.length === 1,
            { logoRequests },
          );
          check(
            `${route} (${colorScheme}): both logos have width=479 height=136 loading=lazy`,
            state.dark?.widthAttr === "479" && state.dark?.heightAttr === "136" && state.dark?.loading === "lazy" &&
              state.light?.widthAttr === "479" && state.light?.heightAttr === "136" && state.light?.loading === "lazy",
            { dark: state.dark, light: state.light },
          );
          check(
            `${route} (${colorScheme}): active logo is visible and decoded at 479x136`,
            active.display !== "none" && active.complete && active.naturalWidth === 479 && active.naturalHeight === 136,
            active,
          );
          check(
            `${route} (${colorScheme}): inactive logo stays display:none and unloaded`,
            inactive.display === "none" && inactive.naturalWidth === 0,
            inactive,
          );
          const ratio = active.rectWidth / active.rectHeight;
          check(
            `${route} (${colorScheme}): active logo keeps 479:136 aspect ratio`,
            Math.abs(ratio - ASPECT) < 0.05,
            { rectWidth: active.rectWidth, rectHeight: active.rectHeight, ratio, expected: ASPECT },
          );
          if (state.clsSupported) {
            check(`${route} (${colorScheme}): zero CLS on cold load`, state.cls === 0, { cls: state.cls });
          }
          check(`${route} (${colorScheme}): zero console/page/CSP errors`, errors.length === 0 && state.cspViolations.length === 0, {
            errors,
            cspViolations: state.cspViolations,
          });
        } finally {
          await context.close();
        }
      }
    }

    // 2. Manual theme toggle loads alternate logo on demand, persists in localStorage across reload, and keeps zero CLS
    for (const { route, darkSel, lightSel } of ROUTES) {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "dark" });
      const page = await context.newPage();
      const { errors, logoRequests } = await setupMonitoring(page);

      try {
        await page.goto(`${base}${route}`, { waitUntil: "networkidle" });
        await page.waitForFunction(() => document.querySelector("x-theme-toggle")?.dataset.ready === "1");
        await page.waitForFunction((sel) => {
          const img = document.querySelector(sel);
          return img && img.complete && img.naturalWidth === 479;
        }, darkSel);

        check(
          `${route} (toggle): starts with only dark logo requested`,
          logoRequests.length === 1 && logoRequests[0] === "dark",
          { logoRequests },
        );

        await page.click("x-theme-toggle button");
        await page.waitForFunction((sel) => {
          const img = document.querySelector(sel);
          return document.documentElement.dataset.theme === "light" &&
            img && getComputedStyle(img).display !== "none" && img.complete && img.naturalWidth === 479;
        }, lightSel, { timeout: 5000 });

        const afterToggle = await readLogoState(page, { darkSel, lightSel });
        check(
          `${route} (toggle): clicking toggle fetches light logo on demand and stores hermet-theme=light`,
          logoRequests.includes("light") && afterToggle.dataTheme === "light" && afterToggle.storedTheme === "light" &&
            afterToggle.light.display !== "none" && afterToggle.light.naturalWidth === 479 &&
            afterToggle.dark.display === "none",
          { logoRequests, dataTheme: afterToggle.dataTheme, storedTheme: afterToggle.storedTheme, light: afterToggle.light },
        );
        if (afterToggle.clsSupported) {
          check(`${route} (toggle): zero CLS after toggling to light`, afterToggle.cls === 0, { cls: afterToggle.cls });
        }

        // Reload with localStorage persistence
        await page.reload({ waitUntil: "networkidle" });
        await page.waitForFunction((sel) => {
          const img = document.querySelector(sel);
          return document.documentElement.dataset.theme === "light" &&
            img && getComputedStyle(img).display !== "none" && img.complete && img.naturalWidth === 479;
        }, lightSel, { timeout: 5000 });

        const afterReload = await readLogoState(page, { darkSel, lightSel });
        check(
          `${route} (reload): localStorage preserves light theme and visible light logo`,
          afterReload.dataTheme === "light" && afterReload.storedTheme === "light" &&
            afterReload.light.display !== "none" && afterReload.light.naturalWidth === 479 &&
            afterReload.dark.display === "none",
          { dataTheme: afterReload.dataTheme, storedTheme: afterReload.storedTheme, light: afterReload.light },
        );
        if (afterReload.clsSupported) {
          check(`${route} (reload): zero CLS after persisted reload`, afterReload.cls === 0, { cls: afterReload.cls });
        }

        // Toggle back to dark
        await page.click("x-theme-toggle button");
        await page.waitForFunction((sel) => {
          const img = document.querySelector(sel);
          return document.documentElement.dataset.theme === "dark" &&
            img && getComputedStyle(img).display !== "none" && img.complete && img.naturalWidth === 479;
        }, darkSel, { timeout: 5000 });

        const afterSecondToggle = await readLogoState(page, { darkSel, lightSel });
        check(
          `${route} (toggle back): switches back to dark logo and stores hermet-theme=dark`,
          afterSecondToggle.dataTheme === "dark" && afterSecondToggle.storedTheme === "dark" &&
            afterSecondToggle.dark.display !== "none" && afterSecondToggle.dark.naturalWidth === 479 &&
            afterSecondToggle.light.display === "none",
          { dataTheme: afterSecondToggle.dataTheme, storedTheme: afterSecondToggle.storedTheme },
        );
        check(`${route} (toggle): zero console/page/CSP errors`, errors.length === 0 && afterSecondToggle.cspViolations.length === 0, {
          errors,
          cspViolations: afterSecondToggle.cspViolations,
        });
      } finally {
        await context.close();
      }
    }

    // 3. Book header logo dimensions on desktop (112px) and narrow mobile (85px under 720px)
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "dark" });
      const page = await context.newPage();
      const { errors } = await setupMonitoring(page);
      try {
        await page.goto(`${base}/book/`, { waitUntil: "networkidle" });
        await page.waitForFunction(() => {
          const img = document.querySelector(".bk-brand .bk-dark");
          return img && img.complete && img.naturalWidth === 479;
        });
        const desktop = await readLogoState(page, { darkSel: ".bk-brand .bk-dark", lightSel: ".bk-brand .bk-light" });
        check(
          "/book/ (1280x800): book logo renders at 112px width with proportional height",
          Math.abs(desktop.dark.rectWidth - 112) < 0.5 && Math.abs(desktop.dark.rectHeight - (112 / ASPECT)) < 1,
          { rectWidth: desktop.dark.rectWidth, rectHeight: desktop.dark.rectHeight, expectedHeight: 112 / ASPECT },
        );

        await page.setViewportSize({ width: 390, height: 844 });
        const mobile = await readLogoState(page, { darkSel: ".bk-brand .bk-dark", lightSel: ".bk-brand .bk-light" });
        check(
          "/book/ (390x844): book logo renders at 85px width with proportional height",
          Math.abs(mobile.dark.rectWidth - 85) < 0.5 && Math.abs(mobile.dark.rectHeight - (85 / ASPECT)) < 1,
          { rectWidth: mobile.dark.rectWidth, rectHeight: mobile.dark.rectHeight, expectedHeight: 85 / ASPECT },
        );
        check("/book/ (responsive): zero console/page/CSP errors", errors.length === 0 && mobile.cspViolations.length === 0, {
          errors,
          cspViolations: mobile.cspViolations,
        });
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
