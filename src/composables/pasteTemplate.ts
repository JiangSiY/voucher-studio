/**
 * 台账粘贴模板的「复制」流程（T1 单据 / T2 流水共用）。
 *
 * 取数口径（用户 2026-11-27 拍板）：**勾选行才导**。数据页把勾选的凭证映射成
 * `document.id` 传 `ids`；核算页按当前选中的往来对象传 `filter.partyCode`。
 * 不传 `ids` 也不传 `filter` 就是全量——界面不允许走到这条路径（按钮在无选择时禁用）。
 *
 * 服务端 `paste_render` 一次给齐：列名、行、问题清单。**有问题就整批不导出**
 * （返回里干脆没有 `tsv`），所以这里不做「跳过坏行」的兜底——半截模板粘进台账更糟。
 *
 * 剪贴板：`navigator.clipboard` 只在安全上下文（https / localhost）可用。不可用时
 * 不退化成「静默失败」，而是把 TSV 放进只读文本框让人全选复制——用户至少拿得到数据。
 */
import { ref } from "vue";
import { api, type PasteProblem, type PasteRenderInput } from "../api/client";

export type PasteTableKey = "documents" | "payments";

/** 问题多时界面只列前几条，其余用「共 N 处」交代清楚 */
export const PASTE_MAX_PROBLEMS_SHOWN = 5;

/** 一条问题的可读文案：第 X 行「列名」：原因（行号 1 基，与服务端一致） */
export function problemText(p: PasteProblem): string {
  return `第 ${p.row} 行「${p.column}」：${p.message}`;
}

export function usePasteTemplate(table: PasteTableKey) {
  const busy = ref(false);
  /** 本次模板的可复制行数（来自 `rowCount`，不是 `rows.length` 的猜测） */
  const rows = ref(0);
  const problems = ref<PasteProblem[]>([]);
  const error = ref("");
  const notice = ref("");
  /** 剪贴板不可用时的兜底文本（只在退化路径出现） */
  const fallbackTsv = ref("");
  const fallbackBox = ref<HTMLTextAreaElement | null>(null);

  function clear(): void {
    rows.value = 0;
    problems.value = [];
    error.value = "";
    notice.value = "";
    fallbackTsv.value = "";
  }

  /** 退化路径：文本框可全选（点击时自动全选，省掉手拖） */
  function selectFallback(): void {
    const box = fallbackBox.value;
    if (!box) return;
    box.focus();
    box.select();
  }

  /**
   * 复制模板。`scope` 决定取哪些行：`ids`（勾选的单据）/ `filter`（当前往来对象）。
   * 两个都不给时**不发请求**——那是「全量导出」，本单已明确禁止。
   */
  async function copy(scope: Pick<PasteRenderInput, "ids" | "filter"> = {}): Promise<void> {
    clear();
    if (!scope.ids?.length && !scope.filter) {
      error.value = "先勾选要导出的行（没有选择就不导出全量）";
      return;
    }
    busy.value = true;
    try {
      const res = await api.pasteRender({ table, ...scope });
      const found = res.problems ?? [];
      rows.value = res.rowCount ?? res.rows.length;
      if (found.length) {
        // 整批不导出：只回问题，没有 tsv（契约如此，不做半截导出）
        problems.value = found;
        error.value = `模板有 ${found.length} 处问题，整批未导出；改完再复制`;
        return;
      }
      const tsv = res.tsv ?? "";
      if (!tsv) {
        error.value = "这一批没有可粘贴的行";
        return;
      }
      try {
        if (!navigator.clipboard) throw new Error("clipboard unavailable");
        await navigator.clipboard.writeText(tsv);
        notice.value = `已复制 ${rows.value} 行，去台账粘贴`;
      } catch {
        // 非安全上下文 / 用户拒绝授权：给可全选文本框，别让数据丢在半路
        fallbackTsv.value = tsv;
        notice.value = `当前环境不能直接写剪贴板：下面 ${rows.value} 行已生成，点「全选」后自行复制`;
      }
    } catch (e) {
      // 后端原文（超 2000 行 / 越界 id / 非法入参）原样上屏，前端不改写不截断
      error.value =
        e && typeof e === "object" && "message" in e
          ? String((e as { message: unknown }).message)
          : String(e);
    } finally {
      busy.value = false;
    }
  }

  return {
    busy,
    rows,
    problems,
    error,
    notice,
    fallbackTsv,
    fallbackBox,
    copy,
    selectFallback,
    clear,
  };
}
