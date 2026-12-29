(function () {
  "use strict";

  const localTimeFmt =
    typeof Intl !== "undefined" && Intl.DateTimeFormat
      ? new Intl.DateTimeFormat(undefined, {
          year: "numeric",
          month: "short",
          day: "numeric",
          hour: "numeric",
          minute: "2-digit",
          timeZoneName: "short",
        })
      : null;

  function formatLocalTimes(root) {
    if (!localTimeFmt) return;
    const scope = root || document;
    const nodes = scope.querySelectorAll("time[datetime]");
    for (const el of nodes) {
      const raw = el.getAttribute("datetime");
      if (!raw) continue;
      const d = new Date(raw);
      if (Number.isNaN(d.getTime())) continue;
      const formatted = localTimeFmt.format(d);
      el.title = formatted;
      if (el.dataset.timeFormat === "full") {
        el.textContent = formatted;
      }
    }
  }

  formatLocalTimes(document);
  document.addEventListener("htmx:afterSwap", (ev) => {
    formatLocalTimes(ev.detail && ev.detail.target ? ev.detail.target : document);
  });

  async function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return;
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.className = "sr-only";
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    try {
      document.execCommand("copy");
    } finally {
      document.body.removeChild(ta);
    }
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

  document.addEventListener("click", async (ev) => {
    const target = ev.target.closest("[data-action]");
    if (!target) return;

    const action = target.dataset.action;

    if (action === "copy-link") {
      if (ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) {
        return;
      }
      ev.preventDefault();
      await copyRowLink(target);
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
      if (editRow) editRow.hidden = true;
      return;
    }

    if (action === "toggle-kbd") {
      ev.preventDefault();
      const panel = document.getElementById("kbd-panel");
      if (panel) panel.classList.toggle("open");
    }
  });

  // Keyboard navigation on entries list (j/k/Enter/o/v/m/s/c/d/?)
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
      rows[focusedIdx].querySelector("[data-action='toggle-read']")?.click();
    } else if (ev.key === "s" && focusedIdx >= 0) {
      ev.preventDefault();
      rows[focusedIdx].querySelector("[data-action='toggle-star']")?.click();
    } else if (ev.key === "c" && focusedIdx >= 0) {
      ev.preventDefault();
      const copyBtn = rows[focusedIdx].querySelector("[data-action='copy-link']");
      if (copyBtn) await copyRowLink(copyBtn);
    } else if (ev.key === "d" && focusedIdx >= 0) {
      const dispatchBtn = rows[focusedIdx].querySelector("[data-action='dispatch-entry']");
      if (dispatchBtn && !dispatchBtn.disabled) {
        ev.preventDefault();
        dispatchBtn.click();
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

  document.addEventListener("change", (ev) => {
    const el = ev.target.closest("[data-auto-submit]");
    if (el && el.form) {
      el.form.submit();
    }
  });
})();
