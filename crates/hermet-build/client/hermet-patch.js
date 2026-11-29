// hermet-patch / hermet-end (plan 8.1)
// Moves the fragments the Gate streams after the Renderer into the data-island elements.
// When the <hermet-end> at the end of a fragment is connected, the contents of its parent <hermet-patch> have been fully read.
// Loaded with a plain <script> in <head> (no defer, no module) so it takes effect in order as the HTML streams in.
"use strict";
customElements.define("hermet-patch", class extends HTMLElement {});
customElements.define("hermet-end", class extends HTMLElement {
  connectedCallback() {
    const patch = this.parentElement;
    if (!patch || patch.localName !== "hermet-patch" || patch.hasAttribute("data-done")) return;
    patch.setAttribute("data-done", "");
    this.remove();
    const name = patch.getAttribute("for") || "";
    const target = document.querySelector('[data-island="' + CSS.escape(name) + '"]');
    if (!target) return;
    target.replaceChildren(...patch.childNodes);
    target.setAttribute("data-filled", String(Math.round(performance.now())));
    // When this Island started and finished on the server (milliseconds since the request was received)
    target.setAttribute("data-server-ms", patch.getAttribute("data-ms") || "");
    patch.remove();
  }
});
