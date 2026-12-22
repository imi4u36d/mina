// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type CSSProperties,
  type DragEvent,
  type KeyboardEvent,
  type RefObject,
} from "react";

import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { ChatSidebar } from "../components/ChatSidebar";
import { Icon } from "../components/Icon";
import { MarkdownView } from "../components/Markdown";
import { ModelThinkingPicker } from "../components/ModelThinkingPicker";
import {
  PersonaEditorModal,
  resolvePersonaIcon,
} from "../components/PersonaEditorModal";
import { TypedTextarea } from "../components/TypedTextarea";
import {
  AppMark,
  Button,
  Collapsible,
  Input,
  LocalImage,
  Modal,
  Pill,
  Popover,
  PulseDot,
  Segmented,
  Slider,
  Spinner,
  Tag,
  Textarea,
  cx,
  useClickOutside,
  usePresence,
} from "../components/ui";
import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { resolvePersonaId } from "../lib/defaults";
import { classifyDrop, takeAttachmentQuota } from "../lib/drop";
import { copyText, duration, maskToolMarkup, stateLabel } from "../lib/format";
import type {
  AcpPermissionRequest,
  ChatMessage,
  EngineView,
  ModelRow,
  Persona,
  Settings,
} from "../lib/types";
import { useApp, type StreamState } from "../store";

/// 输入框一次最多几张附件：与原生版的视觉输入上限一致。
const MAX_ATTACHMENTS = 4;

/// 有些截图工具会在剪贴板里顺带留一段图片名；只有这种文字才让位给位图，
/// 普通整句正文仍然走正常粘贴。
function looksLikeImageReference(text: string): boolean {
  if (!text || text.includes("\n") || text.length > 260) return false;
  if (text.toLowerCase().startsWith("file://")) return true;
  return /\.(png|jpe?g|gif|webp|heic|heif|tiff?)$/i.test(text);
}

function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error(i18n.t("chat.clipboardImageFailed")));
    reader.readAsDataURL(file);
  });
}

/// WKWebView 的 DOM `File` 只暴露 name/type/size，没有路径（路径收集只活在
/// Tauri 原生拖放 handler 里，`dragDropEnabled: false` 时不参与），拖入的文件
/// 一律走 data URL 落盘后再引用。

/// 只高亮并接收真正能处理的拖放：文件与纯文本。纯 <img> 拖放（uri-list /
/// html）直接忽略，避免把无意义的 asset 地址写进正文。
function hasDroppablePayload(dataTransfer: DataTransfer | null): boolean {
  if (!dataTransfer) return false;
  return dataTransfer.types.includes("Files") || dataTransfer.types.includes("text/plain");
}

export function ChatPage() {
  const { t } = useTranslation();
  // 分开订阅热字段：日志、下载进度和引擎状态不再带动整段对话重渲染。
  const chat = useApp((state) => state.snapshot?.chat);
  const providerEngines = useApp((state) => state.snapshot?.providerEngines) ?? [];
  const engines = providerEngines;
  const personas = useApp((state) => state.snapshot?.personas) ?? [];
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const activeWorkspaceId = useApp((state) => state.activeWorkspaceId);
  const settings = useApp((state) => state.snapshot?.settings);
  const selectedEngineId = useApp((state) => state.selectedEngine);
  const selectedModel = useApp((state) => state.selectedModel);
  const switchModel = useApp((state) => state.switchModel);
  const switchingModel = useApp((state) => state.switchingModel);
  const setPage = useApp((state) => state.setPage);
  const openSettingsSection = useApp((state) => state.openSettingsSection);
  const applyChat = useApp((state) => state.applyChat);
  const startNewChat = useApp((state) => state.startNewChat);
  const send = useApp((state) => state.send);
  const sendAcp = useApp((state) => state.sendAcp);
  const respondPermission = useApp((state) => state.respondPermission);
  const acpPermissions = useApp((state) => state.acpPermissions);
  const generateVideo = useApp((state) => state.generateVideo);
  const stop = useApp((state) => state.stop);
  const toast = useApp((state) => state.toast);
  const draft = useApp((state) => state.composerDraft);
  const setDraft = useApp((state) => state.setComposerDraft);
  const phase = useApp((state) => state.chatPhase);

  const conversation = chat?.conversation ?? [];
  const activeThreadId = chat?.activeThreadId ?? null;
  const activeThread = chat?.threads.find((thread) => thread.id === activeThreadId) ?? null;
  // 对话引擎是 store 级视图状态：Mina 与 code 的会话完全独立，切换只换看
  // 哪份会话列表、输入框走哪个引擎，不再改写会话归属。
  const mode = useApp((state) => state.chatMode);
  const setMode = useApp((state) => state.setChatMode);
  // 快照异步到达、会话被外部切换或引擎归属被改写时，模式跟随活跃会话校正。
  useEffect(() => {
    if (!activeThread) return;
    setMode(activeThread.agent === "omp" ? "omp" : "mina");
  }, [activeThread?.id, activeThread?.agent]);
  const isOmp = mode === "omp";
  const defaultPersonaId = resolvePersonaId(personas, settings?.defaultPersonaId);
  const engine =
    engines.find((row) => row.id === selectedEngineId) ??
    engines.find((row) => row.active) ??
    null;
  const runtime = engine?.runtime;
  const model = selectedModel ?? runtime?.model ?? engine?.lastModel ?? null;
  const activeTurnId = useApp((state) => {
    const found = Object.values(state.streaming).find(
      (stream) => stream.threadId === state.snapshot?.chat.activeThreadId,
    );
    return found?.turnId ?? null;
  });
  const streaming = Boolean(activeTurnId);
  const livePhase = phase && phase.threadId === activeThreadId ? phase.phase : null;

  const [pickerOpen, setPickerOpen] = useState(false);
  const [paramsOpen, setParamsOpen] = useState(false);
  // 侧边栏是页内状态：默认展开；ChatPage 首次进入后常驻，切走页面时开关
  // 状态保留，回来仍是离开时的样子。
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [images, setImages] = useState<string[]>([]);
  // 异步 handler（drop → 落盘）要读最新提交的 images 而不是事件闭包里的值，
  // 否则并发粘贴 / 拖放会算错配额；状态镜像进 ref。
  const imagesRef = useRef(images);
  imagesRef.current = images;
  // 拖放高亮：dragenter/dragleave 会按子元素逐个触发，用深度计数判断拖拽
  // 是否真的离开了输入框。
  const [dropActive, setDropActive] = useState(false);
  const dropDepthRef = useRef(0);
  const [jumpVisible, setJumpVisible] = useState(false);
  const selectedRow = engine?.models.find((row) => row.id === model);
  // Drawing is an app-level capability: the text model decides when a picture
  // is needed and calls `generate_images`; there is no draw mode in the UI.
  const supportsChat = selectedRow?.capabilities.includes("chat") ?? true;
  const videoCapable = Boolean(selectedRow?.capabilities.includes("video"));
  const [videoMode, setVideoMode] = useState(false);
  // Voice replies are a per-conversation switch, not a one-shot mode: every
  // assistant turn in this thread speaks its final answer while it is on.
  const [voiceMode, setVoiceMode] = useState(() => Boolean(activeThread?.voiceReplies));
  const voiceCapable = useMemo(
    () =>
      engines.some((row) =>
        row.models.some((model) =>
          model.capabilities.some(
            (capability) => capability === "speech" || capability === "audio",
          ),
        ),
      ),
    [engines],
  );
  useEffect(() => {
    setVoiceMode(Boolean(activeThread?.voiceReplies));
  }, [activeThreadId, activeThread?.voiceReplies]);
  useEffect(() => {
    if (!voiceCapable) setVoiceMode(false);
  }, [voiceCapable]);
  const [draftPersonaId, setDraftPersonaId] = useState<string>(
    () => resolvePersonaId(personas, activeThread?.personaId, settings?.defaultPersonaId),
  );
  const [personaEditor, setPersonaEditor] = useState<{
    open: boolean;
    target: Persona | null;
    selectOnCreate: boolean;
  }>({ open: false, target: null, selectOnCreate: false });
  // 对话页切走后仍常驻以复用已渲染的 DOM；挂在 body 上的弹层需要手动
  // 复位。侧边栏保持展开，它自己的菜单与弹窗在离开页面时自行复位。
  useEffect(() => {
    let prev = useApp.getState().page;
    return useApp.subscribe((state) => {
      if (state.page === prev) return;
      const leftChat = prev === "chat" && state.page !== "chat";
      prev = state.page;
      if (!leftChat) return;
      setPickerOpen(false);
      setParamsOpen(false);
      setPersonaEditor((current) =>
        current.open
          ? { open: false, target: null, selectOnCreate: false }
          : current,
      );
    });
  }, []);

  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const jumpVisibleRef = useRef(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  /// 最近一次真正派发了 paste 事件的时间。WebKit 在剪贴板只有位图时不会
  /// 派发该事件，⌘V 的兜底据此判断要不要直接读系统剪贴板。
  const pasteEventAt = useRef(0);
  /// Synchronous in-flight latch for the composer. `streaming` only flips after
  /// the sendMessage IPC round trip resolves, so a second Enter inside that
  /// window would post the same message twice.
  const sendingRef = useRef(false);
  const [sending, setSending] = useState(false);

  useEffect(() => {
    // Video is still a mode: only video-only models enter it automatically.
    if (!videoCapable) {
      setVideoMode(false);
    } else if (!supportsChat) {
      setVideoMode(true);
    } else {
      setVideoMode(false);
    }
    // Never carry a media mode into another conversation (or a fresh one).
  }, [videoCapable, supportsChat, engine?.id, model, activeThreadId]);

  const visibleMessages = useMemo(
    () => conversation.filter((message) => message.role !== "tool"),
    [conversation],
  );

  useEffect(() => {
    if (!activeThread || activeThread.messages.length === 0) {
      setDraftPersonaId(
        resolvePersonaId(personas, activeThread?.personaId, settings?.defaultPersonaId),
      );
    }
  }, [
    activeThreadId,
    activeThread?.personaId,
    activeThread?.messages.length,
    personas,
    settings?.defaultPersonaId,
  ]);

  // 语音 / 身份这些开关都存在会话上。如果进入对话页时还没有会话，
  // 先落一个草稿会话，否则这些开关没有地方存，切页后就会被重置。
  const ensuringDraftRef = useRef(false);
  useEffect(() => {
    if (!chat || activeThreadId || ensuringDraftRef.current) return;
    ensuringDraftRef.current = true;
    // null = 明确无项目；agent 缺省跟随当前模式，草稿不会把视图拽回 Mina。
    void useApp
      .getState()
      .startNewChat(null)
      .finally(() => {
        ensuringDraftRef.current = false;
      });
  }, [chat, activeThreadId]);

  useEffect(() => {
    if (stickRef.current) scrollToBottom(scrollRef);
  }, [visibleMessages.length, activeThreadId]);

  // 视口尺寸变化（全屏/缩放窗口、侧边栏开合引起重排）后，原本贴底就保持贴底：
  // 内容随底部输入框一起落位，不出现「内容浮上去、底部留空」的上下位移。
  // 没贴底（在翻历史）时不动，保持阅读位置。
  useEffect(() => {
    const element = scrollRef.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (!stickRef.current) return;
      element.scrollTop = element.scrollHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const focusComposer = () => textareaRef.current?.focus();
    window.addEventListener("mina:focus-composer", focusComposer);
    return () => window.removeEventListener("mina:focus-composer", focusComposer);
  }, []);

  const onScroll = () => {
    const element = scrollRef.current;
    if (!element) return;
    const distance = element.scrollHeight - element.scrollTop - element.clientHeight;
    stickRef.current = distance < 90;
    const nextJump = distance > 240;
    if (nextJump !== jumpVisibleRef.current) {
      jumpVisibleRef.current = nextJump;
      setJumpVisible(nextJump);
    }
  };

  const activePersonaId =
    activeThread && activeThread.messages.length > 0
      ? resolvePersonaId(personas, activeThread.personaId, settings?.defaultPersonaId)
      : resolvePersonaId(
          personas,
          draftPersonaId,
          activeThread?.personaId,
          settings?.defaultPersonaId,
        );
  const activePersona = useMemo(
    () => personas.find((item) => item.id === activePersonaId) ?? null,
    [personas, activePersonaId],
  );

  const handleSelectPersona = async (personaId: string) => {
    if (activeThread && activeThread.messages.length > 0) {
      try {
        const next = await api.setChatPersona(activeThread.id, personaId);
        applyChat(next);
      } catch (error) {
        toast("error", errorMessage(error));
      }
      return;
    }
    setDraftPersonaId(personaId);
    if (activeThread) {
      try {
        const next = await api.setChatPersona(activeThread.id, personaId);
        applyChat(next);
      } catch (error) {
        toast("error", errorMessage(error));
      }
    }
    await useApp.getState().updateSettings({ defaultPersonaId: personaId });
  };

  const toggleVoiceMode = async () => {
    if (!voiceCapable) {
      toast("warning", t("chat.needVoiceModel"));
      return;
    }
    const next = !voiceMode;
    setVoiceMode(next);
    if (!activeThread) return;
    try {
      const nextChat = await api.setChatVoice(activeThread.id, next);
      applyChat(nextChat);
    } catch (error) {
      setVoiceMode(!next);
      toast("error", errorMessage(error));
    }
  };

  /// 切换 omp 会话的权限模式："full" 后后续权限请求由 store 自动放行
  /// （见 acp://permission 处理），开启时提示一次。
  const handleSetPermissionMode = async (mode: "ask" | "full") => {
    if (!activeThread) return;
    if ((activeThread.permissionMode ?? "ask") === mode) return;
    try {
      const nextChat = await api.setChatPermissionMode(activeThread.id, mode);
      applyChat(nextChat);
      if (mode === "full") {
        toast("info", t("chat.ompPermissionFullEnabled"));
      }
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };


  const handleChooseWorkspace = async () => {
    const before = new Set(workspaces.map((workspace) => workspace.path));
    try {
      const list = await api.chooseWorkspace();
      if (!list || !list.length) return;
      const added = list.find((workspace) => !before.has(workspace.path)) ?? list[list.length - 1];
      if (activeThread) {
        const nextChat = await api.moveChat(activeThread.id, added.path);
        applyChat(nextChat);
      } else {
        await startNewChat(added.path);
      }
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // composer 项目选择器作用于当前 omp 会话：切换项目即把会话移到该项目
  // （空草稿同样适用），发送目录、归属提示与选择器始终一致。
  const handleSelectWorkspace = async (path: string | null) => {
    try {
      if (activeThread) {
        applyChat(await api.moveChat(activeThread.id, path));
      } else {
        await startNewChat(path, "omp");
      }
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const doSend = async (text: string, attachments: string[]) => {
    if (sendingRef.current) return;
    sendingRef.current = true;
    setSending(true);
    try {
      const ok = isOmp
        ? await sendAcp(text, attachments)
        : await send(text, attachments, activePersonaId, voiceMode);
      if (ok) {
        setDraft("");
        setImages([]);
        stickRef.current = true;
        requestAnimationFrame(() => scrollToBottom(scrollRef));
      }
    } finally {
      sendingRef.current = false;
      setSending(false);
    }
  };

  const submit = async () => {
    if (sendingRef.current) return;
    const text = draft.trim();
    if (!text && images.length === 0) return;
    if (streaming) return;
    if (isOmp) {
      if (!activeThread?.workspaceId) {
        toast("warning", t("chat.ompNeedWorkspace"));
        return;
      }
      await doSend(text, images);
      return;
    }
    if (videoMode && videoCapable) {
      sendingRef.current = true;
      setSending(true);
      try {
        const ok = await generateVideo(text, images);
        if (ok) {
          setDraft("");
          setImages([]);
          stickRef.current = true;
          // One-shot intent: when a chat model is selected, hand the next
          // message back to it instead of keeping every turn on the video model.
          if (supportsChat) setVideoMode(false);
        }
      } finally {
        sendingRef.current = false;
        setSending(false);
      }
      return;
    }
    if (!engine || !model) {
      toast("warning", t("chat.needModel"));
      return;
    }
    await doSend(text, images);
  };

  // 换行快捷键是 ⌘Enter：先把光标处的选区替换成换行，再按新位置放回光标。
  const insertNewline = () => {
    const area = textareaRef.current;
    const start = area?.selectionStart ?? draft.length;
    const end = area?.selectionEnd ?? draft.length;
    setDraft(`${draft.slice(0, start)}\n${draft.slice(end)}`);
    window.requestAnimationFrame(() => {
      area?.setSelectionRange(start + 1, start + 1);
    });
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent as unknown as { isComposing?: boolean };
    if (native.isComposing) return;
    // ⌘V 后没有 paste 事件 = 剪贴板里只有位图（微信截图），走原生兜底。
    if (
      event.metaKey &&
      !event.shiftKey &&
      !event.altKey &&
      event.key.toLowerCase() === "v"
    ) {
      const started = performance.now();
      window.setTimeout(() => {
        if (pasteEventAt.current >= started) return;
        void pasteFromClipboard();
      }, 90);
    }
    if (event.key === "Enter") {
      event.preventDefault();
      if (event.metaKey) insertNewline();
      else void submit();
    }
  };

  const addImages = async () => {
    try {
      const picked = await api.pickImages();
      if (picked.length) {
        setImages((current) => [...current, ...picked].slice(0, MAX_ATTACHMENTS));
      }
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  /// 给输入框附加图片：WKWebView 的 DOM File 没有路径，一律 data URL 落盘
  /// （与剪贴板粘贴同路）；每次落盘产生新路径，不需要去重。配额读 ref 的最新
  /// 值，截断用 toast 提示，setImages 的函数式更新做最终上限。
  const attachImageFiles = async (files: File[]) => {
    const { taken, truncated } = takeAttachmentQuota(
      files,
      imagesRef.current.length,
      MAX_ATTACHMENTS,
    );
    if (!taken.length) {
      toast("warning", t("chat.maxImages", { count: MAX_ATTACHMENTS }));
      return;
    }
    if (truncated > 0) {
      toast("warning", t("chat.maxImages", { count: MAX_ATTACHMENTS }));
    }
    try {
      const saved: string[] = [];
      for (const file of taken) {
        const dataUrl = await readAsDataUrl(file);
        saved.push(await api.savePastedImage(dataUrl));
      }
      if (!saved.length) return;
      setImages((current) => {
        const next = [...current];
        for (const path of saved) {
          if (next.length >= MAX_ATTACHMENTS) break;
          next.push(path);
        }
        return next;
      });
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  /// 微信 / QQ 截图只把位图放在剪贴板里，没有文件路径。webview 能拿到
  /// File，落盘到支持目录后再走和「添加图片」相同的附件路径。
  const pasteImages = async (event: ClipboardEvent<HTMLTextAreaElement>) => {
    pasteEventAt.current = performance.now();
    const clipboard = event.clipboardData;
    if (!clipboard) return;
    const files = Array.from(clipboard.items)
      .filter((item) => item.kind === "file" && item.type.startsWith("image/"))
      .map((item) => item.getAsFile())
      .filter((file): file is File => Boolean(file));
    if (!files.length) return;
    const text = clipboard.getData("text/plain").trim();
    // 截图工具偶尔顺带写一段文件名；没有正文时按图片处理，有正文就让文字
    // 正常粘贴，避免抢走用户真正想贴的内容。
    if (text && !looksLikeImageReference(text)) return;
    event.preventDefault();
    await attachImageFiles(files);
  };

  /// WebKit 对「只有位图」的剪贴板不派发 paste 事件，⌘V 看起来完全没反应。
  /// 按键后等一小会儿，如果没有任何 paste 事件，就直接读系统剪贴板。
  const pasteFromClipboard = async () => {
    if (images.length >= MAX_ATTACHMENTS) {
      toast("warning", t("chat.maxImages", { count: MAX_ATTACHMENTS }));
      return;
    }
    try {
      const path = await api.pasteImageFromClipboard();
      if (!path) return;
      setImages((current) =>
        current.length >= MAX_ATTACHMENTS ? current : [...current, path],
      );
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  /// 把文字插进输入框的光标 / 选区处，光标移到插入文本之后。
  /// 草稿从 store 取调用时的最新值：drop handler 在 await 落盘之后才调这里，
  /// 闭包值会覆盖 await 期间用户继续输入的内容。
  const insertDraftText = (text: string) => {
    const area = textareaRef.current;
    const current = useApp.getState().composerDraft;
    const start = area?.selectionStart ?? current.length;
    const end = area?.selectionEnd ?? start;
    setDraft(current.slice(0, start) + text + current.slice(end));
    area?.focus();
    const caret = start + text.length;
    // 等 React 把新值写回 textarea 之后再移光标，否则选区会被受控更新重置。
    window.setTimeout(() => {
      const current = textareaRef.current;
      if (current) current.setSelectionRange(caret, caret);
    }, 0);
  };

  const handleComposerDragEnter = (event: DragEvent<HTMLDivElement>) => {
    if (!hasDroppablePayload(event.dataTransfer)) return;
    event.preventDefault();
    dropDepthRef.current += 1;
    setDropActive(true);
  };

  const handleComposerDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (!hasDroppablePayload(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
  };

  const handleComposerDragLeave = () => {
    dropDepthRef.current = Math.max(0, dropDepthRef.current - 1);
    if (dropDepthRef.current === 0) setDropActive(false);
  };

  /// 落点优先级：图片 → 附件；其余文件 → 落盘后路径进正文；纯文本 → 插入光标处。
  const handleComposerDrop = async (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    dropDepthRef.current = 0;
    setDropActive(false);
    const dataTransfer = event.dataTransfer;
    if (!dataTransfer) return;
    const { images: imageFiles, others: otherFiles, text } = classifyDrop(
      Array.from(dataTransfer.files),
      dataTransfer.getData("text/plain"),
    );
    if (imageFiles.length) await attachImageFiles(imageFiles);
    if (otherFiles.length) {
      try {
        const saved: string[] = [];
        for (const file of otherFiles) {
          const dataUrl = await readAsDataUrl(file);
          saved.push(await api.saveDroppedFile(file.name, dataUrl));
        }
        if (saved.length) insertDraftText(saved.join("\n"));
      } catch (error) {
        toast("error", errorMessage(error));
      }
    }
    if (text) {
      insertDraftText(text);
      return;
    }
    if (!imageFiles.length && !otherFiles.length) {
      toast("warning", t("chat.dropUnsupported"));
    }
  };

  const isEmpty = visibleMessages.length === 0;
  useEffect(() => {
    if (isEmpty && jumpVisibleRef.current) {
      jumpVisibleRef.current = false;
      setJumpVisible(false);
    }
  }, [isEmpty, activeThreadId]);

  if (!settings) return null;
  const activeWorkspace = activeThread?.workspaceId
    ? workspaces.find((workspace) => workspace.path === activeThread.workspaceId) ?? null
    : null;
  const workspaceName = activeWorkspace?.name ?? null;
  const workspacePath = activeWorkspace?.path ?? null;
  // 标题只在首轮对话结束后由模型生成；会话开始前页头留空。
  const threadTitle = activeThread?.title?.trim() || "";

  return (
    // 侧边栏贴着对话区左缘展开，和对话内容并排而不是盖在上面：
    // 侧边栏是页内控件，不占全局布局；收起时对话区顶满。
    <div className="relative flex h-full min-h-0">
      <ChatSidebar
        open={sidebarOpen}
        onClose={() => setSidebarOpen(false)}
        agent={isOmp ? "omp" : "mina"}
      />
      <div className="relative flex h-full min-h-0 min-w-0 flex-1 flex-col rounded-[14px] bg-canvas chat-stage-bg">
        {/* 舞台圆角描边层：独立于舞台容器，盖得住顶部渐变层，圆角显形。 */}
        <div
          aria-hidden="true"
          className="stage-ring pointer-events-none absolute inset-0 z-40"
        />
        {/* 页内页头：标题居中；新建与历史合成左侧一组悬浮按钮组：与顶栏页面
            切换同款分段样式（凹槽底座、圆角胶囊、选中格一枚弹簧小药丸），只是
            纵向排列；整组绝对定位，滚动消息时仍留在页头。 */}
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-x-0 top-0 z-10 h-12 rounded-t-[14px] bg-gradient-to-b from-canvas via-canvas/90 to-transparent"
        />
        {threadTitle ? (
          <h2
            className="chat-title-pill pointer-events-none absolute left-1/2 top-2.5 z-20 flex h-[30px] w-max -translate-x-1/2 items-center truncate rounded-full px-3.5 text-center text-[13px] font-semibold tracking-[-0.01em] text-ink"
            style={{ maxWidth: "min(520px, calc(100% - 160px))" }}
          >
            {threadTitle}
          </h2>
        ) : null}
        <div className="chat-toolbar-group absolute left-3 top-2.5 z-30 flex w-[32px] flex-col rounded-full p-[3px]">
          {sidebarOpen ? (
            <span
              aria-hidden="true"
              className="chat-toolbar-thumb absolute left-[3px] top-[29px] h-[26px] w-[26px] rounded-full"
            />
          ) : null}
          <button
            type="button"
            // Mina 会话与项目无关：新建显式不带工作区。code 模式新建目标 =
            // 当前 omp 会话的项目（composer 选择器所显示的值）。
            onClick={() => void startNewChat(isOmp ? activeWorkspaceId : null)}
            title={t("chat.newChatTooltip")}
            aria-label={t("chat.newChatAction")}
            className="relative z-10 flex h-[26px] w-[26px] items-center justify-center rounded-full text-ink3 transition-colors duration-[250ms] hover:text-ink2 tactile"
          >
            <Icon name="compose" size={13} className="shrink-0 opacity-75" />
          </button>
          <button
            type="button"
            onClick={() => setSidebarOpen((value) => !value)}
            title={sidebarOpen ? t("chat.collapseSidebar") : t("chat.sidebar")}
            aria-label={sidebarOpen ? t("chat.collapseSidebar") : t("chat.sidebar")}
            aria-pressed={sidebarOpen}
            className={cx(
              "relative z-10 flex h-[26px] w-[26px] items-center justify-center rounded-full transition-colors duration-[250ms] tactile",
              sidebarOpen ? "text-ink" : "text-ink3 hover:text-ink2",
            )}
          >
            <Icon
              name="clock"
              size={13}
              className={cx(
                "shrink-0 transition-colors duration-[250ms]",
                sidebarOpen ? "text-accent" : "opacity-75",
              )}
            />
          </button>
        </div>
        {isEmpty ? <div className="welcome-glow" aria-hidden="true" /> : null}
      <div
        ref={scrollRef}
        onScroll={onScroll}
        className={cx(
          // 始终预留滚动条轨道：思考展开等导致内容变高时，滚动条只是出现，
          // 不会把整列内容往左挤。左侧补回轨道宽度，内容列才会和下方输入框
          // 共用同一条中线（否则会被轨道挤偏半个滚动条）。
          "chat-scroll overflow-y-scroll",
          isEmpty
            ? "flex flex-auto min-h-0 flex-col items-center justify-end pb-3"
            : "min-h-0 flex-1",
        )}
      >
        {isEmpty ? (
          // 与空态输入框同宽，左右边缘对齐。
          <div className="composer-column composer-column-compact">
            <Welcome threadId={activeThreadId} />
          </div>
        ) : (
          <div className="chat-column pb-6 pt-14">
            {activePersona ? (
              <div className="mb-3 flex flex-wrap items-center justify-center gap-1.5">
                {activePersona ? (
                  <span className="inline-flex h-[22px] items-center gap-1.5 rounded-full border border-accent-line/55 bg-accent-soft/80 px-2.5 text-[11px] font-medium text-accent">
                    {activePersona.identity?.referenceImages?.[0] ? (
                      <LocalImage
                        path={activePersona.identity.referenceImages[0]}
                        className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                      />
                    ) : (
                      <Icon name={resolvePersonaIcon(activePersona.icon)} size={11} />
                    )}
                    {activePersona.name}
                  </span>
                ) : null}
              </div>
            ) : null}
            {visibleMessages.map((message) => {
              if (message.role === "user") {
                return <UserMessage key={message.id} message={message} />;
              }
              const messagePersona =
                (message.personaId
                  ? personas.find((persona) => persona.id === message.personaId)
                  : null) ?? activePersona;
              return (
                <AssistantMessage
                  key={message.id}
                  message={message}
                  turnId={message.id}
                  voiceMode={voiceMode}
                  stage={message.id === activeTurnId ? (livePhase ?? inferPhase(runtime)) : null}
                  activePersona={messagePersona}
                  activePersonaId={activePersona?.id ?? activePersonaId}
                  activeIdentityName={
                    activePersona
                      ? activePersona.identity?.name || activePersona.name
                      : t("chat.persona")
                  }
                  scrollRef={scrollRef}
                  stickRef={stickRef}
                />
              );
            })}
            <div className="h-2" />
          </div>
        )}
      </div>

      <div className={cx("relative shrink-0", isEmpty ? "pb-4 pt-0" : "pb-5 pt-2")}>
        {!isEmpty ? (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-x-0 -top-10 h-10 bg-gradient-to-t from-canvas via-canvas/85 to-transparent"
          />
        ) : null}
        {!isEmpty ? (
          <JumpToBottom
            visible={jumpVisible}
            onClick={() => {
              stickRef.current = true;
              scrollToBottom(scrollRef);
              jumpVisibleRef.current = false;
              setJumpVisible(false);
            }}
          />
        ) : null}

        <div className={cx("composer-column", isEmpty && "composer-column-compact")}>
          <div className="relative">
            <Composer
              value={draft}
              onChange={setDraft}
              onSend={() => void submit()}
              onStop={() => activeTurnId && void stop(activeTurnId)}
              agent={isOmp ? "omp" : "mina"}
              permissionMode={activeThread?.permissionMode ?? "ask"}
              onPermissionModeChange={(mode) => void handleSetPermissionMode(mode)}
              workspaceName={workspaceName}
              workspacePath={workspacePath}
              onSelectWorkspace={(path) => void handleSelectWorkspace(path)}
              onChooseWorkspace={() => void handleChooseWorkspace()}
              onPaste={pasteImages}
              dropActive={dropActive}
              onDragEnter={handleComposerDragEnter}
              onDragOver={handleComposerDragOver}
              onDragLeave={handleComposerDragLeave}
              onDrop={handleComposerDrop}
              streaming={streaming}
              sending={sending}
              engine={engine}
              model={model}
              runtime={runtime}
              switchingModel={Boolean(switchingModel)}
              engines={engines}
              modelPickerOpen={pickerOpen}
              onModelPickerOpenChange={setPickerOpen}
              onPickModel={(pickedEngine, row) =>
                void switchModel(pickedEngine.id, row.id)
              }
              onGoProviders={() => openSettingsSection("providers")}
              images={images}
              onAddImages={() => void addImages()}
              onRemoveImage={(index) => setImages((current) => current.filter((_, at) => at !== index))}
              onOpenParams={() => setParamsOpen(true)}
              textareaRef={textareaRef}
              onKeyDown={onKeyDown}
              thinkingMode={activePersona?.thinkingMode ?? settings.thinkingMode}
              reasoningEffort={activePersona?.reasoningEffort ?? settings.reasoningEffort}
              videoMode={videoMode}
              videoCapable={videoCapable}
              supportsChat={supportsChat}
              onToggleVideoMode={() => setVideoMode((value) => !value)}
              onExitMediaMode={() => setVideoMode(false)}
              voiceMode={voiceMode}
              voiceCapable={voiceCapable}
              onToggleVoiceMode={() => void toggleVoiceMode()}
              onThinkingChange={(mode, effort) => {
                if (activePersona && activePersona.thinkingMode !== null) {
                  void api
                    .updatePersona(activePersona.id, {
                      name: activePersona.name,
                      tagline: activePersona.tagline,
                      icon: activePersona.icon,
                      systemPrompt: activePersona.systemPrompt,
                      temperature: activePersona.temperature,
                      topP: activePersona.topP,
                      topK: activePersona.topK,
                      minP: activePersona.minP,
                      presencePenalty: activePersona.presencePenalty,
                      repetitionPenalty: activePersona.repetitionPenalty,
                      thinkingMode: mode,
                      reasoningEffort:
                        mode === "on"
                          ? (effort ?? activePersona.reasoningEffort ?? settings.reasoningEffort)
                          : null,
                      identity: activePersona.identity,
                    })
                    .then((list) => {
                      const current = useApp.getState().snapshot;
                      if (current) {
                        useApp.setState({ snapshot: { ...current, personas: list } });
                      }
                    })
                    .catch((error) => toast("error", errorMessage(error)));
                  return;
                }
                void useApp.getState().updateSettings({
                  thinkingMode: mode,
                  ...(effort ? { reasoningEffort: effort } : {}),
                });
              }}
              personas={personas}
              activePersona={activePersona}
              defaultPersonaId={defaultPersonaId}
              onSelectPersona={(personaId) => void handleSelectPersona(personaId)}
              onCreatePersona={() =>
                setPersonaEditor({ open: true, target: null, selectOnCreate: true })
              }
              onEditPersona={(persona) =>
                setPersonaEditor({ open: true, target: persona, selectOnCreate: false })
              }
              onOpenPersonaSettings={() => {
                useApp.getState().setSettingsSection("personas");
                setPage("settings");
              }}
            />
          </div>
        </div>
      </div>

      <div
        aria-hidden="true"
        className={cx("chat-stage-spacer", isEmpty && "chat-stage-spacer-active")}
      />

      <ParamsModal
        open={paramsOpen}
        onClose={() => setParamsOpen(false)}
        settings={settings}
        activePersona={activePersona}
        onEditPersona={(persona) => {
          setParamsOpen(false);
          setPersonaEditor({ open: true, target: persona, selectOnCreate: false });
        }}
        onSave={(patch) => void useApp.getState().updateSettings(patch)}
      />

      <PersonaEditorModal
        open={personaEditor.open}
        onClose={() =>
          setPersonaEditor({ open: false, target: null, selectOnCreate: false })
        }
        persona={personaEditor.target}
        settings={settings}
        onSaved={(_list, savedId) => {
          if (personaEditor.selectOnCreate && savedId) {
            void handleSelectPersona(savedId);
          }
        }}
      />

      {acpPermissions.length ? (
        <AcpPermissionModal
          key={`${acpPermissions[0].threadId}:${acpPermissions[0].requestId}`}
          request={acpPermissions[0]}
          onRespond={(optionId) =>
            void respondPermission(
              acpPermissions[0].threadId,
              acpPermissions[0].requestId,
              optionId,
            )
          }
        />
      ) : null}
      </div>
    </div>
  );
}

function AcpPermissionModal({
  request,
  onRespond,
}: {
  request: AcpPermissionRequest;
  onRespond: (optionId: string | null) => void;
}) {
  const { t } = useTranslation();
  return (
    <Modal
      open
      onClose={() => onRespond(null)}
      title={t("chat.ompPermissionTitle")}
      width={480}
      footer={
        <Button variant="ghost" onClick={() => onRespond(null)}>
          {t("chat.cancel")}
        </Button>
      }
    >
      <div className="space-y-3">
        <p className="text-[12.5px] leading-5 text-ink2">
          {t("chat.ompPermissionPrompt")}
        </p>
        <div className="break-words rounded-[10px] border border-line bg-well/50 px-3 py-2 text-[12.5px] font-medium text-ink">
          {request.title}
        </div>
        <div className="flex flex-col gap-2">
          {request.options.map((option) => {
            const reject = option.kind?.startsWith("reject") ?? false;
            return (
              <Button
                key={option.optionId}
                variant={
                  reject
                    ? "danger"
                    : option.kind === "allow_once"
                      ? "primary"
                      : "secondary"
                }
                className="!h-auto min-h-[34px] justify-start whitespace-normal py-2 text-left"
                onClick={() => onRespond(option.optionId)}
              >
                {option.name}
              </Button>
            );
          })}
        </div>
      </div>
    </Modal>
  );
}

function inferPhase(runtime: EngineView["runtime"] | undefined): string | null {
  if (!runtime) return null;
  if (runtime.state === "starting") return i18n.t("chat.startingEngine");
  if (runtime.state === "loading") return runtime.phase ?? i18n.t("chat.loadingModel");
  return null;
}

function scrollToBottom(ref: RefObject<HTMLDivElement | null>) {
  requestAnimationFrame(() => {
    const element = ref.current;
    if (!element) return;
    element.scrollTo({ top: element.scrollHeight, behavior: "auto" });
  });
}

function scrollToBottomNow(ref: RefObject<HTMLDivElement | null>) {
  const element = ref.current;
  if (!element) return;
  element.scrollTop = element.scrollHeight;
}

function JumpToBottom({
  visible,
  onClick,
}: {
  visible: boolean;
  onClick: () => void;
}) {
  const { t } = useTranslation();
  const { mounted, state } = usePresence(visible, 150);
  if (!mounted) return null;
  const closing = state === "closing";
  return (
    <button
      type="button"
      onClick={onClick}
      className={cx(
        "glass-panel group absolute -top-11 left-1/2 z-20 flex h-[32px] w-[32px] -translate-x-1/2 items-center justify-center rounded-full text-ink2 transition-colors hover:text-ink tactile",
        closing ? "animate-popover-out pointer-events-none" : "animate-pop-in",
      )}
      aria-label={t("chat.jumpToLatest")}
    >
      <Icon
        name="arrowDown"
        size={14}
        className="transition-transform duration-150 group-hover:translate-y-0.5"
      />
    </button>
  );
}

const WELCOME_QUESTIONS = [
  "chat.welcomeQuestion1",
  "chat.welcomeQuestion2",
  "chat.welcomeQuestion3",
  "chat.welcomeQuestion4",
  "chat.welcomeQuestion5",
] as const;

let lastWelcomeIndex = -1;

/// 每次进入空对话换一句，且不和上一次重复。
function pickWelcomeIndex(): number {
  const count = WELCOME_QUESTIONS.length;
  let index = Math.floor(Math.random() * count);
  if (index === lastWelcomeIndex) {
    index = (index + 1 + Math.floor(Math.random() * (count - 1))) % count;
  }
  lastWelcomeIndex = index;
  return index;
}

function Welcome({ threadId }: { threadId: string | null }) {
  const { t } = useTranslation();
  const [welcome, setWelcome] = useState(() => ({ index: pickWelcomeIndex(), replay: 0 }));
  const lastThreadRef = useRef<string | null>(threadId);

  useEffect(() => {
    if (lastThreadRef.current === threadId) return;
    // 首次自动补草稿会话时线程 id 会从 null 变成实际值，不算切换对话，不重播。
    const switched = lastThreadRef.current !== null;
    lastThreadRef.current = threadId;
    if (!switched) return;
    setWelcome((current) => ({
      index: pickWelcomeIndex(),
      replay: current.replay + 1,
    }));
  }, [threadId]);

  const phrase = t(WELCOME_QUESTIONS[welcome.index]);
  const chars = Array.from(phrase);
  const stagger =
    chars.length > 1
      ? Math.min(34, Math.max(16, Math.round(500 / (chars.length - 1))))
      : 34;

  return (
    <div className="relative z-[1] flex flex-col items-center py-4">
      <div className="welcome-phrase-wrap">
        <h2
          key={welcome.replay}
          className="welcome-phrase"
          style={{ "--stagger": `${stagger}ms` } as CSSProperties}
          aria-label={phrase}
        >
          {chars.map((char, index) => (
            <span
              key={index}
              className="welcome-char"
              style={{ "--i": index } as CSSProperties}
              aria-hidden="true"
            >
              {char}
            </span>
          ))}
        </h2>
      </div>
    </div>
  );
}

const UserMessage = memo(function UserMessage({ message }: { message: ChatMessage }) {
  const { t } = useTranslation();
  return (
    <div className="group flex flex-col items-end py-3 animate-message-in">
      {message.userImagePaths.length ? (
        <div className="mb-2 flex max-w-[80%] flex-wrap justify-end gap-1.5">
          {message.userImagePaths.map((path) => (
            <LocalImage
              key={path}
              path={path}
              className="h-[96px] w-[96px] rounded-[12px] border border-line object-cover shadow-sm"
            />
          ))}
        </div>
      ) : null}
      {message.content ? (
        <div className="user-bubble min-w-0 max-w-[84%] rounded-[20px] rounded-tr-[6px] px-4 py-2.5">
          <div className="selectable whitespace-pre-wrap [overflow-wrap:anywhere] text-[14.5px] leading-[1.62] text-[var(--user-bubble-ink)]">
            {message.content}
          </div>
        </div>
      ) : null}
      <div className="mt-1 flex h-5 items-center gap-1 pr-1 opacity-0 transition-opacity duration-150 group-hover:opacity-100">
        <span className="mr-1 font-mono text-[10.5px] text-ink3">
          {message.createdAt
            ? new Date(message.createdAt * 1000).toLocaleTimeString([], {
                hour: "2-digit",
                minute: "2-digit",
              })
            : ""}
        </span>
        <CopyButtonIcon text={message.content} label={t("chat.copyMessage")} />
      </div>
    </div>
  );
});

const AssistantMessage = memo(function AssistantMessage({
  message,
  turnId,
  voiceMode,
  stage,
  activePersona,
  activePersonaId,
  activeIdentityName,
  scrollRef,
  stickRef,
}: {
  message: ChatMessage;
  turnId: string;
  /** 语音模式下只留语音与正文：思考和工具调用不上屏。 */
  voiceMode: boolean;
  /** 启动 / 准备阶段（与原生 chatStartupStage 对齐）；有工作步骤后不再显示。 */
  stage: string | null;
  activePersona: Persona | null;
  activePersonaId: string;
  activeIdentityName: string;
  scrollRef: RefObject<HTMLDivElement | null>;
  stickRef: RefObject<boolean>;
}) {
  const { t } = useTranslation();
  // 离开对话页时不再逐分片订阅流式正文：隐藏页既不重渲染，也不会让
  // 流式 Markdown 与打字机动画在后台持续占用主线程；切回来时直接取当前流。
  const stream = useApp((state) =>
    state.page === "chat" ? state.streaming[turnId] : undefined,
  );
  // Also mask persisted messages: a round whose wire text slipped past the
  // backend parser (an unclosed `<tool_call>`, an echoed `tool_response`) must
  // not stay visible in history.
  const content = maskToolMarkup(stream ? stream.content : message.content);
  const reasoning = stream?.reasoning || message.reasoning || "";
  const streaming = Boolean(stream);
  /// 正文还没开始：思考仍是活尾巴；正文开始后这段思考就定型了。
  const liveReasoning = streaming && !content;
  const [reasoningOpen, setReasoningOpen] = useState(false);
  /// 工具行与思考行一样默认收起；状态放在消息层，流式结束换成 ToolCalls
  /// 时不至于把用户手动展开的内容又收回去。
  const [toolsOpen, setToolsOpen] = useState(false);
  const wasStreamingRef = useRef(streaming);

  const handleStreamRender = useCallback(() => {
    if (stickRef.current) scrollToBottomNow(scrollRef);
  }, [scrollRef, stickRef]);

  useLayoutEffect(() => {
    const justFinished = wasStreamingRef.current && !streaming;
    wasStreamingRef.current = streaming;
    if (!stickRef.current) return;
    if (
      !justFinished &&
      !streaming &&
      !stream?.reasoning &&
      !(stream?.tools.length ?? 0)
    ) {
      return;
    }
    scrollToBottomNow(scrollRef);
  }, [
    stream?.reasoning,
    stream?.tools.length,
    stream?.speech.length,
    streaming,
    scrollRef,
    stickRef,
  ]);

  /// 语音回复边生成边合成：流式期间逐段出现，原生播放器按顺序连播；
  /// 结束后换成消息上持久化的同一组路径（key 相同，气泡不会重挂载）。
  const speechChunks = stream?.speech?.length
    ? stream.speech
    : message.speechPaths?.length
      ? message.speechPaths.map((path) => ({
          path,
          // One note (the last segment's length) is misleading for a chunked
          // reply; each bubble shows its own clip length instead.
          note: message.speechPaths.length === 1 ? message.speechNote : null,
        }))
      : message.speechPath
        ? [{ path: message.speechPath, note: message.speechNote }]
        : [];

  const tokens = message.completionTokens ?? 0;
  const details = stream
    ? ""
    : [
        message.tokensPerSecond ? `${message.tokensPerSecond.toFixed(1)} tok/s` : null,
        tokens ? `${tokens.toLocaleString()} tokens` : null,
        message.firstTokenSeconds ? t("chat.firstTokenSeconds", { seconds: message.firstTokenSeconds.toFixed(1) }) : null,
      ]
        .filter(Boolean)
        .join(" · ");
  /// 首字时长就是思考时长（两者共用同一段时间）。流式期间 message
  /// 还没写回，先用首个分片的时间戳补上，收起后的行才有读数。
  const thinkingSeconds =
    message.thinkingSeconds ??
    (stream?.firstTokenAt ? (stream.firstTokenAt - stream.startedAt) / 1000 : null);
  /// 与原生一致：只有在还没有任何工作步骤时，才把启动阶段单独排一行；
  /// 计时统一交给底部唯一的工作中一行。
  const showStage =
    Boolean(stage) && !content && !reasoning && !(stream?.tools.length ?? 0);

  const personaName = activePersona?.name || "MINA";
  const personaAvatar = activePersona?.identity?.referenceImages?.[0] ?? null;
  return (
    <div className="group py-4 animate-message-in">
      <div className="mb-2 flex items-center gap-2" title={personaName}>
        {personaAvatar ? (
          <LocalImage
            path={personaAvatar}
            className="h-5 w-5 shrink-0 rounded-[6px] border border-line object-cover object-top"
          />
        ) : (
          <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-[6px] border border-accent-line/45 bg-accent-soft text-accent">
            {activePersona ? (
              <Icon name={resolvePersonaIcon(activePersona.icon)} size={12} />
            ) : (
              <AppMark size={14} />
            )}
          </span>
        )}
        <span className="truncate text-[12px] font-medium text-ink2">
          {personaName}
        </span>
        {streaming ? (
          <PulseDot color="var(--accent)" size={5} active className="ml-0.5" />
        ) : null}
      </div>

      {!voiceMode && reasoning ? (
        <ReasoningRow
          text={reasoning}
          live={liveReasoning}
          duration={thinkingSeconds}
          open={reasoningOpen}
          onToggle={() => setReasoningOpen((value) => !value)}
        />
      ) : null}

      {!voiceMode && stream?.tools.length ? (
        <StreamingToolList
          tools={stream.tools}
          open={toolsOpen}
          onToggle={() => setToolsOpen((value) => !value)}
        />
      ) : !voiceMode && message.toolCalls.length ? (
        <ToolCalls
          calls={message.toolCalls}
          results={message.toolResults}
          open={toolsOpen}
          onToggle={() => setToolsOpen((value) => !value)}
        />
      ) : null}

      <MessageMedia
        message={message}
        activePersonaId={activePersonaId}
        activeIdentityName={activeIdentityName}
      />

      {speechChunks.length ? (
        <div className="mb-2 space-y-1.5">
          {speechChunks.map((chunk) => (
            <AudioBubble key={chunk.path} path={chunk.path} note={chunk.note} />
          ))}
        </div>
      ) : null}

      {content ? (
        <MarkdownView
          text={content}
          streaming={streaming}
          onRender={streaming ? handleStreamRender : undefined}
        />
      ) : null}

      {message.error ? (
        <div className="mt-2 rounded-[10px] border border-[color-mix(in_oklab,var(--bad)_28%,transparent)] bg-[color-mix(in_oklab,var(--bad)_7%,transparent)] px-3 py-2 text-[11.5px] leading-5 text-bad">
          {message.error}
        </div>
      ) : null}

      {stream ? (
        <div className="mt-2 space-y-1">
          {showStage ? (
            <div className="truncate text-[11.5px] leading-5 text-ink3">{stage}</div>
          ) : null}
          <WorkingRow startedAt={stream.startedAt} />
        </div>
      ) : (
        <div className="mt-2 flex h-[24px] items-center gap-1.5 text-[11px] text-ink3 opacity-80 transition-opacity duration-150 group-hover:opacity-100">
          {content || message.error ? <CopyButtonIcon text={content} label={t("chat.copyReply")} /> : null}
          {content && !message.speechPath && !(message.speechPaths?.length) ? (
            <SpeakButton text={content} />
          ) : null}
          {message.finishReason === "length" ? (
            <Pill tone="warn" className="h-[17px] px-1.5 text-[8.5px]">
              {t("chat.outputLimitReached")}
            </Pill>
          ) : null}
          {message.interrupted ? (
            <span className="text-[9.5px] text-warn">{t("chat.stopped")}</span>
          ) : null}
          <span className="num truncate">{details}</span>
        </div>
      )}
    </div>
  );
});

/// 运行中的唯一状态行：Orbit 图标 + 扫光「工作中」+ 连续计时。
/// 快速回答不闪一下，所以 350ms 后才出现（与原生一致）。
function WorkingRow({ startedAt }: { startedAt: number }) {
  const { t } = useTranslation();
  const [visible, setVisible] = useState(false);
  const [now, setNow] = useState(Date.now());

  useEffect(() => {
    const timer = window.setTimeout(() => setVisible(true), 350);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (!visible) return;
    const timer = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(timer);
  }, [visible]);

  if (!visible) return null;
  return (
    <div className="flex h-[22px] items-center gap-2 text-ink3">
      <Spinner size={14} />
      <span className="shimmer-row flex min-w-0 items-center gap-2 text-[12.5px]">
        <span className="shrink-0 font-medium">{t("chat.working")}</span>
        <span className="font-mono text-[10.5px]">
          {duration(Math.max(0, (now - startedAt) / 1000))}
        </span>
      </span>
    </div>
  );
}

function lastNonEmptyLine(text: string): string {
  let end = text.length;
  while (end > 0) {
    const nl = text.lastIndexOf("\n", end - 1);
    const slice = text.slice(nl + 1, end).trim();
    if (slice.length > 0) return slice.slice(0, 160);
    if (nl < 0) break;
    end = nl;
  }
  return "";
}

function ReasoningRow({
  text,
  live,
  duration: seconds,
  open,
  onToggle,
}: {
  text: string;
  live: boolean;
  duration: number | null;
  open: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  const tail = useMemo(() => {
    if (open || !live) return "";
    return lastNonEmptyLine(text);
  }, [text, open, live]);
  return (
    <div className="mb-2.5">
      <button
        type="button"
        onClick={onToggle}
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink dark:hover:bg-white/[0.04]"
      >
        <Icon
          name="chevronRight"
          size={10}
          className={cx(
            "shrink-0 text-ink3 transition-transform duration-200 ease-[var(--ease-spring)]",
            open && "rotate-90",
          )}
        />
        {live && !open ? (
          <span className="shimmer-row flex min-w-0 flex-1 items-center gap-1.5 text-[12.5px]">
            <span className="shrink-0 font-medium">{t("chat.thinkingNow")}</span>
            {tail ? (
              <span className="min-w-0 flex-1 truncate">{tail}</span>
            ) : (
              <span className="flex-1" />
            )}
          </span>
        ) : (
          <>
            <span className="shrink-0 text-[12.5px] font-medium text-ink2">{t("chat.reasoningProcess")}</span>
            {!live && seconds ? (
              <span className="num shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] text-ink3 dark:bg-white/[0.06]">
                {seconds.toFixed(1)}s
              </span>
            ) : null}
            <span className="flex-1" />
          </>
        )}
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 max-h-[240px] overflow-y-auto rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3 dark:bg-white/[0.025]">
          <div className="selectable whitespace-pre-wrap [overflow-wrap:anywhere] text-[12.5px] leading-[1.7] text-ink2">
            {live && text.length > 2400 ? `…${text.slice(-2400)}` : text}
          </div>
        </div>
      </Collapsible>
    </div>
  );
}

function MessageMedia({
  message,
  activePersonaId,
  activeIdentityName,
}: {
  message: ChatMessage;
  activePersonaId: string;
  activeIdentityName: string;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const [lockingPath, setLockingPath] = useState<string | null>(null);
  const paths = message.imagePaths.length
    ? message.imagePaths
    : message.imagePath
      ? [message.imagePath]
      : [];
  // A recalled sticker is sent with an "表情包" caption; give it a small
  // bubble and keep the "set as portrait" affordance away from it.
  const sticker = (message.imageNote ?? "").startsWith("表情包");
  if (!paths.length && !message.videoPath) return null;
  const open = (path: string) => {
    void api.openPath(path).catch((error) => toast("error", errorMessage(error)));
  };
  const lockPortrait = async (path: string) => {
    setLockingPath(path);
    try {
      const res = await api.setIdentityReference({
        personaId: activePersonaId,
        path,
        seed: message.imageSeed ?? null,
        model: message.imageModel ?? null,
        setPrimary: true,
      });
      const current = useApp.getState().snapshot;
      if (current) {
        useApp.setState({
          snapshot: {
            ...current,
            personas: current.personas.map((item) =>
              item.id === res.personaId ? { ...item, identity: res.identity } : item,
            ),
          },
        });
      }
      const seedHint = res.identity.imageSeed
        ? t("chat.seedSuffix", { seed: res.identity.imageSeed })
        : "";
      toast("success", t("chat.portraitSet", { name: activeIdentityName, seedHint }));
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setLockingPath(null);
    }
  };
  return (
    <div className="mb-2">
      {paths.length ? (
        <div
          className={
            paths.length === 1
              ? sticker
                ? "max-w-[180px]"
                : "max-w-[440px]"
              : "flex flex-wrap gap-1.5"
          }
        >
          {paths.map((path, index) => (
            <div
              key={path}
              className="group relative overflow-hidden rounded-[12px] border border-line bg-well"
              style={
                paths.length === 1
                  ? { width: "100%" }
                  : { width: 164, height: 164 }
              }
            >
              <button
                type="button"
                onClick={() => open(path)}
                className="block h-full w-full"
              >
                <LocalImage
                  path={path}
                  className={
                    paths.length === 1
                      ? sticker
                        ? "max-h-[180px] w-full object-contain"
                        : "max-h-[440px] w-full object-contain"
                      : "h-full w-full object-cover"
                  }
                />
              </button>
              {paths.length > 1 ? (
                <span className="pointer-events-none absolute left-1.5 top-1.5 rounded-full bg-black/45 px-1.5 py-px font-mono text-[9px] text-white">
                  {index + 1}
                </span>
              ) : null}
              {!sticker ? (
                <button
                  type="button"
                  disabled={lockingPath === path}
                  onClick={(event) => {
                    event.stopPropagation();
                    void lockPortrait(path);
                  }}
                  title={t("chat.setPortraitEvidenceTitle", { name: activeIdentityName })}
                  className="absolute bottom-2 right-2 inline-flex h-[24px] items-center gap-1 rounded-full bg-black/60 px-2.5 text-[10.5px] font-medium text-white opacity-0 backdrop-blur-sm transition-opacity duration-150 hover:bg-black/80 group-hover:opacity-100 disabled:opacity-60"
                >
                  <Icon name="persona" size={11} />
                  <span>{lockingPath === path ? t("chat.saving") : t("chat.setPortrait")}</span>
                </button>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
      {message.videoPath ? (
        <div className="overflow-hidden rounded-[12px] border border-line bg-black">
          <video
            controls
            preload="metadata"
            src={convertFileSrc(message.videoPath)}
            className="max-h-[460px] w-full"
          />
          <div className="flex items-center gap-2 bg-surface px-3 py-1.5">
            <Icon name="film" size={11} className="text-ink3" />
            <span className="truncate font-mono text-[9.5px] text-ink3">
              {message.videoPath.split("/").pop()}
            </span>
            <button
              type="button"
              onClick={() => open(message.videoPath!)}
              className="ml-auto shrink-0 text-[9.5px] text-accent hover:underline"
            >
              {t("chat.openWithDefaultApp")}
            </button>
          </div>
        </div>
      ) : null}
      {message.imageNote || message.videoNote ? (
        <div className="mt-1 font-mono text-[10px] text-ink3">
          {message.imageNote ?? message.videoNote}
        </div>
      ) : null}
    </div>
  );
}

/// A WeChat-style voice message: one compact bubble whose width follows the
/// clip length, a speaker with live sound bars while it plays, and the duration
/// inside the bubble. Playback itself is native (see `audio.rs`), so the bubble
/// only mirrors `speech://state` and never has to fight the webview autoplay
/// policy.
function AudioBubble({ path, note }: { path: string; note?: string | null }) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const playback = useApp((state) => state.speechPlayback);
  const audioRef = useRef<HTMLAudioElement>(null);
  const [duration, setDuration] = useState(0);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const playing = Boolean(playback?.playing && playback.path === path);

  const toggle = async () => {
    if (failed || busy) return;
    setBusy(true);
    try {
      if (playing) {
        await api.stopSpeech();
      } else {
        await api.playSpeech(path);
      }
    } catch (error) {
      setFailed(true);
      toast("error", errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const seconds = duration > 0 ? Math.max(1, Math.round(duration)) : 0;
  // WeChat stretches the bubble with the clip; cap it so a long answer does not
  // become a full-width bar.
  const width = Math.min(280, Math.max(132, 112 + seconds * 4));

  return (
    <div className="flex items-end gap-2">
      <button
        type="button"
        onClick={() => void toggle()}
        disabled={busy || failed}
        title={note ?? t("chat.voiceMessage")}
        aria-label={
          failed ? t("chat.audioUnplayable") : playing ? t("chat.audioStop") : t("chat.audioPlay")
        }
        aria-pressed={playing}
        className={cx(
          "flex h-[38px] items-center gap-2 rounded-[11px] border px-3 text-left transition-[width,background-color,border-color,color] duration-200 ease-[var(--ease-spring-out)] tactile",
          playing
            ? "border-accent-line bg-accent-soft text-accent"
            : "border-line bg-[var(--surface-grad)] text-ink2 hover:border-accent-line/60 hover:text-ink",
          failed && "opacity-55",
        )}
        style={{ width }}
      >
        <Icon name="speaker" size={15} className="shrink-0" />
        <span className="flex h-[14px] items-center gap-[2.5px]">
          {[0, 1, 2].map((index) => (
            <span
              key={index}
              className={cx(
                "w-[2px] rounded-full bg-current",
                playing && "voice-bar-live",
              )}
              style={{
                height: 12,
                transform: playing ? undefined : `scaleY(${[0.35, 0.7, 0.5][index]})`,
                animationDelay: `${index * 130}ms`,
              }}
            />
          ))}
        </span>
        <span className="ml-auto shrink-0 font-mono text-[11px] tabular-nums">
          {failed ? t("chat.cannotPlay") : seconds ? `${seconds}″` : "…"}
        </span>
      </button>
      <audio
        ref={audioRef}
        src={convertFileSrc(path)}
        preload="metadata"
        className="hidden"
        onLoadedMetadata={(event) => {
          const value = event.currentTarget.duration;
          if (Number.isFinite(value)) setDuration(value);
        }}
        onError={() => setFailed(true)}
      />
    </div>
  );
}

function StreamingToolList({
  tools,
  open,
  onToggle,
}: {
  tools: StreamState["tools"];
  open: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  const active = tools.find((tool) => tool.status === "running");
  const latest = active ?? tools[tools.length - 1];
  const tail = latest ? toolDisplayName(latest.name) : "";
  return (
    <div className="mb-2.5">
      <button
        type="button"
        onClick={onToggle}
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink dark:hover:bg-white/[0.04]"
      >
        <Icon
          name="chevronRight"
          size={10}
          className={cx(
            "shrink-0 text-ink3 transition-transform duration-200 ease-[var(--ease-spring)]",
            open && "rotate-90",
          )}
        />
        <Icon name="tool" size={11.5} className="shrink-0 text-ink3" />
        {active ? (
          <span className="shimmer-row flex min-w-0 flex-1 items-center gap-1.5 text-[12.5px]">
            <span className="shrink-0 font-medium">{t("chat.callingTool")}</span>
            <span className="num shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] text-ink3 dark:bg-white/[0.06]">
              {t("chat.itemCount", { count: tools.length })}
            </span>
            {tail ? (
              <span className="min-w-0 flex-1 truncate">{tail}</span>
            ) : (
              <span className="flex-1" />
            )}
          </span>
        ) : (
          <>
            <span className="shrink-0 text-[12.5px] font-medium text-ink2">{t("chat.toolCalls")}</span>
            <span className="num shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] text-ink3 dark:bg-white/[0.06]">
              {t("chat.itemCount", { count: tools.length })}
            </span>
            {tail ? (
              <span className="min-w-0 flex-1 truncate text-[12.5px] text-ink3">{tail}</span>
            ) : (
              <span className="flex-1" />
            )}
          </>
        )}
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 space-y-2 rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3 dark:bg-white/[0.025]">
          {tools.map((tool) => (
            <div key={tool.callId} className="py-0.5 animate-fade-in">
              <div className="flex items-center gap-2">
                {tool.status === "running" ? (
                  <Spinner size={11} />
                ) : (
                  <span className="inline-flex animate-pop-in">
                    <Icon name="check" size={11} className="text-good" />
                  </span>
                )}
                <span title={tool.name}>
                  <Tag>{toolDisplayName(tool.name)}</Tag>
                </span>
                <span className="truncate font-mono text-[11px] text-ink3">
                  {tool.arguments}
                </span>
              </div>
              {tool.result ? (
                <pre className="selectable mt-1.5 max-h-[120px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] font-mono text-[11px] leading-[1.55] text-ink3">
                  {tool.result.slice(0, 1200)}
                </pre>
              ) : null}
            </div>
          ))}
        </div>
      </Collapsible>
    </div>
  );
}

function ToolCalls({
  calls,
  results = [],
  open,
  onToggle,
}: {
  calls: ChatMessage["toolCalls"];
  results?: ChatMessage["toolResults"];
  open: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  if (!calls.length) return null;
  const summary = [...new Set(calls.map((call) => toolDisplayName(call.name || "tool")))].join(
    " · ",
  );
  return (
    <div className="mb-2.5">
      <button
        type="button"
        onClick={onToggle}
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink dark:hover:bg-white/[0.04]"
      >
        <Icon
          name="chevronRight"
          size={10}
          className={cx(
            "shrink-0 text-ink3 transition-transform duration-200 ease-[var(--ease-spring)]",
            open && "rotate-90",
          )}
        />
        <Icon name="tool" size={11.5} className="shrink-0 text-ink3" />
        <span className="shrink-0 text-[12.5px] font-medium text-ink2">{t("chat.toolCalls")}</span>
        <span className="num shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] text-ink3 dark:bg-white/[0.06]">
          {t("chat.itemCount", { count: calls.length })}
        </span>
        <span className="min-w-0 flex-1 truncate text-[12.5px] text-ink3">{summary}</span>
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 space-y-2.5 rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3 dark:bg-white/[0.025]">
          {calls.map((call) => (
            <div key={call.id || call.name} className="py-0.5">
              <div className="flex items-center gap-2">
                <span title={call.name || "tool"}>
                  <Tag>{toolDisplayName(call.name || "tool")}</Tag>
                </span>
                <span className="truncate font-mono text-[11px] text-ink3">{call.id}</span>
              </div>
              <pre className="selectable mt-1.5 max-h-[120px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] font-mono text-[11px] leading-[1.55] text-ink2">
                {call.arguments || "{}"}
              </pre>
              {results.find((result) => result.callId === call.id) ? (
                <pre className="selectable mt-1.5 max-h-[160px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] rounded-[7px] bg-well px-2.5 py-2 font-mono text-[11px] leading-[1.55] text-ink3">
                  {results.find((result) => result.callId === call.id)?.content}
                </pre>
              ) : null}
            </div>
          ))}
        </div>
      </Collapsible>
    </div>
  );
}

function CopyButtonIcon({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={async () => {
        if (await copyText(text)) {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1400);
        }
      }}
      className={cx(
        "flex h-[22px] w-[22px] items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-well hover:text-ink tactile",
        copied && "text-good",
      )}
    >
      {copied ? (
        <span key="check" className="inline-flex animate-pop-in">
          <Icon name="check" size={11} />
        </span>
      ) : (
        <Icon name="copy" size={11} />
      )}
    </button>
  );
}

/// Fallback for replies that were written before a speech model existed, or
/// when the model chose not to call `generate_speech`. The first click
/// synthesizes through the same helper; later clicks start or stop native
/// playback.
function SpeakButton({ text }: { text: string }) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const playback = useApp((state) => state.speechPlayback);
  const [busy, setBusy] = useState(false);
  const [path, setPath] = useState<string | null>(null);
  const playing = Boolean(path && playback?.playing && playback.path === path);

  const toggle = async () => {
    if (busy) return;
    setBusy(true);
    try {
      if (playing) {
        await api.stopSpeech();
      } else if (path) {
        await api.playSpeech(path);
      } else {
        const next = await api.synthesizeSpeech({ text });
        setPath(next);
        await api.playSpeech(next);
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <button
      type="button"
      title={playing ? t("chat.stopReading") : t("chat.readAloud")}
      aria-label={playing ? t("chat.stopReadingReply") : t("chat.readAloud")}
      aria-pressed={playing}
      onClick={() => void toggle()}
      disabled={busy}
      className={cx(
        "flex h-[22px] w-[22px] items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-well hover:text-ink tactile disabled:opacity-50",
        playing && "text-accent",
      )}
    >
      {busy ? <Spinner size={11} /> : <Icon name="speaker" size={11} />}
    </button>
  );
}


function Composer({
  value,
  onChange,
  onSend,
  onStop,
  agent,
  permissionMode,
  onPermissionModeChange,
  workspaceName,
  workspacePath,
  onSelectWorkspace,
  onChooseWorkspace,
  onPaste,
  dropActive,
  onDragEnter,
  onDragOver,
  onDragLeave,
  onDrop,
  streaming,
  sending,
  engine,
  model,
  runtime,
  switchingModel,
  engines,
  modelPickerOpen,
  onModelPickerOpenChange,
  onPickModel,
  onGoProviders,
  images,
  onAddImages,
  onRemoveImage,
  onOpenParams,
  textareaRef,
  onKeyDown,
  thinkingMode,
  reasoningEffort,
  videoMode,
  videoCapable,
  supportsChat,
  onToggleVideoMode,
  onExitMediaMode,
  voiceMode,
  voiceCapable,
  onToggleVoiceMode,
  onThinkingChange,
  personas,
  activePersona,
  defaultPersonaId,
  onSelectPersona,
  onCreatePersona,
  onEditPersona,
  onOpenPersonaSettings,
}: {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  onStop: () => void;
  agent: "mina" | "omp";
  /// omp 权限模式："ask" 逐条弹框确认；"full" 自动放行全部权限请求。
  permissionMode: "ask" | "full";
  onPermissionModeChange: (mode: "ask" | "full") => void;
  workspaceName: string | null;
  /// 当前 omp 会话的项目路径（选择器选中项）；null = 无项目。
  workspacePath: string | null;
  onSelectWorkspace: (path: string | null) => void;
  onChooseWorkspace: () => void;
  onPaste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  dropActive: boolean;
  onDragEnter: (event: DragEvent<HTMLDivElement>) => void;
  onDragOver: (event: DragEvent<HTMLDivElement>) => void;
  onDragLeave: () => void;
  onDrop: (event: DragEvent<HTMLDivElement>) => void;
  streaming: boolean;
  sending: boolean;
  engine: EngineView | null;
  model: string | null;
  runtime: EngineView["runtime"] | undefined;
  switchingModel: boolean;
  engines: EngineView[];
  modelPickerOpen: boolean;
  onModelPickerOpenChange: (open: boolean) => void;
  onPickModel: (engine: EngineView, model: ModelRow) => void;
  onGoProviders: () => void;
  images: string[];
  onAddImages: () => void;
  onRemoveImage: (index: number) => void;
  onOpenParams: () => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  thinkingMode: Settings["thinkingMode"];
  reasoningEffort: Settings["reasoningEffort"];
  videoMode: boolean;
  videoCapable: boolean;
  supportsChat: boolean;
  onToggleVideoMode: () => void;
  onExitMediaMode: () => void;
  voiceMode: boolean;
  voiceCapable: boolean;
  onToggleVoiceMode: () => void;
  onThinkingChange: (mode: Settings["thinkingMode"], effort?: Settings["reasoningEffort"]) => void;
  personas: Persona[];
  activePersona: Persona | null;
  defaultPersonaId: string;
  onSelectPersona: (personaId: string) => void;
  onCreatePersona: () => void;
  onEditPersona: (persona: Persona) => void;
  onOpenPersonaSettings: () => void;
}) {
  const { t } = useTranslation();
  const [personaOpen, setPersonaOpen] = useState(false);
  // 对话页常驻后，键盘快捷键切走页面也要收起身份 / 权限弹层（工作目录联动
  // 已移到 ChatPage 侧的分组侧边栏）。
  const [permissionOpen, setPermissionOpen] = useState(false);
  useEffect(() => {
    let prev = useApp.getState().page;
    return useApp.subscribe((state) => {
      if (state.page === prev) return;
      const leftChat = prev === "chat" && state.page !== "chat";
      prev = state.page;
      if (leftChat) {
        setPersonaOpen(false);
        setPermissionOpen(false);
        setProjectOpen(false);
      }
    });
  }, []);
  const closePersona = useCallback(() => setPersonaOpen(false), []);
  const personaRef = useClickOutside<HTMLDivElement>(closePersona);
  const closePermission = useCallback(() => setPermissionOpen(false), []);
  const permissionRef = useClickOutside<HTMLDivElement>(closePermission);
  const omp = agent === "omp";
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const [projectOpen, setProjectOpen] = useState(false);
  const closeProject = useCallback(() => setProjectOpen(false), []);
  const projectRef = useClickOutside<HTMLDivElement>(closeProject);
  const canSend = omp
    ? (value.trim().length > 0 || images.length > 0) && !sending &&
      Boolean(workspaceName)
    : (value.trim().length > 0 || images.length > 0) && !sending;
  const startingEngine =
    !omp &&
    !streaming &&
    !engine?.provider &&
    (switchingModel ||
      (runtime && (runtime.state === "starting" || runtime.state === "loading")));
  const ompMissingWorkspace = omp && !workspaceName;
  const showBanner =
    !streaming && (ompMissingWorkspace || videoMode || voiceMode || startingEngine);

  return (
    <div
      onClick={(event) => {
        const target = event.target as HTMLElement;
        if (target.closest("button, input, textarea, [role='slider'], [role='dialog']")) return;
        textareaRef.current?.focus();
      }}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
      className={cx(
        "composer-shell relative overflow-visible rounded-[16px]",
        dropActive && "drop-active",
      )}
    >
      {dropActive ? (
        <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center">
          <span className="animate-pop-in rounded-full border border-accent-line bg-accent-soft px-3 py-1 text-[12px] font-medium text-accent shadow-sm">
            {t("chat.dropHint")}
          </span>
        </div>
      ) : null}
      <Collapsible open={Boolean(showBanner)}>
        <div className="flex items-center gap-2 rounded-t-[16px] border-b border-line/60 bg-[color-mix(in_oklab,var(--ink)_2.8%,transparent)] px-4 py-1.5 text-[11.5px] text-ink2">
          {ompMissingWorkspace ? (
            <>
              <Icon name="folder" size={12.5} className="shrink-0 text-accent" />
              <span className="min-w-0 flex-1 truncate">
                {t("chat.ompNeedWorkspace")}
              </span>
              <button
                type="button"
                onClick={onChooseWorkspace}
                className="shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium text-accent transition-colors hover:bg-accent-soft"
              >
                {t("chat.ompChooseWorkspace")}
              </button>
            </>
          ) : videoMode ? (
            <>
              <Icon name="film" size={12.5} className="shrink-0 text-accent" />
              <span className="min-w-0 flex-1 truncate">
                {t("chat.videoBanner")}
              </span>
              {supportsChat ? (
                <button
                  type="button"
                  onClick={onExitMediaMode}
                  className="shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium text-ink3 transition-colors hover:bg-well hover:text-ink"
                >
                  {t("chat.exitVideoMode")}
                </button>
              ) : null}
            </>
          ) : voiceMode ? (
            <>
              <Icon name="speaker" size={12.5} className="shrink-0 text-accent" />
              <span className="min-w-0 flex-1 truncate">
                {t("chat.voiceBanner")}
              </span>
              <button
                type="button"
                onClick={onToggleVoiceMode}
                className="shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium text-ink3 transition-colors hover:bg-well hover:text-ink"
              >
                {t("chat.disableVoice")}
              </button>
            </>
          ) : startingEngine ? (
            <>
              <Spinner size={11.5} />
              <span className="min-w-0 flex-1 truncate text-ink3">
                {engine?.name}{" "}
                {runtime?.phase ??
                  (switchingModel
                    ? t("chat.switchingModel")
                    : stateLabel(runtime?.state ?? "starting"))}
              </span>
            </>
          ) : null}
        </div>
      </Collapsible>

      <div className="px-3.5 pb-1.5 pt-3">
        {images.length ? (
          <div className="mb-2 flex flex-wrap items-center gap-2 border-b border-line/50 pb-2">
            {images.map((path, index) => (
              <div key={path} className="group relative animate-pop-in">
                <LocalImage
                  path={path}
                  className="h-[52px] w-[52px] rounded-[10px] border border-line/80 object-cover shadow-xs transition-transform duration-150 group-hover:scale-[1.02]"
                />
                <button
                  type="button"
                  onClick={() => onRemoveImage(index)}
                  className="absolute -right-1.5 -top-1.5 flex h-[18px] w-[18px] items-center justify-center rounded-full border border-line bg-surface text-ink3 shadow-sm transition-colors hover:border-line-strong hover:text-bad tactile"
                  aria-label={t("chat.removeImage")}
                >
                  <Icon name="close" size={9.5} />
                </button>
              </div>
            ))}
            <span className="ml-auto self-end font-mono text-[10.5px] text-ink3">
              {images.length}/{MAX_ATTACHMENTS}
            </span>
          </div>
        ) : null}

        <TypedTextarea
          value={value}
          onChange={onChange}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          placeholder={
            omp
              ? t("chat.ompPlaceholder")
              : videoMode
                ? t("chat.videoPlaceholder")
                : voiceMode
                  ? t("chat.voicePlaceholder")
                  : ""
          }
          textareaRef={textareaRef}
        />
      </div>

      <div className="flex items-center gap-2 px-2 pb-2 pt-0.5">
        <div className="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            onClick={onAddImages}
            disabled={images.length >= MAX_ATTACHMENTS}
            title={images.length >= MAX_ATTACHMENTS ? t("chat.maxImages", { count: MAX_ATTACHMENTS }) : t("chat.addImages")}
            className="flex h-[30px] w-[30px] items-center justify-center rounded-full text-ink2 transition-colors duration-150 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink disabled:pointer-events-none disabled:opacity-35 tactile"
          >
            <Icon name="plus" size={15} strokeWidth={1.8} />
          </button>
          {agent === "mina" ? (
            <>
          {videoCapable ? (
            <button
              type="button"
              onClick={onToggleVideoMode}
              title={videoMode ? t("chat.toChatMode") : t("chat.toVideoMode")}
              className={cx(
                "inline-flex h-[30px] items-center gap-1.5 rounded-[8px] px-2.5 text-[12px] font-medium transition-colors duration-150 tactile",
                videoMode
                  ? "bg-accent-soft text-accent"
                  : "text-ink3 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
              )}
            >
              <Icon name="film" size={12.5} />
              {t("chat.video")}
            </button>
          ) : null}
          {voiceCapable && !videoMode ? (
            <button
              type="button"
              onClick={onToggleVoiceMode}
              title={
                voiceMode
                  ? t("chat.voiceOnTitle")
                  : t("chat.voiceOffTitle")
              }
              className={cx(
                "inline-flex h-[30px] items-center gap-1.5 rounded-[8px] px-2.5 text-[12px] font-medium transition-colors duration-150 tactile",
                voiceMode
                  ? "bg-accent-soft text-accent"
                  : "text-ink3 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
              )}
            >
              <Icon name="speaker" size={12.5} />
              {t("chat.voice")}
            </button>
          ) : null}
          <div className="relative" ref={personaRef}>
            <button
              type="button"
              onClick={() => setPersonaOpen((open) => !open)}
              aria-label={t("chat.switchPersona")}
              aria-expanded={personaOpen}
              title={
                activePersona
                  ? t("chat.personaCurrentTitle", {
                      name: activePersona.name,
                      tagline: activePersona.tagline ? ` · ${activePersona.tagline}` : "",
                    })
                  : t("chat.personaSelectTitle")
              }
              className={cx(
                "inline-flex h-[30px] max-w-[136px] items-center gap-1.5 rounded-[8px] px-2.5 text-[12px] font-medium transition-colors duration-150 tactile",
                activePersona
                  ? "bg-accent-soft text-accent"
                  : "text-ink3 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
              )}
            >
              {activePersona?.identity?.referenceImages?.[0] ? (
                <LocalImage
                  path={activePersona.identity.referenceImages[0]}
                  className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                />
              ) : (
                <Icon
                  name={activePersona ? resolvePersonaIcon(activePersona.icon) : "persona"}
                  size={12.5}
                  className="shrink-0"
                />
              )}
              <span className="truncate">{activePersona ? activePersona.name : t("chat.persona")}</span>
              <Icon
                name="chevronDown"
                size={10}
                className={cx(
                  "shrink-0 opacity-75 transition-transform duration-150",
                  personaOpen && "rotate-180",
                )}
              />
            </button>

            <Popover
              open={personaOpen}
              direction="up"
              className="absolute bottom-[calc(100%+10px)] left-0 z-30 w-[304px] p-2"
            >
              <div className="max-h-[320px] space-y-0.5 overflow-y-auto pr-0.5">
                {personas.map((item) => {
                  const selected = activePersona?.id === item.id;
                  const isDefault = defaultPersonaId === item.id;
                  return (
                    <div
                      key={item.id}
                      className={cx(
                        "group/item flex items-center gap-1.5 rounded-[9px] pr-1 transition-colors",
                        selected
                          ? "bg-accent-soft/75"
                          : "hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)]",
                      )}
                    >
                      <button
                        type="button"
                        onClick={() => {
                          onSelectPersona(item.id);
                          setPersonaOpen(false);
                        }}
                        className="flex min-w-0 flex-1 items-center gap-2.5 px-2.5 py-2 text-left"
                      >
                        <span
                          className={cx(
                            "flex h-7 w-7 shrink-0 items-center justify-center overflow-hidden rounded-[8px]",
                            selected ? "bg-surface text-accent" : "bg-well text-ink3",
                          )}
                        >
                          {item.identity?.referenceImages?.[0] ? (
                            <LocalImage
                              path={item.identity.referenceImages[0]}
                              className="h-full w-full object-cover object-top"
                            />
                          ) : (
                            <Icon name={resolvePersonaIcon(item.icon)} size={13.5} />
                          )}
                        </span>
                        <span className="min-w-0 flex-1">
                          <span className="flex items-center gap-1.5 text-[12.5px] font-medium text-ink">
                            <span className="truncate">{item.name}</span>
                            {isDefault ? <Tag className="text-[10px]">{t("chat.defaultTag")}</Tag> : null}
                            {item.thinkingMode === "off" ? (
                              <Tag className="text-[10px]">{t("chat.thinkingOffTag")}</Tag>
                            ) : null}
                          </span>
                          <span className="block truncate text-[11px] text-ink3">
                            {item.tagline || t("chat.customPersona")}
                          </span>
                        </span>
                        {selected ? (
                          <Icon name="check" size={13} className="shrink-0 text-accent" />
                        ) : null}
                      </button>
                      <button
                        type="button"
                        onClick={(event) => {
                          event.stopPropagation();
                          setPersonaOpen(false);
                          onEditPersona(item);
                        }}
                        title={t("chat.editPersonaTitle", { name: item.name })}
                        aria-label={t("chat.editPersonaAria", { name: item.name })}
                        className="flex h-6 w-6 shrink-0 items-center justify-center rounded-[6px] text-ink3 opacity-0 transition-[opacity,background-color,color] hover:bg-surface hover:text-ink group-hover/item:opacity-100"
                      >
                        <Icon name="sliders" size={12} />
                      </button>
                    </div>
                  );
                })}
              </div>

              <div className="mt-1.5 flex items-center justify-between gap-1 border-t border-line pt-1.5">
                <button
                  type="button"
                  onClick={() => {
                    setPersonaOpen(false);
                    onCreatePersona();
                  }}
                  className="flex h-[28px] flex-1 items-center gap-1.5 rounded-[7px] px-2 text-[11.5px] font-medium text-accent transition-colors hover:bg-accent-soft"
                >
                  <Icon name="plus" size={12} />
                  <span>{t("chat.newPersona")}</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setPersonaOpen(false);
                    onOpenPersonaSettings();
                  }}
                  className="flex h-[28px] items-center rounded-[7px] px-2 text-[11.5px] text-ink3 transition-colors hover:bg-well hover:text-ink"
                >
                  {t("chat.managePresets")}
                </button>
              </div>
            </Popover>
          </div>
            </>
          ) : null}
          {omp ? (
            <>
            <div className="relative" ref={permissionRef}>
              <button
                type="button"
                onClick={() => setPermissionOpen((open) => !open)}
                aria-label={t("chat.ompPermissionMode")}
                aria-expanded={permissionOpen}
                title={t("chat.ompPermissionModeTitle", {
                  mode:
                    permissionMode === "full"
                      ? t("chat.ompPermissionFull")
                      : t("chat.ompPermissionAsk"),
                })}
                className={cx(
                  // 常量方形底座：请求批准模式下也要一眼可见（参考 omp CLI 的
                  // 盾牌按钮），不再是一枚无底的描边图标。
                  "inline-flex h-[30px] w-[30px] items-center justify-center rounded-[8px] border transition-colors duration-150 tactile",
                  permissionMode === "full"
                    ? "border-[color-mix(in_oklab,var(--warn)_24%,transparent)] bg-[color-mix(in_oklab,var(--warn)_12%,transparent)] text-warn"
                    : "border-line/70 bg-well/80 text-ink2 hover:text-ink",
                )}
              >
                <Icon name="shield" size={14} className="shrink-0" />
              </button>
              <Popover
                open={permissionOpen}
                direction="up"
                className="absolute bottom-[calc(100%+10px)] left-0 z-30 w-[236px] p-1.5"
              >
                <div className="space-y-0.5">
                  {(
                    [
                      { mode: "ask", icon: "hand", label: t("chat.ompPermissionAsk") },
                      { mode: "full", icon: "shield", label: t("chat.ompPermissionFull") },
                    ] as const
                  ).map((item) => {
                    const selected = permissionMode === item.mode;
                    const danger = item.mode === "full";
                    return (
                      <button
                        key={item.mode}
                        type="button"
                        onClick={() => {
                          onPermissionModeChange(item.mode);
                          setPermissionOpen(false);
                        }}
                        className={cx(
                          "flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[12.5px] transition-colors",
                          selected
                            ? danger
                              ? "bg-[color-mix(in_oklab,var(--warn)_12%,transparent)] font-medium text-warn"
                              : "bg-accent-soft/75 font-medium text-ink"
                            : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
                        )}
                      >
                        <Icon
                          name={item.icon}
                          size={14}
                          className={cx(
                            "shrink-0",
                            selected ? (danger ? "text-warn" : "text-accent") : "text-ink3",
                          )}
                        />
                        <span className="min-w-0 flex-1 truncate">{item.label}</span>
                        {selected ? (
                          <Icon
                            name="check"
                            size={13}
                            className={cx("shrink-0", danger ? "text-warn" : "text-accent")}
                          />
                        ) : null}
                      </button>
                    );
                  })}
                </div>
                {permissionMode === "full" ? (
                  <div className="mt-1 border-t border-line px-2.5 pb-0.5 pt-1.5 text-[11px] leading-4 text-warn">
                    {t("chat.ompPermissionFullHint")}
                  </div>
                ) : null}
              </Popover>
            </div>
            <div className="relative" ref={projectRef}>
              <button
                type="button"
                onClick={() => setProjectOpen((open) => !open)}
                aria-expanded={projectOpen}
                aria-label={t("chat.projectTarget")}
                title={t("chat.projectTarget")}
                className={cx(
                  "inline-flex h-[30px] max-w-[140px] items-center gap-1.5 rounded-[8px] px-2.5 text-[12px] font-medium transition-colors duration-150 tactile",
                  workspacePath
                    ? "bg-accent-soft text-accent"
                    : "text-ink3 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
                )}
              >
                <Icon name="folder" size={12.5} className="shrink-0" />
                <span className="truncate">
                  {workspaceName ?? t("chat.noProject")}
                </span>
                <Icon
                  name="chevronDown"
                  size={10}
                  className={cx(
                    "shrink-0 opacity-75 transition-transform duration-150",
                    projectOpen && "rotate-180",
                  )}
                />
              </button>
              <Popover
                open={projectOpen}
                direction="up"
                className="absolute bottom-[calc(100%+10px)] left-0 z-30 w-[220px] p-1.5"
              >
                <div className="max-h-[260px] space-y-0.5 overflow-y-auto">
                  {workspaces.map((workspace) => {
                    const selected = workspace.path === workspacePath;
                    return (
                      <button
                        key={workspace.path}
                        type="button"
                        onClick={() => {
                          onSelectWorkspace(workspace.path);
                          setProjectOpen(false);
                        }}
                        className={cx(
                          "flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[12.5px] transition-colors",
                          selected
                            ? "bg-accent-soft/75 font-medium text-ink"
                            : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
                        )}
                      >
                        <Icon
                          name="folder"
                          size={13}
                          className={cx("shrink-0", selected ? "text-accent" : "text-ink3")}
                        />
                        <span className="min-w-0 flex-1 truncate">{workspace.name}</span>
                        {selected ? (
                          <Icon name="check" size={13} className="shrink-0 text-accent" />
                        ) : null}
                      </button>
                    );
                  })}
                  <button
                    type="button"
                    onClick={() => {
                      onSelectWorkspace(null);
                      setProjectOpen(false);
                    }}
                    className={cx(
                      "flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[12.5px] transition-colors",
                      workspacePath === null
                        ? "bg-accent-soft/75 font-medium text-ink"
                        : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
                    )}
                  >
                    <Icon
                      name="folder"
                      size={13}
                      className={cx(
                        "shrink-0",
                        workspacePath === null ? "text-accent" : "text-ink3",
                      )}
                    />
                    <span className="min-w-0 flex-1 truncate">{t("chat.noProject")}</span>
                    {workspacePath === null ? (
                      <Icon name="check" size={13} className="shrink-0 text-accent" />
                    ) : null}
                  </button>
                </div>
              </Popover>
            </div>
            </>
          ) : null}
        </div>

        <div className="ml-auto flex min-w-0 items-center gap-1">
          <ModelThinkingPicker
            open={modelPickerOpen}
            onOpenChange={onModelPickerOpenChange}
            engines={engines}
            engineId={engine?.id ?? null}
            value={model}
            onPick={onPickModel}
            onGoProviders={onGoProviders}
            onOpenParams={onOpenParams}
            thinkingMode={thinkingMode}
            reasoningEffort={reasoningEffort}
            onThinkingChange={onThinkingChange}
            switchingModel={switchingModel}
          />

          {streaming ? (
            <button
              type="button"
              onClick={onStop}
              title={omp ? t("chat.ompCancelTurn") : t("chat.stopGenerating")}
              aria-label={omp ? t("chat.ompCancelTurn") : t("chat.stopGenerating")}
              className="flex h-[30px] w-[30px] shrink-0 items-center justify-center rounded-full bg-accent-soft text-accent transition-[background-color,color,transform] duration-150 ease-[var(--ease-spring)] hover:bg-accent-fill hover:text-on-accent-fill active:scale-95"
            >
              <span aria-hidden="true" className="h-[9px] w-[9px] rounded-[2.5px] bg-current" />
            </button>
          ) : (
            <button
              type="button"
              onClick={onSend}
              disabled={!canSend}
              className="group relative flex h-[30px] w-[30px] shrink-0 items-center justify-center rounded-full transition-[transform] duration-150 ease-[var(--ease-spring)] enabled:active:[transform:scale(0.95)]"
              aria-label={t("chat.send")}
            >
              <span
                aria-hidden="true"
                className={cx(
                  "absolute inset-0 rounded-full bg-accent-fill transition-[transform,opacity,box-shadow,background-color]",
                  canSend
                    ? "[transform:scale(1)] opacity-100 shadow-[0_2px_8px_-2px_var(--accent-glow)] duration-[300ms] ease-[var(--ease-spring-snappy)] group-hover:bg-[color-mix(in_oklab,var(--accent-fill)_88%,var(--ink))]"
                    : "[transform:scale(0.55)] opacity-0 shadow-none duration-[160ms] ease-[var(--ease-exit)]",
                )}
              />
              <Icon
                name="arrowUp"
                size={14.5}
                strokeWidth={2.2}
                className={cx(
                  "relative transition-[color,transform] ease-[var(--ease-spring)]",
                  canSend
                    ? "[transform:translateY(0)_scale(1)] text-on-accent-fill duration-[240ms]"
                    : "[transform:translateY(1px)_scale(0.92)] text-ink3/45 duration-[160ms]",
                )}
              />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function ParamsModal({
  open,
  onClose,
  settings,
  activePersona,
  onEditPersona,
  onSave,
}: {
  open: boolean;
  onClose: () => void;
  settings: Settings;
  activePersona: Persona | null;
  onEditPersona: (persona: Persona) => void;
  onSave: (patch: Partial<Settings>) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(settings);
  const wasOpenRef = useRef(false);
  useEffect(() => {
    // Background refreshes (chat://done → +600ms) must not clobber edits made
    // while the sheet is open: seed the draft on the closed → open transition.
    if (!open) {
      wasOpenRef.current = false;
      return;
    }
    if (wasOpenRef.current) return;
    wasOpenRef.current = true;
    setDraft(settings);
  }, [open, settings]);
  const save = () => {
    onSave({
      temperature: draft.temperature,
      topP: draft.topP,
      topK: draft.topK,
      minP: draft.minP,
      presencePenalty: draft.presencePenalty,
      repetitionPenalty: draft.repetitionPenalty,
      maxTokens: draft.maxTokens,
      thinkingMode: draft.thinkingMode,
      reasoningEffort: draft.reasoningEffort,
      systemPrompt: draft.systemPrompt,
    });
    onClose();
  };
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("chat.generationParams")}
      width={520}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("chat.cancel")}
          </Button>
          <Button variant="primary" onClick={save}>
            {t("chat.save")}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        {activePersona ? (
          <div className="flex items-center justify-between gap-3 rounded-[10px] border border-accent-line/60 bg-accent-soft/65 px-3 py-2">
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-[12px] font-medium text-accent">
                <Icon name={resolvePersonaIcon(activePersona.icon)} size={13} />
                <span className="truncate">{t("chat.currentPersona", { name: activePersona.name })}</span>
              </div>
              <div className="mt-0.5 text-[11px] text-ink2">
                {t("chat.personaOverrideHint")}
              </div>
            </div>
            <Button
              size="xs"
              variant="secondary"
              onClick={() => onEditPersona(activePersona)}
            >
              {t("chat.editPersona")}
            </Button>
          </div>
        ) : null}
        <div className="grid grid-cols-2 gap-4">
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              {t("chat.temperature")} <span className="font-mono text-[11px] text-ink3">{draft.temperature.toFixed(2)}</span>
            </span>
            <Slider
              min={0}
              max={2}
              step={0.05}
              value={draft.temperature}
              label={t("chat.temperature")}
              onChange={(temperature) => setDraft({ ...draft, temperature })}
            />
          </label>
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              Top P <span className="font-mono text-[11px] text-ink3">{draft.topP.toFixed(2)}</span>
            </span>
            <Slider
              min={0.01}
              max={1}
              step={0.01}
              value={draft.topP}
              label="Top P"
              onChange={(topP) => setDraft({ ...draft, topP })}
            />
          </label>
        </div>

        <div className="grid grid-cols-2 gap-x-4 gap-y-3.5">
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              Top K
              <span className="font-mono text-[11px] text-ink3">
                {draft.topK === 0 ? t("chat.unlimited") : draft.topK}
              </span>
            </span>
            <Slider
              min={0}
              max={100}
              step={1}
              value={draft.topK}
              label="Top K"
              onChange={(topK) => setDraft({ ...draft, topK })}
            />
          </label>
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              Min P <span className="font-mono text-[11px] text-ink3">{draft.minP.toFixed(2)}</span>
            </span>
            <Slider
              min={0}
              max={1}
              step={0.01}
              value={draft.minP}
              label="Min P"
              onChange={(minP) => setDraft({ ...draft, minP })}
            />
          </label>
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              {t("chat.presencePenalty")}{" "}
              <span className="font-mono text-[11px] text-ink3">{draft.presencePenalty.toFixed(2)}</span>
            </span>
            <Slider
              min={-2}
              max={2}
              step={0.05}
              value={draft.presencePenalty}
              label={t("chat.presencePenalty")}
              onChange={(presencePenalty) => setDraft({ ...draft, presencePenalty })}
            />
          </label>
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              {t("chat.repetitionPenalty")}{" "}
              <span className="font-mono text-[11px] text-ink3">{draft.repetitionPenalty.toFixed(2)}</span>
            </span>
            <Slider
              min={0.5}
              max={2}
              step={0.01}
              value={draft.repetitionPenalty}
              label={t("chat.repetitionPenalty")}
              onChange={(repetitionPenalty) => setDraft({ ...draft, repetitionPenalty })}
            />
          </label>
        </div>

        <label className="block">
          <span className="mb-1.5 flex items-baseline justify-between text-[12px] font-medium text-ink2">
            {t("chat.maxOutput")}
            <span className="text-[11px] font-normal text-ink3">{t("chat.maxOutputHint")}</span>
          </span>
          <Input
            type="number"
            min={0}
            value={draft.maxTokens || ""}
            placeholder={t("chat.unlimited")}
            onChange={(event) => setDraft({ ...draft, maxTokens: Number(event.target.value) || 0 })}
          />
        </label>

        <div>
          <span className="mb-1.5 block text-[12px] font-medium text-ink2">{t("chat.thinkingMode")}</span>
          <Segmented
            value={draft.thinkingMode}
            onChange={(value) => setDraft({ ...draft, thinkingMode: value })}
            options={[
              { value: "off", label: t("chat.thinkingModeOff") },
              { value: "on", label: t("chat.thinkingModeOn") },
            ]}
          />
          {draft.thinkingMode === "on" ? (
            <div className="mt-2.5">
              <Segmented
                size="sm"
                value={draft.reasoningEffort}
                onChange={(value) => setDraft({ ...draft, reasoningEffort: value })}
                options={[
                  { value: "low", label: "Low" },
                  { value: "medium", label: "Medium" },
                  { value: "high", label: "High" },
                  { value: "xhigh", label: "XHigh" },
                ]}
              />
            </div>
          ) : null}
        </div>

        <label className="block">
          <span className="mb-1.5 block text-[12px] font-medium text-ink2">{t("chat.systemPrompt")}</span>
          <Textarea
            rows={3}
            value={draft.systemPrompt}
            placeholder={t("chat.systemPromptPlaceholder")}
            onChange={(event) => setDraft({ ...draft, systemPrompt: event.target.value })}
          />
        </label>
      </div>
    </Modal>
  );
}

function toolDisplayName(name: string): string {
  switch (name) {
    case "persona.list":
      return i18n.t("chat.toolPersonaList");
    case "persona.create":
      return i18n.t("chat.toolPersonaCreate");
    case "persona.update":
      return i18n.t("chat.toolPersonaUpdate");
    case "persona.switch":
      return i18n.t("chat.toolPersonaSwitch");
    case "voice.list":
      return i18n.t("chat.toolVoiceList");
    case "voice.create":
      return i18n.t("chat.toolVoiceCreate");
    case "voice.update":
      return i18n.t("chat.toolVoiceUpdate");
    case "voice.switch":
      return i18n.t("chat.toolVoiceSwitch");
    case "voice.preview":
      return i18n.t("chat.toolVoicePreview");
    case "generate_speech":
      return i18n.t("chat.toolSendSpeech");
    case "read_text_file":
      return i18n.t("chat.toolReadTextFile");
    case "write_text_file":
      return i18n.t("chat.toolWriteTextFile");
    case "list_directory":
      return i18n.t("chat.toolListDirectory");
    case "run_shell_command":
      return i18n.t("chat.toolRunShellCommand");
    default:
      return name;
  }
}
