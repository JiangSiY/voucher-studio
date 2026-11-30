// @vitest-environment node
/** 安装器硬化守卫（H4/M12/M13/M14）。 */
import { describe, expect, it } from "vitest";
import { repoFile } from "./helpers/designGuard";

const sh = repoFile("deploy/install-macos.sh");

describe("install-macos.sh 硬化", () => {
  it("构建锁 lockfile，前端过期会重建，dry-run 不落位", () => {
    expect(sh).toContain("cargo build --release -p center-server --locked");
    expect(sh).toContain("--no-web-build");
    expect(sh).toContain("--dry-run");
    expect(sh).toContain("dry-run：不落位");
  });

  it("备份旧二进制/plist/web，健康失败回滚", () => {
    expect(sh).toContain("center-server.prev");
    expect(sh).toContain("PREV_PLIST");
    expect(sh).toContain("web.prev");
    expect(sh).toContain("rollback()");
    expect(sh).toContain("seq 1 10");
  });

  it("重装保留 P2 开关", () => {
    expect(sh).toContain("plutil -extract EnvironmentVariables.CENTER_P2_ENABLE raw");
    expect(sh).toContain("显式 env > 旧 plist > 0");
  });
});
