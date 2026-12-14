// MIMI global ⌘K Command Palette modal.

import { createFamilyMark } from "./family-mark.js";
import { iconSvg } from "./icons.js";

export function createGlobalCommandModal({ modalEl, getItems }) {
  let open = false;
  let query = "";
  let activeIndex = 0;
  let allItems = [];

  modalEl.innerHTML = `
    <div class="modal-scrim glass-scrim-soft" data-cmd-scrim></div>
    <div class="cmd-modal-panel glass-panel" role="dialog" aria-modal="true" aria-label="命令面板">
      <div class="cmd-search-bar">
        ${iconSvg("search", { size: 16, className: "cmd-search-icon" })}
        <input class="cmd-search-input" type="text" placeholder="搜索操作、模型、Pi 技能或命令…" autocomplete="off" spellcheck="false" />
        <kbd class="cmd-esc-kbd">Esc</kbd>
      </div>
      <div class="cmd-list" role="listbox" aria-label="命令列表"></div>
      <div class="cmd-foot">
        <span>↑↓ 选择 · Enter 执行</span>
        <span class="cmd-count num"></span>
      </div>
    </div>
  `;

  const scrim = modalEl.querySelector("[data-cmd-scrim]");
  const panel = modalEl.querySelector(".cmd-modal-panel");
  const input = modalEl.querySelector(".cmd-search-input");
  const listEl = modalEl.querySelector(".cmd-list");
  const countEl = modalEl.querySelector(".cmd-count");

  function filteredItems() {
    const needle = query.trim().toLowerCase();
    if (!needle) return allItems;
    const tokens = needle.split(/\s+/).filter(Boolean);
    return allItems.filter((item) => {
      const hay = `${item.label} ${item.subtitle || ""} ${item.keywords || ""}`.toLowerCase();
      return tokens.every((t) => hay.includes(t));
    });
  }

  function render() {
    const filtered = filteredItems();
    if (activeIndex >= filtered.length) activeIndex = Math.max(0, filtered.length - 1);
    countEl.textContent = `${filtered.length} 项`;
    listEl.innerHTML = "";

    if (!filtered.length) {
      const empty = document.createElement("div");
      empty.className = "cmd-empty";
      empty.textContent = "没有找到匹配的命令或模型";
      listEl.appendChild(empty);
      return;
    }

    const groupOrder = [];
    const groups = new Map();
    filtered.forEach((item, index) => {
      const g = item.group || "快捷操作";
      if (!groups.has(g)) {
        groups.set(g, []);
        groupOrder.push(g);
      }
      groups.get(g).push({ item, index });
    });

    for (const groupName of groupOrder) {
      const section = document.createElement("div");
      section.className = "cmd-group";

      const head = document.createElement("div");
      head.className = "cmd-group-title";
      head.textContent = groupName;
      section.appendChild(head);

      for (const { item, index } of groups.get(groupName)) {
        const selected = index === activeIndex;
        const row = document.createElement("button");
        row.type = "button";
        row.className = `cmd-row tactile${selected ? " is-selected" : ""}`;
        row.dataset.idx = String(index);
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", selected ? "true" : "false");

        if (item.modelId) {
          row.appendChild(createFamilyMark(item.modelId, { size: 22 }));
        } else if (item.icon) {
          const iconWrap = document.createElement("span");
          iconWrap.className = "cmd-row-icon";
          iconWrap.innerHTML = iconSvg(item.icon, { size: 14 });
          row.appendChild(iconWrap);
        }

        const textWrap = document.createElement("div");
        textWrap.className = "cmd-row-text";
        const label = document.createElement("div");
        label.className = "cmd-row-label";
        label.textContent = item.label;
        textWrap.appendChild(label);
        if (item.subtitle) {
          const sub = document.createElement("div");
          sub.className = "cmd-row-sub";
          sub.textContent = item.subtitle;
          textWrap.appendChild(sub);
        }
        row.appendChild(textWrap);

        if (item.active) {
          const check = document.createElement("span");
          check.className = "cmd-row-check";
          check.innerHTML = iconSvg("check", { size: 13 });
          row.appendChild(check);
        }
        if (item.shortcut) {
          const kbd = document.createElement("kbd");
          kbd.className = "cmd-row-kbd";
          kbd.textContent = item.shortcut;
          row.appendChild(kbd);
        }

        row.addEventListener("mouseenter", () => {
          activeIndex = index;
          for (const el of listEl.querySelectorAll(".cmd-row")) {
            el.classList.toggle("is-selected", el.dataset.idx === String(index));
          }
        });
        row.addEventListener("click", () => {
          close();
          item.run?.();
        });

        section.appendChild(row);
      }

      listEl.appendChild(section);
    }
  }

  function openModal() {
    allItems = typeof getItems === "function" ? getItems() : [];
    query = "";
    activeIndex = 0;
    input.value = "";
    open = true;
    modalEl.classList.remove("hidden");
    scrim.classList.remove("animate-backdrop-out");
    scrim.classList.add("animate-backdrop-in");
    panel.classList.remove("animate-modal-out");
    panel.classList.add("animate-modal-in");
    render();
    requestAnimationFrame(() => input.focus());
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
  input.addEventListener("input", () => {
    query = input.value;
    activeIndex = 0;
    render();
  });
  input.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    const filtered = filteredItems();
    if (!filtered.length) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = (activeIndex + 1) % filtered.length;
      render();
      listEl.querySelector(`[data-idx="${activeIndex}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = (activeIndex - 1 + filtered.length) % filtered.length;
      render();
      listEl.querySelector(`[data-idx="${activeIndex}"]`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter") {
      event.preventDefault();
      const chosen = filtered[activeIndex];
      if (chosen) {
        close();
        chosen.run?.();
      }
    }
  });

  return {
    open: openModal,
    close,
    isOpen: () => open,
  };
}
