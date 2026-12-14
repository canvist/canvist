import CoreText
import Foundation

/// Measures text for the editor with CoreText, the engine UIKit draws text
/// with, so lines wrap where UIKit would wrap them and glyphs land where
/// they were measured.
///
/// ``CanvistView`` makes one per editor. Hosts that drive an ``Editor``
/// without the view (tests, React Native, Lynx) can give it one too.
public final class CoreTextMeasurer: PlatformMeasurer, @unchecked Sendable {
  let fonts = FontTable()

  public init() {}

  public func measure(request: MeasureRequest) -> MeasureResponse {
    for face in request.fonts {
      fonts.register(face)
    }

    let metrics = request.metrics.map { id in Self.metrics(of: fonts.font(id)) }

    var advances: [Float] = []
    advances.reserveCapacity(request.segments.reduce(0) { $0 + $1.text.unicodeScalars.count })

    for segment in request.segments {
      Self.advances(of: segment.text, in: fonts.font(segment.font), into: &advances)
    }

    return MeasureResponse(metrics: metrics, advances: advances)
  }

  /// The extent of `font` around the baseline.
  static func metrics(of font: CTFont?) -> VerticalMetrics {
    guard let font else { return VerticalMetrics(ascent: 0, descent: 0) }

    return VerticalMetrics(
      ascent: Float(CTFontGetAscent(font)), descent: Float(CTFontGetDescent(font)))
  }

  /// Append the advance of each Unicode scalar of `text`: the distance
  /// between the carets CoreText places before and after it. Inside a
  /// ligature CoreText splits the ligature's width between its
  /// characters, so the advances always add up to the line's width.
  static func advances(of text: String, in font: CTFont?, into out: inout [Float]) {
    guard let font else {
      out.append(contentsOf: repeatElement(0, count: text.unicodeScalars.count))

      return
    }

    let line = CTLineCreateWithAttributedString(
      NSAttributedString(
        string: text, attributes: [kCTFontAttributeName as NSAttributedString.Key: font])
    )

    if Self.appendMonotonicAdvances(of: text, line: line, into: &out) {
      return
    }

    var index = 0
    var previous = CTLineGetOffsetForStringIndex(line, 0, nil)

    for scalar in text.unicodeScalars {
      index += scalar.utf16.count
      let offset = CTLineGetOffsetForStringIndex(line, index, nil)
      // A right-to-left segment's carets move leftwards.
      out.append(Float(abs(offset - previous)))
      previous = offset
    }
  }

  /// Fast O(N) path for a single monotonic LTR run whose glyphs map 1:1 to
  /// UTF-16 code units (no ligatures, combining marks, or surrogate pairs).
  private static func appendMonotonicAdvances(
    of text: String, line: CTLine, into out: inout [Float]
  ) -> Bool {
    let utf16Count = text.utf16.count

    if utf16Count == 0 {
      return true
    }

    let runs = CTLineGetGlyphRuns(line) as NSArray

    guard runs.count == 1, let run = runs.firstObject as! CTRun? else {
      return false
    }

    let status = CTRunGetStatus(run)
    guard !status.contains(.rightToLeft), !status.contains(.nonMonotonic) else {
      return false
    }

    let glyphCount = CTRunGetGlyphCount(run)
    guard glyphCount == utf16Count else {
      return false
    }

    var indices = [CFIndex](repeating: 0, count: glyphCount)
    CTRunGetStringIndices(run, CFRange(location: 0, length: glyphCount), &indices)

    for index in 0..<glyphCount where indices[index] != index {
      return false
    }

    // Surrogate pairs occupy two UTF-16 code units for one Unicode scalar.
    if text.unicodeScalars.count != utf16Count {
      return false
    }

    var advances = [CGSize](repeating: .zero, count: glyphCount)
    CTRunGetAdvances(run, CFRange(location: 0, length: glyphCount), &advances)

    for advance in advances {
      out.append(Float(advance.width))
    }

    return true
  }

  /// The font with `id`, for painting.
  func font(_ id: UInt32) -> CTFont? {
    fonts.font(id)
  }
}
