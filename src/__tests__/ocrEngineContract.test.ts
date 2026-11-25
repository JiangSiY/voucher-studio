/**
 * v0.23 OCR 引擎契约（批二起纯云端）：云端识别（DeepSeek 视觉 / 自建旧协议）。
 *
 * 源码级断言（不挂载组件）：设置页只提供 `auto / cloud` 两种策略、云端协议可选
 * `deepseek / custom`；旧的「本地模型未安装 / PP-OCRv5」文案与模型状态字段必须清干净；
 * 命令层只暴露 `ocr_health`。
 */
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8");

describe("OCR 引擎设置契约（纯云端）", () => {
  it("设置页只提供 auto / cloud 两档引擎策略", () => {
    const src = read("src/components/settings/OcrTab.vue");
    for (const value of ['value="auto"', 'value="cloud"']) {
      expect(src).toContain(value);
    }
    expect(src).toContain("云端识别");
    expect(src).not.toContain('value="local"');
  });

  it("云端协议可选 DeepSeek 视觉与自建旧协议", () => {
    const src = read("src/components/settings/OcrTab.vue");
    expect(src).toContain('value="deepseek"');
    expect(src).toContain('value="custom"');
    expect(src).toContain("deepseek-flash");
    // 上传提示：云端识别会把图片发出去，必须让用户知情
    expect(src).toContain("图片会上传");
  });

  it("不再出现 PP-OCRv5 / 本地模型安装相关文案与字段", () => {
    const tab = read("src/components/settings/OcrTab.vue");
    expect(tab).not.toContain("PP-OCRv5");
    expect(tab).not.toContain("本地模型未安装");
    expect(tab).not.toContain("modelsDir");
    expect(tab).not.toContain("Vis" + "ion");
    const client = read("src/api/client.ts");
    expect(client).not.toContain("modelsDir");
    expect(client).not.toContain("ch_PP-OCRv5");
  });

  it("前端 API 与命令名一一对应（ocr_health）", () => {
    const client = read("src/api/client.ts");
    expect(client).toContain('invoke<OcrHealth>("ocr_health")');
    expect(client).toContain("lastCloudError");
    expect(client).not.toContain("local_ocr_status");

    // 命令层的真源是服务端 dispatch（纯 Web 后前端只发 POST /api/cmd/{cmd}）
    const dispatch = read("crates/voucher-api/src/lib.rs");
    expect(dispatch).toContain('"ocr_health"');
    expect(dispatch).not.toContain('"local_ocr_status"');
  });

  it("能力位不再下发本地 OCR", () => {
    const rpc = read("crates/center-server/src/rpc.rs");
    expect(rpc).toContain("pub fn capabilities");
    expect(rpc).not.toContain('"localOcr"');

    const http = read("crates/center-server/src/http.rs");
    expect(http).toContain("/api/capabilities");
  });

  it("附件面板在「已识别」旁显示引擎来源标签", () => {
    const panel = read("src/components/voucher/AttachmentPanel.vue");
    expect(panel).toContain("a.ocrStatus === 'done' && a.ocrEngine");
    expect(panel).toContain("OCR_ENGINE_SHORT[a.ocrEngine]");
    expect(panel).toContain("ocrEngineLabel(a.ocrEngine)");
    const format = read("src/composables/format.ts");
    expect(format).toContain("OCR_ENGINE_LABELS");
    expect(format).toContain("OCR_ENGINE_SHORT");
    expect(format).toContain("export function ocrEngineLabel");
    expect(read("src/api/client.ts")).toContain("ocrEngine?: string | null;");
  });

  it("识别结果卡显示本次识别引擎与列表页提示", () => {
    const card = read("src/components/OcrResultCard.vue");
    const format = read("src/composables/format.ts");
    expect(format).toContain("云端 DeepSeek 视觉");
    expect(card).toContain("ocrEngineLabel(props.extracted?.engine)");
    expect(card).toContain("engineLabel");
    expect(card).toContain("extracted.statementList");
    expect(card).toContain("疑似流水/明细列表页");
    const client = read("src/api/client.ts");
    expect(client).toContain("statementList?: boolean");
    expect(client).toContain("engine?: string | null");
  });

  it("默认配置为云端优先（engine=auto + provider=deepseek）", () => {
    const defaults = read("src/config-defaults.ts");
    expect(defaults).toContain('engine: "auto"');
    expect(defaults).toContain('provider: "deepseek"');
  });
});
