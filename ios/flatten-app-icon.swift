import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data(("App icon: " + message + "\n").utf8))
    exit(1)
}

guard CommandLine.arguments.count == 3 else {
    fail("Expected input and output PNG paths.")
}

let input = URL(fileURLWithPath: CommandLine.arguments[1])
let output = URL(fileURLWithPath: CommandLine.arguments[2])
guard let source = CGImageSourceCreateWithURL(input as CFURL, nil),
      let icon = CGImageSourceCreateImageAtIndex(source, 0, nil),
      icon.width == 1024, icon.height == 1024,
      let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
      let canvas = CGContext(
          data: nil, width: icon.width, height: icon.height, bitsPerComponent: 8,
          bytesPerRow: 0, space: colorSpace, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
      ) else {
    fail("Could not decode the source or create an RGB canvas.")
}

let bounds = CGRect(x: 0, y: 0, width: icon.width, height: icon.height)
canvas.setFillColor(red: 13.0 / 255, green: 20.0 / 255, blue: 42.0 / 255, alpha: 1)
canvas.fill(bounds)
canvas.interpolationQuality = .high
// The ribbon is centered at (504, 525) in the desktop PNG. Preserve its
// proportions and stretch only the surrounding gradient to the iOS edges.
// Source coordinates run down from the top, while the canvas runs up.
let sourceEdges = [-312, -272, 272, 312]
let outputEdges = [0, 172, 852, 1024]
for row in 0..<3 {
    for col in 0..<3 {
        let rect = CGRect(
            x: 504 + sourceEdges[col], y: 525 + sourceEdges[row],
            width: sourceEdges[col + 1] - sourceEdges[col],
            height: sourceEdges[row + 1] - sourceEdges[row]
        )
        guard let tile = icon.cropping(to: rect) else { fail("Invalid artwork bounds.") }
        canvas.draw(tile, in: CGRect(
            x: outputEdges[col], y: 1024 - outputEdges[row + 1],
            width: outputEdges[col + 1] - outputEdges[col],
            height: outputEdges[row + 1] - outputEdges[row]
        ))
    }
}

guard let flattened = canvas.makeImage(),
      let destination = CGImageDestinationCreateWithURL(
          output as CFURL, UTType.png.identifier as CFString, 1, nil
      ) else {
    fail("Could not create the output PNG.")
}
CGImageDestinationAddImage(destination, flattened, nil)
guard CGImageDestinationFinalize(destination) else {
    fail("Could not save the output PNG.")
}
