(function () {
  "use strict";

  function formatLocalTimes() {
    const nodes = document.querySelectorAll("time[datetime]");
    if (!nodes.length || typeof Intl === "undefined" || !Intl.DateTimeFormat) return;
    const fmt = new Intl.DateTimeFormat(undefined, {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
      timeZoneName: "short",
    });
    for (const el of nodes) {
      const raw = el.getAttribute("datetime");
      if (!raw) continue;
      const d = new Date(raw);
      if (Number.isNaN(d.getTime())) continue;
      const formatted = fmt.format(d);
      el.title = formatted;
      if (el.dataset.timeFormat === "full") {
        el.textContent = formatted;
      }
    }
  }

  formatLocalTimes();

  async function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return;
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.left = "-9999px";
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    try {
      document.execCommand("copy");
    } finally {
      document.body.removeChild(ta);
    }
  }

  function updateNavCounts(counts) {
    if (!counts) return;
    const unreadEl = document.getElementById("nav-unread-count");
    const starredEl = document.getElementById("nav-starred-count");
    if (unreadEl) unreadEl.textContent = String(counts.unread);
    if (starredEl) starredEl.textContent = String(counts.starred);
  }

  async function toggleRead(container, explicitState) {
    const id = container.dataset.entryId;
    const isDetail = container.classList.contains("entry-detail-actions");
    const card = isDetail ? document.querySelector(`.entry-detail[data-entry-id="${id}"]`) : container;
    const currentlyRead = card ? card.classList.contains("is-read") : false;
    const nextRead = explicitState !== undefined ? explicitState : !currentlyRead;

    const resp = await fetch(`/api/v1/entries/${id}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ is_read: nextRead }),
    });
    if (!resp.ok) return;
    const data = await resp.json();

    if (card) card.classList.toggle("is-read", data.entry.is_read);
    const btn = container.querySelector("[data-action='toggle-read']");
    if (btn) {
      if (isDetail) {
        btn.textContent = data.entry.is_read ? "Mark Unread" : "Mark Read";
      } else {
        btn.textContent = data.entry.is_read ? "Unread" : "Read";
      }
    }
    updateNavCounts(data.counts);
  }

  async function toggleStar(container) {
    const id = container.dataset.entryId;
    const isDetail = container.classList.contains("entry-detail-actions");
    const btn = container.querySelector("[data-action='toggle-star']");
    const currentlyStarred = btn && btn.classList.contains("starred");

    const resp = await fetch(`/api/v1/entries/${id}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ is_starred: !currentlyStarred }),
    });
    if (!resp.ok) return;
    const data = await resp.json();

    if (btn) {
      btn.classList.toggle("starred", data.entry.is_starred);
      if (isDetail) {
        btn.textContent = data.entry.is_starred ? "★ Starred" : "☆ Star";
      } else {
        btn.textContent = data.entry.is_starred ? "★" : "☆";
      }
    }
    updateNavCounts(data.counts);
  }

  async function copyRowLink(btn) {
    const url = btn.dataset.copyUrl;
    if (!url) return;
    const original = btn.textContent;
    try {
      await copyText(url);
      btn.textContent = "Copied ✓";
      btn.classList.add("copied");
      setTimeout(() => {
        btn.textContent = original;
        btn.classList.remove("copied");
      }, 1500);
    } catch (e) {
      console.error("clipboard copy failed", e);
    }
  }

  async function dispatchEntry(container, btn) {
    const id = container.dataset.entryId;
    const targetId = btn.dataset.targetId;
    if (!id || !targetId) return;

    const isDetail = container.classList.contains("entry-detail-actions");
    const card = isDetail ? document.querySelector(`.entry-detail[data-entry-id="${id}"]`) : container;
    const original = btn.textContent;

    btn.disabled = true;
    btn.classList.remove("dispatch-error", "copied");
    btn.textContent = "Sending…";

    try {
      const resp = await fetch(`/api/v1/entries/${id}/dispatch`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ target_id: targetId }),
      });
      const data = await resp.json();
      if (!resp.ok) {
        const msg = data?.error?.message || "Dispatch failed";
        btn.textContent = "Failed";
        btn.title = msg;
        btn.classList.add("dispatch-error");
        setTimeout(() => {
          btn.textContent = original;
          btn.classList.remove("dispatch-error");
          btn.disabled = false;
        }, 3000);
        return;
      }

      btn.textContent = "Sent ✓";
      btn.title = data.receipt?.message || "Sent";
      btn.classList.add("copied");
      if (data.entry && card) {
        card.classList.toggle("is-read", data.entry.is_read);
        const readBtn = container.querySelector("[data-action='toggle-read']");
        if (readBtn) {
          readBtn.textContent = isDetail
            ? (data.entry.is_read ? "Mark Unread" : "Mark Read")
            : (data.entry.is_read ? "Unread" : "Read");
        }
      }
      updateNavCounts(data.counts);
      setTimeout(() => {
        btn.textContent = original;
        btn.classList.remove("copied");
        btn.disabled = false;
      }, 2500);
    } catch (e) {
      console.error("dispatch failed", e);
      btn.textContent = "Failed";
      btn.classList.add("dispatch-error");
      setTimeout(() => {
        btn.textContent = original;
        btn.classList.remove("dispatch-error");
        btn.disabled = false;
      }, 3000);
    }
  }

  document.addEventListener("click", async (ev) => {
    const target = ev.target.closest("[data-action]");
    if (!target) return;

    const action = target.dataset.action;

    if (action === "dispatch-entry") {
      ev.preventDefault();
      const container = target.closest(".entry-row, .entry-detail-actions");
      if (container) await dispatchEntry(container, target);
      return;
    }

    if (action === "copy-link") {
      if (ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) {
        return;
      }
      ev.preventDefault();
      await copyRowLink(target);
      return;
    }

    if (action === "toggle-read") {
      ev.preventDefault();
      const container = target.closest(".entry-row, .entry-detail-actions");
      if (container) await toggleRead(container);
      return;
    }

    if (action === "toggle-star") {
      ev.preventDefault();
      const container = target.closest(".entry-row, .entry-detail-actions");
      if (container) await toggleStar(container);
      return;
    }

    if (action === "mark-visible-read") {
      ev.preventDefault();
      const beforeId = target.dataset.beforeId ? Number(target.dataset.beforeId) : null;
      const watchlistId = target.dataset.watchlistId ? Number(target.dataset.watchlistId) : null;
      const tag = target.dataset.tag || null;
      const query = target.dataset.query || null;

      target.disabled = true;
      const resp = await fetch("/api/v1/entries/mark-read", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          before_id: beforeId,
          watchlist_id: watchlistId,
          tag: tag,
          query: query,
        }),
      });
      if (resp.ok) {
        window.location.reload();
      } else {
        target.disabled = false;
      }
      return;
    }

    if (action === "refresh-all") {
      ev.preventDefault();
      target.disabled = true;
      const orig = target.textContent;
      target.textContent = "Polling…";
      await fetch("/api/v1/watchlists/refresh", { method: "POST" });
      setTimeout(() => window.location.reload(), 700);
      setTimeout(() => {
        target.disabled = false;
        target.textContent = orig;
      }, 2000);
      return;
    }

    if (action === "refresh-watchlist") {
      ev.preventDefault();
      const id = target.dataset.watchlistId;
      target.disabled = true;
      target.textContent = "Queued…";
      await fetch(`/api/v1/watchlists/${id}/refresh`, { method: "POST" });
      setTimeout(() => window.location.reload(), 700);
      return;
    }

    if (action === "toggle-watchlist") {
      ev.preventDefault();
      const id = target.dataset.watchlistId;
      const nextEnabled = target.dataset.nextEnabled === "true";
      const resp = await fetch(`/api/v1/watchlists/${id}`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ enabled: nextEnabled }),
      });
      if (resp.ok) window.location.reload();
      return;
    }

    if (action === "edit-watchlist") {
      ev.preventDefault();
      const id = target.dataset.watchlistId;
      const editRow = document.querySelector(`tr[data-edit-row-for="${id}"]`);
      if (!editRow) return;
      const willShow = editRow.hidden;
      editRow.hidden = !willShow;
      if (willShow) {
        const titleInput = editRow.querySelector("input[name='title']");
        if (titleInput) titleInput.focus();
      }
      return;
    }

    if (action === "cancel-edit-watchlist") {
      ev.preventDefault();
      const id = target.dataset.watchlistId;
      const editRow = document.querySelector(`tr[data-edit-row-for="${id}"]`);
      if (!editRow) return;
      editRow.hidden = true;
      const errEl = editRow.querySelector(".edit-error");
      if (errEl) {
        errEl.textContent = "";
        errEl.hidden = true;
      }
      return;
    }

    if (action === "delete-watchlist") {
      ev.preventDefault();
      const id = target.dataset.watchlistId;
      const title = target.dataset.watchlistTitle || id;
      if (!window.confirm(`Delete watchlist "${title}" and all its entries?`)) return;
      const resp = await fetch(`/api/v1/watchlists/${id}`, { method: "DELETE" });
      if (resp.ok) window.location.reload();
      return;
    }

    if (action === "preview-feed") {
      ev.preventDefault();
      const urlInput = document.getElementById("add-feed-url");
      const box = document.getElementById("feed-preview-result");
      if (!urlInput || !box) return;
      const feedUrl = urlInput.value.trim();
      if (!feedUrl) {
        urlInput.focus();
        return;
      }
      box.innerHTML = "<p>Fetching &amp; parsing feed…</p>";
      box.hidden = false;
      const resp = await fetch("/api/v1/watchlists/preview", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ feed_url: feedUrl }),
      });
      const payload = await resp.json();
      if (!resp.ok) {
        const msg = payload?.error?.message || "Failed to preview feed";
        box.innerHTML = "";
        const errP = document.createElement("p");
        errP.className = "status-err";
        errP.textContent = msg;
        box.appendChild(errP);
        return;
      }

      const titleInput = document.getElementById("add-title");
      if (titleInput && !titleInput.value && payload.title) {
        titleInput.placeholder = payload.title;
      }

      box.innerHTML = "";
      const header = document.createElement("div");
      header.style.marginBottom = "8px";
      header.textContent = `Parsed "${payload.title || "Untitled Feed"}" — showing ${payload.entries.length} sample entries:`;
      box.appendChild(header);

      const list = document.createElement("div");
      list.className = "entry-list";
      for (const item of payload.entries.slice(0, 8)) {
        const row = document.createElement("div");
        row.className = "entry-row";
        row.style.gridTemplateColumns = "minmax(0, 1fr) auto";

        const main = document.createElement("div");
        main.className = "entry-main";
        const t = document.createElement("div");
        t.className = "entry-title";
        t.textContent = item.title;
        main.appendChild(t);

        const meta = document.createElement("div");
        meta.className = "entry-meta";
        const badge = document.createElement("span");
        badge.className = `badge badge-${item.payload_kind}`;
        badge.textContent = String(item.payload_kind).toUpperCase();
        meta.appendChild(badge);
        if (item.size_bytes) {
          const sz = document.createElement("span");
          sz.className = "meta-mono";
          sz.textContent = `${(item.size_bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
          meta.appendChild(sz);
        }
        if (item.seeders !== null && item.seeders !== undefined) {
          const sw = document.createElement("span");
          sw.className = "meta-mono swarm-good";
          sw.textContent = `S:${item.seeders}`;
          meta.appendChild(sw);
        }
        main.appendChild(meta);
        row.appendChild(main);

        if (item.download_url) {
          const copyBtn = document.createElement("button");
          copyBtn.type = "button";
          copyBtn.className = "btn btn-sm";
          copyBtn.dataset.action = "copy-link";
          copyBtn.dataset.copyUrl = item.download_url;
          copyBtn.textContent = "Copy Link";
          row.appendChild(copyBtn);
        }
        list.appendChild(row);
      }
      box.appendChild(list);
      return;
    }

    if (action === "toggle-kbd") {
      ev.preventDefault();
      const panel = document.getElementById("kbd-panel");
      if (panel) panel.classList.toggle("open");
    }
  });

  // Keyboard navigation on entries list (j/k/m/s/c/v/?)
  let focusedIdx = -1;
  function getRows() {
    return Array.from(document.querySelectorAll(".entry-list > .entry-row[data-entry-id]"));
  }

  function focusRow(idx) {
    const rows = getRows();
    if (!rows.length) return;
    rows.forEach((r) => r.classList.remove("focused"));
    focusedIdx = Math.max(0, Math.min(idx, rows.length - 1));
    const row = rows[focusedIdx];
    row.classList.add("focused");
    row.scrollIntoView({ block: "nearest" });
  }

  document.addEventListener("keydown", async (ev) => {
    const tag = (ev.target && ev.target.tagName) || "";
    if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA" || ev.metaKey || ev.ctrlKey || ev.altKey) {
      return;
    }

    if (ev.key === "?") {
      const panel = document.getElementById("kbd-panel");
      if (panel) panel.classList.toggle("open");
      return;
    }

    const rows = getRows();
    if (!rows.length) return;

    if (ev.key === "j") {
      ev.preventDefault();
      focusRow(focusedIdx + 1);
    } else if (ev.key === "k") {
      ev.preventDefault();
      focusRow(focusedIdx <= 0 ? 0 : focusedIdx - 1);
    } else if (ev.key === "m" && focusedIdx >= 0) {
      ev.preventDefault();
      await toggleRead(rows[focusedIdx]);
    } else if (ev.key === "s" && focusedIdx >= 0) {
      ev.preventDefault();
      await toggleStar(rows[focusedIdx]);
    } else if (ev.key === "c" && focusedIdx >= 0) {
      ev.preventDefault();
      const copyBtn = rows[focusedIdx].querySelector("[data-action='copy-link']");
      if (copyBtn) await copyRowLink(copyBtn);
    } else if (ev.key === "d" && focusedIdx >= 0) {
      const dispatchBtn = rows[focusedIdx].querySelector("[data-action='dispatch-entry']");
      if (dispatchBtn && !dispatchBtn.disabled) {
        ev.preventDefault();
        await dispatchEntry(rows[focusedIdx], dispatchBtn);
      }
    } else if ((ev.key === "Enter" || ev.key === "o") && focusedIdx >= 0) {
      const link = rows[focusedIdx].querySelector("a.entry-title");
      if (link && link.href) {
        ev.preventDefault();
        window.location.href = link.href;
      }
    } else if (ev.key === "v" && focusedIdx >= 0) {
      const link = rows[focusedIdx].querySelector("a[data-original-link]");
      if (link && link.href) {
        ev.preventDefault();
        window.open(link.href, "_blank", "noopener");
      }
    }
  });

  document.addEventListener("submit", async (ev) => {
    const form = ev.target.closest("form.watchlist-edit-form");
    if (!form) return;
    ev.preventDefault();

    const id = form.dataset.watchlistId;
    const submitBtn = form.querySelector("button[type='submit']");
    const errEl = form.querySelector(".edit-error");
    if (errEl) {
      errEl.textContent = "";
      errEl.hidden = true;
    }

    const title = form.querySelector("input[name='title']")?.value.trim() || "";
    const tagRaw = form.querySelector("input[name='tag']")?.value.trim() || "";
    const intervalRaw = form.querySelector("input[name='poll_interval_secs']")?.value.trim() || "";
    const feedUrlRaw = form.querySelector("input[name='feed_url']")?.value.trim() || "";

    const payload = {
      title,
      tag: tagRaw ? tagRaw : null,
      poll_interval_secs: intervalRaw ? Number(intervalRaw) : null,
    };
    if (feedUrlRaw) {
      payload.feed_url = feedUrlRaw;
    }

    if (submitBtn) submitBtn.disabled = true;
    try {
      const resp = await fetch(`/api/v1/watchlists/${id}`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (resp.ok) {
        window.location.reload();
        return;
      }
      let msg = "Failed to update watchlist";
      try {
        const data = await resp.json();
        if (data?.error?.message) msg = data.error.message;
      } catch (_) {}
      if (errEl) {
        errEl.textContent = msg;
        errEl.hidden = false;
      }
    } catch (e) {
      console.error("update watchlist failed", e);
      if (errEl) {
        errEl.textContent = "Network error while saving changes";
        errEl.hidden = false;
      }
    } finally {
      if (submitBtn) submitBtn.disabled = false;
    }
  });

  document.addEventListener("change", (ev) => {
    const el = ev.target.closest("[data-auto-submit]");
    if (el && el.form) {
      el.form.submit();
    }
  });
})();
