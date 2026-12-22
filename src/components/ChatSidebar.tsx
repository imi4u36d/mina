// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { cx, relativeTime } from "../lib/format";
import type { ChatThread, Workspace } from "../lib/types";
import { threadHasContent, useApp } from "../store";
import { Icon } from "./Icon";
import {
  Button,
  Empty,
  IconButton,
  Input,
  MenuDivider,
  MenuItem,
  MenuLabel,
  Modal,
  SearchInput,
  Segmented,
  useOverlayEscape,
} from "./ui";

/// 对话侧边栏，两种形态按模式切换：Mina 模式的会话列表与项目无关（平铺全部、
/// 按日期分组）；code 模式会话与 Mina 完全独立，omp 会话按归属项目分组平铺
/// （组头即项目，点选组头即选中该项目，新对话挂在它下面）。侧边栏贴着对话页
/// 左缘展开，推动（而不是盖住）对话内容；收起后对话区顶满。
///
/// 项目（后端 workspaces.json 的本地目录）只属于 code 模式：新增走原生目录
/// 选择器（choose_workspace）；移除只把项目撤出列表，挂在它下面的对话保留，
/// 可从对话菜单「移动到项目」重新归属。
///
/// 表面与对话区同背景、无边框：侧边栏与内容融为一体，边界只由内容与右缘
/// 拖拽热区给出。

/// 侧边栏宽度边界与默认值；与 settings.rs 的 clamp(180, 320) 保持一致。
const SIDEBAR_MIN_WIDTH = 180;
const SIDEBAR_MAX_WIDTH = 320;
const SIDEBAR_DEFAULT_WIDTH = 220;

/// 浮层菜单状态：kind 区分三种菜单，id 为会话 id 或项目路径，left/top 是
/// 锚点坐标（视口系）。
type SidebarMenu = {
  kind: "thread" | "move" | "project";
  id: string;
  left: number;
  top: number;
};

export function ChatSidebar({
  open,
  onClose,
  agent,
  onAgentChange,
}: {
  open: boolean;
  onClose: () => void;
  agent: "mina" | "omp";
  onAgentChange: (agent: "mina" | "omp") => void;
}) {
  const { t } = useTranslation();
  const chat = useApp((state) => state.snapshot?.chat);
  const workspaces = useApp((state) => state.snapshot?.workspaces) ?? [];
  const activeWorkspaceId = useApp((state) => state.activeWorkspaceId);
  const setActiveWorkspaceId = useApp((state) => state.setActiveWorkspaceId);
  const applyChat = useApp((state) => state.applyChat);
  const toast = useApp((state) => state.toast);
  const page = useApp((state) => state.page);
  const settings = useApp((state) => state.snapshot?.settings);
  const updateSettings = useApp((state) => state.updateSettings);

  // 宽度：设置里存的目标值；拖拽期间用本地值跟手，松手才落盘。
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const storedWidth = settings?.sidebarWidth;
  const width = Math.min(
    Math.max(
      dragWidth ??
        (typeof storedWidth === "number" && Number.isFinite(storedWidth)
          ? storedWidth
          : SIDEBAR_DEFAULT_WIDTH),
      SIDEBAR_MIN_WIDTH,
    ),
    SIDEBAR_MAX_WIDTH,
  );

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

  // 会话按模式完全独立：code 模式只看 omp 会话且不做工作区过滤（分组平铺），
  // Mina 模式只看非 omp 会话并保留按选中项目过滤的原设计。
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
  const [menu, setMenu] = useState<SidebarMenu | null>(null);
  const [renameTarget, setRenameTarget] = useState<ChatThread | null>(null);
  const [renameText, setRenameText] = useState("");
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

  // Escape 关侧边栏；菜单或弹窗在栈顶时先由它们消费按键，侧边栏保持不动。
  // 切到其他页面后不再响应 Escape，免得在设置页按 Esc 把看不见的侧边栏收掉。
  useOverlayEscape(open && page === "chat", onClose);

  // 收起侧边栏、或切走对话页时，顺手关掉挂在 body 上的菜单与改名/删除/
  // 移除弹窗；否则弹层会留在新页面之上。
  useEffect(() => {
    if (open && page === "chat") return;
    setMenu(null);
    setRenameTarget(null);
    setDeleteTarget(null);
    setRemoveTarget(null);
    setSearchOpen(false);
    setQuery("");
  }, [open, page]);

  /// 右缘拖拽调宽：拖动只改本地状态（每帧落盘太吵），松手一次写回设置。
  const startResize = (event: ReactPointerEvent<HTMLElement>) => {
    event.preventDefault();
    const target = event.currentTarget;
    const startX = event.clientX;
    const startWidth = width;
    let latest = startWidth;
    target.setPointerCapture(event.pointerId);
    const move = (moveEvent: PointerEvent) => {
      latest = Math.min(
        Math.max(startWidth + moveEvent.clientX - startX, SIDEBAR_MIN_WIDTH),
        SIDEBAR_MAX_WIDTH,
      );
      setDragWidth(latest);
    };
    const finish = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", finish);
      target.removeEventListener("pointercancel", finish);
      setDragWidth(null);
      // 点了一下没拖动就不写盘，省一次无意义的设置事件。
      if (Math.round(latest) !== Math.round(startWidth)) {
        void updateSettings({ sidebarWidth: Math.round(latest) });
      }
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", finish);
    target.addEventListener("pointercancel", finish);
    setDragWidth(latest);
  };

  const closeMenu = useCallback(() => setMenu(null), []);
  useOverlayEscape(Boolean(menu) && page === "chat", closeMenu);

  useEffect(() => {
    if (!menu) return;
    const onPointerDown = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (
        !target?.closest("[data-sidebar-floating-menu]") &&
        !target?.closest("[data-menu-trigger]")
      ) {
        setMenu(null);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [menu]);

  const menuThread =
    menu && menu.kind !== "project"
      ? (chat?.threads ?? []).find((thread) => thread.id === menu.id) ?? null
      : null;
  const menuProject =
    menu?.kind === "project"
      ? projects.find((workspace) => workspace.path === menu.id) ?? null
      : null;

  // --- 项目 ---

  const addProject = async () => {
    try {
      // null = 用户在目录选择器里取消；结果经 workspaces://changed 事件回写。
      await api.chooseWorkspace();
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  // 点组头选项目（新对话的归属目标），箭头单独控制折叠；「无项目」组不可选。
  const selectProject = (path: string) => {
    setActiveWorkspaceId(path);
    setMenu(null);
  };

  // 项目组折叠态：箭头点击收起/展开线程列表。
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

  const pinProject = async (workspace: Workspace) => {
    try {
      await api.pinWorkspace(workspace.path, !workspace.pinnedAt);
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const removeProject = async () => {
    if (!removeTarget) return;
    try {
      await api.removeWorkspace(removeTarget.path);
      setRemoveTarget(null);
      setMenu(null);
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
    try {
      await useApp.getState().selectPageForThread(thread.id);
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const pinThread = async (thread: ChatThread) => {
    try {
      applyChat(await api.pinChat(thread.id, !thread.pinnedAt));
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const renameThread = async () => {
    if (!renameTarget) return;
    try {
      applyChat(
        await api.renameChat(
          renameTarget.id,
          renameText.trim() || renameTarget.title,
        ),
      );
      setRenameTarget(null);
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const deleteThread = async () => {
    if (!deleteTarget) return;
    try {
      applyChat(await api.deleteChat(deleteTarget.id));
      setDeleteTarget(null);
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const moveThread = async (thread: ChatThread, workspaceId: string | null) => {
    try {
      applyChat(await api.moveChat(thread.id, workspaceId));
      setMenu(null);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const openMenuAt = (
    event: ReactMouseEvent<HTMLElement>,
    next: { kind: SidebarMenu["kind"]; id: string },
    fromContextMenu = false,
  ) => {
    event.preventDefault();
    event.stopPropagation();
    const rect = event.currentTarget.getBoundingClientRect();
    const anchor = fromContextMenu
      ? { left: event.clientX, top: event.clientY + 4 }
      : { left: rect.left, top: rect.bottom + 4 };
    setMenu((prev) => {
      if (fromContextMenu) return { ...next, ...anchor };
      return prev && prev.kind === next.kind && prev.id === next.id
        ? null
        : { ...next, ...anchor };
    });
  };

  // 搜索开关头：两种形态共用——Mina 形态在对话区顶部，code 形态在分组列表顶部。
  const searchHeader = (
    <div className="flex h-[30px] shrink-0 items-center gap-1 pl-3 pr-1.5">
      {searchOpen ? (
        <>
          <SearchInput
            size="sm"
            value={query}
            onChange={setQuery}
            placeholder={t("chat.searchTitles")}
            containerClassName="min-w-0 flex-1"
          />
          <IconButton
            size="iconXs"
            icon="close"
            label={t("chat.clearSearch")}
            onClick={() => {
              setSearchOpen(false);
              setQuery("");
            }}
          />
        </>
      ) : (
        <>
          <span className="min-w-0 flex-1 text-[10.5px] font-semibold tracking-[0.03em] text-ink3/85">
            {t("chat.conversations")}
          </span>
          <IconButton
            size="iconXs"
            icon="search"
            label={t("chat.searchTitles")}
            onClick={() => setSearchOpen(true)}
          />
        </>
      )}
    </div>
  );

  return (
    <aside
      className={cx(
        "relative h-full shrink-0 overflow-hidden bg-shell",
        dragWidth === null
          ? "transition-[width] duration-[260ms] ease-[var(--ease-spring)]"
          : null,
      )}
      style={{ width: open ? width : 0 }}
    >
      <div
        className={cx(
          "flex h-full flex-col transition-opacity duration-200",
          open ? "opacity-100" : "pointer-events-none opacity-0",
        )}
        style={{ width }}
        aria-hidden={!open || undefined}
        inert={!open}
      >
        {/* 对话引擎切换：Mina 走模型提供商；code 走 omp 编码 agent（ACP）。 */}
        <div
          className="flex h-[42px] shrink-0 items-center border-b border-line/70 px-2.5"
          title={t("chat.agentMode")}
        >
          <Segmented
            size="sm"
            className="w-full [&>button]:flex-1 [&>button]:justify-center"
            value={agent}
            options={[
              { value: "mina", label: t("chat.agentMina") },
              { value: "omp", label: t("chat.agentOmp") },
            ]}
            onChange={onAgentChange}
          />
        </div>

        {agent === "omp" ? (
          <>
            {/* 项目区头：标题即「项目」（侧边栏列的就是项目组），搜索与添加
                两个动作靠右成组；搜索展开时标题让位给输入框。 */}
            <div className="flex h-[34px] shrink-0 items-center gap-1 border-b border-line/70 pl-3 pr-1.5">
              {searchOpen ? (
                <SearchInput
                  size="sm"
                  value={query}
                  onChange={setQuery}
                  placeholder={t("chat.searchTitles")}
                  containerClassName="min-w-0 flex-1"
                />
              ) : (
                <span className="min-w-0 flex-1 text-[12px] font-semibold tracking-[-0.01em] text-ink">
                  {t("chat.projects")}
                </span>
              )}
              {searchOpen ? (
                <IconButton
                  size="iconXs"
                  icon="close"
                  label={t("chat.clearSearch")}
                  onClick={() => {
                    setSearchOpen(false);
                    setQuery("");
                  }}
                />
              ) : (
                <IconButton
                  size="iconXs"
                  icon="search"
                  label={t("chat.searchTitles")}
                  onClick={() => setSearchOpen(true)}
                />
              )}
              <IconButton
                size="iconXs"
                icon="plus"
                label={t("chat.addProject")}
                title={t("chat.addProjectHint")}
                onClick={() => void addProject()}
              />
            </div>
            <div
              className="sidebar-scroll-mask min-h-0 flex-1 overflow-y-auto px-2 pb-3 pt-1.5"
              onScroll={() => {
                if (menu) setMenu(null);
              }}
            >
              {query && filtered.length === 0 ? (
                <div className="px-2 py-8 text-center">
                  <div className="text-[11.5px] text-ink3">{t("chat.noMatchingChats")}</div>
                  <button
                    type="button"
                    onClick={() => setQuery("")}
                    className="mt-1.5 text-[11.5px] font-medium text-accent hover:underline"
                  >
                    {t("chat.clearSearch")}
                  </button>
                </div>
              ) : projectGroups.length === 0 ? (
                <Empty
                  icon="chat"
                  title={t("chat.noChatsYet")}
                  detail={t("chat.noChatsDetail")}
                  className="!px-4 !py-14"
                />
              ) : (
                (query
                  ? projectGroups.filter((group) => group.threads.length > 0)
                  : projectGroups
                ).map((group) => {
                  const path = group.path;
                  const collapsed = collapsedGroups.has(group.key);
                  return (
                    <div key={group.key} className="mb-2">
                      {/* 组头对齐参考布局：左＝图标磁贴 + 大名字（点击选为
                          新对话目标），右＝折叠箭头、项目操作、组内新建。 */}
                      <div className="group/pj relative flex h-[34px] items-center gap-1 pr-1">
                        <button
                          type="button"
                          onClick={path === null ? undefined : () => selectProject(path)}
                          title={path ?? undefined}
                          className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
                        >
                          <span
                            className={cx(
                              "flex h-[26px] w-[26px] shrink-0 items-center justify-center rounded-[8px]",
                              path !== null && path === activeWorkspaceId
                                ? "bg-accent-soft text-accent"
                                : "bg-well text-ink3 dark:bg-raised",
                            )}
                          >
                            <Icon name="folder" size={13} />
                          </span>
                          <span
                            className={cx(
                              "truncate text-[13.5px] font-semibold tracking-[-0.01em]",
                              path !== null && path === activeWorkspaceId
                                ? "text-accent"
                                : "text-ink",
                            )}
                          >
                            {group.label}
                          </span>
                        </button>
                        <button
                          type="button"
                          onClick={() => toggleGroup(group.key)}
                          aria-expanded={!collapsed}
                          aria-label={group.label}
                          className={cx(
                            "flex h-[26px] w-[28px] shrink-0 items-center justify-center rounded-[8px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
                            collapsed &&
                              "bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] text-ink2",
                          )}
                        >
                          <Icon
                            name="chevronDown"
                            size={12}
                            className={cx(
                              "transition-transform duration-150",
                              collapsed && "-rotate-90",
                            )}
                          />
                        </button>
                        {path !== null ? (
                          <button
                            type="button"
                            data-menu-trigger
                            aria-label={t("chat.projectActions")}
                            onClick={(event) =>
                              openMenuAt(event, { kind: "project", id: path }, false)
                            }
                            className="flex h-[26px] w-[24px] shrink-0 items-center justify-center rounded-[8px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink"
                          >
                            <Icon name="more" size={13} />
                          </button>
                        ) : null}
                        <button
                          type="button"
                          onClick={() => void useApp.getState().startNewChat(path, "omp")}
                          title={t("chat.newChatAction")}
                          aria-label={t("chat.newChatAction")}
                          className="flex h-[26px] w-[24px] shrink-0 items-center justify-center rounded-[8px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink"
                        >
                          <Icon name="plus" size={13} strokeWidth={1.8} />
                        </button>
                      </div>
                      {collapsed ? null : group.threads.length === 0 ? (
                        <div className="px-6 py-1 text-[11px] text-ink3/70">
                          {t("chat.noChatsYet")}
                        </div>
                      ) : (
                        group.threads.map((thread) => (
                            <ThreadRow
                              key={thread.id}
                              thread={thread}
                              active={activeThreadId === thread.id}
                              streaming={streamingThreadIds.has(thread.id)}
                              menuOpen={menu?.kind === "thread" && menu.id === thread.id}
                              onOpen={() => void openThread(thread)}
                              onMenu={(event, fromContextMenu) =>
                                openMenuAt(
                                  event,
                                  { kind: "thread", id: thread.id },
                                  fromContextMenu,
                                )
                              }
                            />
                          ))
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </>
        ) : (
        <>
        {/* 对话区：Mina 会话与项目无关，平铺全部（按日期分组）；标题行兼搜索开关。 */}
        <div className="flex min-h-0 flex-1 flex-col">
          {searchHeader}

          <div
            className="sidebar-scroll-mask min-h-0 flex-1 overflow-y-auto px-2 pb-3 pt-1"
            onScroll={() => {
              if (menu) setMenu(null);
            }}
          >
            {groups.length === 0 ? (
              query ? (
                <div className="px-2 py-8 text-center">
                  <div className="text-[11.5px] text-ink3">{t("chat.noMatchingChats")}</div>
                  <button
                    type="button"
                    onClick={() => setQuery("")}
                    className="mt-1.5 text-[11.5px] font-medium text-accent hover:underline"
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
              )
            ) : (
              groups.map((group) => (
                <div key={group.label} className="mb-2">
                  <div className="flex h-[24px] items-center pl-2.5 text-[10.5px] font-semibold tracking-[0.03em] text-ink3/85">
                    {group.label}
                  </div>
                  {group.threads.map((thread) => (
                    <ThreadRow
                      key={thread.id}
                      thread={thread}
                      active={activeThreadId === thread.id}
                      streaming={streamingThreadIds.has(thread.id)}
                      menuOpen={menu?.kind === "thread" && menu.id === thread.id}
                      onOpen={() => void openThread(thread)}
                      onMenu={(event, fromContextMenu) =>
                        openMenuAt(
                          event,
                          { kind: "thread", id: thread.id },
                          fromContextMenu,
                        )
                      }
                    />
                  ))}
                </div>
              ))
            )}
          </div>
        </div>
        </>
        )}
      </div>

      {open ? (
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label={t("chat.resizeSidebar")}
          onPointerDown={startResize}
          className="group absolute inset-y-0 right-0 z-10 flex w-[6px] cursor-col-resize touch-none items-center justify-center"
        >
          {/* 调宽反馈只给一枚居中的小圆药丸：悬停或拖动时点亮，避免整条
              边缘亮成硬边竖条、和舞台圆角撞在一起。 */}
          <span
            aria-hidden="true"
            className={cx(
              "h-[36px] w-[4px] rounded-full bg-accent transition-opacity duration-200",
              dragWidth === null ? "opacity-0 group-hover:opacity-45" : "opacity-45",
            )}
          />
        </div>
      ) : null}

      {menuThread && menu?.kind === "thread" ? (
        <FloatingMenu left={menu.left} top={menu.top}>
          <MenuItem
            icon="pin"
            label={menuThread.pinnedAt ? t("chat.unpin") : t("chat.pin")}
            onClick={() => void pinThread(menuThread)}
          />
          <MenuItem
            icon="sliders"
            label={t("chat.rename")}
            onClick={() => {
              setRenameTarget(menuThread);
              setRenameText(menuThread.title);
              setMenu(null);
            }}
          />
          {agent === "omp" ? (
            <MenuItem
              icon="folder"
              label={t("chat.moveToProject")}
              onClick={() =>
                setMenu({
                  kind: "move",
                  id: menuThread.id,
                  left: menu.left,
                  top: menu.top,
                })
              }
            />
          ) : null}
          <MenuDivider />
          <MenuItem
            icon="trash"
            label={t("chat.delete")}
            danger
            onClick={() => {
              setDeleteTarget(menuThread);
              setMenu(null);
            }}
          />
        </FloatingMenu>
      ) : null}

      {menuThread && menu?.kind === "move" && agent === "omp" ? (
        <FloatingMenu left={menu.left} top={menu.top} width={200}>
          <MenuLabel>{t("chat.moveToProject")}</MenuLabel>
          <MenuItem
            icon="chat"
            label={t("chat.noProject")}
            active={menuThread.workspaceId === null}
            onClick={() => void moveThread(menuThread, null)}
          />
          {projects.length > 0 ? <MenuDivider /> : null}
          {projects.map((workspace) => (
            <MenuItem
              key={workspace.path}
              icon="folder"
              label={workspace.name}
              active={menuThread.workspaceId === workspace.path}
              onClick={() => void moveThread(menuThread, workspace.path)}
            />
          ))}
        </FloatingMenu>
      ) : null}

      {menuProject && menu?.kind === "project" ? (
        <FloatingMenu left={menu.left} top={menu.top}>
          <MenuItem
            icon="pin"
            label={menuProject.pinnedAt ? t("chat.unpin") : t("chat.pin")}
            onClick={() => void pinProject(menuProject)}
          />
          <MenuDivider />
          <MenuItem
            icon="trash"
            label={t("chat.removeProject")}
            danger
            onClick={() => {
              setRemoveTarget(menuProject);
              setMenu(null);
            }}
          />
        </FloatingMenu>
      ) : null}

      <Modal
        open={Boolean(renameTarget)}
        onClose={() => setRenameTarget(null)}
        title={t("chat.renameConversation")}
        width={380}
        footer={
          <>
            <Button variant="ghost" onClick={() => setRenameTarget(null)}>
              {t("chat.cancel")}
            </Button>
            <Button variant="primary" onClick={() => void renameThread()}>
              {t("chat.save")}
            </Button>
          </>
        }
      >
        <Input
          autoFocus
          value={renameText}
          onChange={(event) => setRenameText(event.target.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (event.key === "Enter") void renameThread();
          }}
        />
      </Modal>

      <Modal
        open={Boolean(deleteTarget)}
        onClose={() => setDeleteTarget(null)}
        title={t("chat.deleteConversation")}
        width={400}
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
    </aside>
  );
}

/// 对话行：标题 + 时间 + 菜单（置顶 / 重命名 / 移动到项目 / 删除）。选中态
/// 是底色药丸 + 左缘暖色小条。
function ThreadRow({
  thread,
  active,
  streaming = false,
  menuOpen,
  onOpen,
  onMenu,
}: {
  thread: ChatThread;
  active: boolean;
  streaming?: boolean;
  menuOpen: boolean;
  onOpen: () => void;
  onMenu: (event: ReactMouseEvent<HTMLElement>, fromContextMenu?: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="group relative">
      <button
        type="button"
        onClick={onOpen}
        onContextMenu={(event) => onMenu(event, true)}
        title={thread.title || "…"}
        className={cx(
          "flex h-[31px] w-full items-center gap-1.5 rounded-[8px] pl-2.5 pr-2 text-left text-[12.5px] transition-colors duration-150 tactile",
          active
            ? "bg-surface font-medium text-ink shadow-[0_1px_2px_rgba(0,0,0,0.06),0_0_0_0.5px_rgba(0,0,0,0.05)] dark:bg-raised/90 dark:shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
            : "font-normal text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
        )}
      >
        {active ? (
          <span className="animate-pop-in absolute left-1 top-1/2 h-3.5 w-[3px] -translate-y-1/2 rounded-full bg-accent" />
        ) : null}
        {thread.pinnedAt ? (
          <Icon name="pin" size={10} className="shrink-0 text-ink3" />
        ) : null}
        <span className="truncate">{thread.title || "…"}</span>
        {streaming ? (
          <span
            className="breathing-dot h-[6px] w-[6px] shrink-0 rounded-full bg-accent"
            title={t("chat.generating")}
          />
        ) : null}
        <span
          className={cx(
            "num ml-auto w-[36px] shrink-0 text-right text-[10.5px] text-ink3 transition-opacity duration-150",
            menuOpen ? "opacity-0" : "group-hover:opacity-0",
          )}
        >
          {relativeTime(thread.updatedAt)}
        </span>
      </button>
      <button
        type="button"
        data-menu-trigger
        aria-label={t("chat.threadActions")}
        onClick={(event) => onMenu(event, false)}
        className={cx(
          "absolute right-1.5 top-1/2 -translate-y-1/2 rounded-[6px] p-0.5 text-ink3 transition-opacity duration-150 hover:bg-well hover:text-ink",
          menuOpen ? "opacity-100" : "opacity-0 group-hover:opacity-100",
        )}
      >
        <Icon name="more" size={13} />
      </button>
    </div>
  );
}

function FloatingMenu({
  left,
  top,
  width = 172,
  children,
}: {
  left: number;
  top: number;
  width?: number;
  children: ReactNode;
}) {
  if (typeof document === "undefined") return null;
  const maxLeft = Math.max(8, window.innerWidth - width - 8);
  const clampedLeft = Math.min(Math.max(8, left), maxLeft);
  const maxTop = Math.max(8, window.innerHeight - 260);
  const clampedTop = Math.min(Math.max(8, top), maxTop);
  return createPortal(
    <div
      data-sidebar-floating-menu
      className="glass-panel animate-popover-in fixed z-[80] max-h-[250px] overflow-y-auto rounded-[12px] p-1"
      style={{ left: clampedLeft, top: clampedTop, width }}
    >
      {children}
    </div>,
    document.body,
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