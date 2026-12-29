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
  Empty,
  Icon,
  MenuDivider,
  MenuItem,
  MenuLabel,
  Modal,
  Tooltip,
  useOverlayEscape,
} from "midou-ui";

import {
  ChatSessionGroup,
  ChatSessionItem,
  ChatSidebar as LocalChatSidebar,
  ChatSidebarFloatingTrigger,
  ChatSidebarLayout,
  getHighestSessionStatus,
  type ChatSidebarFilter,
  type ChatSidebarStatusSummary,
} from "./ChatSidebarParts";
import i18n from "../i18n";
import { countPermissionsByThread } from "../lib/acpPermissions";
import { api, errorMessage } from "../lib/api";
import { relativeTime } from "../lib/format";
import type { ChatThread, Workspace } from "../lib/types";
import { compareThreadRecency, threadHasContent, useApp } from "../store";

/// 对话侧边栏，基于自持的 ChatSidebarParts（与 midou-ui 0.5.0 通用原子对齐）。
/// 折叠/展开与新建对话统一收口到顶栏左簇（Chrome.tsx）与 ⌘B / ⌘N；页头只留
/// 标题与计数（code 模式保留「+ 添加项目」）。
/// 两种形态按模式切换：Mina 模式按日期分组；code 模式按归属项目分组（组头即项目）。

const SIDEBAR_MIN_WIDTH = 180;
const SIDEBAR_MAX_WIDTH = 320;
const SIDEBAR_DEFAULT_WIDTH = 240;
const WIDTH_PERSIST_DEBOUNCE_MS = 400;
const SIDEBAR_OVERLAY_BREAKPOINT = 640;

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
  const applyChat = useApp((state) => state.applyChat);
  const toast = useApp((state) => state.toast);
  const page = useApp((state) => state.page);
  const settings = useApp((state) => state.snapshot?.settings);
  const updateSettings = useApp((state) => state.updateSettings);
  const acpPermissions = useApp((state) => state.acpPermissions);

  // 宽度：拖拽期间用本地值跟手，落盘做去抖并在卸载时冲刷。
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
        if (value !== null && value !== storedWidthRef.current) {
          void updateSettings({ sidebarWidth: value });
        }
      }, WIDTH_PERSIST_DEBOUNCE_MS);
    },
    [updateSettings],
  );

  useEffect(() => {
    if (dragWidth !== null && dragWidth === storedWidth) setDragWidth(null);
  }, [dragWidth, storedWidth]);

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

  const projects = useMemo(() => {
    const pinned = workspaces.filter((workspace) => workspace.pinnedAt);
    const rest = workspaces.filter((workspace) => !workspace.pinnedAt);
    pinned.sort((a, b) => (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0));
    return [...pinned, ...rest];
  }, [workspaces]);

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

  // needsApproval 信号源：会话行点、筛选胶囊、收起态悬浮锚点共用。计数口径
  // 是全局队列（含被当前 agent 模式隐藏的会话），点只画在可见会话上。
  const pendingCounts = useMemo(
    () => countPermissionsByThread(acpPermissions),
    [acpPermissions],
  );
  // 胶囊与悬浮锚点按可见线程（当前 agent 模式过滤后的 threads）计数：全局
  // 口径会在另一模式下点亮筛成空列表的「待确认 N」胶囊。顶栏徽章保持全局
  // 口径（Chrome.tsx），提示当前模式列表之外的等待。
  const pendingVisibleCount = useMemo(
    () =>
      threads.reduce(
        (sum, thread) => sum + (pendingCounts[thread.id] ?? 0),
        0,
      ),
    [threads, pendingCounts],
  );
  const streamingVisibleCount = useMemo(
    () =>
      threads.reduce(
        (sum, thread) => sum + (streamingThreadIds.has(thread.id) ? 1 : 0),
        0,
      ),
    [threads, streamingThreadIds],
  );
  const statusOf = (thread: ChatThread) =>
    (pendingCounts[thread.id] ?? 0) > 0
      ? ("needsApproval" as const)
      : streamingThreadIds.has(thread.id)
        ? ("running" as const)
        : ("idle" as const);

  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ChatSidebarFilter>("all");
  const [deleteTarget, setDeleteTarget] = useState<ChatThread | null>(null);
  const [removeTarget, setRemoveTarget] = useState<Workspace | null>(null);

  const statusFiltered = useMemo(() => {
    if (filter === "all") return threads;
    return threads.filter((thread) => {
      if (filter === "needsApproval") {
        return (pendingCounts[thread.id] ?? 0) > 0;
      }
      if (filter === "running") return streamingThreadIds.has(thread.id);
      return Boolean(thread.pinnedAt);
    });
  }, [threads, filter, pendingCounts, streamingThreadIds]);
  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return statusFiltered;
    return statusFiltered.filter((thread) =>
      thread.title.toLowerCase().includes(needle),
    );
  }, [statusFiltered, query]);
  const groups = useMemo(() => groupThreads(filtered), [filtered, t]);

  const projectGroups = useMemo(() => {
    const known = new Set(projects.map((workspace) => workspace.path));
    const byPath = new Map<string, ChatThread[]>();
    const orphans: ChatThread[] = [];
    for (const thread of filtered) {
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
    for (const workspace of projects) {
      rows.push({
        key: workspace.path,
        path: workspace.path,
        label: workspace.name,
        threads: [...(byPath.get(workspace.path) ?? [])].sort(compareThreadRecency),
      });
    }
    if (orphans.length) {
      rows.push({
        key: "__none",
        path: null,
        label: t("chat.noProject"),
        threads: [...orphans].sort(compareThreadRecency),
      });
    }
    return rows;
  }, [filtered, projects, t]);

  const visibleProjectGroups = query
    ? projectGroups.filter((group) => group.threads.length > 0)
    : projectGroups;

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

  useOverlayEscape(open && page === "chat", () => onOpenChange(false));

  useEffect(() => {
    if (open && page === "chat") return;
    setDeleteTarget(null);
    setRemoveTarget(null);
    setQuery("");
    setFilter("all");
  }, [open, page]);

  // --- 项目 ---

  const addProject = async () => {
    try {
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

  const removeThreadCount = useMemo(() => {
    if (!removeTarget) return 0;
    return (chat?.threads ?? []).filter(
      (thread) => thread.workspaceId === removeTarget.path,
    ).length;
  }, [chat, removeTarget]);

  // --- 对话 ---

  const openThread = async (thread: ChatThread) => {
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

  const renameThread = async (thread: ChatThread, nextTitle: string) => {
    try {
      applyChat(await api.renameChat(thread.id, nextTitle || thread.title));
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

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

  const filterCounts = useMemo(
    () => ({
      needsApproval: pendingVisibleCount,
      running: streamingVisibleCount,
      pinned: threads.filter((thread) => thread.pinnedAt).length,
    }),
    [pendingVisibleCount, streamingVisibleCount, threads],
  );
  const formatStatusSummary = useCallback(
    (summary: ChatSidebarStatusSummary) => {
      const parts: string[] = [];
      if ((summary.needsApproval ?? 0) > 0) {
        parts.push(
          t("chat.statusSummaryPending", { count: summary.needsApproval }),
        );
      }
      if ((summary.running ?? 0) > 0) {
        parts.push(
          t("chat.statusSummaryRunning", { count: summary.running }),
        );
      }
      return parts.length > 0 ? parts.join(" · ") : undefined;
    },
    [t],
  );

  const sidebarLabels = {
    moreActions: t("chat.threadActions"),
    pin: t("chat.pin"),
    unpin: t("chat.unpin"),
    rename: t("chat.rename"),
    delete: t("chat.delete"),
    newInGroup: t("chat.newChatAction"),
    filterToggle: t("chat.filterToggle"),
    filterAll: t("chat.filterAll"),
    filterNeedsApproval: t("chat.filterNeedsApproval"),
    filterRunning: t("chat.filterRunning"),
    filterPinned: t("chat.filterPinned"),
    defaultStatusApproval: t("chat.needsApproval"),
  };

  const emptyState = query || filter !== "all" ? (
    <div className="px-2 py-8 text-center">
      <div className="text-[11.5px] text-ink3">{t("chat.noMatchingChats")}</div>
      <button
        type="button"
        onClick={() => {
          setQuery("");
          setFilter("all");
        }}
        className="mt-1.5 cursor-pointer text-[11.5px] font-medium text-accent hover:underline"
      >
        {query ? t("chat.clearSearch") : t("chat.clearFilter")}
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
      <LocalChatSidebar
        title={
          <span className="inline-flex items-center gap-1.5 pl-1">
            <span>{t("chat.projects")}</span>
            <span className="num rounded-[5px] bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] px-1.5 py-px text-[10px] font-normal text-ink3">
              {projects.length}
            </span>
          </span>
        }
        searchValue={query}
        onSearchChange={setQuery}
        searchPlaceholder={t("chat.searchTitles")}
        searchClearLabel={t("common.clearSearch")}
        filter={filter}
        onFilterChange={setFilter}
        filterCounts={filterCounts}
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
            const groupStatus = getHighestSessionStatus(
              group.threads.map((thread) => statusOf(thread)),
            );
          return (
            <ChatSessionGroup
              key={group.key}
              id={group.key}
              variant="workspace"
              title={group.label}
              subtitle={group.path ?? undefined}
              open={!collapsed}
              onOpenChange={() => toggleGroup(group.key)}
              collapsedStatus={groupStatus}
              collapsedCount={group.threads.length}
              onNewInGroup={
                group.path === null
                  ? undefined
                  : () => {
                      if (isOverlay) onOpenChange(false);
                      void useApp.getState().startNewChat(group.path, "omp");
                    }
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
                    status={statusOf(thread)}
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
      </LocalChatSidebar>
    ) : (
      <LocalChatSidebar
        title={
          <span className="inline-flex items-center gap-1.5 pl-1">
            <span>{t("chat.conversations")}</span>
            <span className="num rounded-[5px] bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] px-1.5 py-px text-[10px] font-normal text-ink3">
              {threads.length}
            </span>
          </span>
        }
        searchValue={query}
        onSearchChange={setQuery}
        searchPlaceholder={t("chat.searchTitles")}
        searchClearLabel={t("common.clearSearch")}
        filter={filter}
        onFilterChange={setFilter}
        filterCounts={filterCounts}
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
                status={statusOf(thread)}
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
      </LocalChatSidebar>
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
            onNewChat={() =>
              void useApp.getState().startNewChat(undefined, agent)
            }
            statusSummary={{
              needsApproval: pendingVisibleCount,
              running: streamingVisibleCount,
            }}
            statusTextFormatter={formatStatusSummary}
            openLabel={t("chat.expandSidebar")}
            openShortcut="⌘B"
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
