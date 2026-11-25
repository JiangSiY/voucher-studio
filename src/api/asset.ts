/**
 * 资源地址（纯 Web）：图片/PDF 预览走服务端 `/api/asset`，下载走 `/api/download`。
 *
 * 所有图片都在服务端数据目录里，由 `/api/asset?path=` 校验路径后返回
 * （见 `crates/center-server/src/files.rs`）；前端只消费后端下发的绝对路径。
 */

/** 图片/PDF 预览地址；空值返回空串（调用方据此回退占位图） */
export function assetUrl(abs?: string | null): string {
  if (!abs) return "";
  return `/api/asset?path=${encodeURIComponent(abs)}`;
}

/** 下载地址（导出批次、备份包）：交给浏览器接管下载 */
export function downloadUrl(abs: string): string {
  return `/api/download?path=${encodeURIComponent(abs)}`;
}
