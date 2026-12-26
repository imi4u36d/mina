// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import {
  Button,
  ChatSessionGroup,
  ChatSessionItem,
  ChatSidebar as MidouChatSidebar,
  ChatSidebarFloatingTrigger,
  ChatSidebarLayout,
  Empty,
  Icon,
  MenuDivider,
  MenuItem,
  MenuLabel,
  Modal,
  Tooltip,
  useOverlayEscape,
} from "midou-ui";

import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { relativeTime } from "../lib/format";
import type { ChatThread, Workspace } from "../lib/types";
import { threadHasContent, useApp } from "../store";

/// 对话侧边栏，基于 midou-ui 0.4.4 的 ChatSidebar 家族（ChatSidebarLayout /
/// ChatSidebar / ChatSessionGroup / ChatSessionItem / ChatSidebarFloatingTrigger）
/// 适配。两种形态按模式切换：Mina 模式的会话列表与项目无关（平铺全部、按日期
/// 分组）；code 模式会话与 Mina 完全独立，omp 会话按归属项目分组平铺（组头即
/// 项目，点组头折叠/展开，行内 + 在项目内新建）。
///
/// 侧边栏贴着对话页左缘展开，推动（而不是盖住）对话内容；收起后对话区顶满，
/// 左上角由库的悬浮触发器（展开 + 新建对话双键）接管入口。表面与调宽分隔条、
/// 窄容器降级为 Overlay 抽屉、会话行的原地重命名与菜单二次确认等交互全部由
/// 库组件提供，本文件只负责数据编排与后端动作。
///
/// 项目（后端 workspaces.json 的本地目录）只属于 code 模式：新增走原生目录
/// 选择器（choose_workspace）；移除只把项目撤出列表，挂在它下面的对话保留，
/// 可从对话菜单「移动到项目」重新归属。

/// 侧边栏宽度边界与默认值；与 settings.rs 的 clamp(180, 320) 保持一致。
const SIDEBAR_MIN_WIDTH = 180;
const SIDEBAR_MAX_WIDTH = 320;
const SIDEBAR_DEFAULT_WIDTH = 220;

/// 拖拽调宽落盘的去抖时长：拖拽中库每帧回调 onWidthChange，去抖把一次拖拽的
/// 上百次回调收敛为 settle 后的一次写入。
const WIDTH_PERSIST_DEBOUNCE_MS = 400;

/// Overlay 抽屉断点：与 ChatSidebarLayout 的 overlayBreakpoint（默认 640）保持
/// 一致并显式传给库。仅当容器宽度低于此值时侧边栏降级为带遮罩的抽屉；也只有
/// 在这种模式下选中会话 / 新建对话才自动收起侧边栏——桌面推开模式（出厂产品
/// 唯一可达模式，minWidth 1080）保持展开，与迁移前行为一致。
const SIDEBAR_OVERLAY_BREAKPOINT = 640;

/// 项目分组组头右侧的操作钮：置顶 / 移除项目。库的 workspace 组头在 hover /
/// focus 时显露这组动作（与「+ 新建」同槽）。
function ProjectGroupActions({
  workspace,
  onPin,
  onRemove,
}: {
  workspace: Workspace;
  onPin: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <Tooltip content={workspace.pinnedAt ? t("chat.unpin") : t("chat.pin")} side="left">
        <button
          type="button"
          aria-label={workspace.pinnedAt ? t("chat.unpin") : t("chat.pin")}
          onClick={onPin}
          className="inline-flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_7%,transparent)] hover:text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65"
        >
          <Icon name="pin" size={12} weight="regular" />
        </button>
      </Tooltip>
      <Tooltip content={t("chat.removeProject")} side="left">
        <button
          type="button"
          aria-label={t("chat.removeProject")}
          onClick={onRemove}
          className="inline-flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--bad)_12%,transparent)] hover:text-bad outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65"
        >
          <Icon name="trash" size={12} weight="regular" />
        </button>
      </Tooltip>
    </>
  );
}

export function ChatSidebar({
  open,
  onOpenChange,
  agent,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  agent: "mina" | "omp";
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const chat = useApp((state) => state.snapshot?.chat);
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const activeWorkspaceId = useApp((state) => state.activeWorkspaceId);
  const applyChat = useApp((state) => state.applyChat);
  const toast = useApp((state) => state.toast);
  const page = useApp((state) => state.page);
  const settings = useApp((state) => state.snapshot?.settings);
  const updateSettings = useApp((state) => state.updateSettings);

  // 宽度：设置值受控。库的 onWidthChange 在拖拽的每一帧（以及双击重置）都回调，
  // 逐帧落盘会造成大量 IPC + settings.json 写入。因此拖拽期间用本地值跟手
  // （保证视觉同步），落盘做去抖——拖拽 settle 后才写一次；卸载时冲刷未写的值。
  const storedWidth = useMemo(() => {
    const stored = settings?.sidebarWidth;
    if (typeof stored === "number" && Number.isFinite(stored)) {
      return Math.min(Math.max(stored, SIDEBAR_MIN_WIDTH), SIDEBAR_MAX_WIDTH);
    }
    return SIDEBAR_DEFAULT_WIDTH;
  }, [settings?.sidebarWidth]);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const width = dragWidth ?? storedWidth;
  const latestWidth = useRef<number | null>(null);
  const persistTimer = useRef<number | null>(null);
  // 当前已落盘的宽度：去抖写入用它判断是否跳过 no-op 写（如双击重置恰已在
  // 目标宽度时，省掉一次无谓的 settings.json 写入）。
  const storedWidthRef = useRef(storedWidth);
  storedWidthRef.current = storedWidth;

  const handleWidthChange = useCallback(
    (next: number) => {
      const rounded = Math.round(next);
      setDragWidth(rounded);
      latestWidth.current = rounded;
      if (persistTimer.current !== null) window.clearTimeout(persistTimer.current);
      persistTimer.current = window.setTimeout(() => {
        persistTimer.current = null;
        const value = latestWidth.current;
        latestWidth.current = null;
        // 跳过 no-op 写：最终宽度与已落盘值相同时不动 settings.json。
        if (value !== null && value !== storedWidthRef.current) {
          void updateSettings({ sidebarWidth: value });
        }
      }, WIDTH_PERSIST_DEBOUNCE_MS);
    },
    [updateSettings],
  );

  // 落盘值追上本地拖拽值后撤掉本地覆盖，回到以设置值为准（避免陈旧遮蔽）。
  useEffect(() => {
    if (dragWidth !== null && dragWidth === storedWidth) setDragWidth(null);
  }, [dragWidth, storedWidth]);

  // 卸载时冲刷未落盘的宽度，避免拖拽恰在页面销毁结束时丢失。
  useEffect(() => {
    return () => {
      if (persistTimer.current !== null) window.clearTimeout(persistTimer.current);
      const value = latestWidth.current;
      latestWidth.current = null;
      if (value !== null && value !== storedWidthRef.current) {
        void updateSettings({ sidebarWidth: value });
      }
    };
  }, [updateSettings]);

  // Overlay 模式探测：ChatSidebarLayout 不向外暴露 isOverlay，这里用 ResizeObserver
  // 量容器宽度并与 overlayBreakpoint 比较（断点显式传给库，二者判定一致；容器宽
  // 度即库所量的根宽，不用 window.innerWidth 以免与全局栏存在时产生偏差）。只有
  // Overlay 抽屉模式才需要选中会话 / 新建对话时自动收起侧边栏。
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [isOverlay, setIsOverlay] = useState(false);
  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const measured = entries[0]?.contentRect.width ?? 0;
      setIsOverlay(measured > 0 && measured < SIDEBAR_OVERLAY_BREAKPOINT);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // 只订阅原始值：流式分片不再逐帧带动侧边栏重渲染。
  const streamingKey = useApp((state) =>
    Object.values(state.streaming)
      .map((stream) => stream.threadId)
      .sort()
      .join("\0"),
  );
  const streamingThreadIds = useMemo(
    () => new Set(streamingKey ? streamingKey.split("\0") : []),
    [streamingKey],
  );

  // 置顶的项目排前面（新置顶的更靠前），其余保持后端的插入顺序。
  const projects = useMemo(() => {
    const pinned = workspaces.filter((workspace) => workspace.pinnedAt);
    const rest = workspaces.filter((workspace) => !workspace.pinnedAt);
    pinned.sort((a, b) => (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0));
    return [...pinned, ...rest];
  }, [workspaces]);

  // 会话按模式完全独立：code 模式只看 omp 会话（分组平铺），Mina 模式只看
  // 非 omp 会话（按日期分组）。
  const threads = useMemo(
    () =>
      (chat?.threads ?? []).filter((thread) => {
        if (!threadHasContent(thread)) return false;
        if (agent === "omp") return thread.agent === "omp";
        return (thread.agent ?? "mina") === "mina";
      }),
    [chat?.threads, agent],
  );
  const activeThreadId = chat?.activeThreadId ?? null;

  const [query, setQuery] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<ChatThread | null>(null);
  const [removeTarget, setRemoveTarget] = useState<Workspace | null>(null);

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return threads;
    return threads.filter((thread) =>
      thread.title.toLowerCase().includes(needle),
    );
  }, [threads, query]);
  const groups = useMemo(() => groupThreads(filtered), [filtered, t]);

  // code 模式的项目分组：会话挂在归属项目组下、按更新时间倒序；无线程归属
  // 工作区的会话进「无项目」组，排最后。
  const projectGroups = useMemo(() => {
    const known = new Set(projects.map((workspace) => workspace.path));
    const byPath = new Map<string, ChatThread[]>();
    const orphans: ChatThread[] = [];
    for (const thread of filtered) {
      // 指向已移除项目的线程也进「无项目」，不变成找不回的幽灵。
      if (thread.workspaceId && known.has(thread.workspaceId)) {
        const bucket = byPath.get(thread.workspaceId);
        if (bucket) bucket.push(thread);
        else byPath.set(thread.workspaceId, [thread]);
      } else {
        orphans.push(thread);
      }
    }
    const rows: Array<{
      key: string;
      path: string | null;
      label: string;
      threads: ChatThread[];
    }> = [];
    // 所有项目都列出来：新加的项目还没有会话也要出现，才能被选为目标。
    for (const workspace of projects) {
      rows.push({
        key: workspace.path,
        path: workspace.path,
        label: workspace.name,
        threads: [...(byPath.get(workspace.path) ?? [])].sort(
          (a, b) => (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0) || b.updatedAt - a.updatedAt,
        ),
      });
    }
    if (orphans.length) {
      rows.push({
        key: "__none",
        path: null,
        label: t("chat.noProject"),
        threads: [...orphans].sort(
          (a, b) => (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0) || b.updatedAt - a.updatedAt,
        ),
      });
    }
    return rows;
  }, [filtered, projects, t]);

  // 搜索时只列有命中会话的项目组；无搜索词时全部项目都出现。
  const visibleProjectGroups = query
    ? projectGroups.filter((group) => group.threads.length > 0)
    : projectGroups;

  // 项目组折叠态：点组头收起/展开线程列表。
  const [collapsedGroups, setCollapsedGroups] = useState<ReadonlySet<string>>(
    new Set(),
  );
  const toggleGroup = (key: string) =>
    setCollapsedGroups((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  // Escape 关侧边栏；菜单或弹窗在栈顶时先由它们消费按键，侧边栏保持不动。
  // 切到其他页面后不再响应 Escape，免得在设置页按 Esc 把看不见的侧边栏收掉。
  useOverlayEscape(open && page === "chat", () => onOpenChange(false));

  // 收起侧边栏、或切走对话页时，顺手关掉删除/移除弹窗并清空搜索；否则弹层会
  // 留在新页面之上。（会话行菜单由库内部管理，随触发元素卸载自动收起。）
  useEffect(() => {
    if (open && page === "chat") return;
    setDeleteTarget(null);
    setRemoveTarget(null);
    setQuery("");
  }, [open, page]);

  // --- 项目 ---

  const addProject = async () => {
    try {
      // null = 用户在目录选择器里取消；结果经 workspaces://changed 事件回写。
      await api.chooseWorkspace();
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const pinProject = async (workspace: Workspace) => {
    try {
      await api.pinWorkspace(workspace.path, !workspace.pinnedAt);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const removeProject = async () => {
    if (!removeTarget) return;
    try {
      await api.removeWorkspace(removeTarget.path);
      setRemoveTarget(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // 级联删除不可逆：确认框要写明会连带删除多少会话。
  const removeThreadCount = useMemo(() => {
    if (!removeTarget) return 0;
    return (chat?.threads ?? []).filter(
      (thread) => thread.workspaceId === removeTarget.path,
    ).length;
  }, [chat, removeTarget]);

  // --- 对话（自历史面板迁移） ---

  const openThread = async (thread: ChatThread) => {
    // 仅 Overlay 抽屉模式自动收起：否则遮罩会一直压在已 inert 的对话区上。桌面
    // 推开模式保持展开（与迁移前行为一致），悬浮触发器仍可手动再展开。
    if (isOverlay) onOpenChange(false);
    try {
      await useApp.getState().selectPageForThread(thread.id);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const pinThread = async (thread: ChatThread) => {
    try {
      applyChat(await api.pinChat(thread.id, !thread.pinnedAt));
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // 库的会话行支持原地重命名（双击 / F2 / 菜单），提交时回调这里的最终标题。
  const renameThread = async (thread: ChatThread, nextTitle: string) => {
    try {
      applyChat(await api.renameChat(thread.id, nextTitle || thread.title));
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // 删除走确认框（写明不可恢复 + 会话标题），不用库菜单内的二次点击确认，
  // 避免双重确认。
  const deleteThread = async () => {
    if (!deleteTarget) return;
    try {
      applyChat(await api.deleteChat(deleteTarget.id));
      setDeleteTarget(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const moveThread = async (thread: ChatThread, workspaceId: string | null) => {
    try {
      applyChat(await api.moveChat(thread.id, workspaceId));
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // 新建对话：code 模式落到当前选中项目（与 composer 选择器一致），Mina 模式
  // 与项目无关。顶栏 Zone A 的 + 与收起态悬浮触发器共用；仅 Overlay 抽屉模式
  // 自动收起（必须收起抽屉）。⌘N / 命令面板直接走 startNewChat，不经过这里，
  // 不受影响。
  const newChat = () => {
    if (isOverlay) onOpenChange(false);
    void useApp
      .getState()
      .startNewChat(agent === "omp" ? activeWorkspaceId : null, agent);
  };

  // 库内会话行的「移动到项目」扩展菜单：无项目 + 全部项目。
  const moveMenu = (thread: ChatThread): ReactNode => (
    <>
      <MenuLabel>{t("chat.moveToProject")}</MenuLabel>
      <MenuItem
        icon="chat"
        label={t("chat.noProject")}
        active={thread.workspaceId === null}
        onClick={() => void moveThread(thread, null)}
      />
      {projects.length > 0 ? <MenuDivider /> : null}
      {projects.map((workspace) => (
        <MenuItem
          key={workspace.path}
          icon="folder"
          label={workspace.name}
          active={thread.workspaceId === workspace.path}
          onClick={() => void moveThread(thread, workspace.path)}
        />
      ))}
    </>
  );

  const sidebarLabels = {
    close: t("chat.collapseSidebar"),
    newChat: t("chat.newChatAction"),
    moreActions: t("chat.threadActions"),
    pin: t("chat.pin"),
    unpin: t("chat.unpin"),
    rename: t("chat.rename"),
    delete: t("chat.delete"),
    newInGroup: t("chat.newChatAction"),
  };

  // 库的 ChatSidebar 渲染 `empty ?? children`：empty 一旦传入就会顶掉列表，
  // 所以只在列表确实为空时传，否则传 undefined 让 children 渲染。
  const emptyState = query ? (
    <div className="px-2 py-8 text-center">
      <div className="text-[11.5px] text-ink3">{t("chat.noMatchingChats")}</div>
      <button
        type="button"
        onClick={() => setQuery("")}
        className="mt-1.5 cursor-pointer text-[11.5px] font-medium text-accent hover:underline"
      >
        {t("chat.clearSearch")}
      </button>
    </div>
  ) : (
    <Empty
      icon="chat"
      title={t("chat.noChatsYet")}
      detail={t("chat.noChatsDetail")}
      className="!px-4 !py-14"
    />
  );

  const sidebarContent =
    agent === "omp" ? (
      <MidouChatSidebar
        title={t("chat.projects")}
        onClose={() => onOpenChange(false)}
        onNewChat={newChat}
        newChatShortcut="⌘N"
        searchValue={query}
        onSearchChange={setQuery}
        searchPlaceholder={t("chat.searchTitles")}
        searchClearLabel={t("common.clearSearch")}
        headerActions={
          <Tooltip content={t("chat.addProject")} side="left">
            <button
              type="button"
              aria-label={t("chat.addProject")}
              onClick={() => void addProject()}
              className="inline-flex h-[28px] w-[28px] shrink-0 cursor-pointer items-center justify-center rounded-[8px] border border-transparent bg-transparent text-ink2 transition-[background-color,color] duration-150 outline-none hover:bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] hover:text-ink focus-visible:ring-2 focus-visible:ring-accent-ring/65"
            >
              <Icon name="plus" size={15} weight="regular" />
            </button>
          </Tooltip>
        }
        labels={sidebarLabels}
        empty={visibleProjectGroups.length === 0 ? emptyState : undefined}
      >
        {visibleProjectGroups.map((group) => {
          const workspace =
            group.path === null
              ? null
              : projects.find((row) => row.path === group.path) ?? null;
          const collapsed = collapsedGroups.has(group.key);
          return (
            <ChatSessionGroup
              key={group.key}
              id={group.key}
              variant="workspace"
              title={group.label}
              subtitle={group.path ?? undefined}
              open={!collapsed}
              onOpenChange={() => toggleGroup(group.key)}
              collapsedCount={group.threads.length}
              onNewInGroup={
                group.path === null
                  ? undefined
                  : () => void useApp.getState().startNewChat(group.path, "omp")
              }
              actions={
                workspace ? (
                  <ProjectGroupActions
                    workspace={workspace}
                    onPin={() => void pinProject(workspace)}
                    onRemove={() => setRemoveTarget(workspace)}
                  />
                ) : null
              }
            >
              {group.threads.length === 0 ? (
                <div className="px-6 py-1 text-[11px] text-ink3/70">
                  {t("chat.noChatsYet")}
                </div>
              ) : (
                group.threads.map((thread) => (
                  <ChatSessionItem
                    key={thread.id}
                    id={thread.id}
                    title={thread.title || "…"}
                    active={activeThreadId === thread.id}
                    pinned={Boolean(thread.pinnedAt)}
                    status={streamingThreadIds.has(thread.id) ? "running" : "idle"}
                    meta={relativeTime(thread.updatedAt)}
                    onSelect={() => void openThread(thread)}
                    onRename={(nextTitle) => void renameThread(thread, nextTitle)}
                    onTogglePin={() => void pinThread(thread)}
                    onDelete={() => setDeleteTarget(thread)}
                    confirmDelete={false}
                    extraMenuItems={moveMenu(thread)}
                  />
                ))
              )}
            </ChatSessionGroup>
          );
        })}
      </MidouChatSidebar>
    ) : (
      <MidouChatSidebar
        title={t("chat.conversations")}
        onClose={() => onOpenChange(false)}
        onNewChat={newChat}
        newChatShortcut="⌘N"
        searchValue={query}
        onSearchChange={setQuery}
        searchPlaceholder={t("chat.searchTitles")}
        searchClearLabel={t("common.clearSearch")}
        labels={sidebarLabels}
        empty={groups.length === 0 ? emptyState : undefined}
      >
        {groups.map((group) => (
          <ChatSessionGroup
            key={group.label}
            id={group.label}
            variant="section"
            title={group.label}
            collapsible={false}
          >
            {group.threads.map((thread) => (
              <ChatSessionItem
                key={thread.id}
                id={thread.id}
                title={thread.title || "…"}
                active={activeThreadId === thread.id}
                pinned={Boolean(thread.pinnedAt)}
                status={streamingThreadIds.has(thread.id) ? "running" : "idle"}
                meta={relativeTime(thread.updatedAt)}
                onSelect={() => void openThread(thread)}
                onRename={(nextTitle) => void renameThread(thread, nextTitle)}
                onTogglePin={() => void pinThread(thread)}
                onDelete={() => setDeleteTarget(thread)}
                confirmDelete={false}
              />
            ))}
          </ChatSessionGroup>
        ))}
      </MidouChatSidebar>
    );

  return (
    <div ref={containerRef} className="h-full w-full">
      <ChatSidebarLayout
        open={open}
        onOpenChange={onOpenChange}
        width={width}
        defaultWidth={SIDEBAR_DEFAULT_WIDTH}
        onWidthChange={handleWidthChange}
        minWidth={SIDEBAR_MIN_WIDTH}
        maxWidth={SIDEBAR_MAX_WIDTH}
        overlayBreakpoint={SIDEBAR_OVERLAY_BREAKPOINT}
        resizeLabel={t("chat.resizeSidebar")}
        sidebarAriaLabel={t("chat.sidebar")}
        floatingTrigger={
          <ChatSidebarFloatingTrigger
            onOpen={() => onOpenChange(true)}
            onNewChat={newChat}
            openLabel={t("chat.sidebar")}
            newChatLabel={t("chat.newChatAction")}
            newChatShortcut="⌘N"
          />
        }
        sidebar={sidebarContent}
      >
        {children}
      </ChatSidebarLayout>

      <Modal
        open={Boolean(deleteTarget)}
        onClose={() => setDeleteTarget(null)}
        title={t("chat.deleteConversation")}
        width={400}
        closeLabel={t("common.close")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              {t("chat.cancel")}
            </Button>
            <Button variant="danger" onClick={() => void deleteThread()}>
              {t("chat.delete")}
            </Button>
          </>
        }
      >
        <p className="text-[12.5px] leading-5 text-ink2">
          {t("chat.deleteConversationBody")}
        </p>
        <p className="mt-2 truncate rounded-lg bg-well px-2.5 py-2 font-mono text-[11px] text-ink2">
          {deleteTarget?.title}
        </p>
      </Modal>

      <Modal
        open={Boolean(removeTarget)}
        onClose={() => setRemoveTarget(null)}
        title={t("chat.removeProject")}
        width={400}
        closeLabel={t("common.close")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setRemoveTarget(null)}>
              {t("chat.cancel")}
            </Button>
            <Button variant="danger" onClick={() => void removeProject()}>
              {t("chat.removeProject")}
            </Button>
          </>
        }
      >
        <p className="text-[12.5px] leading-5 text-ink2">
          {t("chat.removeProjectBody")}
        </p>
        {removeThreadCount > 0 ? (
          <p className="mt-2 text-[12.5px] font-medium text-bad">
            {t("chat.removeProjectThreads", { count: removeThreadCount })}
          </p>
        ) : null}
        <p className="mt-2 truncate rounded-lg bg-well px-2.5 py-2 text-[11.5px] text-ink2">
          {removeTarget?.name}
        </p>
        <p className="mt-1 truncate px-0.5 font-mono text-[10.5px] text-ink3">
          {removeTarget?.path}
        </p>
      </Modal>
    </div>
  );
}

/// 置顶一组，其余按更新时间分桶；与原历史面板的分组一致。
function groupThreads(threads: ChatThread[]) {
  const pinned = threads.filter((thread) => thread.pinnedAt);
  const rest = threads.filter((thread) => !thread.pinnedAt);
  const now = new Date();
  const startOfToday = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
  ).getTime();
  const day = 86400000;
  const buckets: Array<{ label: string; from: number; to: number }> = [
    { label: i18n.t("chat.groupToday"), from: startOfToday, to: Number.POSITIVE_INFINITY },
    { label: i18n.t("chat.groupYesterday"), from: startOfToday - day, to: startOfToday },
    {
      label: i18n.t("chat.groupLast7Days"),
      from: startOfToday - 7 * day,
      to: startOfToday - day,
    },
    {
      label: i18n.t("chat.groupLast30Days"),
      from: startOfToday - 30 * day,
      to: startOfToday - 7 * day,
    },
    { label: i18n.t("chat.groupEarlier"), from: 0, to: startOfToday - 30 * day },
  ];
  const groups: Array<{ label: string; threads: ChatThread[] }> = [];
  if (pinned.length) groups.push({ label: i18n.t("chat.groupPinned"), threads: pinned });
  for (const bucket of buckets) {
    const rows = rest.filter((thread) => {
      const time = thread.updatedAt * 1000;
      return time >= bucket.from && time < bucket.to;
    });
    if (rows.length) groups.push({ label: bucket.label, threads: rows });
  }
  return groups;
}