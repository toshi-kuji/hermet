// hermet-patch / hermet-end (plan 8.1)
// Moves the fragments the Gate streams after the Shared Renderer into the data-island elements.
// When the <hermet-end> at the end of a fragment is connected, the contents of its parent <hermet-patch> have been fully read.
// Loaded with a plain <script> in <head> (no defer, no module) so it takes effect in order as the HTML streams in.
"use strict";
const d = document, E = (s) => CSS.escape(s), rm = (e, k) => e.removeAttribute(k), O = { once: true };
const F = 'a[href],summary,[tabindex]:not([tabindex="-1"]),:is(button,select,textarea,input:not([type=hidden])):not([disabled])';
addEventListener("DOMContentLoaded", () => d.querySelectorAll("[data-island][aria-busy]").forEach((e) => rm(e, "aria-busy")), O);
customElements.define("hermet-patch", class extends HTMLElement {});
customElements.define("hermet-end", class extends HTMLElement {
  connectedCallback() {
    const patch = this.parentElement;
    if (!patch || patch.localName !== "hermet-patch" || patch.hasAttribute("data-done")) return;
    patch.setAttribute("data-done", "");
    this.remove();
    const t = d.querySelector('[data-island="' + E(patch.getAttribute("for") || "") + '"]');
    if (!t) return;
    const a = d.activeElement, s = [];
    if (a && t.contains(a)) {
      const n = a.getAttribute("name"), h = a.getAttribute("href");
      if (a.id) s.push("#" + E(a.id));
      if (n) s.push('[name="' + E(n) + '"]');
      if (h !== null) s.push(E(a.localName) + '[href="' + E(h) + '"]');
      s.push(F);
    }
    t.replaceChildren(...patch.childNodes);
    rm(t, "aria-busy");
    if (s.length) {
      const o = { preventScroll: true };
      L: for (const k of s) for (const e of t.querySelectorAll(k)) { e.focus(o); if (t.contains(d.activeElement)) break L; }
      if (!t.contains(d.activeElement)) {
        if (!t.hasAttribute("tabindex")) { t.tabIndex = -1; t.addEventListener("blur", () => rm(t, "tabindex"), O); }
        t.focus(o);
      }
    }
    t.setAttribute("data-filled", String(Math.round(performance.now())));
    // When this Island started and finished on the server (milliseconds since the request was received)
    t.setAttribute("data-server-ms", patch.getAttribute("data-ms") || "");
    patch.remove();
  }
});
