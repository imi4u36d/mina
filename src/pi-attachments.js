const IMAGE_MIME = /^image\//i;

function readDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error("unexpected FileReader result"));
    };
    reader.onerror = () => reject(reader.error ?? new Error("read failed"));
    reader.readAsDataURL(file);
  });
}

function formatBytes(bytes) {
  const mb = bytes / (1024 * 1024);
  if (mb >= 1) return `${Math.round(mb * 10) / 10} MB`;
  return `${Math.ceil(bytes / 1024)} KB`;
}

function fileDrag(event) {
  const types = event.dataTransfer?.types;
  return Boolean(types && Array.from(types).includes("Files"));
}

export function createAttachments({
  container,
  dropTarget,
  pasteTarget,
  onError,
  maxFiles = 4,
  maxBytes = 8 * 1024 * 1024,
} = {}) {
  const limit = Math.max(0, Math.floor(maxFiles));
  const items = [];
  const bindings = [];
  let enabled = true;
  let destroyed = false;
  let generation = 0;

  const input = document.createElement("input");
  input.type = "file";
  input.accept = "image/*";
  input.multiple = true;
  input.hidden = true;
  document.body.append(input);

  container.classList.add("attachment-strip");
  container.hidden = true;

  const fail = (message) => {
    if (typeof onError === "function") onError(message);
  };

  const listen = (target, type, handler, options) => {
    target.addEventListener(type, handler, options);
    bindings.push([target, type, handler, options]);
  };

  const render = () => {
    const nodes = items.map((item) => {
      const chip = document.createElement("div");
      chip.className = "attachment-chip";

      const thumb = document.createElement("img");
      thumb.className = "attachment-thumb";
      thumb.src = item.previewUrl;
      thumb.alt = item.name || "";
      thumb.title = item.name || "";
      thumb.draggable = false;

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "attachment-remove";
      remove.setAttribute("aria-label", `移除图片 ${item.name}`);
      remove.title = "移除图片";
      remove.textContent = "×";
      remove.addEventListener("click", (event) => {
        event.stopPropagation();
        removeItem(item);
      });

      chip.append(thumb, remove);
      return chip;
    });
    if (items.length > 0 && limit > 0) {
      const count = document.createElement("span");
      count.className = "attachment-count";
      count.textContent = `${items.length}/${limit}`;
      nodes.push(count);
    }
    container.replaceChildren(...nodes);
    container.hidden = items.length === 0;
  };

  const removeItem = (item) => {
    const index = items.indexOf(item);
    if (index === -1) return;
    items.splice(index, 1);
    URL.revokeObjectURL(item.previewUrl);
    render();
  };

  const clear = () => {
    generation += 1;
    for (const item of items) URL.revokeObjectURL(item.previewUrl);
    items.length = 0;
    if (!destroyed) {
      input.value = "";
      render();
    }
  };

  const addFiles = async (incoming) => {
    if (destroyed || !enabled || !incoming) return [];
    const files = Array.from(incoming);
    const gen = generation;
    const added = [];
    let limitReported = false;

    for (const file of files) {
      if (destroyed || !enabled || gen !== generation) break;

      const name = file.name || "image";
      if (!IMAGE_MIME.test(file.type || "")) {
        fail(`仅支持图片文件：${name}`);
        continue;
      }
      if (file.size > maxBytes) {
        fail(`图片超过 ${formatBytes(maxBytes)}：${name}`);
        continue;
      }
      if (items.length >= limit) {
        if (!limitReported) fail(`最多添加 ${limit} 张图片`);
        limitReported = true;
        break;
      }

      let dataUrl;
      try {
        dataUrl = await readDataUrl(file);
      } catch {
        fail(`读取图片失败：${name}`);
        continue;
      }
      if (destroyed || !enabled || gen !== generation) break;

      const comma = dataUrl.indexOf(",");
      if (comma === -1) {
        fail(`读取图片失败：${name}`);
        continue;
      }
      if (items.length >= limit) {
        if (!limitReported) fail(`最多添加 ${limit} 张图片`);
        break;
      }

      const item = {
        type: "image",
        data: dataUrl.slice(comma + 1),
        mimeType: file.type,
        name,
        previewUrl: URL.createObjectURL(file),
      };
      items.push(item);
      added.push(item);
      render();
    }

    return added;
  };

  const handleInputChange = () => {
    const files = input.files ? Array.from(input.files) : [];
    input.value = "";
    if (files.length > 0) addFiles(files);
  };

  const handleDragEnter = (event) => {
    if (!enabled || !fileDrag(event)) return;
    event.preventDefault();
    dropTarget.classList.add("is-dragover");
  };

  const handleDragOver = (event) => {
    if (!enabled || !fileDrag(event)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
    dropTarget.classList.add("is-dragover");
  };

  const handleDragLeave = (event) => {
    if (!enabled) return;
    if (event.relatedTarget && dropTarget.contains(event.relatedTarget)) return;
    dropTarget.classList.remove("is-dragover");
  };

  const handleDrop = (event) => {
    if (!enabled) return;
    dropTarget.classList.remove("is-dragover");
    const files = event.dataTransfer?.files;
    if (!files || files.length === 0) return;
    event.preventDefault();
    addFiles(files);
  };

  const handlePaste = (event) => {
    if (!enabled) return;
    const transfer = event.clipboardData;
    if (!transfer) return;
    const files = [];
    for (const entry of transfer.items ?? []) {
      if (entry.kind !== "file" || !IMAGE_MIME.test(entry.type || "")) continue;
      const file = entry.getAsFile();
      if (file) files.push(file);
    }
    if (files.length === 0) return;
    event.preventDefault();
    addFiles(files);
  };

  listen(input, "change", handleInputChange);
  listen(dropTarget, "dragenter", handleDragEnter);
  listen(dropTarget, "dragover", handleDragOver);
  listen(dropTarget, "dragleave", handleDragLeave);
  listen(dropTarget, "drop", handleDrop);
  listen(pasteTarget, "paste", handlePaste);

  const openPicker = () => {
    if (destroyed || !enabled) return;
    input.value = "";
    input.click();
  };

  const getImages = () =>
    items.map(({ type, data, mimeType, name, previewUrl }) => ({
      type,
      data,
      mimeType,
      name,
      previewUrl,
    }));

  const hasImages = () => items.length > 0;

  const setEnabled = (next) => {
    const value = Boolean(next);
    if (value === enabled) return;
    enabled = value;
    input.disabled = !enabled;
    if (!enabled) {
      clear();
      dropTarget.classList.remove("is-dragover");
    }
  };

  const destroy = () => {
    if (destroyed) return;
    destroyed = true;
    enabled = false;
    clear();
    input.remove();
    dropTarget.classList.remove("is-dragover");
    for (const [target, type, handler, options] of bindings) {
      target.removeEventListener(type, handler, options);
    }
    bindings.length = 0;
    container.replaceChildren();
    container.hidden = true;
  };

  render();

  return { openPicker, addFiles, getImages, hasImages, clear, destroy, setEnabled };
}
