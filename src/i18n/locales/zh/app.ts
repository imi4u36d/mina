// SPDX-License-Identifier: MIT
// Namespace: app — app-level toasts (store.ts), shared formatters (format.ts), and date labels (overviewMetrics.ts). zh is the source of truth.
export default {
  // format.ts
  justNow: "刚刚",
  noModel: "未选择模型",
  stateStopped: "已停止",
  stateStarting: "启动中",
  stateLoading: "加载模型",
  stateRunning: "运行中",
  stateUnreachable: "无响应",
  stateFailed: "失败",
  // overviewMetrics.ts date labels
  today: "今天",
  fullToday: "今天 ({{month}}月{{day}}日)",
  fullDate: "{{month}}月{{day}}日",
  // store.ts
  downloadDone: "{{repo}} 下载完成",
  downloadFailed: "{{repo}} 下载失败",
  newChat: "新对话",
  generationStopped: "已停止生成",
  gatewayCopied: "网关地址已复制",
  stopBeforeSwitch: "正在生成，先停止再切换模型",
  imageModelDefault: "{{model}} 已设为默认画图模型",
  switchingTo: "正在切换到 {{model}}",
  engineStarting: "{{engine}} 正在启动 {{model}}",
  modelReady: "{{model}} 已就绪",
  needEngine: "先选择一个引擎",
  needModel: "先下载或选择一个模型",
  needVideoModel: "先在模型提供商中配置并选择一个视频模型",
  // lib data labels（思考等级）
  thinkOff: "关闭",
  thinkOffDetail: "关闭思考，直接作答",
  thinkLow: "低",
  thinkLowDetail: "轻度推理，快速响应",
  thinkMedium: "中",
  thinkMediumDetail: "均衡深度与速度",
  thinkHigh: "高",
  thinkHighDetail: "深度推理，适合难题",
  thinkXhigh: "极高",
  thinkXhighDetail: "极致思考，全力推演",
  familyOther: "本地权重",
};
