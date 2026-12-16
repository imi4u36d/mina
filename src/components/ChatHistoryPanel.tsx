// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { cx, relativeTime } from "../lib/format";
import type { ChatThread } from "../lib/types";
import { threadHasContent, useApp } from "../store";
import { Icon } from "./Icon";
import {
  Button,
  Empty,
  IconButton,
  Input,
  MenuDivider,
  MenuItem,
  Modal,
  SearchInput,
  useOverlayEscape,
} from "./ui";

/// 对话历史面板：历史从侧边栏搬进对话页后，搜索、置顶、重命名、删除全部
/// 收在这里。面板贴着窗口左缘滑入，宽度动画用页面级的弹簧曲线；它推动
/// （而不是盖住）对话内容，浏览历史时对话仍然可读。
export function ChatHistoryPanel({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const chat = useApp((state) => state.snapshot?.chat);
  const applyChat = useApp((state) => state.applyChat);
  const toast = useApp((state) => state.toast);

  // 只订阅原始值：流式分片不再逐帧带动面板重渲染。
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

  const threads = useMemo(
    () => (chat?.threads ?? []).filter(threadHasContent),
    [chat?.threads],
  );
  const activeThreadId = chat?.activeThreadId ?? null;

  const [query, setQuery] = useState("");
  const [menu, setMenu] = useState<{
    threadId: string;
    left: number;
    top: number;
  } | null>(null);
  const [renameTarget, setRenameTarget] = useState<ChatThread | null>(null);
  const [renameText, setRenameText] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<ChatThread | null>(null);

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return threads;
    return threads.filter((thread) =>
      thread.title.toLowerCase().includes(needle),
    );
  }, [threads, query]);
  const groups = useMemo(() => groupThreads(filtered), [filtered, t]);

  // Escape 关面板；菜单或弹窗在栈顶时先由它们消费按键，面板保持不动。
  useOverlayEscape(open, onClose);

  // 面板随对话页常驻后，收起面板时顺手关掉挂在 body 上的菜单与改名/删除
  // 弹窗；否则快捷键切走页面后弹层会留在新页面之上。
  useEffect(() => {
    if (open) return;
    setMenu(null);
    setRenameTarget(null);
    setDeleteTarget(null);
  }, [open]);

  const closeMenu = useCallback(() => setMenu(null), []);
  useOverlayEscape(Boolean(menu), closeMenu);

  useEffect(() => {
    if (!menu) return;
    const onPointerDown = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (
        !target?.closest("[data-history-floating-menu]") &&
        !target?.closest("[data-menu-trigger]")
      ) {
        setMenu(null);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [menu]);

  const menuThread =
    menu ? threads.find((thread) => thread.id === menu.threadId) ?? null : null;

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

  const openThreadMenu = (
    event: ReactMouseEvent<HTMLElement>,
    threadId: string,
    fromContextMenu = false,
  ) => {
    event.preventDefault();
    event.stopPropagation();
    const rect = event.currentTarget.getBoundingClientRect();
    const anchor = fromContextMenu
      ? { left: event.clientX, top: event.clientY + 4 }
      : { left: rect.left, top: rect.bottom + 4 };
    setMenu((prev) =>
      !fromContextMenu && prev?.threadId === threadId
        ? null
        : { threadId, ...anchor },
    );
  };

  return (
    <aside
      className={cx(
        "relative h-full shrink-0 overflow-hidden bg-sidebar transition-[width] duration-[260ms] ease-[var(--ease-spring)]",
        open ? "w-[280px] border-r border-line" : "w-0",
      )}
    >
      <div
        className={cx(
          "flex h-full w-[280px] flex-col transition-opacity duration-200",
          open ? "opacity-100" : "pointer-events-none opacity-0",
        )}
        aria-hidden={!open || undefined}
        inert={!open}
      >
        <div className="flex h-[46px] shrink-0 items-center gap-1.5 border-b border-line/70 px-3">
          <Icon name="clock" size={13} className="shrink-0 text-ink3" />
          <span className="text-[12.5px] font-semibold tracking-[-0.01em] text-ink">
            {t("chat.history")}
          </span>
          <span className="num rounded-[5px] bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] px-1.5 py-px text-[10px] text-ink3">
            {threads.length}
          </span>
          <IconButton
            size="iconXs"
            icon="close"
            label={t("chat.closeHistoryPanel")}
            className="ml-auto"
            onClick={onClose}
          />
        </div>

        <div className="shrink-0 px-2.5 pb-1 pt-2">
          <SearchInput
            size="sm"
            value={query}
            onChange={setQuery}
            placeholder={t("chat.searchTitles")}
          />
        </div>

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
                    menuOpen={menu?.threadId === thread.id}
                    onOpen={() => void openThread(thread)}
                    onMenu={(event, fromContextMenu) =>
                      openThreadMenu(event, thread.id, fromContextMenu)
                    }
                  />
                ))}
              </div>
            ))
          )}
        </div>
      </div>

      {menuThread ? (
        <FloatingMenu left={menu!.left} top={menu!.top}>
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
    </aside>
  );
}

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
  children,
}: {
  left: number;
  top: number;
  children: ReactNode;
}) {
  if (typeof document === "undefined") return null;
  const width = 172;
  const maxLeft = Math.max(8, window.innerWidth - width - 8);
  const clampedLeft = Math.min(Math.max(8, left), maxLeft);
  const maxTop = Math.max(8, window.innerHeight - 260);
  const clampedTop = Math.min(Math.max(8, top), maxTop);
  return createPortal(
    <div
      data-history-floating-menu
      className="glass-panel animate-popover-in fixed z-[80] max-h-[250px] overflow-y-auto rounded-[12px] p-1"
      style={{ left: clampedLeft, top: clampedTop, width }}
    >
      {children}
    </div>,
    document.body,
  );
}

/// 置顶一组，其余按更新时间分桶；与侧边栏旧版的历史分组一致。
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