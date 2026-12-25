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

import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  AttachButton,
  AttachmentChip,
  Button,
  Collapsible,
  Composer,
  ComposerToggle,
  CopyButton,
  Icon,
  IconButton,
  Input,
  MenuItem,
  ModelTrigger,
  Modal,
  Popover,
  Pill,
  PulseDot,
  ReasoningPicker,
  SearchInput,
  SendButton,
  Segmented,
  Skeleton,
  Slider,
  Spinner,
  StreamingText,
  SwitcherList,
  Tag,
  Textarea,
  ThinkingIndicator,
  Tooltip,
  cx,
  useClickOutside,
  useOverlayEscape,
  type IconName,
  type SwitcherGroup,
} from "midou-ui";

import appIcon from "../assets/app-icon.png";
import mlxserveLogo from "../assets/engine-mlxserve.png";
import mtplxLogo from "../assets/engine-mtplx.png";
import omlxLogo from "../assets/engine-omlx.png";
import splashLogo from "../assets/engine-splash.png";
import { ChatSidebar } from "../components/ChatSidebar";
import { MarkdownView } from "../components/Markdown";
import {
  PersonaEditorModal,
  resolvePersonaIcon,
} from "../components/PersonaEditorModal";
import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { isImageModel, isSpeechModel } from "../lib/capabilities";
import { resolvePersonaId } from "../lib/defaults";
import { classifyDrop, takeAttachmentQuota } from "../lib/drop";
import { useLocalImage } from "../lib/image";
import { duration, maskToolMarkup, shortModel, stateLabel } from "../lib/format";
import {
  THINKING_LEVELS,
  thinkingLevelFromSettings,
  thinkingLevelToSettings,
  type ThinkingLevel,
} from "../lib/thinking";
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

/// 引擎 logo 资产：与旧 EngineMark 的映射一致（provider 引擎没有 logo，
/// 用 Icon "chip" 兜底，不再做渐变字母砖）。
const ENGINE_LOGOS: Record<string, string> = {
  splash: splashLogo,
  omlx: omlxLogo,
  mtplx: mtplxLogo,
  "mlx-serve": mlxserveLogo,
};

function engineLogo(id: string) {
  const logo = ENGINE_LOGOS[id];
  if (logo) {
    return (
      <img
        src={logo}
        alt={id}
        title={id}
        draggable={false}
        className="h-3.5 w-3.5 shrink-0 rounded-[4px] object-contain"
      />
    );
  }
  return <Icon name="chip" size={13} className="shrink-0 text-ink3" />;
}

/// resolvePersonaIcon（PersonaEditorModal 的冻结导出）历史上可能返回旧图标名
/// "persona"；midou-ui 的对应图标是 "sparkles"。在这里收口，两种状态下都
/// 能编译并渲染出正确图标。
function personaIcon(icon: string | null | undefined): IconName {
  const resolved: string = resolvePersonaIcon(icon);
  return resolved === "persona" ? "sparkles" : (resolved as IconName);
}

/// 本地图片三态（asset 协议 → IPC data URL 回退）收进一个最小渲染单元：
/// hook 不能在循环里调用，列表类调用点（用户附图、生成图、身份头像）复用它；
/// 只输出 <img> / Skeleton / 占位砖，全部是 token 化的库组件与工具类。
function ImageSlot({ path, className }: { path: string; className?: string }) {
  const { t } = useTranslation();
  const { src, failed, pending, handleImageError } = useLocalImage(path);
  if (failed) {
    return (
      <div
        className={cx(
          "flex items-center justify-center bg-well text-ink3",
          className ?? "h-24 w-24 rounded-lg",
        )}
      >
        <Icon name="image" size={18} />
      </div>
    );
  }
  if (pending || !src) {
    return (
      <div aria-hidden="true" className={cx(className, "overflow-hidden")}>
        <Skeleton variant="rect" width="100%" height="100%" />
      </div>
    );
  }
  return (
    <img
      src={src}
      alt={t("common.attachment")}
      onError={handleImageError}
      loading="lazy"
      decoding="async"
      draggable={false}
      className={className}
    />
  );
}

/// 用户附图 chip：缩略图状态机经 preview 自渲染——库内 AttachmentChip 的
/// thumbnail 是裸 <img>、没有 onError 入口，asset 协议被拒（scope 外附件，
/// 如 ~/Pictures、~/Desktop）时只能由我们自己的 onError 触发 IPC data URL
/// 回退；pending 用库内 loading 瓦片，回退也失败时 preview/thumbnail 都不给，
/// 由库退回 kind 图标瓦片。尺寸类与库内缩略图一致。
function ImageAttachmentChip({ path, onRemove }: { path: string; onRemove: () => void }) {
  const name = path.split("/").pop() ?? path;
  const image = useLocalImage(path);
  return (
    <AttachmentChip
      name={name}
      kind="image"
      loading={image.pending}
      preview={
        image.failed || image.pending || !image.src ? undefined : (
          <img
            src={image.src}
            alt={name}
            onError={image.handleImageError}
            loading="lazy"
            decoding="async"
            draggable={false}
            className="h-7 w-7 shrink-0 rounded-[7px] border border-line object-cover"
          />
        )
      }
      onRemove={onRemove}
    />
  );
}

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
  const engines = useApp((state) => state.snapshot?.providerEngines) ?? [];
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
  /// 常留滚动条轨道的宽度：滚动容器内容区比窗口窄这条轨道，居中列因此偏左。
  /// 补同宽左内边距把消息列中线拉回窗口中心，与按全窗宽居中的输入框对齐；
  /// overlay 滚动条系统上该值为 0。
  const [gutter, setGutter] = useState(0);
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    setGutter(element.offsetWidth - element.clientWidth);
  }, []);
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
      <div className="relative flex h-full min-h-0 min-w-0 flex-1 flex-col rounded-[14px] bg-canvas">
        {/* 页头渐隐：滚动消息从标题下方淡出（token 渐变，取代旧舞台渐变层）。 */}
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-x-0 top-0 z-10 h-12 rounded-t-[14px] bg-gradient-to-b from-canvas via-canvas/90 to-transparent"
        />
        {threadTitle ? (
          <h2 className="pointer-events-none absolute left-1/2 top-2.5 z-20 flex h-[30px] w-max max-w-[min(520px,calc(100%-160px))] -translate-x-1/2 items-center truncate rounded-full px-3.5 text-center text-[13px] font-semibold tracking-[-0.01em] text-ink">
            {threadTitle}
          </h2>
        ) : null}
        {/* 新建 + 历史开关：竖排图标按钮组，悬浮在页头左侧。 */}
        <div className="absolute left-3 top-2.5 z-30 flex w-[32px] flex-col items-center gap-1 rounded-full border border-line bg-surface/80 p-1 shadow-[var(--shadow-control)]">
          <IconButton
            size="iconXs"
            icon="compose"
            label={t("chat.newChatAction")}
            title={t("chat.newChatTooltip")}
            onClick={() => void startNewChat(isOmp ? activeWorkspaceId : null)}
          />
          <IconButton
            size="iconXs"
            icon="clock"
            label={sidebarOpen ? t("chat.collapseSidebar") : t("chat.sidebar")}
            aria-pressed={sidebarOpen}
            className={cx(sidebarOpen && "!text-accent")}
            onClick={() => setSidebarOpen((value) => !value)}
          />
        </div>
        {isEmpty ? (
          // 空态的强调色微光：token 变量拼出的径向渐变（取代旧私有辉光层）。
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-x-0 top-1/2 z-0 h-[240px] -translate-y-1/2 bg-[radial-gradient(ellipse_at_center,color-mix(in_oklab,var(--accent)_7%,transparent),transparent_70%)]"
          />
        ) : null}
        {/* 始终预留滚动条轨道：思考展开等导致内容变高时，滚动条只是出现，
            不会把整列内容往左挤。 */}
        <div
          ref={scrollRef}
          onScroll={onScroll}
          style={{ paddingLeft: gutter }}
          className={cx(
            "relative z-[1] overflow-y-scroll",
            isEmpty ? "min-h-0 flex-none" : "min-h-0 flex-1",
          )}
        >
          {isEmpty ? null : (
            <div className="mx-auto w-full max-w-[768px] px-4 pb-6 pt-14">
              {activePersona ? (
                <div className="mb-3 flex flex-wrap items-center justify-center gap-1.5">
                  <span className="inline-flex h-[22px] items-center gap-1.5 rounded-full border border-accent-line/55 bg-accent-soft/80 px-2.5 text-[11px] font-medium text-accent">
                    {activePersona.identity?.referenceImages?.[0] ? (
                      <ImageSlot
                        path={activePersona.identity.referenceImages[0]}
                        className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                      />
                    ) : (
                      <Icon name={personaIcon(activePersona.icon)} size={11} />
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

        <div
          className={cx(
            "relative shrink-0",
            isEmpty ? "my-auto pb-4 pt-0" : "pb-5 pt-2",
          )}
        >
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

          {isEmpty ? (
            // 与输入框同处一个垂直居中块：同宽、左右边缘对齐。
            <div className="mx-auto w-full max-w-[768px] px-4 pb-3">
              <Welcome threadId={activeThreadId} />
            </div>
          ) : null}

          <div className="mx-auto w-full max-w-[768px] px-4">
            <ChatComposer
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

/// omp 权限请求弹窗：标题绑定 chat.ompPermissionTitle（截图 harness 以该文案
/// 等待弹窗出现）；应答队列逻辑（optionId / 取消 = null）保持不变。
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
  if (!visible) return null;
  return (
    <IconButton
      size="iconMd"
      variant="secondary"
      icon="arrowDown"
      label={t("chat.jumpToLatest")}
      onClick={onClick}
      className="absolute -top-11 left-1/2 z-20 -translate-x-1/2 !rounded-full"
    />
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

/// 空态欢迎语：库的打字机流式文本取代旧的逐字私有动画；换会话时以 replay
/// 为 key 重放。role="heading" 保住旧 h2 的大纲语义与可访问名。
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

  return (
    <div className="relative z-[1] flex flex-col items-center py-4">
      <div role="heading" aria-level={2} aria-label={phrase} className="flex justify-center">
        <StreamingText
          key={welcome.replay}
          text={phrase}
          active
          className="text-center text-[17px] font-semibold tracking-[-0.01em] text-ink"
        />
      </div>
    </div>
  );
}

const UserMessage = memo(function UserMessage({ message }: { message: ChatMessage }) {
  const { t } = useTranslation();
  return (
    <div className="group flex flex-col items-end py-3">
      {message.userImagePaths.length ? (
        <div className="mb-2 flex max-w-[80%] flex-wrap justify-end gap-1.5">
          {message.userImagePaths.map((path) => (
            <ImageSlot
              key={path}
              path={path}
              className="h-[96px] w-[96px] rounded-[12px] border border-line object-cover"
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
        <CopyButton text={message.content} label={t("chat.copyMessage")} size="iconXs" />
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
    <div className="group py-4">
      <div className="mb-2 flex items-center gap-2" title={personaName}>
        {personaAvatar ? (
          <ImageSlot
            path={personaAvatar}
            className="h-5 w-5 shrink-0 rounded-[6px] border border-line object-cover object-top"
          />
        ) : (
          <span className="flex h-5 w-5 shrink-0 items-center justify-center overflow-hidden rounded-[6px] border border-accent-line/45 bg-accent-soft text-accent">
            {activePersona ? (
              <Icon name={personaIcon(activePersona.icon)} size={12} />
            ) : (
              <img src={appIcon} alt="MINA" draggable={false} className="h-3.5 w-3.5 scale-[1.2] object-contain" />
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
          {content || message.error ? (
            <CopyButton text={content} label={t("chat.copyReply")} size="iconXs" />
          ) : null}
          {content && !message.speechPath && !(message.speechPaths?.length) ? (
            <SpeakButton text={content} />
          ) : null}
          {message.finishReason === "length" ? (
            <Pill tone="warn" className="!h-[17px] !px-1.5 !text-[8.5px]">
              {t("chat.outputLimitReached")}
            </Pill>
          ) : null}
          {message.interrupted ? (
            <span className="text-[9.5px] text-warn">{t("chat.stopped")}</span>
          ) : null}
          <span className="truncate tabular-nums">{details}</span>
        </div>
      )}
    </div>
  );
});

/// 运行中的唯一状态行：库的 orbital 指示器 + 连续计时。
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
    <ThinkingIndicator
      variant="orbital"
      label={t("chat.working")}
      meta={
        <span className="tabular-nums">
          {duration(Math.max(0, (now - startedAt) / 1000))}
        </span>
      }
    />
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

/// 思考行：折叠头在「活尾巴」态用库的 shimmer 指示器（保留最后一行截断），
/// 展开态用 Collapsible 平滑撑开。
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
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] cursor-pointer items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink"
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
          <>
            {/* 尾巴不进库的 meta 槽：meta wrapper 不参与收缩（min-content 撑宽），
                长尾巴会溢出列宽、把滚动容器撑出横向滚动条；改为行内独立 truncate。 */}
            <ThinkingIndicator
              variant="shimmer"
              label={t("chat.thinkingNow")}
              className="!min-w-0 flex-none !justify-start !border-transparent !bg-transparent !px-0 !py-0"
            />
            {tail ? (
              <span className="min-w-0 flex-1 truncate border-l border-line pl-2 font-mono text-[11px] text-ink3">
                {tail}
              </span>
            ) : null}
          </>
        ) : (
          <>
            <span className="shrink-0 text-[12.5px] font-medium text-ink2">
              {t("chat.reasoningProcess")}
            </span>
            {!live && seconds ? (
              <span className="shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] tabular-nums text-ink3">
                {seconds.toFixed(1)}s
              </span>
            ) : null}
            <span className="flex-1" />
          </>
        )}
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 max-h-[240px] overflow-y-auto rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3">
          <div className="select-text whitespace-pre-wrap [overflow-wrap:anywhere] text-[12.5px] leading-[1.7] text-ink2">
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
                className="block h-full w-full cursor-pointer"
              >
                <ImageSlot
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
                  title={t("chat.setPortraitEvidenceTitle", { name: activeIdentityName })}
                  className="absolute bottom-2 right-2 inline-flex h-[24px] cursor-pointer items-center gap-1 rounded-full bg-black/60 px-2.5 text-[10.5px] font-medium text-white opacity-0 backdrop-blur-sm transition-opacity duration-150 hover:bg-black/80 group-hover:opacity-100 disabled:opacity-60"
                >
                  <Icon name="sparkles" size={11} />
                  <span>
                    {lockingPath === path ? t("chat.saving") : t("chat.setPortrait")}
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
    </div>
  );
}

/// A WeChat-style voice message: one compact bubble whose width follows the
/// clip length; playback itself is native (see `audio.rs`), so the bubble
/// only mirrors `speech://state` and never has to fight the webview autoplay
/// policy. 旧的跳动声柱私有动画移除，改为静态播放/停止图标。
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
          "flex h-[38px] cursor-pointer items-center gap-2 rounded-[11px] border px-3 text-left transition-colors",
          playing
            ? "border-accent-line bg-accent-soft text-accent"
            : "border-line bg-surface text-ink2 hover:border-accent-line/60 hover:text-ink",
          failed && "opacity-55",
        )}
        style={{ width }}
      >
        <Icon name={playing ? "stop" : "play"} size={15} className="shrink-0" />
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

/// 流式工具行：折叠头在活跃态用 shimmer 指示器；行内 running/done 状态、
/// 参数与结果展示保持不变。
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
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] cursor-pointer items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink"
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
          <ThinkingIndicator
            variant="shimmer"
            label={t("chat.callingTool")}
            meta={
              <span className="shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] tabular-nums text-ink3">
                {t("chat.itemCount", { count: tools.length })}
              </span>
            }
            className="!min-w-0 flex-none !justify-start !border-transparent !bg-transparent !px-0 !py-0"
          />
        ) : (
          <>
            <span className="shrink-0 text-[12.5px] font-medium text-ink2">
              {t("chat.toolCalls")}
            </span>
            <span className="shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] tabular-nums text-ink3">
              {t("chat.itemCount", { count: tools.length })}
            </span>
            {tail ? (
              <span className="min-w-0 flex-1 truncate text-[12.5px] text-ink3">{tail}</span>
            ) : (
              <span className="flex-1" />
            )}
          </>
        )}
        {/* 工具名（omp 侧即命令全文）同理不进 meta 槽，行内 truncate 收口。 */}
        {active && tail ? (
          <span className="min-w-0 flex-1 truncate border-l border-line pl-2 font-mono text-[11px] text-ink3">
            {tail}
          </span>
        ) : null}
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 space-y-2 rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3">
          {tools.map((tool) => (
            <div key={tool.callId} className="py-0.5">
              <div className="flex items-center gap-2">
                {tool.status === "running" ? (
                  <Spinner size={11} />
                ) : (
                  <Icon name="check" size={11} className="text-good" />
                )}
                <span title={tool.name}>
                  <Tag>{toolDisplayName(tool.name)}</Tag>
                </span>
                <span className="truncate font-mono text-[11px] text-ink3">
                  {tool.arguments}
                </span>
              </div>
              {tool.result ? (
                <pre className="select-text mt-1.5 max-h-[120px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] font-mono text-[11px] leading-[1.55] text-ink3">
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
        className="-mx-2 flex h-[26px] w-[calc(100%+16px)] cursor-pointer items-center gap-1.5 rounded-[8px] px-2 text-left transition-colors hover:bg-well/70 hover:text-ink"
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
        <span className="shrink-0 text-[12.5px] font-medium text-ink2">
          {t("chat.toolCalls")}
        </span>
        <span className="shrink-0 rounded-[5px] bg-well/80 px-1.5 py-px font-mono text-[10.5px] tabular-nums text-ink3">
          {t("chat.itemCount", { count: calls.length })}
        </span>
        <span className="min-w-0 flex-1 truncate text-[12.5px] text-ink3">{summary}</span>
      </button>
      <Collapsible open={open}>
        <div className="mt-1.5 space-y-2.5 rounded-r-[10px] border-l-2 border-accent-line/65 bg-well/45 py-2 pl-3 pr-3">
          {calls.map((call) => (
            <div key={call.id || call.name} className="py-0.5">
              <div className="flex items-center gap-2">
                <span title={call.name || "tool"}>
                  <Tag>{toolDisplayName(call.name || "tool")}</Tag>
                </span>
                <span className="truncate font-mono text-[11px] text-ink3">{call.id}</span>
              </div>
              <pre className="select-text mt-1.5 max-h-[120px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] font-mono text-[11px] leading-[1.55] text-ink2">
                {call.arguments || "{}"}
              </pre>
              {results.find((result) => result.callId === call.id) ? (
                <pre className="select-text mt-1.5 max-h-[160px] overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] rounded-[7px] bg-well px-2.5 py-2 font-mono text-[11px] leading-[1.55] text-ink3">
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
    <IconButton
      size="iconXs"
      icon={playing ? "stop" : "speaker"}
      label={t("chat.readAloud")}
      title={playing ? t("chat.stopReading") : t("chat.readAloud")}
      aria-label={playing ? t("chat.stopReadingReply") : t("chat.readAloud")}
      aria-pressed={playing}
      loading={busy}
      onClick={() => void toggle()}
      className={cx(playing && "!text-accent")}
    />
  );
}

/// 对话输入区：midou Composer 容器 + 库控件（AttachButton / ComposerToggle /
/// ReasoningPicker / ModelTrigger / SendButton / AttachmentChip），身份、权限、
/// 项目与模型选择菜单用 Popover + MenuItem 组合；行为（草稿、发送、粘贴、
/// 拖放、配额、IME 守卫）与旧版完全一致。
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
  const omp = agent === "omp";
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const [projectOpen, setProjectOpen] = useState(false);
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
  const closeProject = useCallback(() => setProjectOpen(false), []);
  const projectRef = useClickOutside<HTMLDivElement>(closeProject);

  // --- 模型选择面板（旧 ModelThinkingPicker 的列表视图） ---
  const [query, setQuery] = useState("");
  const triggerWrapRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const closePicker = useCallback(
    (restoreFocus: boolean) => {
      onModelPickerOpenChange(false);
      if (!restoreFocus) return;
      window.requestAnimationFrame(() => {
        triggerWrapRef.current?.querySelector("button")?.focus({ preventScroll: true });
      });
    },
    [onModelPickerOpenChange],
  );
  const handlePickerOutside = useCallback(() => closePicker(false), [closePicker]);
  const pickerRootRef = useClickOutside<HTMLDivElement>(handlePickerOutside);
  useOverlayEscape(modelPickerOpen, () => closePicker(true));
  useEffect(() => {
    if (!modelPickerOpen) return;
    setQuery("");
    // 打开即把焦点移入搜索框（旧 ModelThinkingPicker 同款）：面板内的方向键
    // 导航与直接输入过滤都依赖焦点在面板里，否则要先 Tab 进去才能用。
    const frame = window.requestAnimationFrame(() => searchRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, [modelPickerOpen]);

  const engineId = engine?.id ?? null;
  const modelGroups = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return engines
      .map((row) => ({
        engine: row,
        models: row.models.filter(
          (item) =>
            !needle ||
            [item.id, item.name, row.id, row.name].some((field) =>
              field.toLowerCase().includes(needle),
            ),
        ),
      }))
      .filter((group) => group.models.length > 0);
  }, [engines, query]);

  const switcherGroups = useMemo<SwitcherGroup[]>(
    () =>
      modelGroups.map(({ engine: row, models }) => ({
        key: row.id,
        icon: engineLogo(row.id),
        name: row.name,
        badge: row.id === engineId ? t("chat.current") : undefined,
        rows: models.map((item) => {
          const selected = model === item.id && (!engineId || row.id === engineId);
          const nonChat = isImageModel(item) || isSpeechModel(item);
          const loaded =
            row.runtime.model === item.id || row.runtime.loadedModels.includes(item.id);
          const metaParts = [
            item.name && item.name !== item.id ? item.name : null,
            item.quantization ?? item.family ?? null,
            loaded ? t("models.resident") : null,
          ].filter(Boolean) as string[];
          const noteParts = [
            item.capabilities.includes("vision") ? t("models.capabilityVision") : null,
            isImageModel(item) ? t("models.capImage") : null,
            isSpeechModel(item) ? t("models.capSpeech") : null,
          ].filter(Boolean) as string[];
          return {
            key: `${row.id}:${item.id}`,
            label: shortModel(item.id),
            meta: metaParts.length ? (
              <span className="shrink-0 font-mono text-[10px] tabular-nums text-ink3">
                {metaParts.join(" · ")}
              </span>
            ) : undefined,
            note:
              noteParts.length || selected ? (
                <span className="flex shrink-0 items-center gap-1">
                  {noteParts.map((label) => (
                    <span
                      key={label}
                      className="rounded-[5px] bg-well px-1 py-px text-[9.5px] text-ink3"
                    >
                      {label}
                    </span>
                  ))}
                  {selected ? (
                    <Icon name="check" size={12} strokeWidth={2.2} className="text-accent" />
                  ) : null}
                </span>
              ) : undefined,
            selected,
            // 画图 / 语音模型不是对话权重：列出但不可选（旧版直接不列出）。
            disabled: nonChat,
            onSelect: () => {
              if (selected) closePicker(true);
              else onPickModel(row, item);
            },
          };
        }),
      })),
    [modelGroups, engineId, model, t, closePicker, onPickModel],
  );

  const noModels = modelGroups.length === 0 && !query.trim();

  const handleTriggerKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (modelPickerOpen) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      onModelPickerOpenChange(true);
    }
  };

  /// 面板键盘行为：Tab 困在面板内（旧版同款），方向键在搜索框与模型行之间
  /// 移动焦点（跳过不可选行）。
  const handlePanelKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    const root = event.currentTarget;
    if (event.key === "Tab") {
      const focusable = Array.from(
        root.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
        ),
      ).filter(
        (element) =>
          !element.closest("[inert], [hidden]") &&
          element.getClientRects().length > 0 &&
          element.tabIndex >= 0,
      );
      if (focusable.length === 0) {
        event.preventDefault();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (
        event.shiftKey &&
        (document.activeElement === first || !root.contains(document.activeElement))
      ) {
        event.preventDefault();
        last.focus({ preventScroll: true });
      } else if (
        !event.shiftKey &&
        (document.activeElement === last || !root.contains(document.activeElement))
      ) {
        event.preventDefault();
        first.focus({ preventScroll: true });
      }
      return;
    }
    if (
      event.key !== "ArrowDown" &&
      event.key !== "ArrowUp" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    const rows = Array.from(
      root.querySelectorAll<HTMLButtonElement>("[data-switcher-row]"),
    ).filter((row) => !row.disabled);
    if (rows.length === 0) return;
    const target = event.target;
    const rowEl = target instanceof Element ? target.closest("[data-switcher-row]") : null;
    const current = rowEl ? rows.indexOf(rowEl as HTMLButtonElement) : -1;
    let next: number;
    if (event.key === "Home") next = 0;
    else if (event.key === "End") next = rows.length - 1;
    else if (current >= 0) {
      next = (current + (event.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
    } else {
      next = event.key === "ArrowDown" ? 0 : rows.length - 1;
    }
    event.preventDefault();
    rows[next]?.focus();
  };

  // --- 思考等级（旧 ModelThinkingPicker 的滑杆视图 → ReasoningPicker） ---
  const thinkingLevel = thinkingLevelFromSettings(thinkingMode, reasoningEffort);
  const reasoningOptions = useMemo(
    () =>
      THINKING_LEVELS.map((level) => ({
        value: level.id,
        label: level.label,
        description: level.detail,
        level: level.index as 0 | 1 | 2 | 3 | 4,
      })),
    [],
  );
  const handleThinkingLevel = (level: ThinkingLevel) => {
    const next = thinkingLevelToSettings(level);
    onThinkingChange(next.mode, next.effort);
  };
  // 旧版用 aria-live 播报思考等级变化，保留。
  const [announcement, setAnnouncement] = useState("");
  const announcedRef = useRef(thinkingLevel);
  useEffect(() => {
    if (announcedRef.current === thinkingLevel) return;
    announcedRef.current = thinkingLevel;
    const meta = THINKING_LEVELS.find((item) => item.id === thinkingLevel);
    if (meta) {
      setAnnouncement(
        t("chat.thinkingLevelTitle", { label: meta.label, detail: meta.detail }),
      );
    }
  }, [thinkingLevel, t]);

  // --- 输入框：自动增高（30–220px）+ IME 组合态守卫 ---
  const composingRef = useRef(false);
  const pendingCommitRef = useRef(false);
  useLayoutEffect(() => {
    const area = textareaRef.current;
    if (!area) return;
    area.style.height = "0px";
    area.style.height = `${Math.min(220, Math.max(30, area.scrollHeight))}px`;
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
      // 合并到下一帧再读写高度：避免在 ResizeObserver 回调里同步强制重排。
      if (raf) return;
      raf = window.requestAnimationFrame(() => {
        raf = 0;
        const node = textareaRef.current;
        if (!node) return;
        node.style.height = "0px";
        node.style.height = `${Math.min(220, Math.max(30, node.scrollHeight))}px`;
      });
    });
    observer.observe(area);
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [textareaRef]);

  // WebKit 里确认输入法候选的那下 Enter，isComposing 可能是 false；
  // 用组件自己的组合态兜底，否则会把消息直接发出去。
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
    // 等输入法把最终值写进 textarea 后再放行按键；用定时器而不是 rAF，
    // 窗口被遮挡时 rAF 会被节流。
    window.setTimeout(() => {
      pendingCommitRef.current = false;
      composingRef.current = false;
    }, 0);
  };

  // code 模式免项目：发送按钮与 Enter 走同一条件，不再因未选项目而禁用。
  const canSend = (value.trim().length > 0 || images.length > 0) && !sending;
  const startingEngine =
    !omp &&
    !streaming &&
    !engine?.provider &&
    (switchingModel ||
      (runtime && (runtime.state === "starting" || runtime.state === "loading")));
  const ompMissingWorkspace = omp && !workspaceName;
  const showBanner =
    !streaming && (ompMissingWorkspace || videoMode || voiceMode || startingEngine);
  const badgeModel = engine?.models.find((item) => item.id === model);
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
        if (target.closest("button, input, textarea, [role='slider'], [role='dialog']")) return;
        textareaRef.current?.focus();
      }}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
      className="relative"
    >
      <Collapsible
        open={Boolean(showBanner)}
        className="mb-2 flex items-center gap-2 rounded-[12px] border border-line/70 bg-[color-mix(in_oklab,var(--ink)_3%,transparent)] px-3.5 py-1.5 text-[11.5px] text-ink2"
      >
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
              <Button size="xs" variant="ghost" onClick={onExitMediaMode}>
                {t("chat.exitVideoMode")}
              </Button>
            ) : null}
          </>
        ) : voiceMode ? (
          <>
            <Icon name="speaker" size={12.5} className="shrink-0 text-accent" />
            <span className="min-w-0 flex-1 truncate">
              {t("chat.voiceBanner")}
            </span>
            <Button size="xs" variant="ghost" onClick={() => void onToggleVoiceMode()}>
              {t("chat.disableVoice")}
            </Button>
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
      </Collapsible>

      <Composer
        glow="active"
        streaming={streaming}
        dragging={dropActive}
        dropLabel={t("chat.dropHint")}
        attachments={
          images.length ? (
            <>
              {images.map((path, index) => (
                <ImageAttachmentChip
                  key={path}
                  path={path}
                  onRemove={() => onRemoveImage(index)}
                />
              ))}
              <span className="ml-auto self-center font-mono text-[10.5px] tabular-nums text-ink3">
                {images.length}/{MAX_ATTACHMENTS}
              </span>
            </>
          ) : undefined
        }
        left={
          <>
            <AttachButton
              size="sm"
              icon="plus"
              count={images.length}
              disabled={images.length >= MAX_ATTACHMENTS}
              label={
                images.length >= MAX_ATTACHMENTS
                  ? t("chat.maxImages", { count: MAX_ATTACHMENTS })
                  : t("chat.addImages")
              }
              tooltip={
                images.length >= MAX_ATTACHMENTS
                  ? t("chat.maxImages", { count: MAX_ATTACHMENTS })
                  : t("chat.addImages")
              }
              onClick={onAddImages}
            />
            {agent === "mina" ? (
              <>
                {videoCapable ? (
                  <Tooltip
                    content={videoMode ? t("chat.toChatMode") : t("chat.toVideoMode")}
                    side="top"
                    className="shrink-0"
                  >
                    <ComposerToggle
                      size="sm"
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
                      size="sm"
                      icon="speaker"
                      label={t("chat.voice")}
                      active={voiceMode}
                      onChange={() => void onToggleVoiceMode()}
                    />
                  </Tooltip>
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
                            tagline: activePersona.tagline
                              ? ` · ${activePersona.tagline}`
                              : "",
                          })
                        : t("chat.personaSelectTitle")
                    }
                    className={cx(
                      "inline-flex h-[30px] max-w-[136px] cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[12px] font-medium transition-colors",
                      activePersona
                        ? "border-accent-line/75 bg-accent-soft text-accent"
                        : "border-line bg-transparent text-ink2 hover:border-line-strong hover:bg-well/70 hover:text-ink",
                    )}
                  >
                    {activePersona?.identity?.referenceImages?.[0] ? (
                      <ImageSlot
                        path={activePersona.identity.referenceImages[0]}
                        className="h-3.5 w-3.5 shrink-0 rounded-full object-cover object-top"
                      />
                    ) : (
                      <Icon
                        name={activePersona ? personaIcon(activePersona.icon) : "sparkles"}
                        size={12.5}
                        className="shrink-0"
                      />
                    )}
                    <span className="truncate">
                      {activePersona ? activePersona.name : t("chat.persona")}
                    </span>
                    <Icon
                      name="chevronDown"
                      size={10}
                      className={cx(
                        "shrink-0 opacity-75 transition-transform",
                        personaOpen && "rotate-180",
                      )}
                    />
                  </button>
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
                                  selected ? "bg-surface text-accent" : "bg-well text-ink3",
                                )}
                              >
                                {item.identity?.referenceImages?.[0] ? (
                                  <ImageSlot
                                    path={item.identity.referenceImages[0]}
                                    className="h-full w-full object-cover object-top"
                                  />
                                ) : (
                                  <Icon name={personaIcon(item.icon)} size={13.5} />
                                )}
                              </span>
                              <span className="min-w-0 flex-1">
                                <span className="flex items-center gap-1.5 text-[12.5px] font-medium text-ink">
                                  <span className="truncate">{item.name}</span>
                                  {isDefault ? (
                                    <Tag className="!text-[10px]">{t("chat.defaultTag")}</Tag>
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
                                <Icon name="check" size={13} className="shrink-0 text-accent" />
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
                <div className="relative" ref={permissionRef}>
                  <IconButton
                    size="iconMd"
                    icon="shield"
                    label={t("chat.ompPermissionMode")}
                    title={t("chat.ompPermissionModeTitle", {
                      mode:
                        permissionMode === "full"
                          ? t("chat.ompPermissionFull")
                          : t("chat.ompPermissionAsk"),
                    })}
                    aria-expanded={permissionOpen}
                    className={cx(
                      permissionMode === "full" &&
                        "!border-[color-mix(in_oklab,var(--warn)_24%,transparent)] !bg-[color-mix(in_oklab,var(--warn)_12%,transparent)] !text-warn",
                    )}
                    onClick={() => setPermissionOpen((open) => !open)}
                  />
                  <Popover
                    open={permissionOpen}
                    direction="up"
                    className="absolute bottom-[calc(100%+10px)] left-0 z-40 w-[236px]"
                  >
                    <MenuItem
                      icon="alertCircle"
                      label={t("chat.ompPermissionAsk")}
                      active={permissionMode === "ask"}
                      onClick={() => {
                        onPermissionModeChange("ask");
                        setPermissionOpen(false);
                      }}
                    />
                    <MenuItem
                      icon="shield"
                      label={t("chat.ompPermissionFull")}
                      danger
                      active={permissionMode === "full"}
                      onClick={() => {
                        onPermissionModeChange("full");
                        setPermissionOpen(false);
                      }}
                    />
                    {permissionMode === "full" ? (
                      <div className="mx-1 mt-1 border-t border-line px-1.5 pb-1 pt-1.5 text-[11px] leading-4 text-warn">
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
                      "inline-flex h-[30px] max-w-[140px] cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[12px] font-medium transition-colors",
                      workspacePath
                        ? "border-accent-line/75 bg-accent-soft text-accent"
                        : "border-line bg-transparent text-ink2 hover:border-line-strong hover:bg-well/70 hover:text-ink",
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
                        "shrink-0 opacity-75 transition-transform",
                        projectOpen && "rotate-180",
                      )}
                    />
                  </button>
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
            <div className="relative" ref={pickerRootRef}>
              <div ref={triggerWrapRef} className="inline-flex" onKeyDown={handleTriggerKeyDown}>
                <ModelTrigger
                  name={model ? shortModel(model) : t("chat.pickModel")}
                  badge={
                    badgeModel
                      ? (badgeModel.quantization ?? badgeModel.family ?? undefined)
                      : undefined
                  }
                  status={switchingModel ? "loading" : "ready"}
                  open={modelPickerOpen}
                  onClick={() => onModelPickerOpenChange(!modelPickerOpen)}
                  size="sm"
                  maxWidth={170}
                />
              </div>
              <Popover
                open={modelPickerOpen}
                direction="up"
                className="absolute bottom-[calc(100%+10px)] right-0 z-50 w-[340px]"
              >
                <div
                  role="dialog"
                  aria-label={t("chat.modelThinkingDialog")}
                  aria-modal="false"
                  onKeyDown={handlePanelKeyDown}
                  className="flex flex-col"
                >
                  <div className="px-1.5 pt-1.5">
                    <SearchInput
                      ref={searchRef}
                      size="sm"
                      value={query}
                      onChange={setQuery}
                      placeholder={t("models.searchLocalWeights")}
                      aria-label={t("models.searchLocalWeights")}
                      clearLabel={t("common.clearSearch")}
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </div>
                  <SwitcherList
                    label={t("chat.switchTo")}
                    groups={switcherGroups}
                    empty={
                      <div className="flex flex-col items-center gap-1 px-4 py-8 text-center" role="status">
                        <strong className="text-[12.5px] font-medium text-ink">
                          {noModels
                            ? t("models.pickerNoWeights")
                            : t("models.pickerNoMatches")}
                        </strong>
                        <span className="text-[11.5px] leading-4 text-ink3">
                          {noModels
                            ? t("models.pickerNoWeightsHint")
                            : t("models.pickerNoMatchesHint")}
                        </span>
                      </div>
                    }
                  />
                  <div className="border-t border-line px-1 pb-1 pt-1">
                    <MenuItem
                      icon="sliders"
                      label={t("chat.generationParams")}
                      onClick={() => {
                        closePicker(false);
                        onOpenParams();
                      }}
                    />
                    <MenuItem
                      icon="models"
                      label={t("models.configureProviders")}
                      onClick={() => {
                        closePicker(false);
                        onGoProviders();
                      }}
                    />
                  </div>
                </div>
              </Popover>
            </div>
            <ReasoningPicker
              value={thinkingLevel}
              onChange={handleThinkingLevel}
              options={reasoningOptions}
              direction="up"
              align="right"
              size="sm"
            />
            <SendButton
              size="sm"
              state={sendState}
              label={t("chat.send")}
              stopLabel={omp ? t("chat.ompCancelTurn") : t("chat.stopGenerating")}
              tooltip={
                streaming
                  ? omp
                    ? t("chat.ompCancelTurn")
                    : t("chat.stopGenerating")
                  : undefined
              }
              onClick={() => {
                if (streaming) onStop();
                else onSend();
              }}
            />
            <span className="sr-only" aria-live="polite" aria-atomic="true">
              {announcement}
            </span>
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
            omp
              ? t("chat.ompPlaceholder")
              : videoMode
                ? t("chat.videoPlaceholder")
                : voiceMode
                  ? t("chat.voicePlaceholder")
                  : ""
          }
          rows={1}
          className="w-full resize-none bg-transparent text-[13.5px] leading-6 text-ink placeholder:text-ink3 focus:outline-none"
        />
      </Composer>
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
          <div className="flex items-center justify-between gap-3 rounded-[10px] border border-accent-line/60 bg-accent-soft/65 px-3 py-2">
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-[12px] font-medium text-accent">
                <Icon name={personaIcon(activePersona.icon)} size={13} />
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
              onClick={() => onEditPersona(activePersona)}
            >
              {t("chat.editPersona")}
            </Button>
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
                onChange={(value) => setDraft({ ...draft, reasoningEffort: value })}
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
    default:
      return name;
  }
}