#!/bin/bash
# 从 CHANGELOG 的某个版本段生成固定格式的 release 正文（不含标题行）。
#
#   scripts/release-notes.sh 2.2.0 [--prev v2.1.0] [--sha NAME=HASH]...
#   scripts/release-notes.sh unreleased        # 发版前预览 [Unreleased] 段
#
# 固定格式（与 v2.1.0 起的 release 一致，见 docs/release.md）：
#
#   <intro 段落>
#   ## 重点      ← CHANGELOG 该版本段里除「修复」外的全部 ### 小节，原样
#   ## 修复      ← 「### 修复*」小节的内容；没有就整段省略
#   ## 安装      ← 固定文案
#   ## 校验      ← 产物 SHA-256 表；没传 --sha 就省略
#   ## 完整变更  ← 与上一个 tag 的 compare 链接；没传 --prev 就省略
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:?usage: scripts/release-notes.sh <version|unreleased> [--prev TAG] [--sha NAME=HASH]...}"
shift

PREV=""
SHAS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --prev) PREV="${2:?--prev needs a tag}"; shift 2 ;;
        --sha) SHAS+=("${2:?--sha needs NAME=HASH}"); shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

[ -f "$ROOT/CHANGELOG.md" ] || { echo "error: CHANGELOG.md is missing" >&2; exit 1; }

DISPLAY_VERSION="$VERSION"
if [ "$DISPLAY_VERSION" = "unreleased" ]; then
    DISPLAY_VERSION="<version>"
fi

awk -v ver="$VERSION" -v display_ver="$DISPLAY_VERSION" -v prev="$PREV" -v shastr="$(printf '%s\n' "${SHAS[@]+"${SHAS[@]}"}")" '
BEGIN {
    insec = 0; started = 0; sub_mode = "";
    intro = ""; intro_buf = ""; upd = ""; fix = "";
}
# 版本段边界：只进目标段，其余 ## 标题一律跳过。
/^## \[/ {
    if (insec) insec = 0;
    if (ver == "unreleased" && $0 ~ /^## \[Unreleased\]/) insec = 1;
    else if (ver != "unreleased" && $0 ~ "^## \\[" ver "\\]") insec = 1;
    next;
}
!insec { next }
# ### 小节：带「修复」的进修复桶，其余进重点桶；小节标题原样保留。
/^### / {
    started = 1;
    if ($0 ~ /修复/) {
        sub_mode = "fix";
        if (fix == "") fix = "## 修复\n\n";
        next;
    }
    sub_mode = "upd";
    if (upd == "") upd = "## 重点\n\n";
    upd = upd $0 "\n";
    next;
}
{
    if (!started) {
        if ($0 ~ /^[[:space:]]*$/) {
            if (intro_buf != "") { intro = intro intro_buf "\n\n"; intro_buf = ""; }
        } else {
            intro_buf = (intro_buf == "" ? $0 : intro_buf "\n" $0);
        }
        next;
    }
    if (sub_mode == "fix") fix = fix $0 "\n";
    else upd = upd $0 "\n";
}
END {
    if (intro_buf != "") intro = intro intro_buf "\n\n";
    if (intro != "") printf "%s", intro;
    if (upd != "") printf "%s", upd;
    if (fix != "") printf "\n%s", fix;

    printf "\n## 安装\n\n";
    printf "需要 Apple Silicon Mac 与 macOS 12.0 或更新版本。应用使用 ad-hoc 签名、";
    printf "未经过 Apple 公证：首次打开若被 Gatekeeper 拦下，在「应用程序」里右键 MINA →";
    printf "「打开」，或到「系统设置 → 隐私与安全性」点「仍要打开」。\n\n";
    printf "**dmg（推荐）**：打开 \`MINA-%s.dmg\`，把 MINA 拖进「应用程序」。\n", display_ver;
    printf "\n**开始前**：请在「设置 → 模型提供商」配置一个可访问的模型提供商。";
    printf "MINA 不附带推理引擎，也不下载模型；使用「本机 MIMI」模板时，";
    printf "需要自行运行 mimi 并让它监听配置的地址。\n";

    n = split(shastr, rows, "\n");
    if (n > 0 && rows[1] != "") {
        printf "\n## 校验\n\n| 文件 | SHA-256 |\n| --- | --- |\n";
        for (i = 1; i <= n; i++) {
            if (rows[i] == "") continue;
            eq = index(rows[i], "=");
            printf "| `%s` | `%s` |\n", substr(rows[i], 1, eq - 1), substr(rows[i], eq + 1);
        }
    }

    if (prev != "") {
        printf "\n## 完整变更\n\n`%s...v%s`\n", prev, ver;
    }
}
' "$ROOT/CHANGELOG.md"
