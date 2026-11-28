// 用 macOS PDFKit 读页数、逐页文本（找页脚「第 N / 共 M 页」）、并把指定页渲成 PNG。
// 用法：
//   swift pdfscan.swift <pdf>                        → 页数 + 每页页脚
//   swift pdfscan.swift <pdf> render <page> <png> [scale]
import Foundation
import PDFKit
import AppKit

let args = CommandLine.arguments
guard args.count >= 2, let doc = PDFDocument(url: URL(fileURLWithPath: args[1])) else {
    FileHandle.standardError.write("无法打开 PDF\n".data(using: .utf8)!)
    exit(2)
}
print("pages=\(doc.pageCount)")

if args.count >= 5 && args[2] == "render" {
    let pageNo = Int(args[3]) ?? 1
    let out = args[4]
    let scale = args.count >= 6 ? (Double(args[5]) ?? 2.0) : 2.0
    guard let page = doc.page(at: pageNo - 1) else { exit(3) }
    let box = page.bounds(for: .mediaBox)
    // 用 PDFKit 自己的缩略图渲染，方向/坐标由系统处理（手写 CGContext 会画歪）
    let size = NSSize(width: box.width * scale, height: box.height * scale)
    let img = page.thumbnail(of: size, for: .mediaBox)
    guard let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
          let png = rep.representation(using: .png, properties: [:]) else { exit(6) }
    try png.write(to: URL(fileURLWithPath: out))
    print("rendered page \(pageNo) -> \(out) (\(Int(size.width))x\(Int(size.height)))")
    exit(0)
}

let footerRe = try! NSRegularExpression(pattern: "第\\s*(\\d+)\\s*/\\s*共\\s*(\\d+)\\s*页")
for i in 0..<doc.pageCount {
    guard let page = doc.page(at: i), let text = page.string else {
        print("page \(i + 1): <no text>")
        continue
    }
    let ns = text as NSString
    let matches = footerRe.matches(in: text, range: NSRange(location: 0, length: ns.length))
    let footers = matches.map { m -> String in
        let n = ns.substring(with: m.range(at: 1))
        let t = ns.substring(with: m.range(at: 2))
        return "第 \(n) / 共 \(t) 页"
    }
    // 抓页脚前还有一行「YYYY-MM 第 N / 共 M 页」；连同前面的月份一起取
    let firstLine = text.split(separator: "\n").last.map(String.init) ?? ""
    print("page \(i + 1): footers=\(footers.joined(separator: " | ")) lastLine=\(firstLine.prefix(60))")
}
