// What each state of Worker::websockets puts into the built Worker, and what the build says of the routes the site's
// code registers (nothing reaches Cloudflare):
//   node tests/modes.mjs
// It builds the site per mode with hermet build and starts hermet dev on the builds, on port 8804 (HERMET names the
// hermet executable; default: hermet on PATH). The code is the same in the five modes:
//  - default (WebSockets::Enabled) and stopped (WebSockets::DisabledKeepData): the Worker exports Hermet's two classes,
//    and the build of "stopped" names the routes that are stopped
//  - deleted (WebSockets::DeleteData) and unsaid (nothing said): the build stops, naming the mode and the routes. Built
//    without the routes (WEBSOCKET_CHECKS=no-routes), the Worker exports neither class and is the same size in both
//  - record (Worker::revocation_record, nothing said of the routes): the build stops with the routes in the code, as
//    in unsaid. Built without them, the Worker exports the record's class alone, and is smaller than one with the two
// An ID registered at two places in the code stops the build too; a constant that nothing registers is not a route.
import { existsSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { request } from "../../../scripts/site-test.mjs";
import { SITE, build, hermet, withDev } from "./site.mjs";
import { check, same } from "./ws.mjs";

const HOST = "127.0.0.1:8804";
const CLASSES = ["HermetWebSocketRegistry", "HermetWebSocketRoom"];
const file = (...names) => path.join(SITE, ...names);

/** Builds the mode. Returns the classes of Hermet's the Worker exports, the size of its Wasm, and what the build said. */
function built(mode, shape) {
  const said = build(mode, shape);
  const exported = [...readFileSync(file("build", "index.js"), "utf8").matchAll(/^export const (\w+) =/gm)].map((match) => match[1]);
  return { exported: exported.filter((name) => name.startsWith("Hermet")).sort(), size: statSync(file("build", "index_bg.wasm")).size, said };
}
const starting = (text, start) => text.split("\n").filter((line) => line.startsWith(start));

const STOPPED = "Stopped in mode stopped (WebSockets::DisabledKeepData): the WebSocket routes brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text. ";
// The routes are in the code in the two modes that keep the classes; the others are built without them.
// `says`: what hermet dev says about the WebSocket routes (one line, or none), and in the one mode that has it, about the
// record of revocations
const MODES = {
  default: { classes: CLASSES, compiled: "exported", says: "  WebSocket routes: on. " },
  stopped: { classes: CLASSES, compiled: "exported", says: "  WebSocket routes: stopped in this mode (WebSockets::DisabledKeepData). " },
  deleted: { classes: [], compiled: "none", says: "  WebSocket routes: their data is deleted at a deploy (WebSockets::DeleteData). " },
  unsaid: { classes: [], compiled: "none" },
  record: { classes: CLASSES.slice(0, 1), compiled: "record", record: "  Record of revocations: on (RevocationRecord::Enabled). " },
};
const sizes = {};
for (const [mode, { classes, compiled, says, record }] of Object.entries(MODES)) {
  const { exported, size, said } = built(mode, classes.length === 2 ? undefined : "no-routes");
  sizes[mode] = size;
  const what = { 0: "no class of Hermet's", 1: "the record's class alone", 2: "Hermet's two classes" }[classes.length];
  await check(`${mode}: the built Worker exports ${what}`, same(exported, classes), exported);
  // A stop that is written is a choice: the build goes on and names the routes. NOWHERE, a constant nothing registers, is not one
  const notes = said.split("\n").filter((line) => line.includes("WebSocket"));
  if (mode === "stopped") await check("stopped: the build says which routes are stopped", notes.length === 1 && notes[0].startsWith(STOPPED), notes);
  else await check(`${mode}: the build says nothing of the routes`, notes.length === 0, notes);
  // The Worker starts on hermet dev: with the classes, workerd is given their namespaces
  await withDev(mode, async (said) => {
    const { body } = await request(`http://${HOST}/classes`);
    await check(`${mode}: the site's code was compiled with ${what}`, body === JSON.stringify(compiled), body);
    const ofRecord = starting(said(), "  Record of revocations:");
    if (record) await check(`${mode}: hermet dev says that the record of revocations is on`, ofRecord.length === 1 && ofRecord[0].startsWith(record), ofRecord);
    else await check(`${mode}: hermet dev says nothing of a record of revocations`, ofRecord.length === 0, ofRecord);
    const ofRoutes = starting(said(), "  WebSocket routes:");
    if (says) await check(`${mode}: hermet dev says the state of the routes`, ofRoutes.length === 1 && ofRoutes[0].startsWith(says), ofRoutes);
    else await check(`${mode}: hermet dev says nothing of WebSocket routes`, ofRoutes.length === 0, ofRoutes);
  }, { host: HOST });
}
await check("deleted: the Worker is the size of a site that says nothing of WebSocket routes", sizes.deleted === sizes.unsaid, sizes);
await check("the two classes are code of their own: a Worker without them is smaller", sizes.unsaid < sizes.default, sizes);
await check("the record alone: more than a Worker without it, and less than one with the routes' code", sizes.unsaid < sizes.record && sizes.record < sizes.default, sizes);

/** The build of the mode stops, and says each of the expected lines. */
async function stops(name, mode, shape, ...expected) {
  const { status, said } = hermet(["build", "--mode", mode], shape);
  await check(`${name}: the build stops`, status === 1 && said.includes("No build record was written") && !existsSync(file(".hermet", "build-record.json")), said.slice(-1500));
  const errors = starting(said, "error [build.websocket_route]");
  await check(`${name}: it says why`, errors.length === expected.length && expected.every((part) => errors.some((line) => line.includes(part))), errors);
}

// The routes in the code against the mode's state: the build stops before a record is written
const ROUTES = "the site's code registers WebSocket routes (brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text), and ";
await stops("unsaid, with the routes in the code", "unsaid", undefined, ROUTES + "mode unsaid says nothing of WebSocket routes. Write the state on the mode's Worker");
await stops("deleted, with the routes in the code", "deleted", undefined, ROUTES + "mode deleted deletes what their rooms stored (WebSockets::DeleteData). Take the routes out of the manifest");
await stops("record, with the routes in the code: the record does not turn the routes on", "record", undefined, ROUTES + "mode record says nothing of WebSocket routes. Write the state on the mode's Worker");
// An ID at two places in the code
const TWICE = "the WebSocket route ID \"rooms\" is registered at 2 places in the site's code";
await stops("one constant registered at two places", "default", "same-constant-twice", TWICE);
await stops("two constants with one ID, both registered", "default", "same-id-twice", TWICE);
await stops("an ID at two places, in a mode that says nothing", "unsaid", "same-id-twice", TWICE, ROUTES + "mode unsaid says nothing");
// hermet dev builds as hermet build does: it does not start on such a build
const { status, said } = hermet(["dev", "--no-watch", "--mode", "unsaid", "--port", "8804"]);
await check("unsaid, with the routes in the code: hermet dev does not start",
  status === 1 && said.includes(ROUTES + "mode unsaid says nothing") && said.includes("Nothing was started"), said.slice(-1500));
