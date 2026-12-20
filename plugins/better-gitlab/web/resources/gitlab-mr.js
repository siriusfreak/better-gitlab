// GitLab merge request page (Details › Overview and Discussion). Draws the JSON body of kind
// "gitlab-mr" that the plugin builds (src/mr_view.rs) and sends actions back as {"gl": …} messages.
// Text goes in with textContent; only the plugin's sanitized Markdown HTML (descriptionHtml, note
// html) is inserted as HTML.
(() => {
  const bodies = (window.uiKitBodies = window.uiKitBodies || {});
  // Survive the re-render that follows every refresh: reply drafts, open replies, filters, expanded threads.
  const drafts = new Map(), openReplies = new Set(), expanded = new Set();
  const view = { filter: "unresolved", hideBots: false, hideSystem: true, asDraft: null };
  let focusAfterRender = null;

  const el = (tag, text, cls) => { const e = document.createElement(tag); if (text != null) e.textContent = text; if (cls) e.className = cls; return e; };
  const btn = (label, cls, onClick, title) => {
    const b = el("button", label, `ui-button ${cls || ""}`.trim()); b.type = "button";
    if (title) b.title = title; if (onClick) b.addEventListener("click", guard(onClick)); return b;
  };
  const relative = iso => {
    const at = Date.parse(iso); if (!at) return "";
    const s = Math.round((at - Date.now()) / 1000), abs = Math.abs(s);
    const fmt = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
    if (abs < 60) return fmt.format(s, "second");
    if (abs < 3600) return fmt.format(Math.round(s / 60), "minute");
    if (abs < 86400) return fmt.format(Math.round(s / 3600), "hour");
    if (abs < 86400 * 30) return fmt.format(Math.round(s / 86400), "day");
    return new Date(at).toLocaleDateString();
  };
  const chip = (text, tone, onClick, title) => {
    const c = el(onClick ? "button" : "span", text, `gl-chip gl-chip--${tone || "neutral"}`);
    if (onClick) { c.type = "button"; c.addEventListener("click", guard(onClick)); }
    if (title) c.title = title; return c;
  };
  const avatar = name => { const a = el("span", (name || "?").slice(0, 1).toUpperCase(), "gl-avatar"); a.setAttribute("aria-hidden", "true"); return a; };
  const pipelineTone = status => ({ success: "success", failed: "danger", canceled: "neutral", skipped: "neutral", running: "info", pending: "warning", created: "warning", manual: "warning" })[status] || "neutral";

  // The page's error reporter (errors.js) logs each distinct error and notifies once.
  const report = error => {
    if (window.uiKitErrors) { window.uiKitErrors.report(error, "merge request page"); return; }
    const message = `GitLab page: ${error && error.message ? error.message : String(error)}`;
    window.dispatchEvent(new CustomEvent("ui-kit-notification", { detail: { message, warning: true } }));
  };
  const guard = fn => function (...args) { try { return fn.apply(this, args); } catch (error) { report(error); } };

  function mount(container, m, bridge) {
    try { return mountPage(container, m, bridge); }
    catch (error) {
      report(error);
      container.replaceChildren(el("div", "This merge request page could not be shown. Refresh to try again.", "gl-empty"));
      return null;
    }
  }

  function mountPage(container, m, bridge) {
    const send = message => bridge.send({ ...message, iid: m.iid });
    if (view.asDraft == null) view.asDraft = m.replyAsDraft !== false;
    const root = el("div", null, "gl-mr"); container.append(root);

    // ---- header -------------------------------------------------------------------------------
    const header = el("header", null, "gl-header");
    const titleRow = el("div", null, "gl-title-row");
    const title = el("h1", null, "gl-title");
    title.append(el("span", m.title, "gl-title-text"), el("span", ` !${m.iid}`, "gl-iid"));
    title.title = `${m.title} !${m.iid}`;
    titleRow.append(title);
    if (m.updating) { const u = el("span", m.loading ? "Loading…" : "Updating…", "gl-updating"); u.setAttribute("role", "status"); titleRow.append(u); }
    header.append(titleRow);

    const meta = el("div", null, "gl-meta");
    const stateTone = m.state === "opened" ? (m.draft ? "neutral" : "success") : m.state === "merged" ? "info" : "danger";
    meta.append(chip(m.draft && m.state === "opened" ? "Draft" : m.stateLabel, stateTone));
    const who = el("span", null, "gl-author"); who.append(avatar(m.author.username), el("span", m.author.name || m.author.username)); who.title = `@${m.author.username}`;
    meta.append(who);
    const branches = el("span", null, "gl-branches");
    const source = el("code", m.source, "gl-branch"); source.title = m.source;
    branches.append(source, el("span", " → ", "gl-arrow"), Object.assign(el("code", m.target, "gl-branch"), { title: m.target }));
    const copy = btn("", "gl-icon-button", () => send({ gl: "copy-branch" }), `Copy ${m.source}`); copy.setAttribute("aria-label", `Copy branch name ${m.source}`);
    copy.append(bridge.icon("copy") || el("span", "⧉")); branches.append(copy);
    meta.append(branches);
    header.append(meta);

    const checks = el("div", null, "gl-checks");
    if (m.pipeline) checks.append(chip(m.pipeline.label, pipelineTone(m.pipeline.status), () => send({ gl: "pipeline" }), "Open the pipeline"));
    const needed = m.approvals.given + m.approvals.left;
    if (m.loading) checks.append(chip("Loading approvals…", "neutral"));
    else checks.append(chip(needed ? `Approvals ${m.approvals.given}/${needed}` : `Approved by ${m.approvals.given}`, m.approvals.left === 0 ? "success" : "warning", null, m.approvals.by.length ? `Approved by ${m.approvals.by.join(", ")}` : "No approvals yet"));
    if (m.unresolved) checks.append(chip(`${m.unresolved} unresolved ${m.unresolved === 1 ? "thread" : "threads"}`, "warning", () => jumpToUnresolved(), "Show the first unresolved thread"));
    if (m.conflicts) checks.append(chip("Conflicts", "danger", null, "The source branch conflicts with the target"));
    if (m.merge.status && !m.conflicts) checks.append(chip(m.merge.status, m.merge.mergeable ? "success" : "neutral"));
    header.append(checks);

    // Actions: Check out first; the rest collapse into ⋯ when the page is narrow.
    const actions = el("div", null, "gl-actions"); actions.setAttribute("role", "group"); actions.setAttribute("aria-label", "Merge request actions");
    const entries = [];
    if (m.canCheckout) {
      const label = m.checkedOut ? "Pull" : "Check out";
      const tip = m.checkedOut ? `${m.localBranch} is checked out. Pull its latest commits.` : `Fetch ${m.source} and switch to it (asks before stashing your changes)`;
      entries.push({ id: "checkout", label, primary: true, title: tip, run: () => send({ gl: "checkout" }) });
    }
    if (m.approvals.hasApproved) entries.push({ id: "unapprove", label: "Revoke approval", run: () => send({ gl: "unapprove" }) });
    else if (m.approvals.canApprove) entries.push({ id: "approve", label: "Approve", run: () => send({ gl: "approve" }) });
    if (m.merge.canMerge) entries.push({ id: "merge", label: "Merge", split: true, disabled: !m.merge.mergeable, title: m.merge.mergeable ? `Merge into ${m.target}` : (m.merge.status || "Not ready to merge"), run: opts => send({ gl: "merge", ...opts }) });
    entries.push({ id: "browser", label: "Open in browser", run: () => send({ gl: "browser" }) });
    const menuItems = (m.menu || []).map(item => ({ id: item.id, label: item.label, run: () => send({ gl: "menu", id: item.id }) }));
    const renderActions = () => {
      actions.replaceChildren();
      const narrow = root.clientWidth < 560, veryNarrow = root.clientWidth < 380;
      const inline = entries.filter(e => e.primary || (!veryNarrow && (e.id === "merge" || e.id === "approve" || e.id === "unapprove")) || (!narrow && e.id === "browser"));
      const overflow = entries.filter(e => !inline.includes(e)).concat(menuItems);
      for (const e of inline) {
        if (e.split) {
          const group = el("span", null, "gl-split");
          const main = btn(e.label, "", () => e.run({ squash: m.merge.squash, removeSource: m.merge.removeSource }), e.title); main.disabled = !!e.disabled;
          const caret = btn("▾", "gl-split-caret", ev => mergeOptions(ev.currentTarget, e), "Merge options"); caret.disabled = !!e.disabled; caret.setAttribute("aria-label", "Merge options");
          group.append(main, caret); actions.append(group);
        } else {
          const b = btn(e.label, e.primary ? "ui-button--primary" : "", () => e.run(), e.title); b.disabled = !!e.disabled; actions.append(b);
        }
      }
      const more = btn("⋯", "gl-more", ev => popupMenu(ev.currentTarget, overflow), "More actions"); more.setAttribute("aria-label", "More actions"); more.setAttribute("aria-haspopup", "menu");
      actions.append(more);
    };
    header.append(actions);
    root.append(header);

    if (m.message) {
      const note = el("div", null, "gl-banner"); note.setAttribute("role", "status");
      note.append(el("span", m.message));
      const close = btn("×", "gl-icon-button", () => note.remove(), "Dismiss"); close.setAttribute("aria-label", "Dismiss"); note.append(close);
      root.append(note);
    }

    const main = el("div", null, "gl-main"); root.append(main);
    if (m.section === "discussion") renderDiscussion(main); else renderOverview(main);

    if (m.drafts > 0) {
      const bar = el("div", null, "gl-review-bar"); bar.setAttribute("role", "region"); bar.setAttribute("aria-label", "Pending review");
      bar.append(el("span", `Review: ${m.drafts} pending ${m.drafts === 1 ? "comment" : "comments"}`, "gl-review-count"));
      bar.append(btn("Submit review", "ui-button--primary", () => send({ gl: "submit-review" })), btn("Discard", "", () => send({ gl: "discard-review" })));
      root.append(bar);
    }

    // ---- overview -----------------------------------------------------------------------------
    function renderOverview(main) {
      const grid = el("div", null, "gl-overview");
      const description = el("section", null, "gl-card gl-description"); description.setAttribute("aria-label", "Description");
      const md = el("div", null, "gl-md");
      if (m.descriptionHtml && m.descriptionHtml.trim()) md.innerHTML = m.descriptionHtml; else md.append(el("p", "No description.", "gl-muted"));
      description.append(md); grid.append(description);

      const side = el("aside", null, "gl-side");
      const facts = [["Reviewers", m.reviewers], ["Assignees", m.assignees], ["Labels", m.labels], ["Milestone", m.milestone ? [m.milestone] : []]];
      for (const [label, values] of facts) {
        const block = el("div", null, "gl-fact"); block.append(el("div", label, "gl-fact-label"));
        const list = el("div", null, "gl-fact-values");
        if (!values || !values.length) list.append(el("span", "None", "gl-muted"));
        for (const v of values || []) list.append(label === "Labels" ? chip(v, "label") : el("span", v, "gl-person"));
        block.append(list); side.append(block);
      }
      grid.append(side);
      main.append(grid);
      main.append(composer("general", "Comment on the merge request…", body => send({ gl: "comment", body, draft: view.asDraft }), true));
      wireLinks(main);
    }

    // ---- discussion ---------------------------------------------------------------------------
    function renderDiscussion(main) {
      const bar = el("div", null, "gl-filters"); bar.setAttribute("role", "group"); bar.setAttribute("aria-label", "Thread filters");
      const seg = el("div", null, "gl-segmented"); seg.setAttribute("role", "radiogroup"); seg.setAttribute("aria-label", "Show");
      for (const [id, label] of [["unresolved", "Unresolved"], ["all", "All"], ["mine", "Mine"]]) {
        const b = btn(label, view.filter === id ? "is-active" : "", () => { view.filter = id; rerender(); });
        b.setAttribute("role", "radio"); b.setAttribute("aria-checked", String(view.filter === id)); seg.append(b);
      }
      bar.append(seg);
      const toggle = (label, key) => { const l = el("label", null, "gl-toggle"); const c = el("input"); c.type = "checkbox"; c.checked = view[key]; c.addEventListener("change", guard(() => { view[key] = c.checked; rerender(); })); l.append(c, el("span", label)); return l; };
      bar.append(toggle("Hide bots", "hideBots"), toggle("Hide system events", "hideSystem"));
      const nav = el("span", null, "gl-nav");
      nav.append(btn("↑", "gl-icon-button", () => jump(-1), "Previous unresolved thread (Alt+↑)"), btn("↓", "gl-icon-button", () => jump(1), "Next unresolved thread (Alt+↓)"));
      bar.append(nav);
      main.append(bar);

      const list = el("div", null, "gl-threads");
      const threads = (m.threads || []).filter(t => {
        if (t.system) return !view.hideSystem;
        if (view.hideBots && t.notes.every(n => n.bot)) return false;
        if (view.filter === "unresolved") return t.resolvable && !t.resolved;
        if (view.filter === "mine") return t.notes.some(n => n.own);
        return true;
      });
      if (m.loading && !(m.threads || []).length) {
        const loading = el("div", "Loading threads…", "gl-empty gl-loading"); loading.setAttribute("role", "status");
        list.append(loading);
      } else if (!threads.length) {
        const empty = el("div", null, "gl-empty");
        empty.append(el("strong", view.filter === "unresolved" ? "No unresolved threads" : "No threads to show"));
        empty.append(el("p", view.filter === "unresolved" ? "Everything is resolved. Show All to read the resolved ones." : "Change the filter to see more.", "gl-muted"));
        list.append(empty);
      }
      for (const t of threads) list.append(t.system ? systemLine(t) : threadCard(t));
      main.append(list);
      main.append(composer("general", "Start a new thread…", body => send({ gl: "comment", body, draft: view.asDraft }), true));
      wireLinks(main);
    }

    function systemLine(t) {
      const n = t.notes[0], line = el("div", null, "gl-system");
      const text = el("span", null, "gl-system-text"); text.innerHTML = n.html; text.prepend(el("strong", `${n.name || n.author} `));
      line.append(text, el("time", relative(n.at), "gl-time"));
      return line;
    }

    function threadCard(t) {
      const card = el("article", null, "gl-thread"); card.dataset.thread = t.id;
      if (t.resolvable && !t.resolved) card.dataset.unresolved = "";
      const collapsed = t.resolved && !expanded.has(t.id);
      const head = el("div", null, "gl-thread-head");
      if (t.path) {
        const loc = btn(`${t.path}${t.line ? `:${t.line}` : ""}`, "gl-location", () => send({ gl: "open-location", thread: t.id }), "Open in the diff viewer, where you can reply and resolve");
        const file = btn("", "gl-icon-button", () => send({ gl: "open-file", thread: t.id }), "Open the local file at this line");
        file.setAttribute("aria-label", `Open ${t.path} at line ${t.line || 1}`);
        file.append(bridge.icon("file") || el("span", "↗"));
        head.append(loc, file);
      } else head.append(el("span", "Merge request", "gl-muted"));
      if (t.resolvable) head.append(chip(t.resolved ? "Resolved" : "Unresolved", t.resolved ? "success" : "warning"));
      if (t.resolved) {
        const t2 = btn(collapsed ? `Show ${t.notes.length} ${t.notes.length === 1 ? "comment" : "comments"}` : "Hide", "gl-link-button", () => { collapsed ? expanded.add(t.id) : expanded.delete(t.id); rerender(); });
        head.append(t2);
      }
      card.append(head);
      if (collapsed) { card.classList.add("is-collapsed"); const first = t.notes[0]; card.append(el("div", `${first.author}: ${first.html.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ").trim().slice(0, 140)}`, "gl-collapsed-preview")); return card; }
      t.notes.forEach((n, i) => card.append(noteView(n, i === 0)));
      const foot = el("div", null, "gl-thread-foot");
      foot.append(composer(t.id, "Reply…", body => send({ gl: "reply", thread: t.id, body, draft: view.asDraft }), true));
      if (t.resolvable) foot.append(btn(t.resolved ? "Unresolve" : "Resolve", "gl-resolve", () => send({ gl: "resolve", thread: t.id, resolved: !t.resolved })));
      card.append(foot);
      return card;
    }

    function noteView(n, first) {
      const note = el("div", null, "gl-note");
      const head = el("div", null, "gl-note-head");
      head.append(avatar(n.author), el("strong", n.name || n.author), el("span", `@${n.author}`, "gl-muted"));
      if (n.bot) head.append(chip("bot", "neutral"));
      head.append(el("time", relative(n.at), "gl-time"));
      const body = el("div", null, "gl-md"); body.innerHTML = n.html;
      note.append(head, body);
      if (first && n.id) {
        const reactions = el("div", null, "gl-reactions");
        for (const r of m.reactions || []) { const b = btn(r.glyph, "gl-reaction", () => send({ gl: "react", note: n.id, emoji: r.name }), `React with ${r.glyph}`); b.setAttribute("aria-label", `React with ${r.name}`); reactions.append(b); }
        note.append(reactions);
      }
      return note;
    }

    // A reply box that opens on focus; Ctrl/⌘+Enter sends, Esc closes. Text survives refreshes.
    function composer(key, placeholder, submit, collapsible) {
      const id = `${m.iid}:${key}`, box = el("div", null, "gl-composer");
      const area = el("textarea", null, "ui-textarea gl-input"); area.placeholder = placeholder; area.rows = 1; area.value = drafts.get(id) || "";
      area.setAttribute("aria-label", placeholder.replace("…", ""));
      const controls = el("div", null, "gl-composer-controls");
      const review = el("label", null, "gl-toggle"); const check = el("input"); check.type = "checkbox"; check.checked = view.asDraft;
      check.addEventListener("change", () => { view.asDraft = check.checked; sendBtn.textContent = view.asDraft ? "Add to review" : "Comment"; });
      review.append(check, el("span", "Add to review")); review.title = "Keep it pending until you submit the review";
      const sendBtn = btn(view.asDraft ? "Add to review" : "Comment", "ui-button--primary", () => go());
      const cancel = btn("Cancel", "", () => { drafts.delete(id); area.value = ""; close(); });
      controls.append(review, cancel, sendBtn);
      const open = () => { box.classList.add("is-open"); openReplies.add(id); area.rows = 4; };
      const close = () => { box.classList.remove("is-open"); openReplies.delete(id); area.rows = 1; area.blur(); };
      const go = () => { const text = area.value.trim(); if (!text) { area.focus(); return; } drafts.delete(id); openReplies.delete(id); focusAfterRender = null; submit(text); area.value = ""; close(); };
      area.addEventListener("focus", open);
      area.addEventListener("input", () => { drafts.set(id, area.value); });
      area.addEventListener("keydown", guard(e => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); go(); }
        else if (e.key === "Escape") { e.preventDefault(); if (!area.value.trim()) { drafts.delete(id); close(); } else area.blur(); }
      }));
      box.append(area, controls);
      if (!collapsible || openReplies.has(id) || area.value) open();
      if (focusAfterRender === id) queueMicrotask(() => { area.focus(); area.setSelectionRange(area.value.length, area.value.length); });
      area.addEventListener("focus", () => { focusAfterRender = id; });
      area.addEventListener("blur", () => { if (focusAfterRender === id) focusAfterRender = null; });
      return box;
    }

    function wireLinks(scope) {
      scope.querySelectorAll("a[data-markdown-url]").forEach(a => a.addEventListener("click", guard(e => { e.preventDefault(); send({ gl: "link", url: a.dataset.markdownUrl }); })));
    }

    function unresolvedCards() { return [...root.querySelectorAll(".gl-thread[data-unresolved]")]; }
    function jump(step) {
      const cards = unresolvedCards(); if (!cards.length) return;
      const current = cards.findIndex(c => c.classList.contains("is-current"));
      const next = cards[(current + step + cards.length) % cards.length] || cards[0];
      cards.forEach(c => c.classList.remove("is-current")); next.classList.add("is-current");
      next.scrollIntoView({ block: "center", behavior: "smooth" }); next.querySelector("textarea, button")?.focus({ preventScroll: true });
    }
    function jumpToUnresolved() {
      if (m.section !== "discussion") { view.filter = "unresolved"; send({ gl: "section", section: "discussion" }); return; }
      jump(1);
    }

    function popupMenu(anchor, items) {
      root.querySelector(".gl-menu")?.remove();
      const menu = el("div", null, "gl-menu"); menu.setAttribute("role", "menu");
      for (const item of items) {
        const b = btn(item.label, "gl-menu-item", () => { menu.remove(); item.run(); }); b.setAttribute("role", "menuitem"); b.disabled = !!item.disabled; menu.append(b);
      }
      place(menu, anchor);
    }
    function mergeOptions(anchor, entry) {
      root.querySelector(".gl-menu")?.remove();
      const menu = el("div", null, "gl-menu gl-merge-options"); menu.setAttribute("role", "dialog"); menu.setAttribute("aria-label", "Merge options");
      const option = (label, value) => { const l = el("label", null, "gl-toggle"); const c = el("input"); c.type = "checkbox"; c.checked = value; l.append(c, el("span", label)); menu.append(l); return c; };
      const squash = option("Squash commits", m.merge.squash), remove = option("Delete source branch", m.merge.removeSource);
      menu.append(btn(`Merge into ${m.target}`, "ui-button--primary", () => { menu.remove(); entry.run({ squash: squash.checked, removeSource: remove.checked }); }));
      place(menu, anchor);
    }
    function place(menu, anchor) {
      root.append(menu);
      const a = anchor.getBoundingClientRect(), r = root.getBoundingClientRect();
      menu.style.top = `${a.bottom - r.top + root.scrollTop + 4}px`;
      menu.style.right = `${Math.max(4, r.right - a.right)}px`;
      menu.querySelector("button, input")?.focus();
      const away = e => { if (!menu.contains(e.target) && e.target !== anchor) { menu.remove(); document.removeEventListener("pointerdown", away, true); } };
      document.addEventListener("pointerdown", away, true);
      menu.addEventListener("keydown", e => { if (e.key === "Escape") { menu.remove(); anchor.focus(); } });
    }

    function rerender() { container.replaceChildren(); cleanup(); const again = mount(container, m, bridge); cleanupRef = again; }
    const keys = guard(e => {
      if (!e.altKey || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
      if (m.section !== "discussion") return;
      e.preventDefault(); jump(e.key === "ArrowDown" ? 1 : -1);
    });
    document.addEventListener("keydown", keys);
    if (!container.glListening) {
      container.glListening = true;
      bridge.onMessage(text => { try { const msg = JSON.parse(text); if (msg.glFocus) container.glJump?.(msg.glFocus === "prev" ? -1 : 1); } catch { /* not ours */ } });
    }
    container.glJump = jump;
    let widthClass = null, frame = 0;
    const relayout = guard(() => {
      frame = 0;
      const w = root.clientWidth, next = w < 380 ? "xs" : w < 560 ? "s" : "l";
      if (next !== widthClass) { widthClass = next; renderActions(); }
    });
    const observer = new ResizeObserver(() => { if (!frame) frame = requestAnimationFrame(relayout); }); observer.observe(root);
    relayout();
    let cleanupRef = null;
    const cleanup = () => { observer.disconnect(); if (frame) cancelAnimationFrame(frame); document.removeEventListener("keydown", keys); };
    return () => { cleanup(); cleanupRef?.(); };
  }

  bodies["gitlab-mr"] = { mount };
})();
