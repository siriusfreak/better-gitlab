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
  // Initials on a colour picked from the name, so the same person always looks the same.
  const avatar = name => {
    const a = el("span", (name || "?").slice(0, 1).toUpperCase(), "gl-avatar"); a.setAttribute("aria-hidden", "true");
    let hash = 0; for (const c of String(name || "")) hash = (hash * 31 + c.codePointAt(0)) >>> 0;
    a.dataset.hue = String(hash % 6); return a;
  };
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
    if (m.pipeline) {
      const pipeline = chip(m.pipeline.label, pipelineTone(m.pipeline.status), () => send({ gl: "pipeline" }), "Open the pipeline");
      const glyph = bridge.icon({ success: "success", failed: "ci-failed", canceled: "ci-skipped", skipped: "ci-skipped", running: "ci-pending", pending: "ci-pending", created: "ci-pending", manual: "ci-pending" }[m.pipeline.status] || "ci-pending");
      if (glyph) { glyph.setAttribute("aria-hidden", "true"); pipeline.prepend(glyph); }
      checks.append(pipeline);
    }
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
    // Fixing review comments in the real code: checks the branch out (or pulls it), then walks the threads.
    if (m.unresolved && m.canCheckout) entries.push({ id: "address", label: "Fix comments", title: `Check out ${m.localBranch} and go through the ${m.unresolved} unresolved ${m.unresolved === 1 ? "thread" : "threads"} in the editor`, run: () => send({ gl: "address" }) });
    entries.push({ id: "changes", label: m.changes ? `Changes (${m.changes})` : "Changes", title: "The changed files in the GitLab Changes tool window", run: () => send({ gl: "changes-window" }) });
    entries.push({ id: "browser", label: "Open in browser", run: () => send({ gl: "browser" }) });
    const menuItems = (m.menu || []).map(item => ({ id: item.id, label: item.label, run: () => send({ gl: "menu", id: item.id }) }));
    const renderActions = () => {
      actions.replaceChildren();
      const narrow = root.clientWidth < 560, veryNarrow = root.clientWidth < 380;
      const inline = entries.filter(e => e.primary || (!veryNarrow && (e.id === "merge" || e.id === "approve" || e.id === "unapprove" || e.id === "address")) || (!narrow && (e.id === "browser" || e.id === "changes")));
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

      if (m.resolvable) {
        const done = m.resolvedCount || 0, total = m.resolvable;
        const progress = el("div", null, "gl-progress"); progress.setAttribute("role", "status");
        const meter = el("span", null, "gl-progress-bar"); const fill = el("span"); fill.style.width = `${Math.round(done * 100 / total)}%`; meter.append(fill);
        progress.append(meter, el("span", `${done} of ${total} resolved`));
        const changed = (m.threads || []).filter(t => t.changedLocally).length;
        if (changed) progress.append(el("span", ` · ${changed} changed locally`, "gl-muted"));
        main.append(progress);
      }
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
        // The working copy first (editable, followed through local edits); the diff as the alternative.
        const loc = btn(`${t.path}${t.line ? `:${t.line}` : ""}`, "gl-location", () => send({ gl: "open-file", thread: t.id }), "Open the file at this line in the editor");
        const diff = btn("", "gl-icon-button", () => send({ gl: "open-location", thread: t.id }), "Open in the diff viewer");
        diff.setAttribute("aria-label", `Open ${t.path} in the diff viewer`);
        diff.append(bridge.icon("diff") || el("span", "⇄"));
        head.append(loc, diff);
        if (t.changedLocally) { const hint = chip("Changed locally", "info"); hint.title = "You edited these lines since the comment: likely fixed. Reply or resolve when pushed."; head.append(hint); }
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

  // ---- Changes: the changed files as the IDE's changes tree shows them ------------------------------
  // File icons from the IDE's set, status colours, +/− counts, unresolved threads and viewed marks on
  // one line per file; folders with a single child folder fold into one row ("src/main/java").
  const ICON_BY_NAME = { "cargo.toml": "file-cargo", "cargo.lock": "file-cargo-lock", "package.json": "file-npm", "dockerfile": "file-docker",
    "makefile": "file-makefile", "cmakelists.txt": "file-cmake", "build": "file-bazel", "build.bazel": "file-bazel", "workspace": "file-bazel",
    "module.bazel": "file-bazel", "jenkinsfile": "file-jenkins", "license": "file-license", "go.mod": "file-gomod", "go.work": "file-gowork",
    "pyproject.toml": "file-pyproject", "requirements.txt": "file-requirements", "pipfile": "file-pipenv", ".gitignore": "file-git",
    ".gitattributes": "file-git", ".env": "file-dotenv", "build.gradle": "file-gradle", "build.gradle.kts": "file-gradle-kts", "pom.xml": "file-maven" };
  const ICON_BY_EXT = { rs: "file-rust", py: "file-python", ipynb: "file-jupyter", js: "file-js", mjs: "file-js", cjs: "file-js", jsx: "file-jsx",
    ts: "file-ts", mts: "file-ts", tsx: "file-tsx", json: "file-json", md: "file-md", markdown: "file-md", yml: "file-yaml", yaml: "file-yaml",
    toml: "file-toml", html: "file-html", htm: "file-html", css: "file-css", scss: "file-scss", sass: "file-sass", less: "file-less",
    xml: "file-xml", xsd: "file-xsd", sh: "file-shell", bash: "file-shell", zsh: "file-shell", ps1: "file-powershell", bat: "file-windows",
    sql: "file-sql", graphql: "file-graphql", gql: "file-graphql", proto: "file-proto", csv: "file-csv", properties: "file-properties",
    java: "file-java", kt: "file-kotlin", kts: "file-kotlin-script", groovy: "file-groovy", gradle: "file-gradle", scala: "file-scala",
    php: "file-php", pl: "file-perl", c: "file-c", cc: "file-cpp", cpp: "file-cpp", cxx: "file-cpp", h: "file-h", hpp: "file-h", m: "file-objc",
    mm: "file-objcpp", cs: "file-csharp", fs: "file-fsharp", swift: "file-swift", go: "file-go", rb: "file-ruby", lua: "file-lua", zig: "file-zig",
    dart: "file-dart", ex: "file-elixir", exs: "file-elixir", erl: "file-erlang", hs: "file-haskell", ml: "file-ocaml", clj: "file-clojure",
    jl: "file-julia", r: "file-r", nix: "file-nix", tex: "file-latex", rst: "file-rst", adoc: "file-asciidoc", vue: "file-vue", svelte: "file-svelte",
    astro: "file-astro", bzl: "file-bazel", bazel: "file-bazel", tf: "file-terraform", hcl: "file-hcl", lock: "file-lock", log: "file-log",
    http: "file-http", txt: "file-text", png: "file-image", jpg: "file-image", jpeg: "file-image", gif: "file-image", svg: "file-image",
    webp: "file-image", ico: "file-image", zip: "file-archive", gz: "file-archive", tgz: "file-archive", jar: "file-archive",
    ttf: "file-font", otf: "file-font", woff: "file-font", woff2: "file-font", patch: "file-patch", diff: "file-patch", dockerfile: "file-docker" };
  const fileIcon = name => {
    const lower = name.toLowerCase();
    if (ICON_BY_NAME[lower]) return ICON_BY_NAME[lower];
    if (lower.startsWith("readme")) return "file-readme";
    if (lower.includes("gitlab-ci")) return "file-yaml";
    const dot = lower.lastIndexOf(".");
    return (dot > 0 && ICON_BY_EXT[lower.slice(dot + 1)]) || "file";
  };
  const STATUS_LABEL = { added: "Added", deleted: "Deleted", renamed: "Renamed", modified: "Modified" };
  const changesState = { collapsed: new Set(), selected: null };

  function mountChanges(container, m, bridge) {
    try { return mountChangesPage(container, m, bridge); }
    catch (error) { report(error); container.replaceChildren(el("div", "The changed files could not be shown. Refresh to try again.", "gl-empty")); return () => {}; }
  }

  function mountChangesPage(container, m, bridge) {
    const send = value => bridge.send({ ...value, iid: m.iid });
    const icon = name => { const i = bridge.icon(name) || bridge.icon("file"); if (i) i.setAttribute("aria-hidden", "true"); return i; };
    const files = Array.isArray(m.files) ? m.files : [];
    const root = el("div", null, "gl-changes"); container.append(root);

    // Header: totals, layout and viewed progress.
    const bar = el("div", null, "gl-changes-bar");
    const added = files.reduce((n, f) => n + (f.added || 0), 0), deleted = files.reduce((n, f) => n + (f.deleted || 0), 0);
    const summary = el("span", null, "gl-changes-summary");
    summary.append(el("strong", `${files.length} ${files.length === 1 ? "file" : "files"}`), el("span", ` +${added}`, "gl-plus"), el("span", ` −${deleted}`, "gl-minus"));
    const viewedCount = files.filter(f => f.viewed).length;
    if (files.length) summary.append(el("span", ` · ${viewedCount}/${files.length} viewed`, "gl-muted"));
    if (m.local) { const local = el("span", " · local git", "gl-muted"); local.title = "Read from the local repository, not GitLab's diff API"; summary.append(local); }
    bar.append(summary);
    const layout = el("div", null, "gl-segmented"); layout.setAttribute("role", "group"); layout.setAttribute("aria-label", "Layout");
    for (const [id, label, glyph] of [["tree", "Tree", "folder"], ["list", "Flat list", "list"]]) {
      const b = el("button", null, "gl-seg"); b.type = "button"; b.title = label; b.setAttribute("aria-label", label); b.setAttribute("aria-pressed", String(m.layout === id));
      const g = bridge.icon(glyph); if (g) b.append(g); else b.textContent = label;
      b.addEventListener("click", guard(() => { if (m.layout !== id) send({ gl: "changes-layout", layout: id }); }));
      layout.append(b);
    }
    bar.append(layout);
    root.append(bar);
    if (m.message) root.append(el("div", m.message, "gl-banner"));

    const tree = el("div", null, "gl-ftree"); tree.setAttribute("role", "tree"); tree.setAttribute("aria-label", "Changed files"); tree.tabIndex = -1;
    root.append(tree);

    // Folders: a nested map, then single-child folder chains folded.
    const build = () => {
      const top = { dirs: new Map(), files: [] };
      for (const f of files) {
        const parts = f.path.split("/"); let node = top;
        for (const part of parts.slice(0, -1)) { if (!node.dirs.has(part)) node.dirs.set(part, { dirs: new Map(), files: [] }); node = node.dirs.get(part); }
        node.files.push(f);
      }
      const fold = (name, node) => {
        while (node.files.length === 0 && node.dirs.size === 1) { const [child, inner] = [...node.dirs][0]; name = `${name}/${child}`; node = inner; }
        return [name, node];
      };
      return { top, fold };
    };

    const rows = [];
    const fileRow = (f, depth, label) => {
      const row = el("div", null, `gl-frow gl-frow--file gl-status-${f.status}${f.viewed ? " gl-viewed" : ""}`);
      row.setAttribute("role", "treeitem"); row.tabIndex = -1; row.dataset.path = f.path; row.style.setProperty("--depth", depth);
      row.setAttribute("aria-label", `${f.path}, ${STATUS_LABEL[f.status] || f.status}${f.unresolved ? `, ${f.unresolved} unresolved` : ""}${f.viewed ? ", viewed" : ""}`);
      const name = el("span", null, "gl-fname");
      name.append(el("span", label, "gl-fname-text"));
      if (f.oldPath) { const from = el("span", `← ${f.oldPath.split("/").pop()}`, "gl-from"); from.title = `Renamed from ${f.oldPath}`; name.append(from); }
      row.append(el("span", null, "gl-twisty"), icon(fileIcon(label)), name);
      const tail = el("span", null, "gl-ftail");
      if (f.unresolved) { const badge = el("span", null, "gl-badge"); const g = bridge.icon("review-comment"); if (g) badge.append(g); badge.append(el("span", String(f.unresolved))); badge.title = `${f.unresolved} unresolved ${f.unresolved === 1 ? "thread" : "threads"}`; tail.append(badge); }
      if (f.binary) tail.append(el("span", "binary", "gl-muted gl-small"));
      else if (f.tooLarge) tail.append(el("span", "too large", "gl-muted gl-small"));
      else { if (f.added) tail.append(el("span", `+${f.added}`, "gl-plus gl-small")); if (f.deleted) tail.append(el("span", `−${f.deleted}`, "gl-minus gl-small")); }
      const check = el("input", null, "gl-viewed-check"); check.type = "checkbox"; check.checked = !!f.viewed; check.tabIndex = -1;
      check.title = f.viewed ? "Viewed: uncheck to mark it unread" : "Mark as viewed"; check.setAttribute("aria-label", `Viewed ${f.path}`);
      check.addEventListener("click", e => e.stopPropagation());
      check.addEventListener("change", guard(() => send({ gl: "viewed", path: f.path, viewed: check.checked })));
      tail.append(check);
      row.append(tail);
      row.title = `${f.oldPath ? `${f.oldPath} → ` : ""}${f.path}\nDouble-click to review it in the diff viewer`;
      row.addEventListener("click", guard(() => select(row)));
      row.addEventListener("mousedown", e => { if (e.detail > 1) e.preventDefault(); });
      row.addEventListener("dblclick", guard(() => send({ gl: "review-file", path: f.path })));
      rows.push(row); return row;
    };
    const dirRow = (key, label, depth, count) => {
      const open = !changesState.collapsed.has(key);
      const row = el("div", null, "gl-frow gl-frow--dir"); row.setAttribute("role", "treeitem"); row.setAttribute("aria-expanded", String(open));
      row.tabIndex = -1; row.dataset.dir = key; row.style.setProperty("--depth", depth);
      const twisty = el("span", null, "gl-twisty"); const chevron = bridge.icon(open ? "chevron-down" : "chevron-right"); if (chevron) twisty.append(chevron);
      row.append(twisty, icon(open ? "folder-open" : "folder"), el("span", label, "gl-fname gl-dirname"), el("span", String(count), "gl-ftail gl-muted gl-small"));
      const toggle = () => { if (open) changesState.collapsed.add(key); else changesState.collapsed.delete(key); draw(key); };
      row.addEventListener("click", guard(() => { select(row); }));
      row.addEventListener("dblclick", guard(toggle));
      twisty.addEventListener("click", guard(e => { e.stopPropagation(); toggle(); }));
      row.toggle = toggle; rows.push(row); return row;
    };
    const countFiles = node => node.files.length + [...node.dirs.values()].reduce((n, d) => n + countFiles(d), 0);

    function draw(focusKey) {
      rows.length = 0; tree.replaceChildren();
      if (m.layout === "list") {
        for (const f of [...files].sort((a, b) => a.path.localeCompare(b.path))) {
          const row = fileRow(f, 0, f.path.split("/").pop());
          const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
          if (dir) row.querySelector(".gl-fname").append(el("span", dir, "gl-fdir"));
          tree.append(row);
        }
      } else {
        const { top, fold } = build();
        const walk = (node, depth, prefix) => {
          for (const [name, child] of [...node.dirs].sort((a, b) => a[0].localeCompare(b[0]))) {
            const [label, inner] = fold(name, child); const key = prefix + label;
            tree.append(dirRow(key, label, depth, countFiles(inner)));
            if (!changesState.collapsed.has(key)) walk(inner, depth + 1, key + "/");
          }
          for (const f of [...node.files].sort((a, b) => a.path.localeCompare(b.path))) tree.append(fileRow(f, depth, f.path.split("/").pop()));
        };
        walk(top, 0, "");
      }
      if (m.loading) { const busy = el("div", m.loading, "gl-frow gl-loading"); busy.setAttribute("role", "status"); tree.append(busy); }
      if (!files.length && !m.loading) tree.append(el("div", "This merge request changes no files.", "gl-empty"));
      const target = rows.find(r => (focusKey && r.dataset.dir === focusKey) || r.dataset.path === changesState.selected || r.dataset.dir === changesState.selected) || rows[0];
      if (target) { target.tabIndex = 0; if (target.dataset.path === changesState.selected || target.dataset.dir === changesState.selected) target.setAttribute("aria-selected", "true"); if (focusKey) target.focus({ preventScroll: true }); }
    }
    function select(row, focus = true) {
      for (const r of rows) { r.tabIndex = -1; r.removeAttribute("aria-selected"); }
      row.tabIndex = 0; row.setAttribute("aria-selected", "true"); changesState.selected = row.dataset.path || row.dataset.dir;
      if (focus) row.focus({ preventScroll: true });
      row.scrollIntoView({ block: "nearest" });
    }
    tree.addEventListener("keydown", guard(e => {
      const at = rows.indexOf(document.activeElement); if (at < 0) return;
      const row = rows[at];
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); const next = rows[Math.max(0, Math.min(rows.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))]; select(next); }
      else if (e.key === "Home" || e.key === "End") { e.preventDefault(); select(rows[e.key === "Home" ? 0 : rows.length - 1]); }
      else if (e.key === "Enter" && row.dataset.path) { e.preventDefault(); send({ gl: "review-file", path: row.dataset.path }); }
      else if (e.key === " " && row.dataset.path) { e.preventDefault(); const check = row.querySelector(".gl-viewed-check"); check.checked = !check.checked; send({ gl: "viewed", path: row.dataset.path, viewed: check.checked }); }
      else if ((e.key === "ArrowLeft" || e.key === "ArrowRight") && row.dataset.dir) { const open = row.getAttribute("aria-expanded") === "true"; if ((e.key === "ArrowLeft") === open) { e.preventDefault(); row.toggle(); } }
      else if (e.key === "Enter" && row.dataset.dir) { e.preventDefault(); row.toggle(); }
    }));
    draw(null);
    return () => {};
  }
  bodies["gitlab-changes"] = { mount: mountChanges };

})();
