// MIMI model picker — grouped by provider, capability-aware.
// The picker never invents capabilities: every chip comes from the Pi model
// object returned by get_available_models (contextWindow, maxTokens, input,
// reasoning, thinkingLevelMap).

import { createFamilyMark } from "./family-mark.js";
import { iconSvg } from "./icons.js";
import {
  formatContextWindow,
  hostOfUrl,
  levelsFromModel,
  modelCapabilities,
  modelMatchesQuery,
  supportsVision,
} from "./model-catalog.js";

let pickerSeq = 0;

function displayLabel(item) {
  return item.label || item.name || item.rawId || item.id || "";
}

function buildSearchable(item) {
  if (item.model) return item.model;
  return {
    name: item.label || "",
    id: item.rawId || item.id || "",
    provider: item.provider || item.badge || "",
  };
}

export function createModelPickerModal({
  modalEl,
  onSelect,
  onRefresh,
  onOpenSettings,
}) {
  const uid = ++pickerSeq;
  let open = false;
  let query = "";
  let activeIndex = 0;
  let items = [];
  let currentId = "";
  let modeLabel = "Pi Agent";
  let refreshing = false;
  let footnote = "";
  let lastFocus = null;

  modalEl.innerHTML = `
    <div class="modal-scrim glass-scrim" data-modal-scrim></div>
    <section class="modal-panel glass-panel model-picker-panel mp-panel" role="dialog" aria-modal="true" aria-labelledby="mp-title-${uid}">
      <header class="mp-head">
        <div class="mp-head-text">
          <h2 class="mp-title" id="mp-title-${uid}">选择模型</h2>
          <p class="mp-sub">切换后立即生效，当前会话的上下文会保留。</p>
        </div>
        <button type="button" class="mp-close" data-picker-close aria-label="关闭">
          ${iconSvg("close", { size: 14 })}
        </button>
      </header>
      <div class="mp-search">
        ${iconSvg("search", { size: 14, className: "mp-search-icon" })}
        <input class="mp-search-input" type="text" placeholder="搜索模型、提供方或能力，如 图片、思考" aria-label="搜索模型" autocomplete="off" spellcheck="false" role="combobox" aria-expanded="true" aria-autocomplete="list" aria-controls="mp-list-${uid}" />
        <button type="button" class="mp-search-clear hidden" aria-label="清除搜索" title="清除搜索">
          ${iconSvg("close", { size: 10 })}
        </button>
      </div>
      <div class="mp-list" id="mp-list-${uid}" role="listbox" aria-label="模型列表" tabindex="0"></div>
      <div class="mp-empty hidden" data-picker-empty></div>
      <footer class="mp-foot">
        <span class="mp-foot-note">${iconSvg("models", { size: 12 })}<span data-picker-count></span></span>
        <span class="mp-foot-actions">
          <button type="button" class="mp-link-btn" data-picker-refresh title="从 Pi 重新读取可用模型">
            ${iconSvg("refresh", { size: 12 })}<span>刷新</span>
          </button>
          <button type="button" class="mp-link-btn" data-picker-settings title="打开模型与提供方设置">
            ${iconSvg("sliders", { size: 12 })}<span>模型设置</span>
          </button>
        </span>
      </footer>
    </section>
  `;

  const scrim = modalEl.querySelector("[data-modal-scrim]");
  const panel = modalEl.querySelector(".model-picker-panel");
  const closeBtn = modalEl.querySelector("[data-picker-close]");
  const searchInput = modalEl.querySelector(".mp-search-input");
  const clearBtn = modalEl.querySelector(".mp-search-clear");
  const listEl = modalEl.querySelector(".mp-list");
  const emptyEl = modalEl.querySelector("[data-picker-empty]");
  const countEl = modalEl.querySelector("[data-picker-count]");
  const refreshBtn = modalEl.querySelector("[data-picker-refresh]");
  const settingsBtn = modalEl.querySelector("[data-picker-settings]");
  let lastCount = { shown: 0, total: 0, groups: 0 };

  function filteredItems() {
    return items.filter((item) => modelMatchesQuery(buildSearchable(item), query));
  }

  /** Group order follows first appearance; the current provider floats first. */
  function orderedItems(filtered) {
    if (!filtered.length) return [];
    const groups = new Map();
    for (const item of filtered) {
      const provider = item.provider || item.badge || "其他";
      if (!groups.has(provider)) groups.set(provider, []);
      groups.get(provider).push(item);
    }
    const list = [...groups.values()];
    const currentIndex = list.findIndex((group) => group.some((item) => item.id === currentId));
    if (currentIndex > 0) list.unshift(...list.splice(currentIndex, 1));
    return list.flat();
  }

  function createChip(label, iconName) {
    const chip = document.createElement("span");
    chip.className = "mp-chip";
    if (iconName) chip.innerHTML = iconSvg(iconName, { size: 10 });
    const text = document.createElement("span");
    text.textContent = label;
    chip.appendChild(text);
    return chip;
  }

  function createRow(item, idx) {
    const selected = item.id === currentId;
    const focused = idx === activeIndex;
    const label = displayLabel(item);
    const model = item.model || null;
    const row = document.createElement("button");
    row.type = "button";
    row.id = `mp-option-${uid}-${idx}`;
    row.className = `mp-row${selected ? " is-current" : ""}${focused ? " is-focused" : ""}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", selected ? "true" : "false");
    row.tabIndex = -1;
    row.dataset.idx = String(idx);
    row.title = [label, item.rawId || item.id].filter(Boolean).join(" · ");

    const mark = createFamilyMark(item.rawId || label, { size: 34 });
    mark.classList.add("mp-row-mark");

    const body = document.createElement("span");
    body.className = "mp-row-body";

    const top = document.createElement("span");
    top.className = "mp-row-top";
    const name = document.createElement("span");
    name.className = "mp-row-name";
    name.textContent = label;
    top.appendChild(name);
    if (selected) {
      const badge = document.createElement("span");
      badge.className = "mp-current-tag";
      badge.innerHTML = `${iconSvg("check", { size: 10 })}<span>当前</span>`;
      top.appendChild(badge);
    }

    const sub = document.createElement("span");
    sub.className = "mp-row-id";
    sub.textContent = item.rawId || item.subtitle || "";

    const chips = document.createElement("span");
    chips.className = "mp-row-chips";
    if (model) {
      const context = formatContextWindow(model.contextWindow);
      if (context) chips.appendChild(createChip(`${context} 上下文`));
      if (model.reasoning === true) {
        const levelCount = levelsFromModel(model).length;
        if (levelCount > 1) chips.appendChild(createChip(`思考 ${levelCount} 档`, "spark"));
        else chips.appendChild(createChip("可调思考", "spark"));
      } else {
        chips.appendChild(createChip("不思考"));
      }
      if (supportsVision(model)) chips.appendChild(createChip("图片", "image"));
    } else {
      for (const cap of modelCapabilities(null)) {
        chips.appendChild(createChip(cap));
      }
      if (item.subtitle) {
        const subText = document.createElement("span");
        subText.className = "mp-row-sub";
        subText.textContent = item.subtitle;
        chips.appendChild(subText);
      }
    }

    body.append(top, sub, chips);

    const end = document.createElement("span");
    end.className = "mp-row-end";
    end.innerHTML = selected
      ? `${iconSvg("check", { size: 15 })}`
      : `${iconSvg("chevronRight", { size: 13 })}`;

    row.append(mark, body, end);

    row.addEventListener("mouseenter", () => {
      if (activeIndex === idx) return;
      activeIndex = idx;
      syncActiveRow();
    });
    row.addEventListener("focus", () => {
      if (activeIndex === idx) return;
      activeIndex = idx;
      syncActiveRow();
    });
    row.addEventListener("click", () => choose(item));
    return row;
  }

  function syncActiveRow() {
    const rows = listEl.querySelectorAll(".mp-row");
    for (const row of rows) {
      const isActive = row.dataset.idx === String(activeIndex);
      row.classList.toggle("is-focused", isActive);
      if (isActive) {
        searchInput.setAttribute("aria-activedescendant", row.id);
        row.scrollIntoView({ block: "nearest" });
      }
    }
    if (!rows.length) searchInput.removeAttribute("aria-activedescendant");
  }

  function renderEmpty(filtered) {
    emptyEl.innerHTML = "";
    emptyEl.classList.remove("hidden");
    listEl.classList.add("hidden");
    emptyEl.className = "mp-empty";
    emptyEl.innerHTML = `<div class="mp-empty-icon">${iconSvg(query ? "search" : "models", { size: 22 })}</div>`;
    const title = document.createElement("div");
    title.className = "mp-empty-title";
    title.textContent = query ? "没有找到匹配的模型" : "暂无可用模型";
    const detail = document.createElement("div");
    detail.className = "mp-empty-detail";
    detail.textContent = query
      ? `没有模型匹配“${query.trim()}”。试试模型名称、提供方，或 图片 / 思考 等能力词。`
      : "确认模型服务正在运行，或在模型设置中配置提供方与 API Key。";
    emptyEl.append(title, detail);
    const actions = document.createElement("div");
    actions.className = "mp-empty-actions";
    if (query) {
      const clear = document.createElement("button");
      clear.type = "button";
      clear.className = "mp-btn mp-btn-primary";
      clear.textContent = "清除搜索";
      clear.addEventListener("click", () => resetQuery());
      actions.appendChild(clear);
    }
    const settings = document.createElement("button");
    settings.type = "button";
    settings.className = query ? "mp-btn" : "mp-btn mp-btn-primary";
    settings.textContent = "打开模型设置";
    settings.addEventListener("click", () => {
      close();
      onOpenSettings?.();
    });
    actions.appendChild(settings);
    emptyEl.appendChild(actions);
  }

  function renderList() {
    const filtered = filteredItems();
    const ordered = orderedItems(filtered);
    lastCount = {
      shown: ordered.length,
      total: items.length,
      groups: new Set(ordered.map((i) => i.provider || i.badge || "其他")).size,
    };

    clearBtn.classList.toggle("hidden", !query);
    countEl.textContent = query
      ? `${ordered.length} / ${items.length} 个模型`
      : `${items.length} 个模型 · ${new Set(items.map((i) => i.provider || i.badge || "其他")).size} 个提供方`;

    if (!ordered.length) {
      activeIndex = 0;
      listEl.innerHTML = "";
      renderEmpty(filtered);
      return;
    }

    emptyEl.classList.add("hidden");
    emptyEl.innerHTML = "";
    listEl.classList.remove("hidden");
    listEl.innerHTML = "";
    if (activeIndex < 0 || activeIndex >= ordered.length) activeIndex = 0;

    let lastProvider = null;
    ordered.forEach((item, idx) => {
      const provider = item.provider || item.badge || "其他";
      if (provider !== lastProvider) {
        lastProvider = provider;
        const head = document.createElement("div");
        head.className = "mp-group-head";
        const name = document.createElement("span");
        name.className = "mp-group-name";
        name.textContent = provider;
        head.appendChild(name);
        const host = item.host || hostOfUrl(item.model?.baseUrl || "");
        if (host) {
          const hostEl = document.createElement("span");
          hostEl.className = "mp-group-host";
          hostEl.textContent = host;
          head.appendChild(hostEl);
        }
        const count = document.createElement("span");
        count.className = "mp-group-count";
        count.textContent = String(ordered.filter((x) => (x.provider || x.badge || "其他") === provider).length);
        head.appendChild(count);
        listEl.appendChild(head);
      }
      listEl.appendChild(createRow(item, idx));
    });

    syncActiveRow();
  }

  function resetQuery() {
    query = "";
    searchInput.value = "";
    activeIndex = 0;
    clearBtn.classList.add("hidden");
    renderList();
    listEl.scrollTop = 0;
    searchInput.focus({ preventScroll: true });
  }

  function selectIndex(idx) {
    const ordered = orderedItems(filteredItems());
    const item = ordered[idx];
    if (item) choose(item);
  }

  function choose(item) {
    close();
    if (item.id !== currentId) onSelect?.(item.id);
  }

  function openModal({ models = [], selectedId = "", mode = "Pi Agent" } = {}) {
    items = models;
    currentId = selectedId;
    modeLabel = mode;
    query = "";
    footnote = "";
    refreshing = false;
    searchInput.value = "";
    searchInput.placeholder = `搜索模型、提供方或能力，如 图片、思考`;
    activeIndex = Math.max(0, items.findIndex((m) => m.id === selectedId));
    lastFocus = document.activeElement;
    open = true;
    modalEl.classList.remove("hidden");
    scrim.classList.remove("animate-backdrop-out");
    scrim.classList.add("animate-backdrop-in");
    panel.classList.remove("animate-modal-out");
    panel.classList.add("animate-modal-in");
    renderList();
    requestAnimationFrame(() => {
      searchInput.focus({ preventScroll: true });
      const current = listEl.querySelector(".is-current");
      current?.scrollIntoView({ block: "nearest" });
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
    if (lastFocus && typeof lastFocus.focus === "function") {
      try {
        lastFocus.focus({ preventScroll: true });
      } catch {
        // The trigger may have been removed from the DOM; ignore.
      }
    }
  }

  scrim.addEventListener("click", close);
  closeBtn.addEventListener("click", close);
  clearBtn.addEventListener("click", () => resetQuery());
  searchInput.addEventListener("input", () => {
    query = searchInput.value;
    activeIndex = 0;
    renderList();
    listEl.scrollTop = 0;
  });

  searchInput.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const ordered = orderedItems(filteredItems());
    if (!ordered.length) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = (activeIndex + 1) % ordered.length;
      syncActiveRow();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = (activeIndex - 1 + ordered.length) % ordered.length;
      syncActiveRow();
    } else if (event.key === "Home") {
      event.preventDefault();
      activeIndex = 0;
      syncActiveRow();
    } else if (event.key === "End") {
      event.preventDefault();
      activeIndex = ordered.length - 1;
      syncActiveRow();
    } else if (event.key === "Enter") {
      event.preventDefault();
      selectIndex(activeIndex);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  });

  listEl.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = Math.min(orderedItems(filteredItems()).length - 1, activeIndex + 1);
      syncActiveRow();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = Math.max(0, activeIndex - 1);
      syncActiveRow();
    } else if (event.key === "Enter") {
      event.preventDefault();
      selectIndex(activeIndex);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  });

  // Simple focus trap while open (search ↔ list ↔ footer).
  modalEl.addEventListener("keydown", (event) => {
    if (!open || event.key !== "Tab") return;
    const focusables = [
      searchInput,
      ...(query ? [clearBtn] : []),
      listEl,
      refreshBtn,
      settingsBtn,
      closeBtn,
    ].filter((el) => el && !el.classList.contains("hidden") && !el.disabled);
    if (!focusables.length) return;
    const current = document.activeElement;
    const index = focusables.indexOf(current);
    let next = index;
    if (event.shiftKey) next = index <= 0 ? focusables.length - 1 : index - 1;
    else next = index < 0 || index >= focusables.length - 1 ? 0 : index + 1;
    event.preventDefault();
    focusables[next].focus({ preventScroll: true });
  });

  document.addEventListener("keydown", (event) => {
    if (!open) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopImmediatePropagation();
      close();
    }
  });

  refreshBtn.addEventListener("click", async () => {
    if (refreshing) return;
    refreshing = true;
    refreshBtn.disabled = true;
    refreshBtn.classList.add("is-busy");
    const label = refreshBtn.querySelector("span");
    const previousLabel = label ? label.textContent : "";
    if (label) label.textContent = "同步中…";
    countEl.textContent = "正在刷新可用模型…";
    try {
      const result = await onRefresh?.();
      if (result && Array.isArray(result.models)) {
        items = result.models;
        if (result.selectedId) currentId = result.selectedId;
        activeIndex = Math.max(0, orderedItems(filteredItems()).findIndex((m) => m.id === currentId));
        if (activeIndex < 0) activeIndex = 0;
        renderList();
      }
    } catch (error) {
      footnote = `刷新失败：${String(error?.message || error || "未知错误")}`;
      toastInFooter(footnote);
    } finally {
      refreshing = false;
      refreshBtn.disabled = false;
      refreshBtn.classList.remove("is-busy");
      if (label) label.textContent = previousLabel || "刷新";
    }
  });

  function toastInFooter(text) {
    const note = document.createElement("div");
    note.className = "mp-footnote";
    note.textContent = text;
    panel.appendChild(note);
    window.setTimeout(() => note.remove(), 4200);
  }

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
