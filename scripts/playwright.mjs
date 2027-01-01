// Playwright, for the browser tests: import { chromium } from "<path to>/scripts/playwright.mjs". Launching and closing
// the browser is the test's own work.
//
// Playwright is not installed in this repository: CI puts it in a temporary folder and names that folder in NODE_PATH,
// which an `import` does not search. require() does, and it is made for the file that was run (process.argv[1]), not for
// this one, so that a copy in the node_modules of the test's own sample, or of the repository, is found too.
import { createRequire } from "node:module";

export const { chromium, firefox, webkit } = createRequire(process.argv[1])("playwright");
