/* Error reporting for packaged views. Loaded first.
 *
 * Plugin pages run in a sandboxed frame with an opaque origin. WebKit (the
 * macOS and Linux web view) then hides every uncaught error, even the browser's
 * own ResizeObserver notices, as a bare "Script error." without a message,
 * file or line; the `crossorigin` attribute does not change that. So the page
 * catches errors where its code is entered (event listeners, timers, animation
 * frames, observers, host messages) and reports those with their message and
 * stack. Each distinct error goes to the plugin once (it writes the IDE log
 * and shows one notification); repeats and bursts are only counted.
 */
(() => {
  "use strict";
  if (window.uiKitErrors) return;
  const seen = new Map(), queue = [];
  let transport = null, sentInWindow = 0, windowStart = 0;
  const MAX_DISTINCT = 20, MAX_PER_MINUTE = 5;
  const text = (value, limit) => String(value ?? "").slice(0, limit);
  const firstFrame = stack => {
    // The first frame outside this file (its wrappers call the failing code).
    const match = [...String(stack || "").matchAll(/([^/\s()@]+\.(?:js|html)):(\d+)/g)].find(m => m[1] !== "errors.js");
    return match ? { source: match[1], line: Number(match[2]) } : { source: "", line: 0 };
  };
  function deliver(report) {
    if (transport) { try { transport(report); } catch { /* the host is gone */ } }
    else if (queue.length < MAX_DISTINCT) queue.push(report);
  }
  /** Reports `error` (an Error or anything thrown) that happened in `where`; `quiet`: the IDE log only. */
  function report(error, where, quiet = false) {
    const message = text(error && typeof error === "object" && "message" in error ? error.message : error, 1000) || "Unknown error";
    const stack = text(error && typeof error === "object" ? error.stack : "", 4000);
    const location = firstFrame(stack);
    const key = `${message}\n${location.source}:${location.line}`;
    const count = (seen.get(key) || 0) + 1;
    if (seen.size >= MAX_DISTINCT && !seen.has(key)) return;
    seen.set(key, count);
    try { console.error(`[ui-kit] ${where || "page"}:`, error); } catch { /* no console */ }
    if (count > 1) return;
    const now = Date.now();
    if (now - windowStart > 60000) { windowStart = now; sentInWindow = 0; }
    const notify = !quiet && ++sentInWindow <= MAX_PER_MINUTE;
    deliver({ message, stack, source: location.source, line: location.line, where: text(where, 100), notify });
  }
  /** Notes an error the browser hid ("Script error.") once, in the IDE log only. */
  let hiddenNoted = false;
  function hidden() {
    if (hiddenNoted) return;
    hiddenNoted = true;
    deliver({ message: "An error without details (the browser hides it in sandboxed pages).", stack: "", source: "", line: 0, where: "window", notify: false });
  }
  const wrapped = new WeakMap();
  function guard(callback, where) {
    if (typeof callback !== "function") return callback;
    let safe = wrapped.get(callback);
    if (!safe) {
      safe = function (...args) { try { return callback.apply(this, args); } catch (error) { report(error, where); return undefined; } };
      wrapped.set(callback, safe);
    }
    return safe;
  }
  // Entry points. Listener objects ({handleEvent}) and removal keep working.
  const add = EventTarget.prototype.addEventListener, remove = EventTarget.prototype.removeEventListener;
  EventTarget.prototype.addEventListener = function (type, listener, options) {
    return add.call(this, type, typeof listener === "function" ? guard(listener, `${type} listener`) : listener, options);
  };
  EventTarget.prototype.removeEventListener = function (type, listener, options) {
    return remove.call(this, type, typeof listener === "function" ? (wrapped.get(listener) || listener) : listener, options);
  };
  for (const name of ["setTimeout", "setInterval"]) {
    const original = window[name];
    window[name] = function (callback, ...rest) { return original.call(window, typeof callback === "function" ? guard(callback, name) : callback, ...rest); };
  }
  const frame = window.requestAnimationFrame;
  if (frame) window.requestAnimationFrame = callback => frame.call(window, guard(callback, "animation frame"));
  const microtask = window.queueMicrotask;
  if (microtask) window.queueMicrotask = callback => microtask.call(window, guard(callback, "microtask"));
  for (const name of ["ResizeObserver", "MutationObserver", "IntersectionObserver"]) {
    const Original = window[name];
    if (!Original) continue;
    const Safe = class extends Original { constructor(callback, ...rest) { super(guard(callback, name), ...rest); } };
    Object.defineProperty(Safe, "name", { value: name });
    window[name] = Safe;
  }
  // The bridge swallows errors of message listeners into the console.
  if (window.openidea && typeof window.openidea.onMessage === "function") {
    const bridge = window.openidea, onMessage = bridge.onMessage;
    const safeBridge = Object.create(bridge, { onMessage: { value: callback => onMessage(guard(callback, "host message")), enumerable: true } });
    try { Object.defineProperty(window, "openidea", { value: Object.freeze(safeBridge), configurable: true, enumerable: true, writable: false }); }
    catch { /* keep the host's object */ }
  }
  // What still escapes: real errors where the browser shows them, the hidden kind once.
  add.call(window, "error", event => {
    const resizeNotice = /^ResizeObserver loop/.test(event.message || "") && !event.error;
    if (resizeNotice) return;
    if (event.error) report(event.error, "page");
    else if (!event.message || /^Script error\.?$/.test(event.message)) hidden();
    else report({ message: event.message, stack: `${event.filename || ""}:${event.lineno || 0}` }, "page");
  });
  add.call(window, "unhandledrejection", event => report(event.reason, "promise"));
  window.uiKitErrors = Object.freeze({
    report,
    guard,
    /** Where reports go; earlier ones are sent now. */
    connect(send) { transport = send; queue.splice(0).forEach(deliver); },
  });
})();
