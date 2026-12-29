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
  type DragEvent,
  type KeyboardEvent,
  type RefObject,
} from "react";

import { AnimatePresence, motion } from "motion/react";
import { createPortal } from "react-dom";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  Button,
  Callout,
  Collapsible,
  Icon,
  IconButton,
  Input,
  MenuDivider,
  MenuItem,
  Modal,
  Pill,
  Popover,
  Segmented,
  Slider,
  Spinner,
  Tag,
  Textarea,
  ThinkingIndicator,
  Tooltip,
  copyText,
  cx,
  easings,
  springs,
  useClickOutside,
  useOverlayEscape,
  usePresence,
} from "midou-ui";

import { AssistantTrace } from "../components/AssistantTrace";
import {
  AttachButton,
  AttachmentChip,
  Composer,
  ComposerAction,
  ComposerQueue,
  ComposerToggle,
  PermissionPicker,
  SendButton,
} from "../components/ChatComposerParts";
import { ChatSidebar } from "../components/ChatSidebar";
import { LocalImage } from "../components/LocalImage";
import { MarkdownView } from "../components/Markdown";
import {
  ModelThinkingPicker,
  OmpModelPicker,
} from "../components/ModelThinkingPicker";
import {
  PersonaEditorModal,
  resolvePersonaIcon,
} from "../components/PersonaEditorModal";
import i18n from "../i18n";
import { firstPermissionForThread } from "../lib/acpPermissions";
import { api, errorMessage } from "../lib/api";
import { resolvePersonaId } from "../lib/defaults";
import { takeAttachmentQuota } from "../lib/drop";
import { queuePreviewText } from "../lib/inputQueue";
import {
  MAX_ATTACHMENT_TEXT_BYTES,
  attachmentExt,
  attachmentKindOf,
  duration,
  maskToolMarkup,
  stateLabel,
} from "../lib/format";
import type {
  AcpPermissionRequest,
  AttachmentPick,
  ChatMessage,
  ChatPermissionMode,
  EngineView,
  ModelRow,
  OmpModelCatalog,
  OmpModelOption,
  Persona,
  QueuedMessage,
  Settings,
  UserAttachment,
} from "../lib/types";
import { useApp } from "../store";

/// 输入框一次最多几个附件（图片与文本/代码文件合计）。
const MAX_ATTACHMENTS = 4;

/// omp 模型目录尚未加载时共享的空列表，避免每次渲染分配新数组。
const EMPTY_OMP_MODELS: OmpModelOption[] = [];

/// 当前会话无排队消息时共享的空数组，避免选择器每次返回新引用。
const EMPTY_QUEUE: QueuedMessage[] = [];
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
    reader.onerror = () =>
      reject(reader.error ?? new Error(i18n.t("chat.clipboardImageFailed")));
    reader.readAsDataURL(file);
  });
}

/// 字节截断可能落在多字节字符中间：FileReader 会用 U+FFFD 替换残尾，
/// 使解码结果超出字节上限。按码点回退到上限内的最长前缀。
function trimToUtf8Limit(text: string): string {
  const encoder = new TextEncoder();
  if (encoder.encode(text).length <= MAX_ATTACHMENT_TEXT_BYTES) return text;
  let out = text;
  while (encoder.encode(out).length > MAX_ATTACHMENT_TEXT_BYTES) {
    const last = out.codePointAt(out.length - 1);
    out = out.slice(0, out.length - (last !== undefined && last > 0xffff ? 2 : 1));
  }
  return out;
}

/// 拖入的文本/代码文件先截断再落盘：误拖几个 GB 的文件也不会整份进内存。
function readAsTextSlice(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(trimToUtf8Limit(String(reader.result ?? "")));
    reader.onerror = () =>
      reject(reader.error ?? new Error(i18n.t("chat.fileReadFailed")));
    reader.readAsText(file.slice(0, MAX_ATTACHMENT_TEXT_BYTES));
  });
}

function hasDroppablePayload(dataTransfer: DataTransfer | null): boolean {
  if (!dataTransfer) return false;
  return (
    dataTransfer.types.includes("Files") ||
    dataTransfer.types.includes("text/plain")
  );
}

export function ChatPage() {
  const { t } = useTranslation();
  // 分开订阅热字段：日志、下载进度和引擎状态不再带动整段对话重渲染。
    const chat = useApp((state) => state.snapshot?.chat);
    const engines = useApp((state) => state.snapshot?.providerEngines) ?? [];
    const providerList = useApp((state) => state.snapshot?.providers);
    const personas = useApp((state) => state.snapshot?.personas) ?? [];
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const settings = useApp((state) => state.snapshot?.settings);
  const selectedEngineId = useApp((state) => state.selectedEngine);
  const selectedModel = useApp((state) => state.selectedModel);
  const switchModel = useApp((state) => state.switchModel);
  const switchingModel = useApp((state) => state.switchingModel);
  const openSettingsSection = useApp((state) => state.openSettingsSection);
  const applyChat = useApp((state) => state.applyChat);
  const startNewChat = useApp((state) => state.startNewChat);
  const send = useApp((state) => state.send);
  const sendAcp = useApp((state) => state.sendAcp);
  const respondPermission = useApp((state) => state.respondPermission);
  const acpPermissions = useApp((state) => state.acpPermissions);
  const page = useApp((state) => state.page);
  const ompModels = useApp((state) => state.ompModels);
  const ompModelsLoading = useApp((state) => state.ompModelsLoading);
  const ompModelsError = useApp((state) => state.ompModelsError);
  const loadOmpModels = useApp((state) => state.loadOmpModels);
  const switchOmpModel = useApp((state) => state.switchOmpModel);
  const generateVideo = useApp((state) => state.generateVideo);
  const stop = useApp((state) => state.stop);
  const enqueueMessage = useApp((state) => state.enqueueMessage);
  const removeQueuedMessage = useApp((state) => state.removeQueuedMessage);
  const clearQueuedMessages = useApp((state) => state.clearQueuedMessages);
  const recallQueuedMessage = useApp((state) => state.recallQueuedMessage);
  const sendQueuedNow = useApp((state) => state.sendQueuedNow);
  const toast = useApp((state) => state.toast);
  const draft = useApp((state) => state.composerDraft);
  const setDraft = useApp((state) => state.setComposerDraft);
  const phase = useApp((state) => state.chatPhase);
  // 侧栏开合上收到 store：顶栏左簇折叠按钮与 ⌘B 共用。
  const sidebarOpen = useApp((state) => state.sidebarOpen);
  const setSidebarOpen = useApp((state) => state.setSidebarOpen);

  const conversation = chat?.conversation ?? [];
  const activeThreadId = chat?.activeThreadId ?? null;
  const activeThread =
    chat?.threads.find((thread) => thread.id === activeThreadId) ?? null;
  // 权限弹窗只为当前会话弹出：路由认 activeThreadId，不认全局队头——别的
  // 会话占着队头时本会话的请求不被阻塞，后台会话的请求落到侧边栏信号。
  const activePermission = activeThreadId
    ? (firstPermissionForThread(acpPermissions, activeThreadId) ?? null)
    : null;
  const mode = useApp((state) => state.chatMode);
  const setMode = useApp((state) => state.setChatMode);
  useEffect(() => {
    if (!activeThread) return;
    setMode(activeThread.agent === "omp" ? "omp" : "mina");
  }, [activeThread?.id, activeThread?.agent, setMode]);
  const isOmp = mode === "omp";
    useEffect(() => {
        if (!isOmp) return;
        void loadOmpModels();
    }, [isOmp, loadOmpModels, providerList]);
    const storedOmpModel = activeThread?.ompModel ?? null;
    const ompModel = ompModels
        ? storedOmpModel &&
          ompModels.options.some((option) => option.value === storedOmpModel)
            ? storedOmpModel
            : ompModels.current
        : storedOmpModel;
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
  const queuedItems = useApp((state) => {
    const id = state.snapshot?.chat.activeThreadId;
    return id ? (state.queuedMessages[id] ?? EMPTY_QUEUE) : EMPTY_QUEUE;
  });
  const dispatchingQueueId = useApp((state) => {
    const id = state.snapshot?.chat.activeThreadId;
    return id ? (state.immediateQueueTarget[id] ?? null) : null;
  });
  const livePhase =
    phase && phase.threadId === activeThreadId ? phase.phase : null;

  const [paramsOpen, setParamsOpen] = useState(false);
  const [images, setImages] = useState<string[]>([]);
  const [files, setFiles] = useState<AttachmentPick[]>([]);
  const imagesRef = useRef(images);
  imagesRef.current = images;
  const filesRef = useRef(files);
  filesRef.current = files;
  const [dropActive, setDropActive] = useState(false);
  const dropDepthRef = useRef(0);
  const [jumpVisible, setJumpVisible] = useState(false);
  const selectedRow = engine?.models.find((row) => row.id === model);
  const supportsChat = selectedRow?.capabilities.includes("chat") ?? true;
  const videoCapable = Boolean(selectedRow?.capabilities.includes("video"));
  const [videoMode, setVideoMode] = useState(false);
  const [voiceMode, setVoiceMode] = useState(() =>
    Boolean(activeThread?.voiceReplies),
  );
  const voiceCapable = useMemo(
    () =>
      engines.some((row) =>
        row.models.some((item) =>
          item.capabilities.some(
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
  const [draftPersonaId, setDraftPersonaId] = useState<string>(() =>
    resolvePersonaId(personas, activeThread?.personaId, settings?.defaultPersonaId),
  );
  const [personaEditor, setPersonaEditor] = useState<{
    open: boolean;
    target: Persona | null;
    selectOnCreate: boolean;
  }>({ open: false, target: null, selectOnCreate: false });

  // 对话页常驻：切走页面时收起挂在 body 上的弹窗。
  useEffect(() => {
    let prev = useApp.getState().page;
    return useApp.subscribe((state) => {
      if (state.page === prev) return;
      const leftChat = prev === "chat" && state.page !== "chat";
      prev = state.page;
      if (!leftChat) return;
      setParamsOpen(false);
      setPersonaEditor((current) =>
        current.open
          ? { open: false, target: null, selectOnCreate: false }
          : current,
      );
    });
  }, []);

  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const lastScrollTopRef = useRef(0);
  const scrollRafRef = useRef<number | null>(null);
  const jumpVisibleRef = useRef(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const pasteEventAt = useRef(0);
  const sendingRef = useRef(false);
  const [sending, setSending] = useState(false);

  useEffect(() => {
    if (!videoCapable) {
      setVideoMode(false);
    } else if (!supportsChat) {
      setVideoMode(true);
    } else {
      setVideoMode(false);
    }
  }, [videoCapable, supportsChat, engine?.id, model, activeThreadId]);

  const visibleMessages = useMemo(
    () => conversation.filter((message) => message.role !== "tool"),
    [conversation],
  );
  const isEmpty = visibleMessages.length === 0;

  useEffect(() => {
    if (!activeThread || activeThread.messages.length === 0) {
      setDraftPersonaId(
        resolvePersonaId(
          personas,
          activeThread?.personaId,
          settings?.defaultPersonaId,
        ),
      );
    }
  }, [
    activeThreadId,
    activeThread?.personaId,
    activeThread?.messages.length,
    personas,
    settings?.defaultPersonaId,
  ]);

  const ensuringDraftRef = useRef(false);
  useEffect(() => {
    if (!chat || activeThreadId || ensuringDraftRef.current) return;
    ensuringDraftRef.current = true;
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

  // 监听消息内容列高度变化：用 rAF 合并贴底滚动，消除流式期高频抖动与布局争抢。
  useEffect(() => {
    const content = contentRef.current;
    if (!content || typeof ResizeObserver === "undefined") return;
    const scheduleStick = () => {
      if (!stickRef.current || scrollRafRef.current !== null) return;
      scrollRafRef.current = window.requestAnimationFrame(() => {
        scrollRafRef.current = null;
        if (!stickRef.current) return;
        const element = scrollRef.current;
        if (!element) return;
        if (element.scrollHeight - element.scrollTop - element.clientHeight > 1) {
          element.scrollTop = element.scrollHeight;
        }
      });
    };
    const observer = new ResizeObserver(scheduleStick);
    observer.observe(content);
    const element = scrollRef.current;
    if (element) observer.observe(element);
    return () => {
      observer.disconnect();
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
    };
  }, [activeThreadId, isEmpty]);

  useEffect(() => {
    const focusComposer = () => textareaRef.current?.focus();
    window.addEventListener("mina:focus-composer", focusComposer);
    return () => window.removeEventListener("mina:focus-composer", focusComposer);
  }, []);

  // 区分用户主动上滑与流式增长：上滑超过 90px 即解除贴底，不再抢滚动条。
  const onScroll = () => {
    const element = scrollRef.current;
    if (!element) return;
    const scrollTop = element.scrollTop;
    const distance = element.scrollHeight - scrollTop - element.clientHeight;
    const scrolledUp = scrollTop < lastScrollTopRef.current - 2;
    lastScrollTopRef.current = scrollTop;
    if (scrolledUp && distance >= 90) {
      stickRef.current = false;
    } else if (distance < 90) {
      stickRef.current = true;
    }
    const nextJump = distance > 240;
    if (nextJump !== jumpVisibleRef.current) {
      jumpVisibleRef.current = nextJump;
      setJumpVisible(nextJump);
    }
  };

  useEffect(() => {
    if (isEmpty && jumpVisibleRef.current) {
      jumpVisibleRef.current = false;
      setJumpVisible(false);
    }
  }, [isEmpty, activeThreadId]);

  const activePersonaId =
    activeThread && activeThread.messages.length > 0
      ? resolvePersonaId(
          personas,
          activeThread.personaId,
          settings?.defaultPersonaId,
        )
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

  const handleSetPermissionMode = async (nextMode: ChatPermissionMode) => {
    if (!activeThread) return;
    if ((activeThread.permissionMode ?? "ask") === nextMode) return;
    try {
      const nextChat = await api.setChatPermissionMode(activeThread.id, nextMode);
      applyChat(nextChat);
      if (nextMode === "auto") {
        toast("info", t("chat.ompPermissionAutoEnabled"));
      } else if (nextMode === "full") {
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
      const added =
        list.find((workspace) => !before.has(workspace.path)) ??
        list[list.length - 1];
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

  const doSend = async (
    text: string,
    imageList: string[],
    fileList: UserAttachment[],
  ) => {
    if (sendingRef.current) return;
    sendingRef.current = true;
    setSending(true);
    try {
      const ok = isOmp
        ? await sendAcp(text, imageList, fileList)
        : await send(text, imageList, activePersonaId, voiceMode, fileList);
      if (ok) {
        setDraft("");
        setImages([]);
        setFiles([]);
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
    if (!text && images.length === 0 && files.length === 0) return;
    if (streaming) {
      if (!activeThreadId) return;
      if (!isOmp) {
        if (videoMode && videoCapable) {
          if (files.length) {
            toast("warning", t("chat.videoFilesUnsupported"));
            return;
          }
        } else if (!engine || !model) {
          toast("warning", t("chat.needModel"));
          return;
        }
      }
      enqueueMessage({
        threadId: activeThreadId,
        text,
        images: images.slice(),
        files: files.slice(),
        agent: isOmp ? "omp" : "mina",
        videoMode: !isOmp && videoMode && videoCapable,
        personaId: activePersonaId,
        voiceReplies: voiceMode,
      });
      setDraft("");
      setImages([]);
      setFiles([]);
      if (!isOmp && videoMode && videoCapable && supportsChat) {
        setVideoMode(false);
      }
      requestAnimationFrame(() => textareaRef.current?.focus());
      return;
    }
    if (isOmp) {
      await doSend(
        text,
        images,
        files.map((item) => ({ path: item.path, name: item.name })),
      );
      return;
    }
    if (videoMode && videoCapable) {
      if (files.length) {
        toast("warning", t("chat.videoFilesUnsupported"));
        return;
      }
      sendingRef.current = true;
      setSending(true);
      try {
        const ok = await generateVideo(text, images);
        if (ok) {
          setDraft("");
          setImages([]);
          stickRef.current = true;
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
    await doSend(
      text,
      images,
      files.map((item) => ({ path: item.path, name: item.name })),
    );
  };

  const handleRecallQueued = (itemId?: string) => {
    if (!activeThreadId) return;
    const currentText = draft.trim();
    const hasCurrentDraft =
      currentText.length > 0 || images.length > 0 || files.length > 0;
    const stash = hasCurrentDraft
      ? {
          threadId: activeThreadId,
          text: currentText,
          images: images.slice(),
          files: files.slice(),
          agent: (isOmp ? "omp" : "mina") as "mina" | "omp",
          videoMode: !isOmp && videoMode && videoCapable,
          personaId: activePersonaId,
          voiceReplies: voiceMode,
        }
      : null;
    const recalled = recallQueuedMessage(activeThreadId, itemId, stash);
    if (!recalled) return;
    setDraft(recalled.text);
    setImages(recalled.images);
    setFiles(recalled.files);
    if (!isOmp && videoCapable) {
      setVideoMode(recalled.videoMode);
    }
    if (!isOmp && voiceCapable) {
      setVoiceMode(recalled.voiceReplies);
    }
    requestAnimationFrame(() => {
      const area = textareaRef.current;
      if (!area) return;
      area.focus();
      const caret = recalled.text.length;
      area.setSelectionRange(caret, caret);
    });
  };

  const handleSendQueuedNow = (itemId: string) => {
    if (!activeThreadId) return;
    stickRef.current = true;
    void sendQueuedNow(activeThreadId, itemId).then(() => {
      requestAnimationFrame(() => scrollToBottom(scrollRef));
    });
  };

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
    if (
      event.key === "ArrowUp" &&
      !event.metaKey &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.shiftKey &&
      draft.length === 0 &&
      images.length === 0 &&
      files.length === 0 &&
      queuedItems.length > 0
    ) {
      event.preventDefault();
      handleRecallQueued();
      return;
    }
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

  const addAttachments = async () => {
    try {
      const picked = await api.pickAttachments();
      if (!picked.length) return;
      const currentTotal = imagesRef.current.length + filesRef.current.length;
      const { taken, truncated } = takeAttachmentQuota(
        picked,
        currentTotal,
        MAX_ATTACHMENTS,
      );
      if (truncated > 0 || taken.length === 0) {
        toast("warning", t("chat.maxAttachments", { count: MAX_ATTACHMENTS }));
      }
      if (!taken.length) return;
      const addedImages = taken
        .filter((pick) => pick.kind === "image")
        .map((pick) => pick.path);
      const addedFiles = taken.filter((pick) => pick.kind !== "image");
      if (addedImages.length) {
        setImages((current) => [...current, ...addedImages].slice(0, MAX_ATTACHMENTS));
      }
      if (addedFiles.length) {
        setFiles((current) => [...current, ...addedFiles].slice(0, MAX_ATTACHMENTS));
      }
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const attachImageFiles = async (imageFiles: File[]) => {
    const currentTotal = imagesRef.current.length + filesRef.current.length;
    const { taken, truncated } = takeAttachmentQuota(
      imageFiles,
      currentTotal,
      MAX_ATTACHMENTS,
    );
    if (!taken.length) {
      toast("warning", t("chat.maxAttachments", { count: MAX_ATTACHMENTS }));
      return;
    }
    if (truncated > 0) {
      toast("warning", t("chat.maxAttachments", { count: MAX_ATTACHMENTS }));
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
          if (next.length + filesRef.current.length >= MAX_ATTACHMENTS) break;
          next.push(path);
        }
        return next;
      });
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const pasteImages = async (event: ClipboardEvent<HTMLTextAreaElement>) => {
    pasteEventAt.current = performance.now();
    const clipboard = event.clipboardData;
    if (!clipboard) return;
    const pasted = Array.from(clipboard.items)
      .filter((item) => item.kind === "file" && item.type.startsWith("image/"))
      .map((item) => item.getAsFile())
      .filter((file): file is File => Boolean(file));
    if (!pasted.length) return;
    const text = clipboard.getData("text/plain").trim();
    if (text && !looksLikeImageReference(text)) return;
    event.preventDefault();
    await attachImageFiles(pasted);
  };

  const pasteFromClipboard = async () => {
    if (imagesRef.current.length + filesRef.current.length >= MAX_ATTACHMENTS) {
      toast("warning", t("chat.maxAttachments", { count: MAX_ATTACHMENTS }));
      return;
    }
    try {
      const path = await api.pasteImageFromClipboard();
      if (!path) return;
      setImages((current) =>
        current.length + filesRef.current.length >= MAX_ATTACHMENTS
          ? current
          : [...current, path],
      );
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const insertDraftText = (text: string) => {
    const area = textareaRef.current;
    const current = useApp.getState().composerDraft;
    const start = area?.selectionStart ?? current.length;
    const end = area?.selectionEnd ?? start;
    setDraft(current.slice(0, start) + text + current.slice(end));
    area?.focus();
    const caret = start + text.length;
    window.setTimeout(() => {
      const currentArea = textareaRef.current;
      if (currentArea) currentArea.setSelectionRange(caret, caret);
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

  /// 落点优先级：
  /// 1. 图片文件 → 附件缩略图
  /// 2. 文本/代码文件（attachmentKindOf 命中）→ savePastedText 成为 AttachmentChip（保留原名）
  /// 3. 其余二进制文件 → 保留 saveDroppedFile 路径进正文兜底
  /// 4. 纯文本 → 插入光标处
  const handleComposerDrop = async (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    dropDepthRef.current = 0;
    setDropActive(false);
    const dataTransfer = event.dataTransfer;
    if (!dataTransfer) return;

    const droppedFiles = Array.from(dataTransfer.files);
    const rawText = dataTransfer.getData("text/plain");
    if (droppedFiles.length === 0) {
      if (rawText) insertDraftText(rawText);
      else toast("warning", t("chat.dropUnsupported"));
      return;
    }

    const imageFiles: File[] = [];
    const textFiles: Array<{ file: File; kind: "file" | "code" }> = [];
    const otherFiles: File[] = [];
    for (const file of droppedFiles) {
      const byName = attachmentKindOf(file.name);
      if (file.type.startsWith("image/") || byName === "image") {
        imageFiles.push(file);
      } else if (byName === "file" || byName === "code") {
        textFiles.push({ file, kind: byName });
      } else {
        otherFiles.push(file);
      }
    }

    // 图片与文本/代码附件共享 MAX_ATTACHMENTS 配额。
    const attachmentItems: Array<
      | { type: "image"; file: File }
      | { type: "text"; file: File; kind: "file" | "code" }
    > = [
      ...imageFiles.map((file) => ({ type: "image" as const, file })),
      ...textFiles.map((entry) => ({
        type: "text" as const,
        file: entry.file,
        kind: entry.kind,
      })),
    ];

    if (attachmentItems.length > 0) {
      const currentTotal = imagesRef.current.length + filesRef.current.length;
      const { taken, truncated } = takeAttachmentQuota(
        attachmentItems,
        currentTotal,
        MAX_ATTACHMENTS,
      );
      if (truncated > 0 || taken.length === 0) {
        toast("warning", t("chat.maxAttachments", { count: MAX_ATTACHMENTS }));
      }
      const savedImages: string[] = [];
      const savedFiles: AttachmentPick[] = [];
      for (const item of taken) {
        if (item.file.size === 0) {
          toast("warning", t("chat.emptyAttachment", { name: item.file.name }));
          continue;
        }
        try {
          if (item.type === "image") {
            const dataUrl = await readAsDataUrl(item.file);
            savedImages.push(await api.savePastedImage(dataUrl));
          } else {
            const content = await readAsTextSlice(item.file);
            const path = await api.savePastedText(
              content,
              attachmentExt(item.file.name),
            );
            savedFiles.push({ path, kind: item.kind, name: item.file.name });
          }
        } catch (error) {
          toast("error", errorMessage(error));
        }
      }
      if (savedImages.length) {
        setImages((current) => [...current, ...savedImages].slice(0, MAX_ATTACHMENTS));
      }
      if (savedFiles.length) {
        setFiles((current) => [...current, ...savedFiles].slice(0, MAX_ATTACHMENTS));
      }
    }

    if (otherFiles.length > 0) {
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
  };

  const activeWorkspace = activeThread?.workspaceId
    ? workspaces.find((workspace) => workspace.path === activeThread.workspaceId) ??
      null
    : null;
  const workspaceName = activeWorkspace?.name ?? null;
  const workspacePath = activeWorkspace?.path ?? null;

  // code 模式输入框下方的工作区/分支状态行：工作区变化或一轮结束时重取，
  // 以反映 omp 在会话中切换或新建的分支。状态行只在 code 模式渲染，mina
  // 会话不白 spawn git；旧值先清空，切工作区时不在新请求返回前短暂显示
  // 上一个工作区的分支名。
  const [workspaceBranch, setWorkspaceBranch] = useState<string | null>(null);
  const [branchEpoch, setBranchEpoch] = useState(0);
  const streamingRef = useRef(streaming);
  useEffect(() => {
    const wasStreaming = streamingRef.current;
    streamingRef.current = streaming;
    if (isOmp && wasStreaming && !streaming) setBranchEpoch((epoch) => epoch + 1);
  }, [isOmp, streaming]);
  useEffect(() => {
    setWorkspaceBranch(null);
    if (!isOmp || !workspacePath) return;
    let cancelled = false;
    api
      .workspaceBranch(workspacePath)
      .then((branch) => {
        if (!cancelled) setWorkspaceBranch(branch);
      })
      .catch(() => {
        if (!cancelled) setWorkspaceBranch(null);
      });
    return () => {
      cancelled = true;
    };
  }, [isOmp, workspacePath, branchEpoch]);

  if (!settings) return null;

  return (
    <ChatSidebar
      open={sidebarOpen}
      onOpenChange={setSidebarOpen}
      agent={isOmp ? "omp" : "mina"}
    >
      <div className="relative flex h-full min-h-0 min-w-0 flex-1 flex-col bg-canvas">
        {/* 对话标题与折叠/新建/Mina|code 已收口到顶栏左簇（Chrome.tsx），
            对话区顶部不再绘制悬浮标题与渐变遮罩。 */}
        {isEmpty ? (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute left-1/2 top-1/2 z-0 h-[min(900px,88%)] w-[min(1400px,96%)] -translate-x-1/2 -translate-y-1/2 blur-[44px]"
            style={{
              background:
                "radial-gradient(ellipse 50% 50% at 50% 50%, color-mix(in oklab, var(--accent) 20%, transparent) 0%, color-mix(in oklab, var(--accent) 8%, transparent) 48%, transparent 75%)",
            }}
          />
        ) : null}

        <div
          ref={scrollRef}
          onScroll={onScroll}
          className={cx(
            // 自定义 6px 胶囊滚动条槽位恒预留，切会话不横跳；关掉滚动锚定，
            // 贴底逻辑完全由 stickRef 管理。
            "relative z-[1] overflow-x-hidden overflow-y-scroll [overflow-anchor:none]",
            isEmpty
              ? "flex min-h-0 flex-auto flex-col items-center justify-end pb-3"
              : "min-h-0 flex-1",
          )}
        >
          {isEmpty ? (
            <div className="mx-auto w-full max-w-[720px] px-6">
              <Welcome threadId={activeThreadId} />
            </div>
          ) : (
            <div
              ref={contentRef}
              className="mx-auto w-full max-w-[clamp(820px,calc(75%+12px),1248px)] px-6 pb-6 pt-8 transition-[max-width] duration-[420ms] ease-[var(--ease-spring)]"
            >
              {!isOmp && activePersona ? (
                <div className="mb-3 flex flex-wrap items-center justify-center gap-1.5">
                  <span className="inline-flex h-[22px] items-center gap-1.5 rounded-full border border-accent-line/55 bg-accent-soft/80 px-2.5 text-[11px] font-medium text-accent">
                    {activePersona.identity?.referenceImages?.[0] ? (
                      <LocalImage
                        path={activePersona.identity.referenceImages[0]}
                        eager
                        className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                        placeholderClassName="h-3.5 w-3.5 rounded-full"
                      />
                    ) : (
                      <Icon name={resolvePersonaIcon(activePersona.icon)} size={11} />
                    )}
                    {activePersona.name}
                  </span>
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
                const showDifferentPersona =
                  Boolean(messagePersona) &&
                  messagePersona?.id !== activePersona?.id;
                return (
                  <AssistantMessage
                    key={message.id}
                    message={message}
                    turnId={message.id}
                    voiceMode={voiceMode}
                    stage={
                      message.id === activeTurnId
                        ? (livePhase ?? inferPhase(runtime))
                        : null
                    }
                    personaBadge={!isOmp && showDifferentPersona ? messagePersona : null}
                    activePersonaId={activePersona?.id ?? activePersonaId}
                    activeIdentityName={
                      activePersona
                        ? activePersona.identity?.name || activePersona.name
                        : t("chat.persona")
                    }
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

          <div
            className={cx(
              "mx-auto w-full px-6 transition-[max-width] duration-[420ms] ease-[var(--ease-spring)]",
              isEmpty ? "max-w-[720px]" : "max-w-[clamp(820px,75%,1248px)]",
            )}
          >
            <ChatComposer
              value={draft}
              onChange={setDraft}
              onSend={() => void submit()}
              onStop={() => activeTurnId && void stop(activeTurnId)}
              agent={isOmp ? "omp" : "mina"}
              permissionMode={activeThread?.permissionMode ?? "ask"}
              onPermissionModeChange={(nextMode) =>
                void handleSetPermissionMode(nextMode)
              }
              workspaceName={workspaceName}
              workspacePath={workspacePath}
              workspaceBranch={workspaceBranch}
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
              queuedItems={queuedItems}
              dispatchingQueueId={dispatchingQueueId}
              onSendQueuedNow={handleSendQueuedNow}
              onEditQueued={handleRecallQueued}
              onRemoveQueued={(itemId) => {
                if (activeThreadId) removeQueuedMessage(activeThreadId, itemId);
              }}
              onClearQueued={() => {
                if (activeThreadId) clearQueuedMessages(activeThreadId);
              }}
              engine={engine}
              model={model}
              ompModel={ompModel}
              ompModels={ompModels}
              ompModelsLoading={ompModelsLoading}
              ompModelsError={ompModelsError}
              ompModelDisabled={!activeThread}
              onPickOmpModel={(picked) => {
                if (activeThread) void switchOmpModel(activeThread.id, picked);
              }}
              runtime={runtime}
              switchingModel={Boolean(switchingModel)}
              engines={engines}
              onPickModel={(pickedEngine, row) =>
                void switchModel(pickedEngine.id, row.id)
              }
              onGoProviders={() => openSettingsSection("providers")}
              images={images}
              files={files}
              onAddAttachments={() => void addAttachments()}
              onRemoveImage={(index) =>
                setImages((current) => current.filter((_, at) => at !== index))
              }
              onRemoveFile={(index) =>
                setFiles((current) => current.filter((_, at) => at !== index))
              }
              onOpenParams={() => setParamsOpen(true)}
              textareaRef={textareaRef}
              scrollRef={scrollRef}
              onKeyDown={onKeyDown}
              thinkingMode={activePersona?.thinkingMode ?? settings.thinkingMode}
              reasoningEffort={
                activePersona?.reasoningEffort ?? settings.reasoningEffort
              }
              videoMode={videoMode}
              videoCapable={videoCapable}
              supportsChat={supportsChat}
              onToggleVideoMode={() => setVideoMode((value) => !value)}
              onExitMediaMode={() => setVideoMode(false)}
              voiceMode={voiceMode}
              voiceCapable={voiceCapable}
              onToggleVoiceMode={() => void toggleVoiceMode()}
              onThinkingChange={(nextMode, effort) => {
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
                      thinkingMode: nextMode,
                      reasoningEffort:
                        nextMode === "on"
                          ? (effort ??
                            activePersona.reasoningEffort ??
                            settings.reasoningEffort)
                          : null,
                      identity: activePersona.identity,
                    })
                    .then((list) => {
                      const current = useApp.getState().snapshot;
                      if (current) {
                        useApp.setState({
                          snapshot: { ...current, personas: list },
                        });
                      }
                    })
                    .catch((error) => toast("error", errorMessage(error)));
                  return;
                }
                void useApp.getState().updateSettings({
                  thinkingMode: nextMode,
                  ...(effort ? { reasoningEffort: effort } : {}),
                });
              }}
              personas={personas}
              activePersona={activePersona}
              defaultPersonaId={defaultPersonaId}
              onSelectPersona={(personaId) => void handleSelectPersona(personaId)}
              onCreatePersona={() =>
                setPersonaEditor({
                  open: true,
                  target: null,
                  selectOnCreate: true,
                })
              }
              onEditPersona={(persona) =>
                setPersonaEditor({
                  open: true,
                  target: persona,
                  selectOnCreate: false,
                })
              }
              onOpenPersonaSettings={() => {
                openSettingsSection("personas");
              }}
            />
          </div>
        </div>

        {/* 空态居中弹性占位：发送首条消息时平滑收起，输入框随之落底。 */}
        <div
          aria-hidden="true"
          className={cx(
            "min-h-0 transition-[flex-grow] duration-[420ms] ease-[var(--ease-spring)]",
            isEmpty ? "flex-[1_1_0%]" : "flex-[0_1_0%]",
          )}
        />

        <ParamsModal
          open={paramsOpen}
          onClose={() => setParamsOpen(false)}
          settings={settings}
          personas={personas}
          activePersona={activePersona}
          onSelectPersona={(personaId) => void handleSelectPersona(personaId)}
          onSave={(patch) => void useApp.getState().updateSettings(patch)}
        />

        <PersonaEditorModal
          open={personaEditor.open}
          onClose={() =>
            setPersonaEditor({
              open: false,
              target: null,
              selectOnCreate: false,
            })
          }
          persona={personaEditor.target}
          settings={settings}
          onSaved={(_list, savedId) => {
            if (personaEditor.selectOnCreate && savedId) {
              void handleSelectPersona(savedId);
            }
          }}
        />

        {page === "chat" && activePermission ? (
          <AcpPermissionModal
            key={`${activePermission.threadId}:${activePermission.requestId}`}
            request={activePermission}
            onRespond={(optionId) =>
              void respondPermission(
                activePermission.threadId,
                activePermission.requestId,
                optionId,
              )
            }
          />
        ) : null}
      </div>
    </ChatSidebar>
  );
}

/// omp 权限请求弹窗：标题绑定 chat.ompPermissionTitle（截图 harness 以该文案断言）。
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
      closeLabel={t("common.close")}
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
  if (runtime.state === "loading")
    return runtime.phase ?? i18n.t("chat.loadingModel");
  return null;
}

function scrollToBottom(ref: RefObject<HTMLDivElement | null>) {
  requestAnimationFrame(() => {
    const element = ref.current;
    if (!element) return;
    element.scrollTo({ top: element.scrollHeight, behavior: "auto" });
  });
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
        "glass-panel group absolute -top-11 left-1/2 z-20 flex h-[32px] w-[32px] -translate-x-1/2 cursor-pointer items-center justify-center rounded-full text-ink2 transition-colors hover:text-ink tactile",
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

function pickWelcomeIndex(): number {
  const count = WELCOME_QUESTIONS.length;
  let index = Math.floor(Math.random() * count);
  if (index === lastWelcomeIndex) {
    index = (index + 1 + Math.floor(Math.random() * (count - 1))) % count;
  }
  lastWelcomeIndex = index;
  return index;
}

/// 空态欢迎语：逐字模糊浮现弹簧动效（展示级排版）。
function Welcome({ threadId }: { threadId: string | null }) {
  const { t } = useTranslation();
  const [welcome, setWelcome] = useState(() => ({
    index: pickWelcomeIndex(),
    replay: 0,
  }));
  const lastThreadRef = useRef<string | null>(threadId);

  useEffect(() => {
    if (lastThreadRef.current === threadId) return;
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
      <div className="overflow-hidden pt-[0.08em] pb-[0.14em]">
        <h2
          key={welcome.replay}
          aria-label={phrase}
          className="m-0 text-center text-[clamp(24px,3vw,30px)] font-semibold leading-[1.32] tracking-[-0.02em] text-ink whitespace-nowrap max-[720px]:whitespace-normal"
        >
          {chars.map((char, index) => (
            <motion.span
              key={index}
              aria-hidden="true"
              initial={{ opacity: 0, y: "0.5em", filter: "blur(4px)" }}
              animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
              transition={{
                delay: 0.04 + (index * stagger) / 1000,
                duration: 0.24,
                ease: easings.out,
              }}
              className="inline-block whitespace-pre"
            >
              {char}
            </motion.span>
          ))}
        </h2>
      </div>
    </div>
  );
}

const UserMessage = memo(function UserMessage({
  message,
}: {
  message: ChatMessage;
}) {
  const { t } = useTranslation();
  const userFiles = message.userFiles ?? [];
  return (
    // 只用位移入场（不动 opacity）：避免 WKWebView 在后台挂起透明度动画导致空白。
    <motion.div
      initial={{ y: 6 }}
      animate={{ y: 0 }}
      transition={springs.gentle}
      className="group flex flex-col items-end py-3 [content-visibility:auto] [contain-intrinsic-size:auto_72px]"
    >
      {message.userImagePaths.length ? (
        <div className="mb-2 flex max-w-[80%] flex-wrap justify-end gap-1.5">
          {message.userImagePaths.map((path) => (
            <LocalImage
              key={path}
              path={path}
              className="h-[96px] w-[96px] rounded-[12px] border border-line object-cover shadow-[0_1px_2px_rgba(0,0,0,0.08)] dark:shadow-none"
            />
          ))}
        </div>
      ) : null}
      {userFiles.length ? (
        <div className="mb-2 flex max-w-[80%] flex-wrap justify-end gap-1.5">
          {userFiles.map((file) => (
            <AttachmentChip
              key={file.path}
              name={
                file.name ||
                file.path.split(/[\\/]/).pop() ||
                t("chat.fileAttachment")
              }
              kind={attachmentKindOf(file.name) ?? "file"}
            />
          ))}
        </div>
      ) : null}
      {message.content ? (
        <div className="min-w-0 max-w-[84%] rounded-[20px] rounded-tr-[6px] border border-line bg-well px-4 py-2.5 text-ink">
          <div className="select-text whitespace-pre-wrap [overflow-wrap:anywhere] text-[14.5px] leading-[1.62]">
            {message.content}
          </div>
        </div>
      ) : null}
      <div className="mt-1 flex h-5 items-center gap-1 pr-1 opacity-0 transition-opacity duration-150 group-hover:opacity-100">
        <span className="mr-1 font-mono text-[10.5px] tabular-nums text-ink3">
          {message.createdAt
            ? new Date(message.createdAt * 1000).toLocaleTimeString([], {
                hour: "2-digit",
                minute: "2-digit",
              })
            : ""}
        </span>
        <CopyButtonIcon text={message.content} label={t("chat.copyMessage")} />
      </div>
    </motion.div>
  );
});

const AssistantMessage = memo(function AssistantMessage({
  message,
  turnId,
  voiceMode,
  stage,
  personaBadge,
  activePersonaId,
  activeIdentityName,
}: {
  message: ChatMessage;
  turnId: string;
  voiceMode: boolean;
  stage: string | null;
  personaBadge: Persona | null;
  activePersonaId: string;
  activeIdentityName: string;
}) {
  const { t } = useTranslation();
  // 离开对话页时不再逐分片订阅流式正文：隐藏页不重渲染也不占用主线程。
  const stream = useApp((state) =>
    state.page === "chat" ? state.streaming[turnId] : undefined,
  );
  const rawContent = stream ? stream.content : message.content;
  const needsMask = stream ? stream.hasToolHint : true;
  const content = useMemo(
    () => (needsMask ? maskToolMarkup(rawContent) : rawContent),
    [rawContent, needsMask],
  );
  const reasoning = stream?.reasoning || message.reasoning || "";
  const streaming = Boolean(stream);
  const [traceOpen, setTraceOpen] = useState(false);

  const hasRunningTool = Boolean(
    stream?.tools.some((tool) => tool.status === "running"),
  );
  const hasReasoning = reasoning.trim().length > 0;
  const hasTools = Boolean(stream?.tools.length || message.toolCalls.length);
  const liveReasoning = streaming && !content && !hasRunningTool && hasReasoning;
  const showTrace = !voiceMode && (hasReasoning || hasTools);

  const speechChunks = stream?.speech?.length
    ? stream.speech
    : message.speechPaths?.length
      ? message.speechPaths.map((path) => ({
          path,
          note: message.speechPaths.length === 1 ? message.speechNote : null,
        }))
      : message.speechPath
        ? [{ path: message.speechPath, note: message.speechNote }]
        : [];

  const tokens = message.completionTokens ?? 0;
  const details = stream
    ? ""
    : [
        message.tokensPerSecond
          ? `${message.tokensPerSecond.toFixed(1)} tok/s`
          : null,
        tokens ? `${tokens.toLocaleString()} tokens` : null,
        message.firstTokenSeconds
          ? t("chat.firstTokenSeconds", {
              seconds: message.firstTokenSeconds.toFixed(1),
            })
          : null,
      ]
        .filter(Boolean)
        .join(" · ");
  const thinkingSeconds =
    message.thinkingSeconds ??
    (stream?.firstTokenAt ? (stream.firstTokenAt - stream.startedAt) / 1000 : null);
  const showStage =
    Boolean(stage) && !content && !reasoning && !(stream?.tools.length ?? 0);
  const hasMedia = Boolean(
    message.imagePaths.length || message.imagePath || message.videoPath,
  );
  const hasAboveWorking =
    showTrace ||
    hasMedia ||
    speechChunks.length > 0 ||
    Boolean(content) ||
    Boolean(message.error);

  return (
    <motion.div
      initial={{ y: 6 }}
      animate={{ y: 0 }}
      transition={springs.gentle}
      className={cx(
        "group py-3.5",
        !streaming && "[content-visibility:auto] [contain-intrinsic-size:auto_180px]",
      )}
    >
      {personaBadge ? (
        <div className="mb-1.5 inline-flex items-center gap-1.5 rounded-full border border-line bg-well/70 px-2 py-0.5 text-[11px] font-medium text-ink2">
          {personaBadge.identity?.referenceImages?.[0] ? (
            <LocalImage
              path={personaBadge.identity.referenceImages[0]}
              eager
              className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
              placeholderClassName="h-3.5 w-3.5 rounded-full"
            />
          ) : (
            <Icon name={resolvePersonaIcon(personaBadge.icon)} size={11} />
          )}
          <span>{personaBadge.name}</span>
        </div>
      ) : null}

      {showTrace ? (
        <AssistantTrace
          reasoning={reasoning}
          liveReasoning={liveReasoning}
          thinkingSeconds={thinkingSeconds}
          streamingTools={stream?.tools}
          toolCalls={message.toolCalls}
          toolResults={message.toolResults}
          open={traceOpen}
          onToggle={() => setTraceOpen((value) => !value)}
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

      {content ? <MarkdownView text={content} streaming={streaming} /> : null}

      {message.error ? (
        <Callout
          tone="bad"
          title={message.error}
          className="mt-2 py-2.5 text-[11.5px]"
        />
      ) : null}

      {stream ? (
        <div className={cx("space-y-1", hasAboveWorking && "mt-2")}>
          {showStage ? (
            <div className="truncate text-[11.5px] leading-5 text-ink3">{stage}</div>
          ) : null}
          <WorkingRow startedAt={stream.startedAt} />
        </div>
      ) : (
        <div className="mt-2 flex h-[24px] items-center gap-1.5 text-[11px] text-ink3 opacity-80 transition-opacity duration-150 group-hover:opacity-100">
          {content || message.error ? (
            <CopyButtonIcon text={content} label={t("chat.copyReply")} />
          ) : null}
          {content && !message.speechPath && !message.speechPaths?.length ? (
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
    </motion.div>
  );
});

/// 运行中的唯一状态行：Orbit 图标 + 扫光「工作中」+ 连续计时，350ms 后才出现避免快答闪动。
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
    <ThinkingIndicator
      variant="orbital"
      label={t("chat.working")}
      meta={duration(Math.max(0, (now - startedAt) / 1000))}
      active
      className="py-1 text-[11.5px]"
    />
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
  const [menu, setMenu] = useState<{ path: string; x: number; y: number } | null>(
    null,
  );
  const paths = message.imagePaths.length
    ? message.imagePaths
    : message.imagePath
      ? [message.imagePath]
      : [];
  const sticker = (message.imageNote ?? "").startsWith("表情包");
  if (!paths.length && !message.videoPath) return null;
  const open = (path: string) => {
    void api.openPath(path).catch((error) => toast("error", errorMessage(error)));
  };
  const reveal = (path: string) => {
    void api.revealPath(path).catch((error) => toast("error", errorMessage(error)));
  };
  const saveAs = async (path: string) => {
    try {
      if (await api.saveImageAs(path)) toast("success", t("chat.imageSaved"));
    } catch (error) {
      toast("error", errorMessage(error));
    }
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
              className={cx(
                "group relative overflow-hidden rounded-[12px] border border-line bg-well",
                paths.length === 1 && "w-fit",
              )}
              style={paths.length === 1 ? undefined : { width: 164, height: 164 }}
              onContextMenu={(event) => {
                event.preventDefault();
                setMenu({ path, x: event.clientX, y: event.clientY });
              }}
            >
              <button
                type="button"
                onClick={() => open(path)}
                className="block cursor-pointer"
              >
                <LocalImage
                  path={path}
                  eager={paths.length === 1}
                  className={
                    paths.length === 1
                      ? sticker
                        ? "block max-h-[180px] max-w-[180px] w-auto"
                        : "block max-h-[440px] max-w-[440px] w-auto"
                      : "h-full w-full object-cover"
                  }
                  placeholderClassName={
                    paths.length === 1 ? "h-32 w-32" : "h-full w-full"
                  }
                />
              </button>
              {paths.length > 1 ? (
                <span className="pointer-events-none absolute left-1.5 top-1.5 rounded-full bg-black/45 px-1.5 py-px font-mono text-[9px] tabular-nums text-white">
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
                  title={t("chat.setPortraitEvidenceTitle", {
                    name: activeIdentityName,
                  })}
                  className="absolute bottom-2 right-2 inline-flex h-[24px] cursor-pointer items-center gap-1 rounded-full bg-black/60 px-2.5 text-[10.5px] font-medium text-white opacity-0 backdrop-blur-sm transition-opacity duration-150 hover:bg-black/80 group-hover:opacity-100 disabled:opacity-60"
                >
                  <Icon name="sparkles" size={11} />
                  <span>
                    {lockingPath === path
                      ? t("chat.saving")
                      : t("chat.setPortrait")}
                  </span>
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
              className="ml-auto shrink-0 cursor-pointer text-[9.5px] text-accent hover:underline"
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
      {menu
        ? createPortal(
            <>
              <div
                className="fixed inset-0 z-[70]"
                onMouseDown={() => setMenu(null)}
                onContextMenu={(event) => event.preventDefault()}
              />
              <div
                className="glass-panel animate-popover-in fixed z-[71] w-[190px] overflow-hidden rounded-[12px] p-1"
                style={{
                  left: Math.min(menu.x, window.innerWidth - 200),
                  top: Math.min(menu.y, window.innerHeight - 150),
                }}
              >
                <MenuItem
                  icon="external"
                  label={t("chat.openWithDefaultApp")}
                  onClick={() => {
                    setMenu(null);
                    open(menu.path);
                  }}
                />
                <MenuItem
                  icon="folder"
                  label={t("chat.revealInFinder")}
                  onClick={() => {
                    setMenu(null);
                    reveal(menu.path);
                  }}
                />
                <MenuDivider />
                <MenuItem
                  icon="download"
                  label={t("chat.saveImageAs")}
                  onClick={() => {
                    setMenu(null);
                    void saveAs(menu.path);
                  }}
                />
              </div>
            </>,
            document.body,
          )
        : null}
    </div>
  );
}

/// 微信风语音气泡：3 根动态 wave-bar 波形条（隐藏页自动暂停），播放走原生播放器。
function AudioBubble({ path, note }: { path: string; note?: string | null }) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const playback = useApp((state) => state.speechPlayback);
  const audioRef = useRef<HTMLAudioElement>(null);
  const [clipDuration, setClipDuration] = useState(0);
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

  const seconds = clipDuration > 0 ? Math.max(1, Math.round(clipDuration)) : 0;
  const width = Math.min(280, Math.max(132, 112 + seconds * 4));

  return (
    <div className="flex items-end gap-2">
      <button
        type="button"
        onClick={() => void toggle()}
        disabled={busy || failed}
        title={note ?? t("chat.voiceMessage")}
        aria-label={
          failed
            ? t("chat.audioUnplayable")
            : playing
              ? t("chat.audioStop")
              : t("chat.audioPlay")
        }
        aria-pressed={playing}
        className={cx(
          "flex h-[38px] cursor-pointer items-center gap-2 rounded-[11px] border px-3 text-left transition-[width,background-color,border-color,color] duration-200 ease-[var(--ease-spring-out)] tactile",
          playing
            ? "border-accent-line bg-accent-soft text-accent"
            : "border-line bg-surface text-ink2 hover:border-accent-line/60 hover:text-ink",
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
                playing && "animate-[wave-bar_0.9s_ease-in-out_infinite]",
              )}
              style={{
                height: 12,
                transform: playing
                  ? undefined
                  : `scaleY(${[0.35, 0.7, 0.5][index]})`,
                animationDelay: playing ? `${index * 130}ms` : undefined,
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
          if (Number.isFinite(value)) setClipDuration(value);
        }}
        onError={() => setFailed(true)}
      />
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
        "flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-well hover:text-ink tactile",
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
        "flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-well hover:text-ink tactile disabled:opacity-50",
        playing && "text-accent",
      )}
    >
      {busy ? <Spinner size={11} /> : <Icon name="speaker" size={11} />}
    </button>
  );
}

function ChatComposer({
  value,
  onChange,
  onSend,
  onStop,
  agent,
  permissionMode,
  onPermissionModeChange,
  workspaceName,
  workspacePath,
  workspaceBranch,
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
  queuedItems,
  dispatchingQueueId,
  onSendQueuedNow,
  onEditQueued,
  onRemoveQueued,
  onClearQueued,
  engine,
  model,
  ompModel,
  ompModels,
  ompModelsLoading,
  ompModelsError,
  ompModelDisabled,
  onPickOmpModel,
  runtime,
  switchingModel,
  engines,
  onPickModel,
  onGoProviders,
  images,
  files,
  onAddAttachments,
  onRemoveImage,
  onRemoveFile,
  onOpenParams,
  textareaRef,
  scrollRef,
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
  permissionMode: ChatPermissionMode;
  onPermissionModeChange: (mode: ChatPermissionMode) => void;
  workspaceName: string | null;
  workspacePath: string | null;
  workspaceBranch: string | null;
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
  queuedItems: QueuedMessage[];
  dispatchingQueueId: string | null;
  onSendQueuedNow: (itemId: string) => void;
  onEditQueued: (itemId: string) => void;
  onRemoveQueued: (itemId: string) => void;
  onClearQueued: () => void;
  engine: EngineView | null;
  model: string | null;
  ompModel: string | null;
  ompModels: OmpModelCatalog | null;
  ompModelsLoading: boolean;
  ompModelsError: string | null;
  ompModelDisabled: boolean;
  onPickOmpModel: (model: string) => void;
  runtime: EngineView["runtime"] | undefined;
  switchingModel: boolean;
  engines: EngineView[];
  onPickModel: (engine: EngineView, model: ModelRow) => void;
  onGoProviders: () => void;
  images: string[];
  files: AttachmentPick[];
  onAddAttachments: () => void;
  onRemoveImage: (index: number) => void;
  onRemoveFile: (index: number) => void;
  onOpenParams: () => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  scrollRef: RefObject<HTMLDivElement | null>;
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
  onThinkingChange: (
    mode: Settings["thinkingMode"],
    effort?: Settings["reasoningEffort"],
  ) => void;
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
  const [projectOpen, setProjectOpen] = useState(false);
  const [pickerEpoch, setPickerEpoch] = useState(0);
  const omp = agent === "omp";
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];

  useEffect(() => {
    let prev = useApp.getState().page;
    return useApp.subscribe((state) => {
      if (state.page === prev) return;
      const leftChat = prev === "chat" && state.page !== "chat";
      prev = state.page;
      if (leftChat) {
        setPersonaOpen(false);
        setProjectOpen(false);
        setPickerEpoch((epoch) => epoch + 1);
      }
    });
  }, []);

  const closePersona = useCallback(() => setPersonaOpen(false), []);
  const personaRef = useClickOutside<HTMLDivElement>(closePersona);
  const closeProject = useCallback(() => setProjectOpen(false), []);
  const projectRef = useClickOutside<HTMLDivElement>(closeProject);

  // 自适应高度 44–220px；重测前记录并恢复 scrollTop，修复键入时对话内容下移。
  const composingRef = useRef(false);
  const pendingCommitRef = useRef(false);
  const remeasure = () => {
    const area = textareaRef.current;
    if (!area) return;
    const scroller = scrollRef.current;
    const prevTop = scroller ? scroller.scrollTop : 0;
    area.style.height = "0px";
    area.style.height = `${Math.min(220, Math.max(44, area.scrollHeight))}px`;
    if (scroller) scroller.scrollTop = prevTop;
  };
  useLayoutEffect(() => {
    remeasure();
  }, [value, textareaRef]);
  useEffect(() => {
    const area = textareaRef.current;
    if (!area || typeof ResizeObserver === "undefined") return;
    let lastWidth = area.getBoundingClientRect().width;
    let raf = 0;
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width === undefined || Math.abs(width - lastWidth) < 0.5) return;
      lastWidth = width;
      if (raf) return;
      raf = window.requestAnimationFrame(() => {
        raf = 0;
        remeasure();
      });
    });
    observer.observe(area);
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [textareaRef]);

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent as unknown as {
      isComposing?: boolean;
      keyCode?: number;
    };
    if (
      composingRef.current ||
      pendingCommitRef.current ||
      native.isComposing ||
      native.keyCode === 229 ||
      event.keyCode === 229
    ) {
      return;
    }
    onKeyDown(event);
  };
  const handleCompositionStart = () => {
    pendingCommitRef.current = false;
    composingRef.current = true;
  };
  const handleCompositionEnd = () => {
    pendingCommitRef.current = true;
    window.setTimeout(() => {
      pendingCommitRef.current = false;
      composingRef.current = false;
    }, 0);
  };

  const totalAttachments = images.length + files.length;
  const canSend =
    (value.trim().length > 0 || images.length > 0 || files.length > 0) &&
    !sending;
  const startingEngine =
    !omp &&
    !streaming &&
    !engine?.provider &&
    (switchingModel ||
      (runtime && (runtime.state === "starting" || runtime.state === "loading")));
  const ompMissingWorkspace = omp && !workspaceName;
  const showBanner =
    !streaming &&
    (ompMissingWorkspace || videoMode || voiceMode || startingEngine);
  const sendState = streaming
    ? "streaming"
    : sending
      ? "loading"
      : canSend
        ? "ready"
        : "idle";

  return (
    <div
      onClick={(event) => {
        const target = event.target as HTMLElement;
        if (
          target.closest(
            "button, input, textarea, [role='slider'], [role='dialog']",
          )
        ) {
          return;
        }
        textareaRef.current?.focus();
      }}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
      className="relative overflow-visible"
    >
      <Collapsible open={Boolean(showBanner)}>
        <div className="mb-1.5 flex items-center gap-2 rounded-[12px] border border-line/60 bg-[color-mix(in_oklab,var(--ink)_2.8%,transparent)] px-3.5 py-1.5 text-[11.5px] text-ink2">
          {ompMissingWorkspace ? (
            <>
              <Icon name="folder" size={12.5} className="shrink-0 text-accent" />
              <span className="min-w-0 flex-1 truncate">
                {t("chat.ompWorkspaceOptional")}
              </span>
              <Button
                size="xs"
                variant="ghost"
                className="!text-accent !hover:bg-accent-soft"
                onClick={onChooseWorkspace}
              >
                {t("chat.ompChooseWorkspace")}
              </Button>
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
                  className="shrink-0 cursor-pointer rounded-full px-2 py-0.5 text-[11px] font-medium text-ink3 transition-colors hover:bg-well hover:text-ink"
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
                onClick={() => void onToggleVoiceMode()}
                className="shrink-0 cursor-pointer rounded-full px-2 py-0.5 text-[11px] font-medium text-ink3 transition-colors hover:bg-well hover:text-ink"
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

      <Composer
        glow="streaming"
        streaming={streaming}
        dragging={dropActive}
        dropLabel={t("chat.dropAttachments")}
        queue={
          queuedItems.length > 0 ? (
            <ComposerQueue
              items={queuedItems.map((item) => ({
                id: item.id,
                preview: queuePreviewText(item.text),
                fullText: item.text,
                imageCount: item.images.length,
                fileNames: item.files.map((file) => file.name),
                videoMode: item.videoMode,
              }))}
              streaming={streaming}
              dispatchingId={dispatchingQueueId}
              title={t("chat.queueTitle")}
              statusHint={
                dispatchingQueueId
                  ? t("chat.queueDispatchingHint")
                  : streaming
                    ? t("chat.queueAutoSendHint")
                    : t("chat.queuePausedHint")
              }
              sendNowLabel={t("chat.queueSendNow")}
              sendingNowLabel={t("chat.queueSendingNow")}
              sendNowTooltip={
                streaming
                  ? t("chat.queueSendNowStreamingTooltip")
                  : t("chat.queueSendNowIdleTooltip")
              }
              editTooltip={t("chat.queueEditTooltip")}
              removeTooltip={t("chat.queueRemoveTooltip")}
              clearAllLabel={t("chat.queueClearAll")}
              imageCountLabel={(count) => t("chat.queueImageCount", { count })}
              fileCountLabel={(count) => t("chat.queueFileCount", { count })}
              videoLabel={t("chat.video")}
              onSendNow={onSendQueuedNow}
              onEdit={onEditQueued}
              onRemove={onRemoveQueued}
              onClearAll={onClearQueued}
            />
          ) : null
        }
        attachments={
          totalAttachments > 0 ? (
            <AnimatePresence initial={false}>
              {images.map((path, index) => {
                const name =
                  path.split(/[\\/]/).pop() || t("chat.imageAttachment");
                return (
                  <AttachmentChip
                    key={path}
                    name={name}
                    kind="image"
                    preview={
                      <LocalImage
                        path={path}
                        eager
                        className="h-7 w-7 rounded-[7px] border border-line object-cover"
                        placeholderClassName="h-7 w-7 rounded-[7px]"
                      />
                    }
                    onRemove={() => onRemoveImage(index)}
                  />
                );
              })}
              {files.map((file, index) => (
                <AttachmentChip
                  key={file.path}
                  name={
                    file.name ||
                    file.path.split(/[\\/]/).pop() ||
                    t("chat.fileAttachment")
                  }
                  kind={file.kind}
                  onRemove={() => onRemoveFile(index)}
                />
              ))}
              <span
                key="quota"
                className="ml-auto self-center font-mono text-[10.5px] tabular-nums text-ink3"
              >
                {totalAttachments}/{MAX_ATTACHMENTS}
              </span>
            </AnimatePresence>
          ) : null
        }
        left={
          <>
            <AttachButton
              size="md"
              icon="plus"
              count={totalAttachments}
              disabled={totalAttachments >= MAX_ATTACHMENTS}
              label={
                totalAttachments >= MAX_ATTACHMENTS
                  ? t("chat.maxAttachments", { count: MAX_ATTACHMENTS })
                  : t("chat.addAttachments")
              }
              tooltip={
                totalAttachments >= MAX_ATTACHMENTS
                  ? t("chat.maxAttachments", { count: MAX_ATTACHMENTS })
                  : t("chat.addAttachments")
              }
              onClick={onAddAttachments}
            />
            {agent === "mina" ? (
              <>
                {videoCapable ? (
                  <Tooltip
                    content={
                      videoMode ? t("chat.toChatMode") : t("chat.toVideoMode")
                    }
                    side="top"
                    className="shrink-0"
                  >
                    <ComposerToggle
                      size="md"
                      icon="film"
                      label={t("chat.video")}
                      active={videoMode}
                      onChange={() => onToggleVideoMode()}
                    />
                  </Tooltip>
                ) : null}
                {voiceCapable && !videoMode ? (
                  <Tooltip
                    content={
                      voiceMode ? t("chat.voiceOnTitle") : t("chat.voiceOffTitle")
                    }
                    side="top"
                    className="shrink-0"
                  >
                    <ComposerToggle
                      size="md"
                      icon="speaker"
                      label={t("chat.voice")}
                      active={voiceMode}
                      onChange={() => void onToggleVoiceMode()}
                    />
                  </Tooltip>
                ) : null}
                <div className="relative" ref={personaRef}>
                  <ComposerAction
                    size="md"
                    className="max-w-[144px]"
                    leading={
                      activePersona?.identity?.referenceImages?.[0] ? (
                        <LocalImage
                          path={activePersona.identity.referenceImages[0]}
                          eager
                          className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                          placeholderClassName="h-3.5 w-3.5 rounded-full"
                        />
                      ) : (
                        <Icon
                          name={
                            activePersona
                              ? resolvePersonaIcon(activePersona.icon)
                              : "sparkles"
                          }
                          size={14.5}
                          className="shrink-0"
                        />
                      )
                    }
                    label={
                      <span className="block max-w-[88px] truncate">
                        {activePersona ? activePersona.name : t("chat.persona")}
                      </span>
                    }
                    chevron
                    hasPopup="menu"
                    open={personaOpen}
                    active={Boolean(activePersona)}
                    tooltip={
                      activePersona
                        ? t("chat.personaCurrentTitle", {
                            name: activePersona.name,
                            tagline: activePersona.tagline
                              ? ` · ${activePersona.tagline}`
                              : "",
                          })
                        : t("chat.personaSelectTitle")
                    }
                    ariaLabel={t("chat.switchPersona")}
                    onClick={() => setPersonaOpen((open) => !open)}
                  />
                  <Popover
                    open={personaOpen}
                    direction="up"
                    className="absolute bottom-[calc(100%+10px)] left-0 z-40 w-[304px]"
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
                              className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 px-2.5 py-2 text-left"
                            >
                              <span
                                className={cx(
                                  "flex h-7 w-7 shrink-0 items-center justify-center overflow-hidden rounded-[8px]",
                                  selected
                                    ? "bg-surface text-accent"
                                    : "bg-well text-ink3",
                                )}
                              >
                                {item.identity?.referenceImages?.[0] ? (
                                  <LocalImage
                                    path={item.identity.referenceImages[0]}
                                    eager
                                    className="h-full w-full object-cover object-top"
                                    placeholderClassName="h-full w-full"
                                  />
                                ) : (
                                  <Icon name={resolvePersonaIcon(item.icon)} size={13.5} />
                                )}
                              </span>
                              <span className="min-w-0 flex-1">
                                <span className="flex items-center gap-1.5 text-[12.5px] font-medium text-ink">
                                  <span className="truncate">{item.name}</span>
                                  {isDefault ? (
                                    <Tag className="!text-[10px]">
                                      {t("chat.defaultTag")}
                                    </Tag>
                                  ) : null}
                                  {item.thinkingMode === "off" ? (
                                    <Tag className="!text-[10px]">
                                      {t("chat.thinkingOffTag")}
                                    </Tag>
                                  ) : null}
                                </span>
                                <span className="block truncate text-[11px] text-ink3">
                                  {item.tagline || t("chat.customPersona")}
                                </span>
                              </span>
                              {selected ? (
                                <Icon
                                  name="check"
                                  size={13}
                                  className="shrink-0 text-accent"
                                />
                              ) : null}
                            </button>
                            <IconButton
                              size="iconXs"
                              icon="sliders"
                              label={t("chat.editPersonaAria", { name: item.name })}
                              title={t("chat.editPersonaTitle", { name: item.name })}
                              className="shrink-0 opacity-0 transition-opacity group-hover/item:opacity-100"
                              onClick={(event) => {
                                event.stopPropagation();
                                setPersonaOpen(false);
                                onEditPersona(item);
                              }}
                            />
                          </div>
                        );
                      })}
                    </div>
                    <div className="mt-1.5 flex items-center justify-between gap-1 border-t border-line pt-1.5">
                      <Button
                        size="xs"
                        variant="ghost"
                        icon="plus"
                        className="flex-1 !text-accent !hover:bg-accent-soft"
                        onClick={() => {
                          setPersonaOpen(false);
                          onCreatePersona();
                        }}
                      >
                        {t("chat.newPersona")}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => {
                          setPersonaOpen(false);
                          onOpenPersonaSettings();
                        }}
                      >
                        {t("chat.managePresets")}
                      </Button>
                    </div>
                  </Popover>
                </div>
              </>
            ) : null}
            {omp ? (
              <>
                <PermissionPicker
                  key={pickerEpoch}
                  value={permissionMode}
                  onChange={onPermissionModeChange}
                  size="md"
                  direction="up"
                  align="left"
                  title={t("chat.ompPermissionMode")}
                  ariaLabel={t("chat.ompPermissionMode")}
                  tooltip={t("chat.ompPermissionModeTitle", {
                    mode:
                      permissionMode === "full"
                        ? t("chat.ompPermissionFull")
                        : permissionMode === "auto"
                          ? t("chat.ompPermissionAuto")
                          : t("chat.ompPermissionAsk"),
                  })}
                  options={[
                    {
                      value: "ask",
                      icon: "shield",
                      label: t("chat.ompPermissionAsk"),
                    },
                    {
                      value: "auto",
                      icon: "sparkles",
                      tone: "info",
                      label: t("chat.ompPermissionAuto"),
                    },
                    {
                      value: "full",
                      icon: "warning",
                      tone: "warn",
                      label: t("chat.ompPermissionFull"),
                    },
                  ]}
                />
                <div className="relative" ref={projectRef}>
                  <ComposerAction
                    size="md"
                    className="max-w-[144px]"
                    icon="folder"
                    label={
                      <span className="block max-w-[88px] truncate">
                        {workspaceName ?? t("chat.noProject")}
                      </span>
                    }
                    chevron
                    open={projectOpen}
                    active={Boolean(workspacePath)}
                    tooltip={t("chat.projectTarget")}
                    ariaLabel={t("chat.projectTarget")}
                    onClick={() => setProjectOpen((open) => !open)}
                  />
                  <Popover
                    open={projectOpen}
                    direction="up"
                    className="absolute bottom-[calc(100%+10px)] left-0 z-40 w-[220px]"
                  >
                    <div className="max-h-[260px] space-y-0.5 overflow-y-auto">
                      {workspaces.map((workspace) => (
                        <MenuItem
                          key={workspace.path}
                          icon="folder"
                          label={workspace.name}
                          active={workspace.path === workspacePath}
                          onClick={() => {
                            onSelectWorkspace(workspace.path);
                            setProjectOpen(false);
                          }}
                        />
                      ))}
                      <MenuItem
                        icon="folder"
                        label={t("chat.noProject")}
                        active={workspacePath === null}
                        onClick={() => {
                          onSelectWorkspace(null);
                          setProjectOpen(false);
                        }}
                      />
                    </div>
                  </Popover>
                </div>
              </>
            ) : null}
          </>
        }
        right={
          <>
            {omp ? (
              <OmpModelPicker
                value={ompModel}
                options={ompModels?.options ?? EMPTY_OMP_MODELS}
                loading={ompModelsLoading}
                error={ompModelsError}
                disabled={streaming || ompModelDisabled}
                onPick={onPickOmpModel}
              />
            ) : (
              <ModelThinkingPicker
                engines={engines}
                engineId={engine?.id ?? null}
                value={model}
                onPick={onPickModel}
                onGoProviders={onGoProviders}
                onOpenParams={onOpenParams}
                thinkingMode={thinkingMode}
                reasoningEffort={reasoningEffort}
                onThinkingChange={onThinkingChange}
              />
            )}
            <AnimatePresence initial={false}>
              {streaming && canSend ? (
                <motion.span
                  key="queue-send"
                  initial={{ opacity: 0, scale: 0.85, x: 4 }}
                  animate={{ opacity: 1, scale: 1, x: 0 }}
                  exit={{ opacity: 0, scale: 0.85, x: 4 }}
                  transition={springs.snappy}
                  className="inline-flex shrink-0"
                >
                  <SendButton
                    size="md"
                    shape="pill"
                    state="ready"
                    label={t("chat.queueMessage")}
                    tooltip={t("chat.queueMessageTooltip")}
                    shortcut="⏎"
                    onClick={onSend}
                  />
                </motion.span>
              ) : null}
            </AnimatePresence>
            <SendButton
              size="md"
              state={sendState}
              label={t("chat.send")}
              stopLabel={omp ? t("chat.ompCancelTurn") : t("chat.stopGenerating")}
              tooltip={
                streaming
                  ? omp
                    ? t("chat.ompCancelTurn")
                    : t("chat.stopGenerating")
                  : t("chat.send")
              }
              onClick={() => {
                if (streaming) onStop();
                else onSend();
              }}
            />
          </>
        }
      >
        <textarea
          ref={textareaRef}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={handleKeyDown}
          onPaste={onPaste}
          onCompositionStart={handleCompositionStart}
          onCompositionEnd={handleCompositionEnd}
          placeholder={
            streaming
              ? queuedItems.length > 0
                ? t("chat.queueContinuePlaceholder")
                : omp
                  ? t("chat.ompQueuePlaceholder")
                  : t("chat.queuePlaceholder")
              : omp
                ? t("chat.ompPlaceholder")
                : videoMode
                  ? t("chat.videoPlaceholder")
                  : voiceMode
                    ? t("chat.voicePlaceholder")
                    : t("chat.inputPlaceholder")
          }
          rows={1}
          className="w-full resize-none bg-transparent text-[14.5px] leading-[1.62] text-ink caret-ink placeholder:text-ink3 focus:outline-none [&::-webkit-scrollbar]:hidden"
        />
      </Composer>
      {omp && workspacePath ? (
        <div className="mt-2 flex items-center gap-4 px-1.5 text-[11.5px] leading-none text-ink2">
          <span
            className="flex min-w-0 items-center gap-1.5"
            title={workspacePath ?? undefined}
          >
            <Icon name="folder" size={12} className="shrink-0" />
            <span className="truncate">{workspaceName}</span>
          </span>
          {workspaceBranch ? (
            <span className="flex min-w-0 items-center gap-1.5">
              <BranchIcon />
              <span className="truncate font-mono">{workspaceBranch}</span>
            </span>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function BranchIcon() {
  return (
    <svg
      width="12"
      height="12"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="shrink-0"
    >
      <line x1="6" y1="3" x2="6" y2="15" />
      <circle cx="18" cy="6" r="3" />
      <circle cx="6" cy="18" r="3" />
      <path d="M18 9a9 9 0 0 1-9 9" />
    </svg>
  );
}

function ParamsModal({
  open,
  onClose,
  settings,
  personas,
  activePersona,
  onSelectPersona,
  onSave,
}: {
  open: boolean;
  onClose: () => void;
  settings: Settings;
  personas: Persona[];
  activePersona: Persona | null;
  onSelectPersona: (personaId: string) => void;
  onSave: (patch: Partial<Settings>) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(settings);
  const [personaMenuOpen, setPersonaMenuOpen] = useState(false);
  const closePersonaMenu = useCallback(() => setPersonaMenuOpen(false), []);
  const personaMenuRef = useClickOutside<HTMLDivElement>(closePersonaMenu);
  useOverlayEscape(personaMenuOpen, closePersonaMenu);
  const wasOpenRef = useRef(false);
  useEffect(() => {
    if (!open) {
      wasOpenRef.current = false;
      setPersonaMenuOpen(false);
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
      closeLabel={t("common.close")}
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
          <div
            ref={personaMenuRef}
            className="relative flex items-center justify-between gap-3 rounded-[10px] border border-accent-line/60 bg-accent-soft/65 px-3 py-2"
          >
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-[12px] font-medium text-accent">
                <Icon name={resolvePersonaIcon(activePersona.icon)} size={13} />
                <span className="truncate">
                  {t("chat.currentPersona", { name: activePersona.name })}
                </span>
              </div>
              <div className="mt-0.5 text-[11px] text-ink2">
                {t("chat.personaOverrideHint")}
              </div>
            </div>
            <Button
              size="xs"
              variant="secondary"
              iconRight="chevronDown"
              aria-haspopup="menu"
              aria-expanded={personaMenuOpen}
              active={personaMenuOpen}
              onClick={() => setPersonaMenuOpen((current) => !current)}
            >
              {t("chat.switchPersonaAction")}
            </Button>
            <Popover
              open={personaMenuOpen}
              className="absolute right-0 top-[calc(100%+6px)] z-40 w-[248px]"
            >
              <div
                role="menu"
                className="max-h-[260px] space-y-0.5 overflow-y-auto pr-0.5"
              >
                {personas.map((item) => {
                  const selected = item.id === activePersona.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      role="menuitemradio"
                      aria-checked={selected}
                      onClick={() => {
                        setPersonaMenuOpen(false);
                        if (!selected) onSelectPersona(item.id);
                      }}
                      className={cx(
                        "flex w-full cursor-pointer items-center gap-2 rounded-[7px] px-2.5 py-2 text-left transition-colors",
                        selected
                          ? "bg-accent-soft/75"
                          : "hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)]",
                      )}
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
                            eager
                            className="h-full w-full object-cover object-top"
                            placeholderClassName="h-full w-full"
                          />
                        ) : (
                          <Icon name={resolvePersonaIcon(item.icon)} size={13.5} />
                        )}
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-[12.5px] font-medium text-ink">
                          {item.name}
                        </span>
                        <span className="block truncate text-[11px] text-ink3">
                          {item.tagline || t("chat.customPersona")}
                        </span>
                      </span>
                      {selected ? (
                        <Icon
                          name="check"
                          size={13}
                          className="shrink-0 text-accent"
                        />
                      ) : null}
                    </button>
                  );
                })}
              </div>
            </Popover>
          </div>
        ) : null}
        <div className="grid grid-cols-2 gap-4">
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              {t("chat.temperature")}{" "}
              <span className="font-mono text-[11px] tabular-nums text-ink3">
                {draft.temperature.toFixed(2)}
              </span>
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
              Top P{" "}
              <span className="font-mono text-[11px] tabular-nums text-ink3">
                {draft.topP.toFixed(2)}
              </span>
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
              <span className="font-mono text-[11px] tabular-nums text-ink3">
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
              Min P{" "}
              <span className="font-mono text-[11px] tabular-nums text-ink3">
                {draft.minP.toFixed(2)}
              </span>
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
              <span className="font-mono text-[11px] tabular-nums text-ink3">
                {draft.presencePenalty.toFixed(2)}
              </span>
            </span>
            <Slider
              min={-2}
              max={2}
              step={0.05}
              value={draft.presencePenalty}
              label={t("chat.presencePenalty")}
              onChange={(presencePenalty) =>
                setDraft({ ...draft, presencePenalty })
              }
            />
          </label>
          <label className="block">
            <span className="mb-1 flex items-baseline justify-between text-[12px] font-medium text-ink2">
              {t("chat.repetitionPenalty")}{" "}
              <span className="font-mono text-[11px] tabular-nums text-ink3">
                {draft.repetitionPenalty.toFixed(2)}
              </span>
            </span>
            <Slider
              min={0.5}
              max={2}
              step={0.01}
              value={draft.repetitionPenalty}
              label={t("chat.repetitionPenalty")}
              onChange={(repetitionPenalty) =>
                setDraft({ ...draft, repetitionPenalty })
              }
            />
          </label>
        </div>

        <label className="block">
          <span className="mb-1.5 flex items-baseline justify-between text-[12px] font-medium text-ink2">
            {t("chat.maxOutput")}
            <span className="text-[11px] font-normal text-ink3">
              {t("chat.maxOutputHint")}
            </span>
          </span>
          <Input
            type="number"
            min={0}
            value={draft.maxTokens || ""}
            placeholder={t("chat.unlimited")}
            onChange={(event) =>
              setDraft({ ...draft, maxTokens: Number(event.target.value) || 0 })
            }
          />
        </label>

        <div>
          <span className="mb-1.5 block text-[12px] font-medium text-ink2">
            {t("chat.thinkingMode")}
          </span>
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
                onChange={(value) =>
                  setDraft({ ...draft, reasoningEffort: value })
                }
                options={[
                  { value: "low", label: t("app.thinkLow") },
                  { value: "medium", label: t("app.thinkMedium") },
                  { value: "high", label: t("app.thinkHigh") },
                  { value: "xhigh", label: t("app.thinkXhigh") },
                ]}
              />
            </div>
          ) : null}
        </div>

        <label className="block">
          <span className="mb-1.5 block text-[12px] font-medium text-ink2">
            {t("chat.systemPrompt")}
          </span>
          <Textarea
            rows={3}
            value={draft.systemPrompt}
            placeholder={t("chat.systemPromptPlaceholder")}
            onChange={(event) =>
              setDraft({ ...draft, systemPrompt: event.target.value })
            }
          />
        </label>
      </div>
    </Modal>
  );
}
