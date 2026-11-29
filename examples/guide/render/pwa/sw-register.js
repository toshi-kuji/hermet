// Registers /sw.js (guide sample). The page renderer (render/src/main.rs) puts this file's content as is into an inline script
// in the head and adds its hash to the CSP.
// Hermet's CSP has require-trusted-types-for 'script', so the URL passed to register() must be a TrustedScriptURL.
// The only policy is the named hermet-sw (CSP trusted-types hermet-sw), and it lets only /sw.js through.
// In browsers without Trusted Types, pass the plain string (require-trusted-types-for has no effect there either).
if ("serviceWorker" in navigator) {
  const url = window.trustedTypes
    ? window.trustedTypes
        .createPolicy("hermet-sw", {
          createScriptURL: (u) => {
            if (u === "/sw.js") return u;
            throw new TypeError("hermet-sw: only /sw.js can be registered");
          },
        })
        .createScriptURL("/sw.js")
    : "/sw.js";
  navigator.serviceWorker.register(url, { scope: "/" }).catch((error) => console.warn("Service Worker registration failed:", error));
}
