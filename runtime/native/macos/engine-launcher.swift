import Foundation

// MundusEngine.app lives at Contents/Helpers/MundusEngine.app inside Mundus.app,
// so five parent hops from Contents/MacOS/engine-launcher land on Mundus.app/Contents.
let selfPath = Bundle.main.executablePath ?? CommandLine.arguments[0]
let contentsURL = URL(fileURLWithPath: selfPath)
    .resolvingSymlinksInPath()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
let targetPath = contentsURL.appendingPathComponent("MacOS/mundus-engine").path

let argv = [targetPath] + CommandLine.arguments.dropFirst()
var cArgs: [UnsafeMutablePointer<CChar>?] = argv.map { strdup($0) }
cArgs.append(nil)

execv(targetPath, &cArgs)

let err = String(cString: strerror(errno))
FileHandle.standardError.write(
    Data("engine-launcher: execv(\(targetPath)) failed: \(err)\n".utf8)
)
exit(1)
