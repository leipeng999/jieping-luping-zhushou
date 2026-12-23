// 统一操作反馈（UI 优化第 8 项）：主窗 toast / 小窗 say / 框选层 flashMsg /
// 贴图窗 say 共用同一套分类与时长，渲染共用 styles.css 的 .feedback-* 类。
// 调用处只传文案即可自动分：成功绿勾、失败红字停留更久、信息中性；
// 明确知道结果时可传 kind 覆盖自动分类。
export type FeedbackKind = "ok" | "err" | "info";

const ERR_RE = /失败|错误|无法|没能|未能|未识别到|未转写|不存在|被占用|超时|无效|损坏|拒绝|打不开|读不到|写不进/;
const OK_RE = /成功|已|完成|复制|保存|导出|入库|生成|生效|恢复|导入|合并|清空|删除|定位|打开|贴图|置顶|送入|载入|切换|更新|添加/;

const GUIDE_RE = /^(请先|先|至少|还没有|没有|未配置|提醒|选区太小|裁剪区域太小|文字为空)/;

export function feedbackKind(msg: string): FeedbackKind {
  if (ERR_RE.test(msg)) return "err";
  if (GUIDE_RE.test(msg)) return "info";
  if (OK_RE.test(msg)) return "ok";
  return "info";
}

export function feedbackIcon(kind: FeedbackKind): string {
  return kind === "ok" ? "✓" : kind === "err" ? "!" : "i";
}

// 失败停留更久给人看清原因；长文案按长度多留一会儿，上限封顶不赖着不走。
export function feedbackDuration(msg: string, kind: FeedbackKind): number {
  const base = kind === "err" ? 6000 : kind === "info" ? 3600 : 2600;
  const extra = Math.min(3000, Math.max(0, msg.length - 30) * 40);
  return base + extra;
}
