import Foundation
import PDFKit
let path = CommandLine.arguments[1]
guard let doc = PDFDocument(url: URL(fileURLWithPath: path)) else { print("open fail"); exit(1) }
print("pages=\(doc.pageCount)")
for i in 0..<doc.pageCount {
  let t = doc.page(at: i)?.string ?? ""
  let foot = t.split(separator: "\n").last.map(String.init) ?? ""
  print("p\(i+1): \(foot.prefix(40))")
}
