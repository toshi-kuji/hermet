// Contrast regression checks for a pinned list of pairs in the example apps (knowledge-base, shop, law). Runs in CI.
// Parses CSS custom properties and color declarations directly from the example stylesheets and
// layout component, then verifies WCAG 2.2 SC 1.4.11 (>= 3.0:1 non-text) and SC 1.4.3 (>= 4.5:1 text).
// Exits with status 1 and prints the failing file, token, hex pair, and ratio on any violation.
//
// Usage: node scripts/check-example-contrast.mjs
import fs from "node:fs";
import path from "node:path";

const root = path.join(import.meta.dirname, "..");

const parseHex = (raw) => {
  const s = String(raw || "").trim();
  const short = s.match(/^#([0-9a-f]{3})$/i);
  if (short) {
    return short[1].split("").map((c) => parseInt(c + c, 16));
  }
  const full = s.match(/^#([0-9a-f]{6})$/i);
  if (full) {
    const n = parseInt(full[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  return null;
};

const normalizeHex = (raw) => {
  const rgb = parseHex(raw);
  if (!rgb) return null;
  return "#" + rgb.map((v) => v.toString(16).padStart(2, "0")).join("");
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
  return (hi + 0.05) / (lo + 0.05);
};

const stripComments = (css) => css.replace(/\/\*[\s\S]*?\*\//g, "");

const extractStyleTag = (html) => {
  const matches = [...html.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/gi)];
  return matches.map((m) => m[1]).join("\n");
};

const normalizeSelector = (sel) => sel.replace(/\s+/g, " ").trim();

const parseDeclarations = (body) => {
  const decls = new Map();
  for (const part of body.split(";")) {
    const idx = part.indexOf(":");
    if (idx === -1) continue;
    const prop = part.slice(0, idx).trim().toLowerCase();
    const val = part.slice(idx + 1).trim();
    if (prop && val) decls.set(prop, val);
  }
  return decls;
};

const parseRuleList = (css) => {
  const rules = [];
  let i = 0;
  const n = css.length;
  while (i < n) {
    while (i < n && /\s/.test(css[i])) i++;
    if (i >= n) break;
    const start = i;
    while (i < n && css[i] !== "{" && css[i] !== ";") i++;
    if (i >= n) break;
    if (css[i] === ";") {
      i++;
      continue;
    }
    const header = css.slice(start, i).trim();
    let depth = 1;
    i++;
    const bodyStart = i;
    while (i < n && depth > 0) {
      if (css[i] === "{") depth++;
      else if (css[i] === "}") depth--;
      i++;
    }
    const body = css.slice(bodyStart, i - 1);
    rules.push({ header, body });
  }
  return rules;
};

const parseCss = (rawCss) => {
  const clean = stripComments(rawCss);
  const base = [];
  const dark = [];
  for (const block of parseRuleList(clean)) {
    if (block.header.startsWith("@media")) {
      if (/prefers-color-scheme\s*:\s*dark/i.test(block.header)) {
        for (const inner of parseRuleList(block.body)) {
          if (inner.header.startsWith("@")) continue;
          dark.push({
            selectors: inner.header.split(",").map(normalizeSelector),
            decls: parseDeclarations(inner.body),
          });
        }
      }
      continue;
    }
    if (block.header.startsWith("@")) continue;
    base.push({
      selectors: block.header.split(",").map(normalizeSelector),
      decls: parseDeclarations(block.body),
    });
  }
  return { base, dark };
};

const collectTokens = (rules, inherited = {}) => {
  const tokens = { ...inherited };
  for (const r of rules) {
    if (r.selectors.includes(":root")) {
      for (const [prop, val] of r.decls.entries()) {
        if (prop.startsWith("--")) tokens[prop] = val;
      }
    }
  }
  return tokens;
};

const findDecl = (rules, selector, prop) => {
  const target = normalizeSelector(selector);
  let found = null;
  for (const r of rules) {
    if (r.selectors.includes(target) && r.decls.has(prop)) {
      found = r.decls.get(prop);
    }
  }
  return found;
};

const extractColorExpr = (raw) => {
  if (!raw) return null;
  const varMatch = raw.match(/var\(\s*(--[a-z0-9-]+)(?:\s*,\s*([^)]+))?\s*\)/i);
  if (varMatch) return varMatch[0];
  const hexMatch = raw.match(/#[0-9a-f]{6}\b|#[0-9a-f]{3}\b/i);
  if (hexMatch) return hexMatch[0];
  return null;
};

const resolveColor = (rawExpr, tokens, seen = new Set()) => {
  const expr = extractColorExpr(rawExpr);
  if (!expr) return { hex: null, token: rawExpr || "(missing)", fallbackHex: null };

  const varMatch = expr.match(/^var\(\s*(--[a-z0-9-]+)(?:\s*,\s*([^)]+))?\s*\)$/i);
  if (varMatch) {
    const tokenName = varMatch[1];
    const fallbackRaw = varMatch[2] ? varMatch[2].trim() : null;
    const fallbackHex = fallbackRaw ? normalizeHex(fallbackRaw) : null;
    if (seen.has(tokenName)) return { hex: null, token: tokenName, fallbackHex };
    seen.add(tokenName);
    if (Object.prototype.hasOwnProperty.call(tokens, tokenName)) {
      const inner = resolveColor(tokens[tokenName], tokens, seen);
      return { hex: inner.hex, token: tokenName, fallbackHex };
    }
    return { hex: fallbackHex, token: tokenName, fallbackHex };
  }

  return { hex: normalizeHex(expr), token: expr, fallbackHex: null };
};

let ng = 0;
const checkBool = (file, label, ok, detail) => {
  console.log(`${ok ? "OK" : "NG"}  ${file} | ${label}${ok || !detail ? "" : ` (${detail})`}`);
  if (!ok) ng++;
};

const checkContrast = ({ file, label, fgExpr, bgExpr, tokens, minRatio, criterion }) => {
  const fg = resolveColor(fgExpr, tokens);
  const bg = resolveColor(bgExpr, tokens);
  const fgRgb = parseHex(fg.hex);
  const bgRgb = parseHex(bg.hex);
  const ratio = contrastRatio(fgRgb, bgRgb);
  const ok = Boolean(fgRgb && bgRgb && ratio >= minRatio);
  const shownRatio = !ok && Number(ratio.toFixed(2)) >= minRatio ? ratio.toFixed(4) : ratio.toFixed(2);
  const tokenInfo = fg.token === bg.token ? fg.token : `${fg.token} on ${bg.token}`;
  const pairInfo = `${fg.hex || "unresolved"} vs ${bg.hex || "unresolved"}`;
  if (ok) {
    console.log(`OK  ${file} | ${label} (${tokenInfo}, ${pairInfo}, ${shownRatio}:1 >= ${minRatio.toFixed(1)}:1, ${criterion})`);
  } else {
    console.log(`NG  ${file} | ${label} (token=${tokenInfo}, pair=${pairInfo}, ratio=${shownRatio}:1 < ${minRatio.toFixed(1)}:1, ${criterion})`);
    ng++;
  }
};

const readCssFile = (relPath) => {
  const fullPath = path.join(root, relPath);
  const raw = fs.readFileSync(fullPath, "utf8");
  return relPath.endsWith(".html") ? parseCss(extractStyleTag(raw)) : parseCss(raw);
};

// 1. examples/knowledge-base/src/global.css (light and dark modes)
{
  const file = "examples/knowledge-base/src/global.css";
  const parsed = readCssFile(file);
  const lightTokens = collectTokens(parsed.base);
  const darkTokens = collectTokens(parsed.dark, lightTokens);

  const textareaFocusOutline = findDecl(parsed.base, "textarea:focus-visible", "outline");
  const inputFocusOutline = findDecl(parsed.base, "input:focus-visible", "outline");
  const topFocusOutline =
    findDecl(parsed.base, ".top :focus-visible", "outline-color") ||
    findDecl(parsed.base, ".top :focus-visible", "outline");

  checkBool(
    file,
    "textarea:focus-visible defines outline",
    Boolean(textareaFocusOutline),
    "missing textarea:focus-visible outline rule",
  );
  checkBool(
    file,
    ".top :focus-visible defines outline-color",
    Boolean(topFocusOutline),
    "missing .top :focus-visible outline-color rule",
  );

  const searchInputBorder = findDecl(parsed.base, 'input[type="search"]', "border");
  const textInputBorder = findDecl(parsed.base, 'input[type="text"]', "border");
  const textareaBorder = findDecl(parsed.base, "textarea", "border");
  const tagBorder = findDecl(parsed.base, ".tag", "border");

  const themes = [
    { name: "light", tokens: lightTokens, rules: parsed.base },
    { name: "dark", tokens: darkTokens, rules: [...parsed.base, ...parsed.dark] },
  ];

  for (const theme of themes) {
    const t = theme.tokens;
    const prefix = `${theme.name}:`;
    const bodyBg = findDecl(theme.rules, "body", "background");
    const bodyColor = findDecl(theme.rules, "body", "color");
    const inputBg = findDecl(theme.rules, 'input[type="text"]', "background");
    const linkColor = findDecl(theme.rules, "a", "color");
    const btnBg = findDecl(theme.rules, "button", "background");
    const btnColor = findDecl(theme.rules, "button", "color");
    const topBg = findDecl(theme.rules, ".top", "background");
    const topColor = findDecl(theme.rules, ".top", "color");
    const mutedColor = findDecl(theme.rules, ".lead", "color");
    const errorColor = findDecl(theme.rules, ".error", "color");
    const invalidBorder = findDecl(theme.rules, 'input[aria-invalid="true"]', "border-color");

    // Text contrast (SC 1.4.3 >= 4.5:1)
    checkContrast({ file, label: `${prefix} body text on --bg`, fgExpr: bodyColor, bgExpr: bodyBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} body text on --surface`, fgExpr: bodyColor, bgExpr: inputBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} muted text on --bg`, fgExpr: mutedColor, bgExpr: bodyBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} muted text on --surface`, fgExpr: mutedColor, bgExpr: inputBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} link on --bg`, fgExpr: linkColor, bgExpr: bodyBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} link on --surface`, fgExpr: linkColor, bgExpr: inputBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} button text on button bg`, fgExpr: btnColor, bgExpr: btnBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} header text on .top`, fgExpr: topColor, bgExpr: topBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} .error text on --bg`, fgExpr: errorColor, bgExpr: bodyBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });
    checkContrast({ file, label: `${prefix} .error text on --surface`, fgExpr: errorColor, bgExpr: inputBg, tokens: t, minRatio: 4.5, criterion: "SC 1.4.3" });

    // Non-text contrast (SC 1.4.11 >= 3.0:1)
    checkContrast({ file, label: `${prefix} input[type="search"] border on --surface`, fgExpr: searchInputBorder, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} input[type="search"] border on --bg`, fgExpr: searchInputBorder, bgExpr: bodyBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} input[type="text"] border on --surface`, fgExpr: textInputBorder, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} input[type="text"] border on --bg`, fgExpr: textInputBorder, bgExpr: bodyBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} textarea border on --surface`, fgExpr: textareaBorder, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} textarea border on --bg`, fgExpr: textareaBorder, bgExpr: bodyBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} .tag border on --bg`, fgExpr: tagBorder, bgExpr: bodyBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} .tag border on --surface`, fgExpr: tagBorder, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} input:focus-visible outline on --surface`, fgExpr: inputFocusOutline, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} textarea:focus-visible outline on --surface`, fgExpr: textareaFocusOutline, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} .top :focus-visible outline on --top`, fgExpr: topFocusOutline, bgExpr: topBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
    checkContrast({ file, label: `${prefix} invalid input border on --surface`, fgExpr: invalidBorder, bgExpr: inputBg, tokens: t, minRatio: 3.0, criterion: "SC 1.4.11" });
  }
}

// 2. examples/shop/src/global.css and examples/shop/src/components/layout.html
{
  const cssFile = "examples/shop/src/global.css";
  const layoutFile = "examples/shop/src/components/layout.html";
  const css = readCssFile(cssFile);
  const layout = readCssFile(layoutFile);
  const tokens = collectTokens(css.base);

  const bodyBg = findDecl(css.base, "body", "background");
  const bodyColor = findDecl(css.base, "body", "color");
  const linkColor = findDecl(css.base, "a", "color");
  const smallColor = findDecl(css.base, "small", "color");
  const btnBg = findDecl(css.base, "form button", "background");
  const btnColor = findDecl(css.base, "form button", "color");
  const tdBtnBg = findDecl(css.base, "td form button", "background");
  const inputBorder = findDecl(css.base, "input[type=text]", "border");
  const newBadgeBg = findDecl(css.base, '.badge[data-kind="new"]', "background");
  const newBadgeColor = findDecl(css.base, '.badge[data-kind="new"]', "color");
  const soldoutBadgeBg = findDecl(css.base, '.badge[data-kind="soldout"]', "background");
  const soldoutBadgeColor = findDecl(css.base, '.badge[data-kind="soldout"]', "color");

  const topBg = findDecl(layout.base, ".top", "background");
  const topColor = findDecl(layout.base, ".top", "color");
  const accountBtnBorder = findDecl(layout.base, ".account button", "border");

  // Text contrast (SC 1.4.3 >= 4.5:1)
  checkContrast({ file: cssFile, label: "body text on body bg", fgExpr: bodyColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: "link on body bg", fgExpr: linkColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: "small text on body bg", fgExpr: smallColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: "form button text on button bg", fgExpr: btnColor, bgExpr: btnBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: "td form button text on button bg", fgExpr: btnColor, bgExpr: tdBtnBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: '.badge[data-kind="new"] text on badge bg', fgExpr: newBadgeColor, bgExpr: newBadgeBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: cssFile, label: '.badge[data-kind="soldout"] text on badge bg', fgExpr: soldoutBadgeColor, bgExpr: soldoutBadgeBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file: layoutFile, label: ".top text on .top bg", fgExpr: topColor, bgExpr: topBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });

  // Non-text contrast (SC 1.4.11 >= 3.0:1)
  checkContrast({ file: cssFile, label: "input[type=text] border on #ffffff", fgExpr: inputBorder, bgExpr: "#ffffff", tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
  checkContrast({ file: cssFile, label: "input[type=text] border on body bg", fgExpr: inputBorder, bgExpr: bodyBg, tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
  checkContrast({ file: layoutFile, label: ".account button border on .top bg", fgExpr: accountBtnBorder, bgExpr: topBg, tokens, minRatio: 3.0, criterion: "SC 1.4.11" });

  const resolvedAccountBtn = resolveColor(accountBtnBorder, tokens);
  if (resolvedAccountBtn.fallbackHex) {
    checkContrast({
      file: layoutFile,
      label: ".account button border fallback on .top bg",
      fgExpr: resolvedAccountBtn.fallbackHex,
      bgExpr: topBg,
      tokens: {},
      minRatio: 3.0,
      criterion: "SC 1.4.11",
    });
  }
}

// 3. examples/law/src/global.css
{
  const file = "examples/law/src/global.css";
  const parsed = readCssFile(file);
  const tokens = collectTokens(parsed.base);

  const bodyBg = findDecl(parsed.base, "body", "background");
  const bodyColor = findDecl(parsed.base, "body", "color");
  const linkColor = findDecl(parsed.base, "a", "color");
  const smallColor = findDecl(parsed.base, "small", "color");
  const btnBg = findDecl(parsed.base, "form button", "background");
  const btnColor = findDecl(parsed.base, "form button", "color");
  const btnBorder = findDecl(parsed.base, "form button", "border");
  const inputBorder = findDecl(parsed.base, "input[type=text]", "border");

  // Text contrast (SC 1.4.3 >= 4.5:1)
  checkContrast({ file, label: "body text on body bg", fgExpr: bodyColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file, label: "link on body bg", fgExpr: linkColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file, label: "link on #ffffff", fgExpr: linkColor, bgExpr: "#ffffff", tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file, label: "small text on body bg", fgExpr: smallColor, bgExpr: bodyBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file, label: "small text on #ffffff", fgExpr: smallColor, bgExpr: "#ffffff", tokens, minRatio: 4.5, criterion: "SC 1.4.3" });
  checkContrast({ file, label: "form button text on button bg", fgExpr: btnColor, bgExpr: btnBg, tokens, minRatio: 4.5, criterion: "SC 1.4.3" });

  // Non-text contrast (SC 1.4.11 >= 3.0:1)
  checkContrast({ file, label: "input[type=text] border on #ffffff", fgExpr: inputBorder, bgExpr: "#ffffff", tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
  checkContrast({ file, label: "input[type=text] border on body bg", fgExpr: inputBorder, bgExpr: bodyBg, tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
  checkContrast({ file, label: "form button border on button bg", fgExpr: btnBorder, bgExpr: btnBg, tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
  checkContrast({ file, label: "form button border on body bg", fgExpr: btnBorder, bgExpr: bodyBg, tokens, minRatio: 3.0, criterion: "SC 1.4.11" });
}

process.exit(ng ? 1 : 0);
