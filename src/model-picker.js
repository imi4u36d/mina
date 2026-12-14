// MIMI searchable Model Picker modal for Pi Agent.

import { createFamilyMark } from "./family-mark.js";
import { iconSvg } from "./icons.js";

function shortModelName(id) {
  if (!id) return "";
  const parts = String(id).split("/");
  return parts.length > 1 ? parts[parts.length - 1] : id;
}

export function createModelPickerModal({
  modalEl,
  onSelect,
  onRefresh,
  onOpenSettings,
}) {
  let open = false;
  let query = "";
  let activeIndex = 0;
  let items = [];
  let currentId = "";
  let modeLabel = "Pi Agent";

  modalEl.innerHTML = `
    <div class="modal-scrim glass-scrim" data-modal-scrim></div>
    <div class="modal-panel glass-panel model-picker-panel" role="dialog" aria-modal="true" aria-label="选择模型">
      <div class="modal-head">
        <h2 class="modal-title">选择模型</h2>
        <button type="button" class="icon-btn" data-picker-close aria-label="关闭">
          ${iconSvg("close", { size: 15 })}
        </button>
      </div>
      <div class="picker-search-wrap">
        ${iconSvg("search", { size: 14, className: "picker-search-icon" })}
        <input class="picker-search-input" type="text" placeholder="搜索模型名称或提供方…" autocomplete="off" spellcheck="false" />
        <button type="button" class="picker-search-clear hidden" aria-label="清除搜索">
          ${iconSvg("close", { size: 11 })}
        </button>
      </div>
      <div class="picker-list" role="listbox" aria-label="模型列表"></div>
      <div class="picker-foot">
        <button type="button" class="btn btn-sm" data-picker-refresh>
          ${iconSvg("refresh", { size: 13 })}
          <span>刷新模型</span>
        </button>
        <button type="button" class="btn btn-sm btn-ghost" data-picker-settings>
          ${iconSvg("sliders", { size: 13 })}
          <span>管理模型服务</span>
        </button>
      </div>
    </div>
  `;

  const scrim = modalEl.querySelector("[data-modal-scrim]");
  const panel = modalEl.querySelector(".model-picker-panel");
  const closeBtn = modalEl.querySelector("[data-picker-close]");
  const searchInput = modalEl.querySelector(".picker-search-input");
  const clearBtn = modalEl.querySelector(".picker-search-clear");
  const listEl = modalEl.querySelector(".picker-list");
  const refreshBtn = modalEl.querySelector("[data-picker-refresh]");
  const settingsBtn = modalEl.querySelector("[data-picker-settings]");

  function filteredItems() {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    const tokens = q.split(/\s+/).filter(Boolean);
    return items.filter((item) => {
      const hay = `${item.label} ${item.subtitle || ""} ${item.id}`.toLowerCase();
      return tokens.every((t) => hay.includes(t));
    });
  }

  function renderList() {
    const filtered = filteredItems();
    clearBtn.classList.toggle("hidden", !query);
    if (activeIndex >= filtered.length) activeIndex = Math.max(0, filtered.length - 1);

    listEl.innerHTML = "";
    if (!filtered.length) {
      const empty = document.createElement("div");
      empty.className = "picker-empty";
      empty.innerHTML = `
        <div class="picker-empty-icon">${iconSvg("models", { size: 22 })}</div>
        <div class="picker-empty-title">${query ? "没有匹配的模型" : "暂无可用模型"}</div>
        <div class="picker-empty-detail">${query ? "换个关键词试试，或清空搜索查看全部。" : "请确认模型服务已运行，或在设置中配置模型端点 / API Key。"}</div>
      `;
      listEl.appendChild(empty);
      return;
    }

    filtered.forEach((item, idx) => {
      const selected = item.id === currentId;
      const focused = idx === activeIndex;
      const row = document.createElement("button");
      row.type = "button";
      row.className = `picker-row tactile${selected ? " is-selected" : ""}${focused ? " is-focused" : ""}`;
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", selected ? "true" : "false");
      row.dataset.idx = String(idx);

      const mark = createFamilyMark(item.rawId || item.label, { size: 32 });
      const info = document.createElement("div");
      info.className = "picker-row-info";

      const titleRow = document.createElement("div");
      titleRow.className = "picker-row-title-line";
      const title = document.createElement("span");
      title.className = "picker-row-title";
      title.textContent = shortModelName(item.label);
      titleRow.appendChild(title);
      if (item.badge) {
        const badge = document.createElement("span");
        badge.className = "pill pill-neutral";
        badge.textContent = item.badge;
        titleRow.appendChild(badge);
      }

      const sub = document.createElement("div");
      sub.className = "picker-row-sub";
      sub.textContent = item.subtitle || item.rawId || item.id;

      info.append(titleRow, sub);
      row.append(mark, info);

      if (selected) {
        const check = document.createElement("span");
        check.className = "picker-row-check";
        check.innerHTML = iconSvg("check", { size: 14 });
        row.appendChild(check);
      } else {
        const hint = document.createElement("span");
        hint.className = "picker-row-hint";
        hint.textContent = "选择";
        row.appendChild(hint);
      }

      row.addEventListener("mouseenter", () => {
        activeIndex = idx;
        for (const el of listEl.children) {
          el.classList.toggle("is-focused", el.dataset.idx === String(idx));
        }
      });
      row.addEventListener("click", () => {
        close();
        onSelect?.(item.id);
      });

      listEl.appendChild(row);
    });
  }

  function openModal({ models = [], selectedId = "", mode = "Pi Agent" } = {}) {
    items = models;
    currentId = selectedId;
    modeLabel = mode;
    query = "";
    activeIndex = Math.max(0, items.findIndex((m) => m.id === selectedId));
    searchInput.value = "";
    open = true;
    modalEl.classList.remove("hidden");
    scrim.classList.remove("animate-backdrop-out");
    scrim.classList.add("animate-backdrop-in");
    panel.classList.remove("animate-modal-out");
    panel.classList.add("animate-modal-in");
    renderList();
    requestAnimationFrame(() => {
      searchInput.focus();
      const sel = listEl.querySelector(".is-selected");
      sel?.scrollIntoView({ block: "nearest" });
    });
  }

  function close() {
    if (!open) return;
    open = false;
    scrim.classList.remove("animate-backdrop-in");
    scrim.classList.add("animate-backdrop-out");
    panel.classList.remove("animate-modal-in");
    panel.classList.add("animate-modal-out");
    window.setTimeout(() => {
      if (!open) modalEl.classList.add("hidden");
    }, 160);
  }

  scrim.addEventListener("click", close);
  closeBtn.addEventListener("click", close);
  clearBtn.addEventListener("click", () => {
    query = "";
    searchInput.value = "";
    activeIndex = 0;
    renderList();
    searchInput.focus();
  });
  searchInput.addEventListener("input", () => {
    query = searchInput.value;
    activeIndex = 0;
    renderList();
  });
  searchInput.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const filtered = filteredItems();
    if (!filtered.length) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = (activeIndex + 1) % filtered.length;
      renderList();
      listEl.querySelector(`[data-idx="${activeIndex}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = (activeIndex - 1 + filtered.length) % filtered.length;
      renderList();
      listEl.querySelector(`[data-idx="${activeIndex}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter") {
      event.preventDefault();
      const chosen = filtered[activeIndex];
      if (chosen) {
        close();
        onSelect?.(chosen.id);
      }
    }
  });
  refreshBtn.addEventListener("click", () => {
    close();
    onRefresh?.();
  });
  settingsBtn.addEventListener("click", () => {
    close();
    onOpenSettings?.();
  });

  return {
    open: openModal,
    close,
    isOpen: () => open,
  };
}
