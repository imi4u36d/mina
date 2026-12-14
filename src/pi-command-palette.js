/**
 * Slash-command palette for the composer.
 *
 * Pi exposes commands over RPC (`get_commands`) as
 * `{ name, description, source: "extension"|"prompt"|"skill", sourceInfo }`.
 * This module renders them as a floating listbox above the composer and owns
 * only presentation + keyboard navigation. Selecting a command hands the
 * original object to `onSelect`; insertion/sending stays with the caller.
 */

let paletteSeq = 0;

export function createCommandPalette({ container, onSelect } = {}) {
  if (!container) throw new Error("createCommandPalette: container is required");

  const root = document.createElement("div");
  root.className = "command-palette hidden";
  root.id = `command-palette-${++paletteSeq}`;
  root.setAttribute("role", "listbox");
  root.setAttribute("aria-label", "命令");

  let commands = [];
  let filtered = [];
  let activeIndex = 0;
  let filterText = "";
  let visible = false;
  let destroyed = false;

  let ariaOwner = null;
  let anchorChanged = false;
  let originalAnchorPosition = "";

  container.appendChild(root);

  // The palette anchors to `container`; make a statically positioned host an
  // anchor instead of relying on an unrelated ancestor. Restored in destroy().
  function ensureAnchor() {
    if (anchorChanged) return;
    if (getComputedStyle(container).position !== "static") return;
    originalAnchorPosition = container.style.position;
    container.style.position = "relative";
    anchorChanged = true;
  }

  function captureAriaOwner(element = document.activeElement) {
    if (ariaOwner) return;
    if (!element || element === root || !container.contains(element)) return;
    if (element.tagName !== "TEXTAREA" && element.tagName !== "INPUT") return;
    ariaOwner = element;
    ariaOwner.setAttribute("aria-controls", root.id);
  }

  function releaseAriaOwner() {
    if (!ariaOwner) return;
    ariaOwner.removeAttribute("aria-activedescendant");
    if (ariaOwner.getAttribute("aria-controls") === root.id) {
      ariaOwner.removeAttribute("aria-controls");
    }
    ariaOwner = null;
  }

  function commandName(command) {
    return String(command?.name ?? "").trim();
  }

  function commandDescription(command) {
    return String(command?.description ?? "").trim();
  }

  function commandSource(command) {
    return String(command?.source ?? "").trim().toLowerCase();
  }

  function sourceInfoLabel(command) {
    const info = command?.sourceInfo;
    if (!info) return "";
    if (typeof info === "string") return info;
    if (typeof info !== "object") return "";
    return String(info.path || info.source || info.scope || "");
  }

  function buildRow(command, index) {
    const row = document.createElement("div");
    row.className = "command-row";
    row.id = `${root.id}-opt-${index}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", "false");
    row.dataset.index = String(index);

    const name = document.createElement("span");
    name.className = "command-name";
    const rawName = commandName(command);
    name.textContent = rawName ? `/${rawName}` : "/";
    name.title = rawName ? `/${rawName}` : "";

    const desc = document.createElement("span");
    desc.className = "command-desc";
    const rawDesc = commandDescription(command);
    desc.textContent = rawDesc;
    if (rawDesc) desc.title = rawDesc;

    const source = document.createElement("span");
    source.className = "command-source";
    const rawSource = commandSource(command);
    source.textContent = rawSource;
    if (rawSource) source.dataset.source = rawSource;
    else source.hidden = true;
    const info = sourceInfoLabel(command);
    if (info) source.title = info;

    row.append(name, desc, source);

    row.addEventListener("mouseenter", () => {
      if (visible) setActive(index);
    });
    // Keep focus in the composer textarea: never let a row start a focus or
    // text-selection interaction.
    row.addEventListener("mousedown", (event) => event.preventDefault());
    row.addEventListener("click", () => select(index));

    return row;
  }

  function render() {
    const fragment = document.createDocumentFragment();
    for (let index = 0; index < filtered.length; index += 1) {
      fragment.appendChild(buildRow(filtered[index], index));
    }

    if (filtered.length) {
      root.replaceChildren(fragment);
      setActive(0);
      return;
    }

    const empty = document.createElement("div");
    empty.className = "command-empty";
    empty.setAttribute("role", "presentation");
    empty.textContent = commands.length ? "没有匹配的命令" : "暂无可用的命令";
    root.replaceChildren(empty);
    root.removeAttribute("aria-activedescendant");
    if (ariaOwner) ariaOwner.removeAttribute("aria-activedescendant");
  }

  function setActive(index) {
    if (!filtered.length) return;
    activeIndex = ((index % filtered.length) + filtered.length) % filtered.length;

    const rows = root.querySelectorAll(".command-row");
    for (let i = 0; i < rows.length; i += 1) {
      const isActive = i === activeIndex;
      rows[i].classList.toggle("is-active", isActive);
      rows[i].setAttribute("aria-selected", isActive ? "true" : "false");
    }

    const row = rows[activeIndex];
    if (!row) return;

    root.setAttribute("aria-activedescendant", row.id);
    if (ariaOwner?.isConnected) {
      ariaOwner.setAttribute("aria-activedescendant", row.id);
    }

    // Scroll only the palette, never the page.
    const top = row.offsetTop;
    const bottom = top + row.offsetHeight;
    if (top < root.scrollTop) {
      root.scrollTop = Math.max(0, top - 4);
    } else if (bottom > root.scrollTop + root.clientHeight) {
      root.scrollTop = bottom - root.clientHeight + 4;
    }
  }

  function applyFilter() {
    const query = filterText.trim().toLowerCase();
    if (!query) {
      filtered = commands.slice();
    } else {
      filtered = commands.filter((command) => {
        return (
          commandName(command).toLowerCase().includes(query) ||
          commandDescription(command).toLowerCase().includes(query)
        );
      });
    }
    render();
  }

  function select(index) {
    const command = filtered[index];
    if (!command) return;
    close();
    onSelect?.(command);
  }

  function open(nextFilterText = "") {
    if (destroyed) return;
    ensureAnchor();
    filterText = String(nextFilterText ?? "").replace(/^\s*\/+/, "");
    if (!visible) {
      visible = true;
      root.classList.remove("hidden");
      captureAriaOwner();
    }
    applyFilter();
  }

  function close() {
    if (!visible && root.classList.contains("hidden")) return;
    visible = false;
    filterText = "";
    filtered = [];
    activeIndex = 0;
    root.classList.add("hidden");
    root.removeAttribute("aria-activedescendant");
    root.replaceChildren();
    releaseAriaOwner();
  }

  function isOpen() {
    return visible;
  }

  function setCommands(nextCommands) {
    commands = Array.isArray(nextCommands) ? nextCommands.filter(Boolean) : [];
    if (visible) applyFilter();
  }

  function handleKeydown(event) {
    if (!visible || destroyed || event.isComposing) return false;
    if (event.metaKey || event.ctrlKey || event.altKey) return false;
    if (!ariaOwner) captureAriaOwner(event.target);

    const key = event.key;
    if (key === "Escape") {
      event.preventDefault();
      close();
      return true;
    }

    // Shift+Arrow/Enter/Tab stay with the textarea (selection, newline,
    // reverse focus). Only plain keys drive the palette.
    if (event.shiftKey) return false;
    if (!filtered.length) return false;

    if (key === "ArrowDown" || key === "ArrowUp") {
      event.preventDefault();
      setActive(activeIndex + (key === "ArrowDown" ? 1 : -1));
      return true;
    }

    if (key === "Enter" || key === "Tab") {
      event.preventDefault();
      select(activeIndex);
      return true;
    }

    return false;
  }

  function onPointerDown(event) {
    if (!visible) return;
    const target = event.target;
    if (!target || typeof target.nodeType !== "number") return;
    if (root.contains(target) || container.contains(target)) return;
    close();
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    document.removeEventListener("pointerdown", onPointerDown, true);
    close();
    root.remove();
    if (anchorChanged && container.style.position === "relative") {
      container.style.position = originalAnchorPosition;
    }
    anchorChanged = false;
    commands = [];
  }

  document.addEventListener("pointerdown", onPointerDown, true);

  return {
    setCommands,
    open,
    close,
    isOpen,
    handleKeydown,
    destroy,
  };
}
