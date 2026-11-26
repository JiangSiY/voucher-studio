// @vitest-environment node
/**
 * 业务类型白名单缓存（挂账 #103）：真源只在后端，前端不手抄。
 * 这里守三件事：成功取回后第二次不再发请求、并发只发一次、失败时标记 failed 且不留任何兜底表。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ bizTypeList: vi.fn() }));

vi.mock("../../api/client", () => ({
  api: { bizTypeList: mocks.bizTypeList },
}));

import { resetBizTypes, useBizTypes } from "../bizTypes";

const RES = {
  bizTypes: ["工程款", "并网款", "材料", "施工", "业务", "运输", "上料", "电费"],
  stockSubTypes: ["领用出库", "采购入库", "退货入库", "盘亏", "盘盈"],
};

beforeEach(() => {
  vi.clearAllMocks();
  resetBizTypes();
});

describe("useBizTypes", () => {
  it("成功取回后写入缓存，第二次 ensure 不再发请求", async () => {
    mocks.bizTypeList.mockResolvedValue(RES);
    const { bizTypes, stockSubTypes, loaded, failed, ensureLoaded } = useBizTypes();

    await ensureLoaded();
    expect(bizTypes.value).toEqual(RES.bizTypes);
    expect(stockSubTypes.value).toEqual(RES.stockSubTypes);
    expect(loaded.value).toBe(true);
    expect(failed.value).toBe(false);

    await ensureLoaded();
    expect(mocks.bizTypeList).toHaveBeenCalledTimes(1);
  });

  it("并发调用共用同一个请求（不会打两次）", async () => {
    let resolve!: (v: unknown) => void;
    mocks.bizTypeList.mockReturnValue(new Promise((r) => (resolve = r)));
    const { ensureLoaded } = useBizTypes();

    const a = ensureLoaded();
    const b = ensureLoaded();
    resolve(RES);
    await Promise.all([a, b]);
    expect(mocks.bizTypeList).toHaveBeenCalledTimes(1);
  });

  it("失败时只置 failed，列表保持空——不兜底一份手抄表", async () => {
    mocks.bizTypeList.mockRejectedValue({ code: "unknown_command", message: "未知命令" });
    const { bizTypes, loaded, failed, ensureLoaded } = useBizTypes();

    await ensureLoaded();
    expect(failed.value).toBe(true);
    expect(loaded.value).toBe(false);
    expect(bizTypes.value).toEqual([]);
  });

  it("force 重取：失败后可再试并恢复", async () => {
    mocks.bizTypeList.mockRejectedValueOnce({ message: "网络断了" });
    const { bizTypes, failed, ensureLoaded } = useBizTypes();
    await ensureLoaded();
    expect(failed.value).toBe(true);

    mocks.bizTypeList.mockResolvedValueOnce(RES);
    await ensureLoaded(true);
    expect(failed.value).toBe(false);
    expect(bizTypes.value).toEqual(RES.bizTypes);
  });
});
