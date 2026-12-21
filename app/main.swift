// swper: a small Mac shell around a local model.
// - Shows web/index.html in a window at once.
// - On first launch, copies the model out of the disk image (ModelInstaller).
// - Starts the bundled llama-server on 127.0.0.1 with a random key.
// - Gives the page a handful of tools (pick a folder, read/write files inside
//   it, search, run a command there), through a WebKit message bridge, not a
//   network port, so no web page or other program can call them.
import Cocoa
import CryptoKit
import EventKit
import Network
import PDFKit
import QuickLookThumbnailing
import Security
import UniformTypeIdentifiers
import UserNotifications
import WebKit

// MARK: - Hardware check (see INSTALL-DESIGN.md)

struct HardwareProfile {
    let memoryGB: Int
    let appleSilicon: Bool
    let contextSize: Int     // tokens; 0 when this Mac can't run swper
    let tier: String         // which model fits: "big" (35B-A3B), "full" (9B), "small" (4B) or "tiny" (2B)
    let problem: String?     // one plain sentence for the person, or nil

    /// The model and context for a Mac with this much memory. There is no floor: every Apple
    /// Silicon Mac gets the biggest model it can hold (INSTALL-DESIGN.md). Measured on the 4B
    /// (2026-12-20): about 4.3 GB in use with 16K of context. The 35B-A3B's context costs about
    /// 0.7 GB per 32K (10 of its 40 layers keep a cache), on top of its 37.8 GB file.
    static func fit(memoryGB gb: Int) -> (tier: String, context: Int) {
        switch gb {
        case 96...: return ("big", 262144)    // 35B-A3B Q8_0, est. ~45 GB (not yet measured on a 96 GB Mac)
        case 64...: return ("big", 131072)    // 35B-A3B Q8_0, est. ~42 GB (not yet measured on a 64 GB Mac)
        case 48...: return ("full", 262144)   // 9B, ~13 GB
        case 24...: return ("full", 131072)   // 9B, ~11.5 GB
        case 16...: return ("full", 32768)    // 9B, ~8.5 GB
        case 12...: return ("small", 16384)   // 4B, ~4.3 GB
        case 8...:  return ("small", 8192)    // 4B, est. ~3.9 GB (not yet measured on an 8 GB Mac)
        default:    return ("tiny", 8192)     // 2B, est. ~2 GB (not yet measured)
        }
    }

    static func detect() -> HardwareProfile {
        let env = ProcessInfo.processInfo.environment
        var bytes: UInt64 = 0
        var len = MemoryLayout<UInt64>.size
        sysctlbyname("hw.memsize", &bytes, &len, nil, 0)
        var gb = Int((Double(bytes) / 1_073_741_824).rounded())
        if let fake = env["SWPER_TEST_MEMORY_GB"].flatMap(Int.init) { gb = fake }   // for testing the table
        var arm: Int32 = 0
        var alen = MemoryLayout<Int32>.size
        var isArm = sysctlbyname("hw.optional.arm64", &arm, &alen, nil, 0) == 0 && arm == 1
        if env["SWPER_TEST_INTEL"] != nil { isArm = false }

        if !isArm {
            // llama.cpp publishes no Intel Mac build yet, so there is no engine to run here.
            return HardwareProfile(memoryGB: gb, appleSilicon: false, contextSize: 0, tier: "",
                problem: "swper doesn't work on this Mac yet: it needs a Mac with an Apple chip (most Macs from 2021 on). We're working on it.")
        }
        var (tier, ctx) = fit(memoryGB: gb)
        if let o = env["SWPER_CTX"].flatMap(Int.init), o >= 2048 { ctx = o }
        return HardwareProfile(memoryGB: gb, appleSilicon: true, contextSize: ctx, tier: tier, problem: nil)
    }
}

// MARK: - Model server

final class ModelServer {
    private(set) var port: Int
    private(set) var apiKey: String
    let hardware = HardwareProfile.detect()
    private(set) var contextSize = 0
    private var process: Process?
    var logURL: URL

    init() {
        port = ModelServer.freePort()
        apiKey = ModelServer.newKey()
        let logs = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Logs/swper", isDirectory: true)
        try? FileManager.default.createDirectory(at: logs, withIntermediateDirectories: true)
        logURL = logs.appendingPathComponent("model-server.log")
    }

    static func newKey() -> String {
        var bytes = [UInt8](repeating: 0, count: 24)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    static func freePort() -> Int {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        defer { close(fd) }
        var addr = sockaddr_in()
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr.s_addr = inet_addr("127.0.0.1")
        addr.sin_port = 0
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, len) }
        }
        _ = withUnsafeMutablePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &len) }
        }
        return Int(UInt16(bigEndian: addr.sin_port))
    }

    private(set) var modelPath: String?

    private var keyFile: URL { FileManager.default.temporaryDirectory.appendingPathComponent("swper-\(getpid())-\(port).key") }

    /// Starts llama-server on a fresh port with a fresh key. ctx 0 means the hardware's pick.
    /// keepAddress (a restart after a failure) keeps the port and key the page already uses.
    func start(model: String, ctx: Int = 0, keepAddress: Bool = false) throws {
        if let problem = hardware.problem { throw ToolError(problem) }
        modelPath = model
        if !keepAddress { port = ModelServer.freePort(); apiKey = ModelServer.newKey() }
        contextSize = ctx > 0 ? min(ctx, hardware.contextSize) : hardware.contextSize
        let exe = ProcessInfo.processInfo.environment["SWPER_LLAMA_SERVER"]
            ?? Bundle.main.resourceURL!.appendingPathComponent("llama/llama-server").path
        let keyFile = self.keyFile
        try apiKey.write(to: keyFile, atomically: true, encoding: .utf8)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: keyFile.path)
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = [
            "-m", model,
            "--host", "127.0.0.1", "--port", String(port),
            "--api-key-file", keyFile.path,
            "--no-webui", "--offline", "--jinja",
            "-c", String(contextSize), "-np", "1",
            "-ngl", "99", "-fa", "on",
            // Small models can think in circles on simple questions; cap it.
            "--reasoning-budget", "2048",
            "--reasoning-budget-message", "Okay, I have thought enough. Time to answer clearly.",
            // Give the memory back to the Mac when nobody is using swper.
            "--sleep-idle-seconds", "300",
        ]
        if !FileManager.default.fileExists(atPath: logURL.path) { FileManager.default.createFile(atPath: logURL.path, contents: nil) }
        let log = try FileHandle(forWritingTo: logURL)
        log.seekToEndOfFile()
        log.write("\n== \(Date()) starting \(URL(fileURLWithPath: model).lastPathComponent), context \(contextSize)\n".data(using: .utf8)!)
        p.standardOutput = log
        p.standardError = log
        ModelServer.stopOrphans()
        try p.run()
        process = p
        try? FileManager.default.createDirectory(at: ModelServer.serversDir, withIntermediateDirectories: true)
        try? "\(getpid())".write(to: ModelServer.serversDir.appendingPathComponent("\(p.processIdentifier)"), atomically: true, encoding: .utf8)
    }

    /// One file per model server we start, named by its pid. If swper is killed or crashes, nothing
    /// stops its server, which keeps ~8 GB. The next start stops any recorded server whose swper is
    /// gone (its parent is now launchd). Servers of other swper copies that are still running stay.
    static let serversDir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("swper/servers", isDirectory: true)
    static func stopOrphans() {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: serversDir.path)) ?? []
        for name in names {
            let file = serversDir.appendingPathComponent(name)
            guard let pid = Int32(name) else { try? FileManager.default.removeItem(at: file); continue }
            let r = Tools().runProcess("/bin/ps", ["-o", "ppid=,comm=", "-p", String(pid)], cwd: URL(fileURLWithPath: "/"), timeout: 5)
            let parts = r.output.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: " ", maxSplits: 1)
            if parts.count == 2, parts[0] == "1", parts[1].hasSuffix("llama-server") {
                kill(pid, SIGTERM)
                let until = Date().addingTimeInterval(5)
                while kill(pid, 0) == 0 && Date() < until { Thread.sleep(forTimeInterval: 0.1) }
                if kill(pid, 0) == 0 { kill(pid, SIGKILL) }
                NSLog("swper: stopped a model server (pid \(pid)) left running by a swper that quit unexpectedly")
            } else if parts.count == 2 && parts[1].hasSuffix("llama-server") {
                continue   // another swper copy's server, still in use
            }
            try? FileManager.default.removeItem(at: file)
        }
    }

    func stop() {
        if let p = process { try? FileManager.default.removeItem(at: ModelServer.serversDir.appendingPathComponent("\(p.processIdentifier)")) }
        try? FileManager.default.removeItem(at: keyFile)
        guard let p = process, p.isRunning else { return }
        p.terminate()
        DispatchQueue.global().asyncAfter(deadline: .now() + 3) { if p.isRunning { kill(p.processIdentifier, SIGKILL) } }
    }

    /// Stops the server and waits (up to 5 s) until its memory is given back.
    func stopAndWait() {
        stop()
        let until = Date().addingTimeInterval(5)
        while isRunning && Date() < until { Thread.sleep(forTimeInterval: 0.05) }
    }

    var isRunning: Bool { process?.isRunning ?? false }

    /// After a GPU failure llama-server keeps answering /health but every request fails,
    /// so the page asks for a fresh start of the same model on the same port, with the same key.
    func restart() throws {
        guard let model = modelPath else { throw ToolError("No model is loaded.") }
        if let p = process, p.isRunning {
            p.terminate()
            let deadline = Date().addingTimeInterval(5)
            while p.isRunning && Date() < deadline { usleep(100_000) }
            if p.isRunning { kill(p.processIdentifier, SIGKILL); p.waitUntilExit() }
        }
        try start(model: model, ctx: contextSize, keepAddress: true)
    }

    /// Blocks until /health answers 200 (the model is loaded), the process dies, or the timeout.
    func waitHealthy(timeout: Double = 180) -> Bool {
        let until = Date().addingTimeInterval(timeout)
        while Date() < until && isRunning {
            var req = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/health")!)
            req.timeoutInterval = 2
            let sem = DispatchSemaphore(value: 0)
            var ok = false
            URLSession.shared.dataTask(with: req) { _, resp, _ in ok = (resp as? HTTPURLResponse)?.statusCode == 200; sem.signal() }.resume()
            _ = sem.wait(timeout: .now() + 3)
            if ok { return true }
            Thread.sleep(forTimeInterval: 0.2)
        }
        return false
    }
}

// MARK: - Model install
// The model (8 GB) is not inside swper.app. macOS checks the code signature and runs an
// XProtect scan over the whole app bundle before its first launch, and with the model inside
// that took 35-40 seconds of nothing on screen. So the disk image carries the model in a
// hidden ".model" folder next to the app, and the first launch copies it to
// ~/Library/Application Support/swper/models, checking its SHA-256 while it copies.
//
// Fast start: the disk image also carries a small model (Qwen3.5-4B, 2.7 GB). On the first
// launch swper copies that one first and answers with it within seconds, while the full model
// copies in the background ("upgrade"). The page asks to switch between turns (switchModel).
// Once the full model is in place the small one is deleted; later launches use the full model.
//
// Big Macs (64 GB or more, HardwareProfile.fit) keep a bigger model, always downloaded. There the
// 4B answers first, then the 9B (copied from the disk image or downloaded), then the big model,
// each switching between turns; nobody waits for the big download.

/// Streams a URL to a file while hashing it, resuming a partial file when the server allows.
/// Used for the model (first launch, when the disk image doesn't carry it) and for updates.
final class HashingDownload: NSObject, URLSessionDataDelegate {
    private let out: FileHandle
    private(set) var hasher = SHA256()
    private(set) var done: Int64
    private(set) var status = 0
    private(set) var failure: Error?
    private let onProgress: (Int64) -> Void
    private let finished = DispatchSemaphore(value: 0)

    /// Downloads url into file (appending to what is there when the server honors Range).
    /// Returns the SHA-256 (hex) and byte count of the whole file.
    static func run(_ url: URL, to file: URL, progress: @escaping (Int64) -> Void) throws -> (sha256: String, bytes: Int64) {
        let fm = FileManager.default
        if !fm.fileExists(atPath: file.path) { fm.createFile(atPath: file.path, contents: nil) }
        let d = try HashingDownload(file, progress)
        defer { try? d.out.close() }
        var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 60)
        if d.done > 0 { req.setValue("bytes=\(d.done)-", forHTTPHeaderField: "Range") }
        let session = URLSession(configuration: .ephemeral, delegate: d, delegateQueue: nil)
        session.dataTask(with: req).resume()
        d.finished.wait()
        session.finishTasksAndInvalidate()
        if let e = d.failure { throw e }
        guard d.status == 200 || d.status == 206 else { throw ToolError("The download server answered \(d.status).") }
        return (d.hasher.finalize().map { String(format: "%02x", $0) }.joined(), d.done)
    }

    private init(_ file: URL, _ progress: @escaping (Int64) -> Void) throws {
        let fh = try FileHandle(forUpdating: file)
        out = fh
        onProgress = progress
        // Re-hash what an earlier, interrupted download left, then carry on after it.
        var h = SHA256(), n: Int64 = 0
        while let chunk = try autoreleasepool(invoking: { try fh.read(upToCount: 8 << 20) }), !chunk.isEmpty { h.update(data: chunk); n += Int64(chunk.count) }
        hasher = h; done = n
        super.init()
    }

    func urlSession(_ s: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        status = (response as? HTTPURLResponse)?.statusCode ?? (response.url?.isFileURL == true ? 200 : 0)   // file: only in tests
        if status == 200 && done > 0 {   // the server sent the whole file again: start over
            do { try out.truncate(atOffset: 0); try out.seek(toOffset: 0) } catch { failure = error; completionHandler(.cancel); return }
            hasher = SHA256(); done = 0
        }
        completionHandler(status == 200 || status == 206 ? .allow : .cancel)
    }
    func urlSession(_ s: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        do { try out.write(contentsOf: data) } catch { failure = error; dataTask.cancel(); return }
        hasher.update(data: data); done += Int64(data.count); onProgress(done)
    }
    func urlSession(_ s: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let e = error, failure == nil, status == 200 || status == 206 || status == 0 { failure = e }
        finished.signal()
    }
}

final class ModelInstaller {
    struct Expected { let file: String; let bytes: Int64; let sha256: String; var url: URL? = nil }

    // What the page shows while it waits; read with snapshot().
    private let lock = NSLock()
    private var phase = "checking"     // checking, waiting, copying, ready, failed
    private var message = ""
    private var progress = 0.0
    // The background copy of the full model while the small one answers.
    private var upPhase = ""           // "", waiting, copying, ready, failed
    private var upMessage = ""
    private var upProgress = 0.0
    private var fullPath: String?      // the next model up, ready for the page's switchModel
    private(set) var quickDownload = false   // the small model is being fetched before the first answer

    /// A pinned model from Info.plist: file, size, SHA-256, and where to download it when no disk
    /// image carries it (only https). SwperModel is the 9B, SwperQuickModel the 4B, SwperTinyModel
    /// the 2B, SwperBigModel the one big Macs keep (scripts/build_app.sh writes them all).
    static func expected(_ prefix: String) -> Expected? {
        let info = Bundle.main.infoDictionary ?? [:]
        guard let f = info[prefix + "File"] as? String, let h = info[prefix + "SHA256"] as? String,
              let b = (info[prefix + "Bytes"] as? String).flatMap(Int64.init) else { return nil }
        let s = (prefix == "SwperModel" ? ProcessInfo.processInfo.environment["SWPER_MODEL_URL"] : nil) ?? info[prefix + "URL"] as? String ?? ""
        let url = URL(string: s).flatMap { $0.scheme == "https" ? $0 : nil }
        return Expected(file: f, bytes: b, sha256: h.lowercased(), url: url)
    }
    /// The model this Mac keeps (HardwareProfile.fit): the big one on big Macs, the 9B on 16 GB or
    /// more, the 4B on 8-15 GB, the 2B below that. The quick model answers first only when a bigger
    /// one is on its way; step is the 9B, which answers next on a Mac that keeps a big model.
    let expected: Expected?
    let quick: Expected?
    let step: Expected?
    init(tier: String = HardwareProfile.detect().tier) {
        let full = ModelInstaller.expected("SwperModel"), small = ModelInstaller.expected("SwperQuickModel")
        switch tier {
        case "small": expected = small ?? full; quick = nil; step = nil
        case "tiny": expected = ModelInstaller.expected("SwperTinyModel") ?? small ?? full; quick = nil; step = nil
        case "big":
            let big = ModelInstaller.expected("SwperBigModel")
            expected = big ?? full; quick = small; step = big == nil ? nil : full
        default: expected = full; quick = small; step = nil
        }
    }

    // SWPER_MODELS_DIR is for testing a true first launch without touching the real folder.
    static let modelsDir = ProcessInfo.processInfo.environment["SWPER_MODELS_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
        ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("swper/models", isDirectory: true)

    func set(_ p: String, _ m: String = "", progress pr: Double = 0, background: Bool = false) {
        lock.lock()
        if background { upPhase = p; upMessage = m; upProgress = pr } else { phase = p; message = m; progress = pr }
        lock.unlock()
    }
    func snapshot() -> [String: Any] {
        lock.lock(); defer { lock.unlock() }
        // A message may carry technical detail after "|": the page shows it only under Details.
        let split = { (m: String) -> (String, String) in
            guard let i = m.firstIndex(of: "|") else { return (m, "") }
            return (String(m[..<i]), String(m[m.index(after: i)...]))
        }
        let (msg, detail) = split(message), (upMsg, _) = split(upMessage)
        return ["phase": phase, "message": msg, "detail": detail, "progress": progress, "quickFirst": quickDownload,
                "upgrade": ["phase": upPhase, "message": upMsg, "progress": upProgress]]
    }
    /// A better model is in place: the page switches to it between turns (switchModel).
    func offer(_ p: String) { lock.lock(); fullPath = p; upPhase = "ready"; upMessage = ""; upProgress = 1; lock.unlock() }
    /// The model to switch to now, once. A later one may be on its way behind it.
    func takeOffer() -> String? {
        lock.lock(); defer { lock.unlock() }
        let p = fullPath; fullPath = nil
        if p != nil, upPhase == "ready" { upPhase = "" }
        return p
    }
    func isFinal(_ path: String) -> Bool { expected.map { URL(fileURLWithPath: path).lastPathComponent == $0.file } ?? true }

    /// What answers on a launch before the model this Mac keeps is in place: the 9B if it's here
    /// already (a big download was cut short), else the small model, else (no small one to be had)
    /// the 9B, copied or downloaded first. Then the models to get behind it, best last.
    func standIn() -> (path: String, next: [Expected])? {
        guard let e = expected else { return nil }
        if let s = step, let p = installed(s) { return (p, [e]) }
        if let p = prepareQuick() { return (p, [step, e].compactMap { $0 }) }
        if let s = step, let p = prepare(s, background: false) { return (p, [e]) }
        return nil
    }

    /// A model that can be used now, without copying, or nil.
    func readyModel() -> String? {
        let fm = FileManager.default
        if let p = ProcessInfo.processInfo.environment["SWPER_MODEL"] { return p }   // for tinkerers
        // Older builds and development builds carry the model inside the app.
        if let dir = Bundle.main.resourceURL?.appendingPathComponent("model"),
           let files = try? fm.contentsOfDirectory(atPath: dir.path),
           let f = files.filter({ $0.hasSuffix(".gguf") }).sorted().first { return dir.appendingPathComponent(f).path }
        guard let e = expected else { return nil }
        return installed(e)
    }

    func installed(_ e: Expected) -> String? {
        let dest = ModelInstaller.modelsDir.appendingPathComponent(e.file)
        let marker = try? String(contentsOf: dest.appendingPathExtension("sha256"), encoding: .utf8)
        if fileSize(dest) == e.bytes, marker?.trimmingCharacters(in: .whitespacesAndNewlines) == e.sha256 { return dest.path }
        return nil
    }

    /// A model file on the swper disk image: next to the app, or on a mounted read-only volume
    /// (an app opened straight from the disk image may run from a hidden copy elsewhere).
    /// Read-only, because a downloaded disk image always is, and the writable volume that
    /// hdiutil builds a disk image from must not be touched while it works.
    func findSource(_ e: Expected) -> URL? {
        let volumes = (FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: [.volumeIsReadOnlyKey], options: []) ?? [])
            .filter { (try? $0.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly == true }
        for p in [Bundle.main.bundleURL.deletingLastPathComponent()] + volumes {
            let u = p.appendingPathComponent(".model").appendingPathComponent(e.file)
            if fileSize(u) == e.bytes { return u }
        }
        return nil
    }

    func fileSize(_ u: URL) -> Int64? {
        (try? FileManager.default.attributesOfItem(atPath: u.path)[.size] as? NSNumber)?.int64Value
    }

    /// The small model, ready to use (copying it first if needed), or nil if this build has none
    /// or it can't be had right now. Never waits for the disk image: prepare() does that.
    func prepareQuick() -> String? {
        guard let q = quick else { return nil }
        if let p = installed(q) { return p }
        if let source = findSource(q) { return copy(from: source, q, background: false) }
        // The release download carries no model: fetch the small one first (a third of the size),
        // so the first answer comes minutes sooner, then the full one behind it.
        guard let url = q.url, (step ?? expected).flatMap({ findSource($0) }) == nil else { return nil }
        lock.lock(); quickDownload = true; lock.unlock()
        defer { lock.lock(); quickDownload = false; lock.unlock() }
        while true {
            switch download(url, q, background: false) {
            case .done(let path): return path
            case .failed: return nil   // prepare() tries the full model instead
            case .retry: Thread.sleep(forTimeInterval: 5)
            }
        }
    }

    /// Blocks until the full model is ready (copying it if needed). Returns its path, or nil after
    /// set("failed", ...). With background: true, progress goes to the "upgrade" fields.
    func prepare(background: Bool = false) -> String? {
        if let p = readyModel() { return p }
        guard let e = expected else { set("failed", "This copy of swper is incomplete. Please download it again.|No model is pinned in Info.plist.", background: background); return nil }
        return prepare(e, background: background)
    }
    func prepare(_ e: Expected, background: Bool) -> String? {
        if let p = installed(e) { return p }
        while true {
            guard let source = findSource(e) else {
                if let url = e.url {
                    switch download(url, e, background: background) {
                    case .done(let path): return path
                    case .failed: return nil
                    case .retry: Thread.sleep(forTimeInterval: 5); continue
                    }
                }
                set("waiting", background
                    ? "To finish setting up, open swper's disk image again (the .dmg file, usually in Downloads)."
                    : "swper needs one more file from its disk image. Double-click swper's disk image (the .dmg file, usually in Downloads) to open it again. swper will carry on by itself.",
                    background: background)
                Thread.sleep(forTimeInterval: 2)
                continue
            }
            if let path = copy(from: source, e, background: background) { return path }
            // The disk image was ejected part way: wait for it again. Anything else is final.
            if FileManager.default.fileExists(atPath: source.path) { return nil }
        }
    }

    enum DownloadResult { case done(String), retry, failed }

    /// Downloads the model once, hashing as it goes; resumes after a lost connection.
    func download(_ url: URL, _ e: Expected, background: Bool) -> DownloadResult {
        let fm = FileManager.default
        do { try fm.createDirectory(at: ModelInstaller.modelsDir, withIntermediateDirectories: true) } catch {
            set("failed", "swper couldn't save its files on this Mac. Restarting the Mac and opening swper again usually fixes this.|Could not create \(ModelInstaller.modelsDir.path): \(error.localizedDescription)", background: background); return .failed
        }
        if !hasSpace(e, background: background) { return .failed }
        let dest = ModelInstaller.modelsDir.appendingPathComponent(e.file)
        let part = ModelInstaller.modelsDir.appendingPathComponent("." + e.file + ".download")
        set("downloading", "", progress: Double(fileSize(part) ?? 0) / Double(e.bytes), background: background)
        do {
            let r = try HashingDownload.run(url, to: part) { n in self.set("downloading", "", progress: Double(n) / Double(e.bytes), background: background) }
            guard r.bytes == e.bytes, r.sha256 == e.sha256 else {
                try? fm.removeItem(at: part)
                set("failed", "Part of the download arrived damaged, so swper threw it away. Open swper again to try once more.|\(e.file): got \(r.bytes) bytes, SHA-256 \(r.sha256); expected \(e.bytes) bytes, \(e.sha256)", background: background)
                return .failed
            }
            removeOthers(keeping: [part.lastPathComponent])
            try? fm.removeItem(at: dest)
            try fm.moveItem(at: part, to: dest)
            try e.sha256.write(to: dest.appendingPathExtension("sha256"), atomically: true, encoding: .utf8)
            return .done(dest.path)
        } catch {
            set("waiting", "swper needs the internet once to finish getting ready. It carries on by itself when this Mac is back online.|\(e.file): \(error.localizedDescription)", background: background)
            return .retry
        }
    }

    func hasSpace(_ e: Expected, background: Bool) -> Bool {
        let free = (try? ModelInstaller.modelsDir.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?
            .volumeAvailableCapacityForImportantUsage ?? Int64.max
        if free >= e.bytes + 1_000_000_000 { return true }
        let need = Int((Double(e.bytes + 1_000_000_000) / 1e9).rounded(.up))
        set("failed", "This Mac is almost out of space. Free about \(need) GB (emptying the Trash often does it), then open swper again.", background: background)
        return false
    }

    /// Deletes everything in the models folder except the current models, their markers and `extra`.
    /// With quickToo, the models that only stand in while the kept one arrives go as well.
    func removeOthers(keeping extra: Set<String>, quickToo: Bool = false) {
        let fm = FileManager.default
        var keep = extra
        for e in ([expected] + (quickToo ? [] : [quick, step])).compactMap({ $0 }) { keep.formUnion([e.file, e.file + ".sha256", "." + e.file + ".partial", "." + e.file + ".download"]) }
        for f in (try? fm.contentsOfDirectory(atPath: ModelInstaller.modelsDir.path)) ?? [] where !keep.contains(f) {
            try? fm.removeItem(at: ModelInstaller.modelsDir.appendingPathComponent(f))
        }
    }

    /// Once the model this Mac keeps answers, the small one (and on a big Mac the 9B) isn't needed.
    /// A server that still has one open keeps its copy until it stops.
    func removeQuick() { if expected.flatMap(installed) != nil { removeOthers(keeping: [], quickToo: true) } }

    /// Copies a model, hashing as it goes. Returns its path, or nil after set("failed", ...).
    func copy(from source: URL, _ e: Expected, background: Bool) -> String? {
        do {
            let fm = FileManager.default
            try fm.createDirectory(at: ModelInstaller.modelsDir, withIntermediateDirectories: true)
            if !hasSpace(e, background: background) { return nil }
            let dest = ModelInstaller.modelsDir.appendingPathComponent(e.file)
            let part = ModelInstaller.modelsDir.appendingPathComponent("." + e.file + ".partial")
            try? fm.removeItem(at: part)
            fm.createFile(atPath: part.path, contents: nil)
            let input = try FileHandle(forReadingFrom: source)
            let output = try FileHandle(forWritingTo: part)
            var hash = SHA256()
            var done: Int64 = 0
            set("copying", "", progress: 0, background: background)
            while true {
                let chunk = try autoreleasepool { try input.read(upToCount: 8 << 20) } ?? Data()
                if chunk.isEmpty { break }
                hash.update(data: chunk)
                try output.write(contentsOf: chunk)
                done += Int64(chunk.count)
                set("copying", "", progress: Double(done) / Double(e.bytes), background: background)
            }
            try input.close(); try output.close()
            let digest = hash.finalize().map { String(format: "%02x", $0) }.joined()
            guard done == e.bytes, digest == e.sha256 else {
                try? fm.removeItem(at: part)
                set("failed", "swper's disk image is damaged. Please download swper again.|\(source.path): SHA-256 \(digest), expected \(e.sha256)", background: background)
                return nil
            }
            // Remove models left by older versions; only swper puts files here. The small model
            // stays until the full one has taken over (removeQuick).
            removeOthers(keeping: [part.lastPathComponent])
            try? fm.removeItem(at: dest)
            try fm.moveItem(at: part, to: dest)
            try e.sha256.write(to: dest.appendingPathExtension("sha256"), atomically: true, encoding: .utf8)
            return dest.path
        } catch {
            try? FileManager.default.removeItem(at: ModelInstaller.modelsDir.appendingPathComponent("." + e.file + ".partial"))
            if FileManager.default.fileExists(atPath: source.path) {   // otherwise prepare() waits for the disk image again
                set("failed", "swper couldn't finish getting ready. Opening it again usually fixes this.|Copying \(e.file): \(error.localizedDescription)", background: background)
            }
            return nil
        }
    }
}

// MARK: - Updates
// Like Claude's: checks at launch and every 6 hours (unless turned off in the swper menu),
// downloads in the background, and only offers "Relaunch to update" once the new version has
// passed every check. It installs when the person relaunches, or when they quit.
// Checks, in order; any failure stops the update and leaves the running copy alone:
//  1. The feed (update.json) is signed with swper's update key (Ed25519). The public key is in
//     Info.plist; the private key never leaves the release machine.
//  2. Its version is newer than this one (never a downgrade) and this macOS is new enough.
//  3. The download's size and SHA-256 match the signed feed.
//  4. The unpacked app has swper's bundle id and the version the feed promised.
//  5. Its code signature is valid, Developer ID, from the same team as the running app.
//  6. Gatekeeper accepts it (so it is notarized).
// The feed request carries nothing about the person: a plain GET of a public file.

final class Updater {
    weak var app: AppDelegate?
    private let lock = NSLock()
    private var state = "idle"       // idle, checking, current, downloading, ready, installing, failed, off
    private var message = ""
    private var progress = 0.0
    private var newVersion = ""
    private var notes = ""
    private var staged: URL?          // the verified swper.app, ready to swap in
    private var timer: Timer?
    private var installStarted = false

    let current = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0"
    let feedURL: URL? = {
        let s = ProcessInfo.processInfo.environment["SWPER_UPDATE_FEED"] ?? Bundle.main.infoDictionary?["SwperUpdateFeed"] as? String ?? ""
        guard let u = URL(string: s), u.scheme == "https" || (u.scheme == "file" && ProcessInfo.processInfo.environment["SWPER_UPDATE_TEST"] != nil) else { return nil }
        return u
    }()
    let publicKey: Curve25519.Signing.PublicKey? = {
        let s = ProcessInfo.processInfo.environment["SWPER_UPDATE_PUBLIC_KEY"] ?? Bundle.main.infoDictionary?["SwperUpdatePublicKey"] as? String ?? ""
        return Data(base64Encoded: s).flatMap { try? Curve25519.Signing.PublicKey(rawRepresentation: $0) }
    }()
    static let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("swper/updates")
    /// updates/update.log: one line per state change (no personal data), kept under 64 KB.
    static func log(_ line: String) {
        let f = dir.appendingPathComponent("update.log")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if let n = (try? FileManager.default.attributesOfItem(atPath: f.path)[.size] as? NSNumber)?.intValue, n > 64_000 { try? FileManager.default.removeItem(at: f) }
        let text = "\(ISO8601DateFormatter().string(from: Date())) \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] ?? "?") \(line)\n"
        if let h = FileHandle(forWritingAtPath: f.path) { h.seekToEndOfFile(); h.write(Data(text.utf8)); try? h.close() }
        else { try? text.write(to: f, atomically: true, encoding: .utf8) }
    }
    static let platform = "macos"
    /// SWPER_UPDATE_TEST lets a local file feed and a locally signed (not notarized) build stand in
    /// for a release, to test updating end to end. "autoinstall" also installs and relaunches as
    /// soon as an update is ready. Never set in a release.
    static let testing = ProcessInfo.processInfo.environment["SWPER_UPDATE_TEST"] != nil

    var automatic: Bool {
        get { UserDefaults.standard.bool(forKey: "SwperAutoUpdate") }
        set { UserDefaults.standard.set(newValue, forKey: "SwperAutoUpdate"); reschedule() }
    }

    func snapshot() -> [String: Any] {
        lock.lock(); defer { lock.unlock() }
        return ["state": state, "message": message, "progress": progress, "version": newVersion, "current": current,
                "notes": notes, "automatic": automatic, "available": feedURL != nil && publicKey != nil]
    }
    private func set(_ st: String, _ msg: String = "", progress p: Double = 0) {
        lock.lock(); let changed = st != state || msg != message; state = st; message = msg; progress = p; lock.unlock()
        if changed { Updater.log("\(st) \(msg)") }
        let json = (try? JSONSerialization.data(withJSONObject: snapshot())).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        DispatchQueue.main.async { self.app?.web?.evaluateJavaScript("window.swperUpdate && window.swperUpdate(\(json))") }
    }
    private var busy: Bool { lock.lock(); defer { lock.unlock() }; return ["checking", "downloading", "ready", "installing"].contains(state) }

    func start() {
        UserDefaults.standard.register(defaults: ["SwperAutoUpdate": true])
        reportLastInstall()
        reschedule()
        if automatic { DispatchQueue.main.asyncAfter(deadline: .now() + (Updater.testing ? 3 : 20)) { if self.automatic { self.check(userInitiated: false) } } }
    }
    private func reschedule() {
        DispatchQueue.main.async {
            self.timer?.invalidate(); self.timer = nil
            guard self.automatic else { return }
            self.timer = Timer.scheduledTimer(withTimeInterval: 6 * 3600, repeats: true) { _ in self.check(userInitiated: false) }
        }
    }

    // ---- versions and signatures (shared with scripts/update_key.swift) ----

    static func newer(_ a: String, than b: String) -> Bool {
        let x = a.split(separator: ".").map { Int($0) ?? 0 }, y = b.split(separator: ".").map { Int($0) ?? 0 }
        for i in 0..<max(x.count, y.count) {
            let p = i < x.count ? x[i] : 0, q = i < y.count ? y[i] : 0
            if p != q { return p > q }
        }
        return false
    }
    /// The exact bytes the release signs. Keep in step with scripts/update_key.swift.
    static func signedMessage(version: String, platform: String, sha256: String, size: Int64) -> Data {
        Data("swper-update-v1\n\(platform)\n\(version)\n\(sha256.lowercased())\n\(size)".utf8)
    }

    /// The running app's Developer ID team, or nil (ad-hoc or unsigned builds can't update).
    static func teamID(of url: URL) -> String? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let c = code else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(c, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let d = info as? [String: Any] else { return nil }
        return d[kSecCodeInfoTeamIdentifier as String] as? String
    }

    /// Why this copy can't update itself, or nil.
    func cannotUpdate() -> String? {
        if feedURL == nil || publicKey == nil { return "This build of swper has no update feed or key." }
        let path = Bundle.main.bundlePath
        if path.contains("/AppTranslocation/") || path.hasPrefix("/Volumes/") {
            return "swper can update itself once it is in your Applications folder. Drag it there from the disk image, then open it from Applications."
        }
        if Updater.teamID(of: Bundle.main.bundleURL) == nil && ProcessInfo.processInfo.environment["SWPER_UPDATE_TEST"] == nil {
            return "This copy of swper isn't signed with a Developer ID, so it can't update itself."
        }
        return nil
    }

    // ---- check, download, verify ----

    func check(userInitiated: Bool) {
        guard !busy else { if userInitiated { DispatchQueue.main.async { self.app?.updateAlert(self.snapshot()) } }; return }
        if let why = cannotUpdate() {
            set("off", why)
            if userInitiated { DispatchQueue.main.async { self.app?.updateAlert(self.snapshot()) } }
            return
        }
        set("checking")
        DispatchQueue.global(qos: .utility).async {
            do {
                try self.run()
            } catch {
                // Background checks fail quietly (offline is normal); asked-for checks say why.
                self.set(userInitiated ? "failed" : "idle", error.localizedDescription)
            }
            if userInitiated { DispatchQueue.main.async { self.app?.updateAlert(self.snapshot()) } }
        }
    }

    private func run() throws {
        guard let feedURL = feedURL, let key = publicKey else { return }
        var req = URLRequest(url: feedURL, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 30)
        req.setValue("swper/\(current)", forHTTPHeaderField: "User-Agent")
        let data = try fetch(req)
        guard let feed = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let version = feed["version"] as? String,
              let entry = (feed["platforms"] as? [String: Any])?[Updater.platform] as? [String: Any],
              let urlS = entry["url"] as? String, let url = URL(string: urlS), url.scheme == "https" || (url.isFileURL && Updater.testing),
              let sha = (entry["sha256"] as? String)?.lowercased(), sha.count == 64,
              let size = (entry["size"] as? NSNumber)?.int64Value, size > 0,
              let sigS = entry["signature"] as? String, let sig = Data(base64Encoded: sigS)
        else { throw ToolError("The update information wasn't in the expected form.") }
        // 1. Signed by swper's update key.
        guard key.isValidSignature(sig, for: Updater.signedMessage(version: version, platform: Updater.platform, sha256: sha, size: size)) else {
            throw ToolError("The update information isn't signed by swper's update key, so swper ignored it.")
        }
        // 2. Newer, and runs here.
        guard Updater.newer(version, than: current) else { set("current", "swper \(current) is the newest version."); return }
        if let minOS = entry["minimumSystemVersion"] as? String {
            let v = ProcessInfo.processInfo.operatingSystemVersion
            if Updater.newer(minOS, than: "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)") {
                set("current", "swper \(version) needs macOS \(minOS) or newer."); return
            }
        }
        lock.lock(); newVersion = version; notes = feed["notes"] as? String ?? ""; lock.unlock()
        // A verified copy of this version may already be waiting from an earlier run.
        let vdir = Updater.dir.appendingPathComponent(version)
        let unpacked = vdir.appendingPathComponent("app")
        let fm = FileManager.default
        try fm.createDirectory(at: vdir, withIntermediateDirectories: true)
        for old in (try? fm.contentsOfDirectory(atPath: Updater.dir.path)) ?? [] where old != version && old != "previous" && !old.hasPrefix(".") && !old.hasSuffix(".txt") && !old.hasSuffix(".sh") {
            try? fm.removeItem(at: Updater.dir.appendingPathComponent(old))
        }
        // 3. Size and hash.
        let zip = vdir.appendingPathComponent("swper.zip")
        set("downloading", "", progress: 0)
        var got: (sha256: String, bytes: Int64)
        if let n = (try? fm.attributesOfItem(atPath: zip.path)[.size] as? NSNumber)?.int64Value, n >= size {
            // Already downloaded (or too long): hash what is there instead of asking for more.
            var h = SHA256(); let fh = try FileHandle(forReadingFrom: zip); defer { try? fh.close() }
            while let c = try autoreleasepool(invoking: { try fh.read(upToCount: 8 << 20) }), !c.isEmpty { h.update(data: c) }
            got = (h.finalize().map { String(format: "%02x", $0) }.joined(), n)
        } else {
            got = try HashingDownload.run(url, to: zip) { n in self.set("downloading", "", progress: Double(n) / Double(size)) }
        }
        guard got.bytes == size, got.sha256 == sha else {
            try? fm.removeItem(at: zip)
            throw ToolError("The downloaded update didn't match its signed checksum, so swper deleted it.")
        }
        try? fm.removeItem(at: unpacked)
        try fm.createDirectory(at: unpacked, withIntermediateDirectories: true)
        let unzip = Process()
        unzip.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        unzip.arguments = ["-x", "-k", zip.path, unpacked.path]
        try unzip.run(); unzip.waitUntilExit()
        let newApp = unpacked.appendingPathComponent("swper.app")
        guard unzip.terminationStatus == 0, fm.fileExists(atPath: newApp.path) else { throw ToolError("The update couldn't be unpacked.") }
        try verify(newApp, version: version)
        lock.lock(); staged = newApp; lock.unlock()
        set("ready", "swper \(version) is ready. Relaunch to update.")
        if ProcessInfo.processInfo.environment["SWPER_UPDATE_TEST"] == "autoinstall" { DispatchQueue.main.async { self.app?.relaunchToUpdate() } }
    }

    private func fetch(_ req: URLRequest) throws -> Data {
        if let u = req.url, u.isFileURL { return try Data(contentsOf: u) }
        let done = DispatchSemaphore(value: 0)
        var out: Data?, code = 0, failure: Error?
        URLSession(configuration: .ephemeral).dataTask(with: req) { d, r, e in out = d; code = (r as? HTTPURLResponse)?.statusCode ?? 0; failure = e; done.signal() }.resume()
        done.wait()
        if let e = failure { throw e }
        guard code == 200, let d = out else { throw ToolError("The update server answered \(code).") }
        return d
    }

    /// Checks 4–6 on an unpacked app. Throws with a plain reason.
    func verify(_ newApp: URL, version: String) throws {
        let info = NSDictionary(contentsOf: newApp.appendingPathComponent("Contents/Info.plist")) as? [String: Any] ?? [:]
        guard info["CFBundleIdentifier"] as? String == Bundle.main.bundleIdentifier else { throw ToolError("The update is a different app, so swper ignored it.") }
        guard info["CFBundleShortVersionString"] as? String == version else { throw ToolError("The update's version doesn't match what was announced.") }
        if ProcessInfo.processInfo.environment["SWPER_UPDATE_TEST"] != nil && Updater.teamID(of: Bundle.main.bundleURL) == nil { return }
        guard let team = Updater.teamID(of: Bundle.main.bundleURL) else { throw ToolError("This copy of swper isn't signed, so it can't check updates.") }
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(newApp as CFURL, [], &code) == errSecSuccess, let c = code else { throw ToolError("The update's signature couldn't be read.") }
        // Developer ID, issued by Apple, for the same team as this copy.
        let reqText = "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"\(team)\""
        var req: SecRequirement?
        guard SecRequirementCreateWithString(reqText as CFString, [], &req) == errSecSuccess else { throw ToolError("Couldn't check the update's signature.") }
        let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode)
        var err: Unmanaged<CFError>?
        guard SecStaticCodeCheckValidityWithErrors(c, flags, req, &err) == errSecSuccess else {
            throw ToolError("The update isn't signed by swper's developer, so swper ignored it.")
        }
        if ProcessInfo.processInfo.environment["SWPER_UPDATE_SKIP_GATEKEEPER"] == nil {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/sbin/spctl")
            p.arguments = ["--assess", "--type", "execute", newApp.path]
            p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
            try p.run(); p.waitUntilExit()
            guard p.terminationStatus == 0 else { throw ToolError("macOS didn't accept the update (it isn't notarized), so swper ignored it.") }
        }
    }

    // ---- install ----

    /// Swaps the verified copy in after swper quits: the old copy moves to updates/previous (kept
    /// until the new one has run for a minute), the new one takes its place, and with relaunch
    /// it opens again. If the swap fails, the old copy is put back.
    @discardableResult func install(relaunch: Bool) -> Bool {
        lock.lock()
        guard let newApp = staged, !installStarted else { lock.unlock(); return false }
        installStarted = true
        let version = newVersion
        lock.unlock()
        let target = Bundle.main.bundleURL
        guard FileManager.default.isWritableFile(atPath: target.deletingLastPathComponent().path) else {
            lock.lock(); installStarted = false; lock.unlock()
            set("failed", "swper can't replace itself in \(target.deletingLastPathComponent().path). Move swper to your Applications folder and try again.")
            return false
        }
        set("installing", "Installing swper \(version)…")
        let script = Updater.dir.appendingPathComponent("install.sh")
        let text = """
        #!/bin/sh
        # Written by swper: waits for swper to quit, then swaps in the verified update.
        pid="$1"; target="$2"; staged="$3"; backup="$4"; relaunch="$5"; result="$6"; version="$7"
        while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
        rm -rf "$backup"; mkdir -p "$(dirname "$backup")"
        if mv "$target" "$backup"; then
          if mv "$staged" "$target"; then echo "ok $version" > "$result"
          else mv "$backup" "$target"; echo "failed $version couldn't move the new version into place" > "$result"; fi
        else echo "failed $version couldn't move the old version aside" > "$result"; fi
        if [ "$relaunch" = 1 ]; then open "$target"; fi
        """
        do {
            try text.write(to: script, atomically: true, encoding: .utf8)
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/bin/sh")
            p.arguments = [script.path, String(getpid()), target.path, newApp.path,
                           Updater.dir.appendingPathComponent("previous/swper.app").path, relaunch ? "1" : "0",
                           Updater.dir.appendingPathComponent("last-install.txt").path, version]
            p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
            try p.run()
            return true
        } catch {
            lock.lock(); installStarted = false; lock.unlock()
            set("failed", "The update couldn't start installing: \(error.localizedDescription)")
            return false
        }
    }

    /// After an install: say if it failed, and once the new version has run a minute, drop the old copy.
    private func reportLastInstall() {
        let f = Updater.dir.appendingPathComponent("last-install.txt")
        guard let line = try? String(contentsOf: f, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines) else { return }
        try? FileManager.default.removeItem(at: f)
        let parts = line.split(separator: " ", maxSplits: 2).map(String.init)
        if parts.first == "failed" {
            set("failed", "The update to swper \(parts.count > 1 ? parts[1] : "") didn't install: \(parts.count > 2 ? parts[2] : "unknown reason"). Relaunch to retry update.")
            // The verified copy is still staged; let the next check find it again.
        } else if parts.count > 1, parts[1] == current {
            DispatchQueue.main.asyncAfter(deadline: .now() + 60) {
                try? FileManager.default.removeItem(at: Updater.dir.appendingPathComponent("previous"))
                try? FileManager.default.removeItem(at: Updater.dir.appendingPathComponent(self.current))
            }
        }
    }
}

// MARK: - Tools for the page

final class Tools {
    var root: URL?
    /// Overnight jobs run commands at background priority, so the Mac stays cool and quiet.
    var lowPriority = false
    // Keep in step with nodeTools in tests/run_evals.cjs: the two hosts must behave the same.
    let skipDirs: Set<String> = [".git", "node_modules", "__pycache__", ".venv", "venv", ".DS_Store", ".build", "dist", "build"]
    let gitCommands: Set<String> = ["status", "diff", "log", "show", "blame"]
    let gitDeny = ["--output", "--exec", "--no-index", "--git-dir", "--work-tree", "--upload-pack", "--ext-diff", "--textconv", "--contents", "--config", "--namespace", "--super-prefix", "--open-files-in-pager", "--paginate", "--show-signature"]

    func resolve(_ rel: String?) throws -> URL {
        guard let root = root else { throw ToolError("No project folder is open.") }
        let r = rel ?? "."
        let url = (r.hasPrefix("/") ? URL(fileURLWithPath: r) : root.appendingPathComponent(r))
            .standardizedFileURL.resolvingSymlinksInPath()
        let rp = root.path
        guard url.path == rp || url.path.hasPrefix(rp + "/") else { throw ToolError("That path is outside the project folder.") }
        return url
    }

    func list(_ rel: String?, depth: Int) throws -> String {
        let base = try resolve(rel)
        var out: [String] = []
        func walk(_ dir: URL, _ d: Int) {
            guard let items = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.isDirectoryKey]) else { return }
            for item in items.sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
                if skipDirs.contains(item.lastPathComponent) || out.count > 400 { continue }
                let isDir = (try? item.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) ?? false
                let rel = String(item.standardizedFileURL.resolvingSymlinksInPath().path.dropFirst(root!.path.count + 1))
                out.append(rel + (isDir ? "/" : ""))
                if isDir && d > 1 { walk(item, d - 1) }
            }
        }
        walk(base, max(1, min(4, depth)))
        return out.isEmpty ? "(empty)" : out.joined(separator: "\n")
    }

    func read(_ rel: String) throws -> String {
        let url = try resolve(rel)
        let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int) ?? 0
        if size > 500_000 { throw ToolError("The file is too large to read (\(size / 1000) KB).") }
        guard let data = FileManager.default.contents(atPath: url.path) else { throw ToolError("File not found: \(rel)") }
        guard let s = String(data: data, encoding: .utf8) else { throw ToolError("Not a text file: \(rel)") }
        return s
    }

    func write(_ rel: String, _ content: String) throws -> String {
        let url = try resolve(rel)
        let existed = FileManager.default.fileExists(atPath: url.path)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try content.write(to: url, atomically: true, encoding: .utf8)
        return existed ? "updated" : "created"
    }

    func relPath(_ url: URL) -> String {
        url.path == root!.path ? "." : String(url.path.dropFirst(root!.path.count + 1))
    }

    func capOutput(_ s: String) -> String {
        s.count > 20000 ? String(s.prefix(8000)) + "\n... [output cut] ...\n" + String(s.suffix(12000)) : s
    }

    func search(_ pattern: String, _ rel: String?, glob: String, ignoreCase: Bool) throws -> String {
        let url = try resolve(rel)
        let relBase = relPath(url)
        var isDir: ObjCBool = false
        FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir)
        var r: (code: Int, output: String, timedOut: Bool)
        if repoProblem() == nil {
            let spec = !isDir.boolValue || glob.isEmpty ? relBase : ":(glob)" + (relBase == "." ? "" : relBase + "/") + "**/" + glob
            r = git(["grep", "-n", "-I", "-E"] + (ignoreCase ? ["-i"] : []) + ["--no-textconv", "--untracked", "--max-count", "5", "-e", pattern, "--", spec])
        } else {
            var args = ["-rnHIE"] + (ignoreCase ? ["-i"] : []) + ["-m", "5"]
            for d in skipDirs.sorted() { args.append("--exclude-dir=\(d)") }
            if !glob.isEmpty { args.append("--include=\(glob)") }
            args += ["-e", pattern, url.path]
            r = runProcess("/usr/bin/grep", args, cwd: root!, timeout: 30)
            r.output = r.output.replacingOccurrences(of: root!.path + "/", with: "")
        }
        if r.code > 1 { return "search failed: " + String(r.output.prefix(500)) }
        let lines = r.output.split(separator: "\n").map { $0.count > 300 ? String($0.prefix(300)) + " …" : String($0) }
        var out = lines.prefix(100).joined(separator: "\n")
        if lines.count > 100 { out += "\n[\(lines.count - 100) more matches not shown; narrow with path or glob]" }
        return out
    }

    /// "*.js" matches a file name; "src/**/*.js" matches a path. No wildcard: part of the name.
    func globRegex(_ pattern: String) -> NSRegularExpression? {
        if !pattern.contains("*") && !pattern.contains("?") {
            return try? NSRegularExpression(pattern: NSRegularExpression.escapedPattern(for: pattern), options: .caseInsensitive)
        }
        let c = Array(pattern)
        var re = "", i = 0
        while i < c.count {
            if c[i] == "*" && i + 1 < c.count && c[i + 1] == "*" {
                i += 1
                if i + 1 < c.count && c[i + 1] == "/" { i += 1; re += "(?:.*/)?" } else { re += ".*" }
            } else if c[i] == "*" { re += "[^/]*" }
            else if c[i] == "?" { re += "[^/]" }
            else { re += NSRegularExpression.escapedPattern(for: String(c[i])) }
            i += 1
        }
        return try? NSRegularExpression(pattern: "^" + re + "$", options: .caseInsensitive)
    }

    func find(_ pattern: String, _ rel: String?) throws -> String {
        let base = try resolve(rel)
        guard let re = globRegex(pattern) else { throw ToolError("Bad file pattern.") }
        let byPath = pattern.contains("/")
        var files: [String] = []
        if repoProblem() == nil {
            let out = git(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", relPath(base)], timeout: 120).output
            var seen = Set<String>()
            for f in out.split(separator: "\0").map(String.init) where !f.isEmpty && !seen.contains(f) {
                seen.insert(f)
                if FileManager.default.fileExists(atPath: root!.appendingPathComponent(f).path) { files.append(f) }
            }
        } else {
            func walk(_ dir: URL) {
                guard let items = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.isDirectoryKey, .isRegularFileKey]) else { return }
                for item in items {
                    if skipDirs.contains(item.lastPathComponent) || files.count >= 50000 { continue }
                    let v = try? item.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey])
                    if v?.isDirectory == true { walk(item) } else if v?.isRegularFile == true { files.append(relPath(item.standardizedFileURL)) }
                }
            }
            walk(base)
        }
        let basePrefix = relPath(base) == "." ? "" : relPath(base) + "/"
        let hits = files.filter { f in
            let r = f.hasPrefix(basePrefix) ? String(f.dropFirst(basePrefix.count)) : f
            let subject = byPath ? r : (r as NSString).lastPathComponent
            return re.firstMatch(in: subject, range: NSRange(subject.startIndex..., in: subject)) != nil
        }.sorted()
        var out = hits.prefix(200).joined(separator: "\n")
        if hits.count > 200 { out += "\n[\(hits.count - 200) more files match; use a more specific pattern or path]" }
        return out
    }

    /// git that cannot run anything else, even in a hostile repo: no pager, hooks, fsmonitor,
    /// system config or prompts, and it never looks above the project folder for a repo.
    func git(_ args: [String], timeout: Double = 30) -> (code: Int, output: String, timedOut: Bool) {
        var env = ProcessInfo.processInfo.environment.filter { !$0.key.hasPrefix("GIT_") }
        env["GIT_PAGER"] = "cat"; env["GIT_CONFIG_NOSYSTEM"] = "1"; env["GIT_TERMINAL_PROMPT"] = "0"
        env["GIT_OPTIONAL_LOCKS"] = "0"; env["GIT_CEILING_DIRECTORIES"] = root!.deletingLastPathComponent().path
        return runProcess("/usr/bin/git", ["--no-pager", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "color.ui=false",
                                                "-c", "gpg.program=false", "-c", "gpg.openpgp.program=false", "-c", "gpg.ssh.program=false", "-c", "gpg.x509.program=false",
                                                "-c", "log.showSignature=false", "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false", "-c", "core.sshCommand=false"] + args,
                          cwd: root!, timeout: timeout, env: env)
    }

    /// nil if git tools may run here, else the reason.
    /// On a Mac without developer tools /usr/bin/git is a stub that pops up an install dialog,
    /// so check quietly (xcode-select -p never prompts) before ever calling it.
    static let gitInstalled: Bool = {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/xcode-select")
        p.arguments = ["-p"]
        p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
        do { try p.run(); p.waitUntilExit(); return p.terminationStatus == 0 } catch { return false }
    }()

    func repoProblem() -> String? {
        if !Tools.gitInstalled { return "git is not installed on this Mac (it comes with Apple's developer tools)." }
        let top = git(["rev-parse", "--show-toplevel"])
        if top.code != 0 || URL(fileURLWithPath: top.output.trimmingCharacters(in: .whitespacesAndNewlines)).resolvingSymlinksInPath().path != root!.path { return "This project folder is not the top of a git repository." }
        let keys = git(["config", "--local", "--includes", "--name-only", "--list"]).output.split(separator: "\n")
        let filter = try! NSRegularExpression(pattern: "^filter\\..+\\.(clean|smudge|process)$", options: .caseInsensitive)
        if keys.contains(where: { filter.firstMatch(in: String($0), range: NSRange($0.startIndex..., in: $0)) != nil }) {
            return "This repository's own git settings run filter commands, so the git tool is off here. Use run_command (the user will be asked)."
        }
        return nil
    }

    func gitTool(_ command: String, _ args: [String]) throws -> [String: Any] {
        guard root != nil else { throw ToolError("No project folder is open.") }
        if !gitCommands.contains(command) {
            return ["code": 2, "output": "Only these git commands are allowed: status, diff, log, show, blame. Use run_command for anything else."]
        }
        if let p = repoProblem() { return ["code": 2, "output": p] }
        var afterDashes = false
        for a in args {
            if a == "--" { afterDashes = true; continue }
            if !afterDashes && a.hasPrefix("-") {
                let denied = gitDeny.contains { a == $0 || a.hasPrefix($0 + "=") } || a.range(of: "^-[cCoO]", options: .regularExpression) != nil
                if denied { return ["code": 2, "output": "The option \(a) is not allowed here. Use run_command if you really need it."] }
                continue
            }
            if afterDashes || a.hasPrefix("/") || a.split(whereSeparator: { $0 == "/" || $0 == "\\" }).contains("..") {
                do { _ = try resolve(a) } catch { return ["code": 2, "output": "\(a): path is outside the project folder"] }
            }
        }
        let forced = command == "status" ? [] : ["--no-ext-diff", "--no-textconv"]
        let r = git([command] + forced + args)
        return ["code": r.code, "output": capOutput(r.output)]
    }

    /// The branch and uncommitted changes (lines added and removed per file), for the side panel.
    func projectInfo() throws -> [String: Any] {
        guard let root = root else { throw ToolError("No project folder is open.") }
        if repoProblem() != nil { return ["branch": "", "changes": []] }
        var branch = git(["rev-parse", "--abbrev-ref", "HEAD"]).output.trimmingCharacters(in: .whitespacesAndNewlines)
        if branch == "HEAD" { branch = "" }
        var changes: [[String: Any]] = []
        for l in git(["diff", "--numstat", "--no-ext-diff", "--no-textconv", "HEAD"]).output.split(separator: "\n") {
            let p = l.split(separator: "\t", maxSplits: 2).map(String.init)
            if p.count == 3 { changes.append(["path": p[2], "add": Int(p[0]) ?? 0, "del": Int(p[1]) ?? 0]) }
        }
        for f in git(["ls-files", "--others", "--exclude-standard"]).output.split(separator: "\n").prefix(50).map(String.init) {
            let n = (try? String(contentsOf: root.appendingPathComponent(f), encoding: .utf8))?.split(separator: "\n", omittingEmptySubsequences: false).count ?? 0
            changes.append(["path": f, "add": max(0, n - 1), "del": 0])
        }
        return ["branch": branch, "changes": changes]
    }

    func run(_ command: String, timeout: Double) throws -> [String: Any] {
        guard let root = root else { throw ToolError("No project folder is open.") }
        // -l loads the user's login profile so their usual PATH (python, node, ...) works.
        let shell = ["/bin/zsh", "-lc", "setopt pipefail; " + command]
        let r = lowPriority
            ? runProcess("/usr/sbin/taskpolicy", ["-b"] + shell, cwd: root, timeout: timeout)
            : runProcess(shell[0], Array(shell.dropFirst()), cwd: root, timeout: timeout)
        return ["code": r.code, "output": capOutput(r.output), "timedOut": r.timedOut]
    }

    func runProcess(_ exe: String, _ args: [String], cwd: URL, timeout: Double, env: [String: String]? = nil) -> (code: Int, output: String, timedOut: Bool) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = args
        if let env = env { p.environment = env }
        p.currentDirectoryURL = cwd
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        p.standardInput = FileHandle.nullDevice
        var data = Data()
        var ended = false
        let lock = NSLock()
        pipe.fileHandleForReading.readabilityHandler = { h in
            let chunk = h.availableData
            lock.lock(); if chunk.isEmpty { ended = true } else if data.count < 2_000_000 { data.append(chunk) }; lock.unlock()
        }
        do { try p.run() } catch { return (-1, "Could not start: \(error.localizedDescription)", false) }
        let deadline = Date().addingTimeInterval(timeout)
        var timedOut = false
        while p.isRunning {
            if Date() > deadline { timedOut = true; kill(-p.processIdentifier, SIGKILL); p.terminate(); break }
            Thread.sleep(forTimeInterval: 0.05)
        }
        p.waitUntilExit()
        // A program the command left running in the background (`server &`) keeps the pipe open, so
        // don't wait for it to close (that waited forever): take the output once it ends, or 2 s after exit.
        let grace = Date().addingTimeInterval(2)
        while Date() < grace { lock.lock(); let e = ended; lock.unlock(); if e { break }; Thread.sleep(forTimeInterval: 0.02) }
        pipe.fileHandleForReading.readabilityHandler = nil
        lock.lock(); let out = data; lock.unlock()
        return (Int(p.terminationStatus), String(decoding: out, as: UTF8.self), timedOut)
    }

    /// Text from a document the user picked: plain text, PDF, Word/RTF/HTML.
    static func documentText(_ url: URL) throws -> String {
        let ext = url.pathExtension.lowercased()
        var text: String
        if ext == "pdf" {
            guard let doc = PDFDocument(url: url) else { throw ToolError("Could not open the PDF.") }
            text = doc.string ?? ""
            if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { throw ToolError("This PDF has no text layer (it may be a scan).") }
        } else if ["docx", "doc", "rtf", "rtfd", "odt", "html", "htm", "webarchive"].contains(ext) {
            let attr = try NSAttributedString(url: url, options: [:], documentAttributes: nil)
            text = attr.string
        } else if ext == "xlsx" || ext == "numbers" {
            throw ToolError("Spreadsheet files can't be read yet. In Excel or Numbers, use File > Export > CSV, then attach the CSV.")
        } else {
            guard let data = try? Data(contentsOf: url), let s = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1) else {
                throw ToolError("Could not read this file as text.")
            }
            text = s
        }
        return text
    }
}

// MARK: - The person's own files, calendar and mail (read-only)
// Everything here only reads. Files: Spotlight (mdfind) across the home folder; a file can be
// opened only if a search in this launch returned it. Calendar: EventKit, which asks the system
// permission once. Mail: Apple Mail through its public scripting interface (macOS asks once to
// let swper "control Mail"); only searching and reading, and a message can be read only if a
// search returned it. What these return is untrusted text: web/agent.js marks it as data.

final class PersonalData {
    private let lock = NSLock()
    private var foundPaths = Set<String>()
    private var foundMail = Set<String>()
    private var store = EKEventStore()
    let gmail = Gmail()
    let home = FileManager.default.homeDirectoryForCurrentUser.standardizedFileURL.path

    static let typeExtensions: [String: Set<String>] = [
        "spreadsheet": ["xlsx", "xls", "numbers", "csv", "tsv", "ods"],
        "document": ["doc", "docx", "pages", "rtf", "txt", "md", "odt", "pdf"],
        "pdf": ["pdf"],
        "presentation": ["key", "ppt", "pptx", "odp"],
        "image": ["jpg", "jpeg", "png", "heic", "gif", "tif", "tiff", "webp"],
    ]

    func display(_ path: String) -> String { path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path }
    func expand(_ path: String) -> String {
        let p = path.hasPrefix("~/") ? home + path.dropFirst(1) : path
        return URL(fileURLWithPath: p).standardizedFileURL.path
    }

    /// Words safe to put inside a Spotlight query string, cut to their stem so that "plumber"
    /// finds "plumbing" and "refunds" finds "refund" (every word is matched as a prefix).
    /// Keep in step with nodePersonal in tests/run_evals.cjs.
    static func words(_ q: String) -> [String] {
        let bad = CharacterSet(charactersIn: "\"\\*()=<>&|$'`!?")
        return q.components(separatedBy: .whitespacesAndNewlines)
            .map { $0.components(separatedBy: bad).joined().lowercased() }
            .filter { !$0.isEmpty }.prefix(6).map(stem)
    }
    static let stemRE = try! NSRegularExpression(pattern: "^(.{4,}?)(ings?|ers?|ed|es|s)$")
    static func stem(_ w: String) -> String {
        guard let m = stemRE.firstMatch(in: w, range: NSRange(w.startIndex..., in: w)), let r = Range(m.range(at: 1), in: w) else { return w }
        return String(w[r])
    }

    func findFiles(_ query: String, type: String, limit: Int) throws -> [[String: Any]] {
        let ws = PersonalData.words(query)
        if ws.isEmpty { throw ToolError("Give one or more words to search for.") }
        // Each word must match a word in the file's name, title or text (word prefix), or be part of its name.
        let q = ws.map { "(** == \"\($0)*\"cdw || kMDItemFSName == \"*\($0)*\"cd)" }.joined(separator: " && ")
        let r = runQuiet("/usr/bin/mdfind", ["-onlyin", home, q], timeout: 20)
        let exts = PersonalData.typeExtensions[type.lowercased()]
        let skip = ["/Library/", "/.Trash/", "/node_modules/", ".app/", "/.git/", "/Applications/"]
        let fm = FileManager.default
        var hits: [(String, Date, Int64, Bool)] = []
        for line in r.split(separator: "\n").prefix(5000) {
            let p = String(line)
            guard p.hasPrefix(home + "/") else { continue }
            let rel = String(p.dropFirst(home.count))
            if rel.contains("/.") || skip.contains(where: { rel.contains($0) }) || rel.hasPrefix("/Library") { continue }
            if let exts = exts, !exts.contains((p as NSString).pathExtension.lowercased()) { continue }
            guard let a = try? fm.attributesOfItem(atPath: p) else { continue }
            let isDir = (a[.type] as? FileAttributeType) == .typeDirectory
            hits.append((p, a[.modificationDate] as? Date ?? .distantPast, (a[.size] as? NSNumber)?.int64Value ?? 0, isDir))
        }
        hits.sort { $0.1 > $1.1 }
        let top = hits.prefix(max(1, min(30, limit)))
        lock.lock(); for h in top where !h.3 { foundPaths.insert(h.0) }; lock.unlock()
        let iso = ISO8601DateFormatter(); iso.formatOptions = [.withFullDate]
        return top.map { ["path": display($0.0), "modified": iso.string(from: $0.1), "bytes": $0.2, "folder": $0.3] }
    }

    /// A file a search showed, for the result card: Show in Finder, Open, or a small picture of it.
    /// Only files find_my_files returned, like readFound. Opening hands the file to its own app.
    func foundFile(_ path: String, action: String, done: @escaping (Result<Any, Error>) -> Void) {
        let p = expand(path)
        lock.lock(); let ok = foundPaths.contains(p); lock.unlock()
        guard ok, FileManager.default.fileExists(atPath: p) else { return done(.failure(ToolError("That file isn't there anymore."))) }
        let url = URL(fileURLWithPath: p)
        switch action {
        case "reveal": DispatchQueue.main.async { NSWorkspace.shared.activateFileViewerSelecting([url]); done(.success(true)) }
        case "open": DispatchQueue.main.async { done(.success(NSWorkspace.shared.open(url))) }
        case "thumb":
            // Quick Look's own preview (a photo, a PDF's first page), else the file's icon.
            let req = QLThumbnailGenerator.Request(fileAt: url, size: CGSize(width: 160, height: 160), scale: 2, representationTypes: .all)
            QLThumbnailGenerator.shared.generateBestRepresentation(for: req) { rep, _ in
                let image = rep?.nsImage ?? NSWorkspace.shared.icon(forFile: p)
                guard let tiff = image.tiffRepresentation, let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return done(.success("")) }
                done(.success("data:image/png;base64," + png.base64EncodedString()))
            }
        default: done(.failure(ToolError("unknown action \(action)")))
        }
    }

    func readFound(_ path: String) throws -> String {
        let p = expand(path)
        lock.lock(); let ok = foundPaths.contains(p); lock.unlock()
        guard ok else { throw ToolError("swper can only open files that find_my_files returned. Search for it first.") }
        let size = (try? FileManager.default.attributesOfItem(atPath: p)[.size] as? NSNumber)?.intValue ?? 0
        if size > 50_000_000 { throw ToolError("That file is too large to read (\(size / 1_000_000) MB).") }
        let text = try Tools.documentText(URL(fileURLWithPath: p))
        return text.count > 200_000 ? String(text.prefix(200_000)) : text
    }

    // ---- Calendar (EventKit) ----

    func calendar(from: String, to: String, query: String, done: @escaping (Result<Any, Error>) -> Void) {
        let fetch = { [self] in
            let f = DateFormatter(); f.dateFormat = "yyyy-MM-dd"; f.locale = Locale(identifier: "en_US_POSIX")
            let cal = Calendar.current
            let start = f.date(from: from).map { cal.startOfDay(for: $0) } ?? cal.startOfDay(for: Date())
            var end = f.date(from: to).flatMap { cal.date(byAdding: .day, value: 1, to: cal.startOfDay(for: $0)) }
                ?? cal.date(byAdding: .day, value: 7, to: start)!
            if end <= start { end = cal.date(byAdding: .day, value: 1, to: start)! }
            if end.timeIntervalSince(start) > 400 * 86400 { end = start.addingTimeInterval(400 * 86400) }
            let pred = store.predicateForEvents(withStart: start, end: end, calendars: nil)
            let ws = PersonalData.words(query).map { $0.lowercased() }
            let iso = DateFormatter(); iso.dateFormat = "yyyy-MM-dd'T'HH:mm"; iso.locale = Locale(identifier: "en_US_POSIX")
            var out: [[String: Any]] = []
            for e in store.events(matching: pred).sorted(by: { $0.startDate < $1.startDate }) {
                let hay = [e.title, e.location, e.notes, e.calendar?.title].compactMap { $0 }.joined(separator: " ").lowercased()
                if !ws.allSatisfy({ hay.contains($0) }) { continue }
                out.append(["title": e.title ?? "(no title)", "start": iso.string(from: e.startDate), "end": iso.string(from: e.endDate),
                            "allDay": e.isAllDay, "calendar": e.calendar?.title ?? "", "location": e.location ?? "",
                            "notes": String((e.notes ?? "").prefix(300))])
                if out.count >= 80 { break }
            }
            done(.success(out))
        }
        let denied = ToolError("swper isn't allowed to see the calendar. The person can allow it in System Settings → Privacy & Security → Calendars → swper.")
        let status = EKEventStore.authorizationStatus(for: .event)
        let granted: (Bool, Error?) -> Void = { [self] ok, _ in
            if ok { store = EKEventStore(); fetch() } else { done(.failure(denied)) }
        }
        if #available(macOS 14.0, *) {
            switch status {
            case .fullAccess: fetch()
            case .notDetermined: store.requestFullAccessToEvents(completion: granted)
            default: done(.failure(denied))
            }
        } else {
            switch status {
            case .authorized: fetch()
            case .notDetermined: store.requestAccess(to: .event, completion: granted)
            default: done(.failure(denied))
            }
        }
    }

    // ---- Mail (Apple Mail's scripting interface, read-only) ----
    // Searching subject and sender is fast enough on big mailboxes; message bodies are searched
    // by reading the messages a search returned. If Mail wasn't open, swper closes it again.
    static let mailScript = """
    function run(argv) {
      const Mail = Application('Mail');
      const wasRunning = Mail.running();
      try {
        if (argv[0] === 'search') {
          const limit = +argv[1], days = +argv[2], words = argv.slice(3);
          const one = w => ({ _or: [{ subject: { _contains: w } }, { sender: { _contains: w } }] });
          const parts = words.map(one);
          if (days > 0) parts.push({ dateReceived: { _greaterThan: new Date(Date.now() - days * 86400000) } });
          const cond = parts.length === 1 ? parts[0] : { _and: parts };
          const out = [];
          for (const [box, name] of [[Mail.inbox, 'Inbox'], [Mail.sentMailbox, 'Sent']]) {
            const ms = box.messages.whose(cond);
            const ids = ms.id(), subj = ms.subject(), from = ms.sender(), dates = ms.dateReceived();
            for (let i = 0; i < ids.length; i++) out.push({ id: String(ids[i]), subject: subj[i] || '', from: from[i] || '', date: dates[i] ? dates[i].toISOString() : '', mailbox: name });
          }
          out.sort((a, b) => a.date < b.date ? 1 : -1);
          return JSON.stringify(out.slice(0, limit));
        }
        if (argv[0] === 'read') {
          const id = +argv[1];
          for (const box of [Mail.inbox, Mail.sentMailbox]) {
            const ms = box.messages.whose({ id: id });
            if (ms.id().length) {
              const m = ms[0];
              let to = '';
              try { to = m.toRecipients.address().join(', '); } catch (e) {}
              return JSON.stringify({ subject: m.subject() || '', from: m.sender() || '', to: to, date: m.dateReceived().toISOString(), body: String(m.content() || '').slice(0, 30000) });
            }
          }
          return 'null';
        }
        return 'null';
      } finally {
        if (!wasRunning) { try { Mail.quit(); } catch (e) {} }
      }
    }
    """

    func runMail(_ args: [String]) throws -> Any {
        let r = runQuiet("/usr/bin/osascript", ["-l", "JavaScript", "-e", PersonalData.mailScript] + args, timeout: 90, withStatus: true)
        if r.hasPrefix("ERROR ") {
            if r.contains("-1743") || r.lowercased().contains("not allowed") {
                throw ToolError("swper isn't allowed to read Apple Mail. The person can allow it in System Settings → Privacy & Security → Automation → swper → Mail.")
            }
            throw ToolError("Couldn't search Apple Mail: " + String(r.dropFirst(6).prefix(300)))
        }
        guard let data = r.data(using: .utf8), let v = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]) else {
            throw ToolError("Apple Mail gave an answer swper couldn't read.")
        }
        return v
    }

    /// Gmail when the person connected it, otherwise Apple Mail. days > 0: only the last N days.
    func searchMail(_ query: String, limit: Int, days: Int = 0) throws -> Any {
        let list: [[String: Any]]
        if gmail.connected {
            list = try gmail.search(query, limit: limit, days: days)
        } else {
            let ws = PersonalData.words(query)
            if ws.isEmpty { throw ToolError("Give one or two words to search for.") }
            let v = try runMail(["search", String(max(1, min(30, limit))), String(max(0, min(3650, days)))] + ws)
            list = v as? [[String: Any]] ?? []
        }
        lock.lock(); for m in list { if let id = m["id"] as? String { foundMail.insert(id) } }; lock.unlock()
        return list
    }

    func readMail(_ id: String) throws -> Any {
        lock.lock(); let ok = foundMail.contains(id); lock.unlock()
        guard ok else { throw ToolError("swper can only open messages that search_mail returned. Search for it first.") }
        if id.hasPrefix("g:") { return try gmail.read(String(id.dropFirst(2))) }
        guard Int(id) != nil else { throw ToolError("swper can only open messages that search_mail returned. Search for it first.") }
        let v = try runMail(["read", id])
        if v is NSNull { throw ToolError("That message is no longer in Mail.") }
        return v
    }

    /// Runs a read-only helper and returns its output ("ERROR <text>" on failure when withStatus).
    func runQuiet(_ exe: String, _ args: [String], timeout: Double, withStatus: Bool = false) -> String {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = args
        let out = Pipe(), err = Pipe()
        p.standardOutput = out; p.standardError = err; p.standardInput = FileHandle.nullDevice
        var data = Data(), edata = Data()
        let l = NSLock()
        out.fileHandleForReading.readabilityHandler = { h in let c = h.availableData; l.lock(); if data.count < 4_000_000 { data.append(c) }; l.unlock() }
        err.fileHandleForReading.readabilityHandler = { h in let c = h.availableData; l.lock(); if edata.count < 100_000 { edata.append(c) }; l.unlock() }
        do { try p.run() } catch { return withStatus ? "ERROR could not start" : "" }
        let until = Date().addingTimeInterval(timeout)
        while p.isRunning && Date() < until { Thread.sleep(forTimeInterval: 0.05) }
        if p.isRunning { p.terminate() }
        p.waitUntilExit()
        out.fileHandleForReading.readabilityHandler = nil; err.fileHandleForReading.readabilityHandler = nil
        l.lock(); data.append(out.fileHandleForReading.readDataToEndOfFile()); edata.append(err.fileHandleForReading.readDataToEndOfFile()); l.unlock()
        let s = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        if withStatus && p.terminationStatus != 0 { return "ERROR " + String(decoding: edata, as: UTF8.self) }
        return s
    }
}

struct ToolError: LocalizedError {
    let message: String
    init(_ m: String) { message = m }
    var errorDescription: String? { message }
}

// MARK: - Gmail (read-only, off until the person connects it)
// The one part of swper that goes online, and only after the person clicks "Connect Gmail" and
// signs in to Google in their own browser. Everything happens here in the shell: the page's
// Content-Security-Policy still allows only 127.0.0.1, and the page never sees a Google token.
// - Sign-in: OAuth 2.0 for installed apps, with PKCE and a one-shot listener on 127.0.0.1.
// - Scope: gmail.readonly. swper has no code that sends, deletes, labels or changes mail.
// - The refresh token lives in the login Keychain; Disconnect revokes it at Google and deletes it.
// - The OAuth client comes from SWPER_GOOGLE_CLIENT_ID / SWPER_GOOGLE_CLIENT_SECRET (env, or
//   Info.plist keys written by scripts/build_app.sh). Without one, Connect explains that this
//   build has no Google sign-in. A desktop client's "secret" is not secret (Google says so).

enum Keychain {
    static let service = "org.swper.gmail"
    static func get(_ account: String) -> String? {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account, kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }
    @discardableResult static func set(_ account: String, _ value: String) -> Bool {
        delete(account)
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account, kSecValueData as String: Data(value.utf8),
                                kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }
    static func delete(_ account: String) {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
        SecItemDelete(q as CFDictionary)
    }
}

/// Waits for Google to send the browser back to http://127.0.0.1:<port>/?code=…, answers with a
/// short "you can close this tab" page, and hands over the query. Listens on loopback only.
final class LoopbackCatcher {
    private let listener: NWListener
    private let got = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var query: [String: String]?

    init() throws {
        let p = NWParameters.tcp
        p.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: p)
    }

    func start() throws -> UInt16 {
        let ready = DispatchSemaphore(value: 0)
        var failure: Error?
        listener.stateUpdateHandler = { st in
            switch st {
            case .ready: ready.signal()
            case .failed(let e): failure = e; ready.signal()
            default: break
            }
        }
        listener.newConnectionHandler = { [weak self] c in self?.handle(c) }
        listener.start(queue: .global(qos: .userInitiated))
        if ready.wait(timeout: .now() + 5) == .timedOut || failure != nil { listener.cancel(); throw ToolError("Couldn't start Google sign-in on this Mac.") }
        guard let port = listener.port?.rawValue else { listener.cancel(); throw ToolError("Couldn't start Google sign-in on this Mac.") }
        return port
    }

    private func handle(_ c: NWConnection) {
        c.start(queue: .global(qos: .userInitiated))
        c.receive(minimumIncompleteLength: 1, maximumLength: 16384) { [weak self] data, _, _, _ in
            let req = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
            let parts = (req.components(separatedBy: "\r\n").first ?? "").split(separator: " ")
            var q: [String: String]?
            if parts.count >= 2, parts[0] == "GET", let comps = URLComponents(string: "http://127.0.0.1" + parts[1]), comps.path == "/" || comps.path.isEmpty {
                var d: [String: String] = [:]
                for i in comps.queryItems ?? [] { d[i.name] = i.value ?? "" }
                if d["code"] != nil || d["error"] != nil { q = d }
            }
            let ok = q?["code"] != nil
            let msg = ok ? "<h2>swper is connected to Gmail.</h2><p>You can close this tab and go back to swper.</p>"
                         : "<h2>Gmail wasn't connected.</h2><p>You can close this tab and try again in swper.</p>"
            let body = "<!doctype html><meta charset=utf-8><title>swper</title><body style=\"font:16px -apple-system,sans-serif;margin:4em;color:#222\">\(msg)</body>"
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n" + body
            c.send(content: Data(resp.utf8), completion: .contentProcessed { _ in c.cancel() })
            if let q = q, let self = self { self.lock.lock(); let first = self.query == nil; if first { self.query = q }; self.lock.unlock(); if first { self.got.signal() } }
        }
    }

    /// The query Google sent back, or nil on timeout or cancel.
    func wait(timeout: Double) -> [String: String]? {
        _ = got.wait(timeout: .now() + timeout)
        listener.cancel()
        lock.lock(); defer { lock.unlock() }
        return query
    }
    func cancel() { got.signal() }
}

final class Gmail {
    static let scope = "https://www.googleapis.com/auth/gmail.readonly"
    static let api = "https://gmail.googleapis.com/gmail/v1/users/me/"
    let clientID: String, clientSecret: String
    private let lock = NSLock()
    private var accessToken: String?
    private var accessExpiry = Date.distantPast
    private var catcher: LoopbackCatcher?

    init() {
        let env = ProcessInfo.processInfo.environment
        let info = Bundle.main.infoDictionary ?? [:]
        clientID = env["SWPER_GOOGLE_CLIENT_ID"] ?? info["SwperGoogleClientID"] as? String ?? ""
        clientSecret = env["SWPER_GOOGLE_CLIENT_SECRET"] ?? info["SwperGoogleClientSecret"] as? String ?? ""
    }

    var configured: Bool { !clientID.isEmpty }
    var connected: Bool { Keychain.get("refresh_token") != nil }
    var email: String { UserDefaults.standard.string(forKey: "SwperGmailEmail") ?? "" }
    func status() -> [String: Any] { ["configured": configured, "connected": connected, "email": email] }

    // ---- sign-in ----

    static func b64url(_ d: Data) -> String {
        d.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }
    static func random(_ n: Int) -> String {
        var b = [UInt8](repeating: 0, count: n)
        _ = SecRandomCopyBytes(kSecRandomDefault, n, &b)
        return b64url(Data(b))
    }

    /// Opens Google's sign-in page in the person's browser and waits (up to 5 minutes) for it to come back.
    func connect() throws -> [String: Any] {
        guard configured else {
            throw ToolError("This copy of swper has no Google sign-in set up. Whoever built it needs to add a Google OAuth client (SWPER_GOOGLE_CLIENT_ID); see the README.")
        }
        let c = try LoopbackCatcher()
        lock.lock()
        if catcher != nil { lock.unlock(); throw ToolError("Google sign-in is already open in your browser.") }
        catcher = c
        lock.unlock()
        defer { lock.lock(); catcher = nil; lock.unlock() }
        let port = try c.start()
        let verifier = Gmail.random(48)
        let challenge = Gmail.b64url(Data(SHA256.hash(data: Data(verifier.utf8))))
        let state = Gmail.random(16)
        let redirect = "http://127.0.0.1:\(port)"
        var u = URLComponents(string: "https://accounts.google.com/o/oauth2/v2/auth")!
        u.queryItems = [
            .init(name: "client_id", value: clientID), .init(name: "redirect_uri", value: redirect),
            .init(name: "response_type", value: "code"), .init(name: "scope", value: Gmail.scope),
            .init(name: "code_challenge", value: challenge), .init(name: "code_challenge_method", value: "S256"),
            .init(name: "state", value: state), .init(name: "access_type", value: "offline"), .init(name: "prompt", value: "consent"),
        ]
        DispatchQueue.main.async { NSWorkspace.shared.open(u.url!) }
        guard let q = c.wait(timeout: 300) else { throw ToolError("Gmail wasn't connected. The sign-in was closed or took too long.") }
        if q["error"] != nil { throw ToolError("Gmail wasn't connected. Google said: \(q["error"]!).") }
        guard q["state"] == state, let code = q["code"] else { throw ToolError("Gmail wasn't connected: the sign-in answer didn't match. Try again.") }
        var f = ["code": code, "client_id": clientID, "redirect_uri": redirect, "grant_type": "authorization_code", "code_verifier": verifier]
        if !clientSecret.isEmpty { f["client_secret"] = clientSecret }
        let (st, j) = try post("https://oauth2.googleapis.com/token", f)
        guard st == 200, let access = j["access_token"] as? String else { throw ToolError("Google didn't finish the sign-in: \(j["error_description"] ?? j["error"] ?? st).") }
        guard let refresh = j["refresh_token"] as? String else { throw ToolError("Google didn't give swper lasting access. Try Connect Gmail again.") }
        guard Keychain.set("refresh_token", refresh) else { throw ToolError("swper couldn't save the Gmail sign-in in the Keychain.") }
        lock.lock(); accessToken = access; accessExpiry = Date().addingTimeInterval((j["expires_in"] as? Double ?? 3600)); lock.unlock()
        if let p = try? get("profile", []), let e = p["emailAddress"] as? String { UserDefaults.standard.set(e, forKey: "SwperGmailEmail") }
        return status()
    }

    func cancelConnect() { lock.lock(); let c = catcher; lock.unlock(); c?.cancel() }

    /// Revokes the token at Google (best effort) and forgets it here.
    func disconnect() -> [String: Any] {
        if let t = Keychain.get("refresh_token") { _ = try? post("https://oauth2.googleapis.com/revoke", ["token": t]) }
        Keychain.delete("refresh_token")
        UserDefaults.standard.removeObject(forKey: "SwperGmailEmail")
        lock.lock(); accessToken = nil; accessExpiry = .distantPast; lock.unlock()
        return status()
    }

    // ---- HTTP ----

    static func formEncode(_ d: [String: String]) -> Data {
        let ok = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-._~"))
        return Data(d.map { "\($0.key)=\($0.value.addingPercentEncoding(withAllowedCharacters: ok) ?? "")" }.joined(separator: "&").utf8)
    }

    func send(_ req: URLRequest) throws -> (Int, [String: Any]) {
        var r = req; r.timeoutInterval = 30
        let done = DispatchSemaphore(value: 0)
        var out: (Int, Data)?
        var failure: Error?
        URLSession.shared.dataTask(with: r) { d, resp, e in
            if let e = e { failure = e } else { out = ((resp as? HTTPURLResponse)?.statusCode ?? 0, d ?? Data()) }
            done.signal()
        }.resume()
        done.wait()
        if let e = failure { throw ToolError("Couldn't reach Gmail. Is this Mac online? (\(e.localizedDescription))") }
        let (code, data) = out!
        return (code, (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:])
    }

    func post(_ url: String, _ form: [String: String]) throws -> (Int, [String: Any]) {
        var r = URLRequest(url: URL(string: url)!)
        r.httpMethod = "POST"
        r.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        r.httpBody = Gmail.formEncode(form)
        return try send(r)
    }

    func token() throws -> String {
        lock.lock()
        if let t = accessToken, accessExpiry > Date().addingTimeInterval(60) { lock.unlock(); return t }
        lock.unlock()
        guard let refresh = Keychain.get("refresh_token") else { throw ToolError("Gmail isn't connected. The person can connect it with the Connect Gmail button.") }
        var f = ["refresh_token": refresh, "client_id": clientID, "grant_type": "refresh_token"]
        if !clientSecret.isEmpty { f["client_secret"] = clientSecret }
        let (st, j) = try post("https://oauth2.googleapis.com/token", f)
        if st == 400 || st == 401, (j["error"] as? String) == "invalid_grant" {
            Keychain.delete("refresh_token")
            throw ToolError("swper's access to Gmail expired or was removed. The person can connect Gmail again with the Connect Gmail button.")
        }
        guard st == 200, let t = j["access_token"] as? String else { throw ToolError("Gmail sign-in failed (\(j["error"] ?? st)).") }
        lock.lock(); accessToken = t; accessExpiry = Date().addingTimeInterval(j["expires_in"] as? Double ?? 3600); lock.unlock()
        return t
    }

    func get(_ path: String, _ items: [URLQueryItem]) throws -> [String: Any] {
        var u = URLComponents(string: Gmail.api + path)!
        if !items.isEmpty { u.queryItems = items }
        for attempt in 0..<2 {
            var r = URLRequest(url: u.url!)
            r.setValue("Bearer " + (try token()), forHTTPHeaderField: "Authorization")
            let (st, j) = try send(r)
            if st == 200 { return j }
            if st == 401 && attempt == 0 { lock.lock(); accessToken = nil; lock.unlock(); continue }
            if st == 404 { throw ToolError("That message is no longer in Gmail.") }
            let msg = ((j["error"] as? [String: Any])?["message"] as? String) ?? "HTTP \(st)"
            throw ToolError("Gmail answered with an error: \(msg)")
        }
        throw ToolError("Gmail sign-in failed.")
    }

    // ---- reading mail ----

    /// Gmail search words: letters, digits and the few marks Gmail's own operators use
    /// (from:amazon, has:attachment). Search is read-only whatever the words are.
    static func queryWords(_ q: String) -> [String] {
        let ok = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "@.-_:"))
        return q.components(separatedBy: .whitespacesAndNewlines)
            .map { String($0.unicodeScalars.filter { ok.contains($0) }) }
            .filter { !$0.isEmpty }.prefix(8).map { $0 }
    }

    static func header(_ msg: [String: Any], _ name: String) -> String {
        let hs = (msg["payload"] as? [String: Any])?["headers"] as? [[String: Any]] ?? []
        return hs.first { ($0["name"] as? String)?.lowercased() == name.lowercased() }?["value"] as? String ?? ""
    }
    static func date(_ msg: [String: Any]) -> String {
        guard let ms = Double(msg["internalDate"] as? String ?? "") else { return "" }
        return ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: ms / 1000))
    }

    /// Newest first, like Apple Mail search. Spam and trash are left out (Gmail's default).
    func search(_ query: String, limit: Int, days: Int) throws -> [[String: Any]] {
        var ws = Gmail.queryWords(query)
        if days > 0 { ws.append("newer_than:\(min(days, 3650))d") }
        if ws.isEmpty { throw ToolError("Give one or two words to search for.") }
        let list = try get("messages", [.init(name: "q", value: ws.joined(separator: " ")), .init(name: "maxResults", value: String(max(1, min(30, limit))))])
        let ids = (list["messages"] as? [[String: Any]] ?? []).compactMap { $0["id"] as? String }
        var out = [[String: Any]?](repeating: nil, count: ids.count)
        let l = NSLock()
        DispatchQueue.concurrentPerform(iterations: ids.count) { i in
            guard let m = try? get("messages/" + ids[i], [.init(name: "format", value: "metadata"),
                                                         .init(name: "metadataHeaders", value: "From"), .init(name: "metadataHeaders", value: "Subject")]) else { return }
            let sent = (m["labelIds"] as? [String] ?? []).contains("SENT")
            let row: [String: Any] = ["id": "g:" + ids[i], "from": Gmail.header(m, "From"), "subject": Gmail.header(m, "Subject"),
                                      "date": Gmail.date(m), "mailbox": sent ? "Gmail Sent" : "Gmail"]
            l.lock(); out[i] = row; l.unlock()
        }
        return out.compactMap { $0 }.sorted { ($0["date"] as? String ?? "") > ($1["date"] as? String ?? "") }
    }

    static func decode(_ s: String) -> String {
        var b = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while b.count % 4 != 0 { b += "=" }
        return Data(base64Encoded: b).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
    /// The plain-text body, or the HTML body with tags taken out.
    static func bodyText(_ part: [String: Any]) -> String {
        func find(_ p: [String: Any], _ type: String) -> String? {
            if (p["mimeType"] as? String ?? "").lowercased() == type, let d = (p["body"] as? [String: Any])?["data"] as? String { return decode(d) }
            for c in p["parts"] as? [[String: Any]] ?? [] { if let t = find(c, type) { return t } }
            return nil
        }
        if let t = find(part, "text/plain"), !t.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return t }
        guard var h = find(part, "text/html") else { return "" }
        for (pat, rep) in [("(?is)<(script|style|head)[^>]*>.*?</\\1>", ""), ("(?i)<br\\s*/?>|</(p|div|tr|li|h[1-6])>", "\n"), ("(?s)<[^>]+>", ""),
                           ("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("[ \\t]+", " "), ("\\n\\s*\\n+", "\n\n")] {
            h = h.replacingOccurrences(of: pat, with: rep, options: .regularExpression)
        }
        return h.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func read(_ id: String) throws -> [String: Any] {
        let m = try get("messages/" + id, [.init(name: "format", value: "full")])
        return ["from": Gmail.header(m, "From"), "to": Gmail.header(m, "To"), "subject": Gmail.header(m, "Subject"),
                "date": Gmail.date(m), "body": String(Gmail.bodyText(m["payload"] as? [String: Any] ?? [:]).prefix(30000))]
    }
}

// MARK: - App

// MARK: - Overnight jobs

/// One overnight job: a git worktree on its own branch, tools rooted there, and the Mac kept awake.
final class OvernightJob {
    let id: String, branch: String, folder: URL, work: URL, repo: Tools
    let tools = Tools()
    var activity: NSObjectProtocol?

    init(repo: Tools) throws {
        guard let root = repo.root else { throw ToolError("Open a project folder first.") }
        if let problem = repo.repoProblem() { throw ToolError("Overnight jobs need a git repository: \(problem)") }
        let f = DateFormatter(); f.dateFormat = "yyyyMMdd-HHmm"
        id = f.string(from: Date())
        branch = "swper/night-\(id)"
        folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("swper/jobs/\(root.lastPathComponent)-\(id)")
        work = folder.appendingPathComponent("work")
        self.repo = repo
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let r = repo.git(["worktree", "add", "-q", "-b", branch, work.path, "HEAD"], timeout: 300)
        if r.code != 0 { throw ToolError("Couldn't set up the job's branch: \(r.output.prefix(300))") }
        tools.root = work.standardizedFileURL.resolvingSymlinksInPath()
        tools.lowPriority = true
        activity = ProcessInfo.processInfo.beginActivity(options: [.idleSystemSleepDisabled, .suddenTerminationDisabled],
                                                         reason: "swper is working on an overnight job")
    }

    var uncommittedInProject: Bool { !repo.git(["status", "--porcelain"]).output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    static var onBattery: Bool {
        let r = Tools().runProcess("/usr/bin/pmset", ["-g", "batt"], cwd: URL(fileURLWithPath: "/"), timeout: 5)
        return r.output.contains("Battery Power")
    }
    var topFiles: [String] { (try? FileManager.default.contentsOfDirectory(atPath: work.path)) ?? [] }

    /// Commits what the job changed on its branch, saves the report, lets the Mac sleep again.
    func finish(task: String, report: String) -> [String: Any] {
        let t = tools
        let changed = !t.git(["status", "--porcelain"]).output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        var stat = "(no changes)"
        if changed {
            _ = t.git(["add", "-A"])
            _ = t.git(["-c", "user.name=swper", "-c", "user.email=swper@localhost", "commit", "-q", "-m", "swper overnight job: \(task.prefix(60))"])
            stat = t.git(["diff", "--stat", "HEAD~1", "HEAD"]).output
        }
        let md = "# Morning report\n\n**Task:** \(task)\n**Branch:** \(branch)\n\n\(report)\n\n---\n```\n\(stat)\n```\n"
        let reportURL = folder.appendingPathComponent("REPORT.md")
        try? md.write(to: reportURL, atomically: true, encoding: .utf8)
        if let a = activity { ProcessInfo.processInfo.endActivity(a); activity = nil }
        return ["changed": changed, "stat": stat, "branch": branch, "report": reportURL.path]
    }

    /// Keep: the branch stays in the project for the person to look at or merge. Discard: gone.
    func close(keep: Bool) {
        if let a = activity { ProcessInfo.processInfo.endActivity(a); activity = nil }
        _ = repo.git(["worktree", "remove", "--force", work.path], timeout: 120)
        if !keep { _ = repo.git(["branch", "-D", branch]) }
    }

    func diff() -> String { tools.capOutput(tools.git(["show", "--stat", "--patch", "HEAD"]).output) }
}

/// Development only (SWPER_WEB set): watches the web folder and reloads the page when a file changes.
/// A stylesheet change swaps the CSS in place; any other change saves the chat and reloads the page.
final class WebWatcher {
    let dir: URL
    var stamps: [String: Date] = [:]
    var timer: Timer?
    let onChange: (_ cssOnly: Bool, _ names: [String]) -> Void

    init(dir: URL, onChange: @escaping (Bool, [String]) -> Void) {
        self.dir = dir; self.onChange = onChange
        stamps = scan()
        timer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] _ in self?.tick() }
    }

    func scan() -> [String: Date] {
        var out: [String: Date] = [:]
        let names = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
        for n in names where ["js", "css", "html"].contains((n as NSString).pathExtension) {
            if let d = (try? FileManager.default.attributesOfItem(atPath: dir.appendingPathComponent(n).path))?[.modificationDate] as? Date { out[n] = d }
        }
        return out
    }

    func tick() {
        let now = scan()
        let changed = Set(now.keys).union(stamps.keys).filter { now[$0] != stamps[$0] }.sorted()
        stamps = now
        if changed.isEmpty { return }
        onChange(changed.allSatisfy { $0.hasSuffix(".css") }, changed)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, WKScriptMessageHandlerWithReply, WKNavigationDelegate, WKUIDelegate {
    var window: NSWindow!
    var web: WKWebView!
    var webWatcher: WebWatcher?
    /// Development only: whether swper is mid-reply or on an overnight job (the page says so), and
    /// web files that changed meanwhile. SWPER_DEV_BUSY_FILE exists while busy, so scripts/dev.sh
    /// can hold a restart too.
    var pageBusy = false
    var reloadPending = Set<String>()
    static let chatFile = (ProcessInfo.processInfo.environment["SWPER_CHAT_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
        ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("swper/chat", isDirectory: true))
        .appendingPathComponent("current.json")
    static var historyDir: URL { chatFile.deletingLastPathComponent().appendingPathComponent("history", isDirectory: true) }
    /// A chat id as a safe file name (letters, digits and dashes), or nil.
    static func chatId(_ v: Any?) -> String? {
        let id = (v as? String ?? "").filter { $0.isLetter || $0.isNumber || $0 == "-" }
        return id.isEmpty || id.count > 80 ? nil : id
    }
    /// Folders the person picked with Open project folder; a past chat may reopen only these.
    static func rememberProject(_ path: String) {
        var list = (UserDefaults.standard.stringArray(forKey: "SwperProjects") ?? []).filter { $0 != path }
        list.insert(path, at: 0)
        UserDefaults.standard.set(Array(list.prefix(50)), forKey: "SwperProjects")
    }
    static let devBusyFile = ProcessInfo.processInfo.environment["SWPER_DEV_BUSY_FILE"].map { URL(fileURLWithPath: $0) }

    func setDevBusy(_ busy: Bool) {
        pageBusy = busy
        if let f = AppDelegate.devBusyFile {
            if busy { FileManager.default.createFile(atPath: f.path, contents: Data("busy\n".utf8)) }
            else { try? FileManager.default.removeItem(at: f) }
        }
        if !busy && !reloadPending.isEmpty { devReload() }
    }

    func devReload() {
        reloadPending = []
        let web = self.web!
        web.evaluateJavaScript("window.swperBeforeReload && window.swperBeforeReload()") { _, _ in web.reload() }
    }
    var signalSources: [DispatchSourceSignal] = []
    var server = ModelServer()
    let tools = Tools()
    var job: OvernightJob?
    let personal = PersonalData()
    let installer = ModelInstaller()
    let updater = Updater()
    var quickMode = false          // answering with the small model while the full one copies
    var starting: ModelServer?     // the full model's server while it loads (stopped if swper quits)

    func applicationDidFinishLaunching(_ note: Notification) {
        // Quit properly on SIGTERM, SIGHUP or SIGINT (kill, a closed Terminal window, scripts/dev.sh
        // restarting the app), so the model server stops too instead of being left running.
        for sig in [SIGTERM, SIGHUP, SIGINT] {
            signal(sig, SIG_IGN)
            let src = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            src.setEventHandler { NSApp.terminate(nil) }
            src.resume()
            signalSources.append(src)
        }
        buildMenu()
        showWindow()
        updater.app = self
        updater.start()
        // Everything slow happens after the window is up; the page shows the progress.
        DispatchQueue.global(qos: .userInitiated).async {
            // Not a failure: this Mac can't run swper yet. The page says so calmly, with no report button.
            if let problem = self.server.hardware.problem { self.installer.set("unsupported", problem); return }
            // First launch: answer with the small model right away, copy the full one behind it
            // (on a big Mac: the 9B, then the big one).
            if self.installer.readyModel() == nil, let (first, next) = self.installer.standIn() {
                do {
                    // The small model needs little context to be useful, and less memory leaves
                    // the Mac responsive while the full model copies.
                    let small = URL(fileURLWithPath: first).lastPathComponent == self.installer.quick?.file
                    try self.server.start(model: first, ctx: small ? 32768 : 0)
                    self.quickMode = true
                    self.installer.set("ready")
                } catch { self.installer.set("failed", "swper couldn't start. Opening it again usually fixes this.|\(error.localizedDescription)"); return }
                _ = self.server.waitHealthy(timeout: 120)   // don't slow the first answer with a big copy
                for e in next {
                    guard let path = self.installer.prepare(e, background: true) else { return }
                    self.installer.offer(path)
                    // Tell the page now: a hidden window's timers are throttled, so its poll can stall.
                    DispatchQueue.main.async { self.web.evaluateJavaScript("window.swperUpgradeReady && window.swperUpgradeReady()") }
                }
                return
            }
            guard let model = self.installer.prepare() else { return }
            self.installer.removeQuick()   // left over if swper quit before switching last time
            do { try self.server.start(model: model); self.installer.set("ready") }
            catch { self.installer.set("failed", "swper couldn't start. Opening it again usually fixes this.|\(error.localizedDescription)") }
        }
    }

    /// Moves up to the better model that's ready; the page calls this between turns. With memory
    /// to spare for both, the new server loads while the old one still answers; otherwise (16 GB
    /// Macs, or a big model) the old one stops first. Replies once the new one answers /health.
    func switchToFull() throws -> [String: Any] {
        guard quickMode, let full = installer.takeOffer() else { return configDict() }
        let next = ModelServer()
        let size = { (p: String?) in Double(p.flatMap { self.installer.fileSize(URL(fileURLWithPath: $0)) } ?? 0) / 1e9 }
        let overlap = size(server.modelPath) + size(full) + 4 <= Double(server.hardware.memoryGB) * 0.7
        if !overlap { server.stopAndWait() }
        starting = next
        defer { starting = nil }
        try next.start(model: full)
        guard next.waitHealthy() else {
            next.stop()
            throw ToolError("The full model did not start. Details are in \(next.logURL.path)")
        }
        let old = server
        server = next
        quickMode = !installer.isFinal(full)   // the 9B, with the big model still on its way
        if overlap { old.stop() }
        if !quickMode { installer.removeQuick() }
        return configDict()
    }

    func configDict() -> [String: Any] {
        [
            "port": server.port, "key": server.apiKey,
            "running": server.isRunning, "log": server.logURL.path,
            "memoryGB": server.hardware.memoryGB, "context": server.contextSize,
            "model": server.modelPath.map { URL(fileURLWithPath: $0).deletingPathExtension().lastPathComponent } ?? "",
            "quick": quickMode,
            "tier": server.hardware.tier,
            "version": Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev",
            "os": ProcessInfo.processInfo.operatingSystemVersionString,
            "canReport": AppDelegate.issuesURL != nil,
            "dev": webWatcher != nil,
            "edition": (Bundle.main.infoDictionary?["SwperEdition"] as? String) == "dev" ? "dev" : "release",
        ]
    }

    /// Where "Report a problem" files issues: SWPER_ISSUES_URL, or the SwperIssuesURL that
    /// scripts/build_app.sh writes (the repository's own issues page). Only https.
    static var issuesURL: URL? {
        let s = ProcessInfo.processInfo.environment["SWPER_ISSUES_URL"] ?? Bundle.main.infoDictionary?["SwperIssuesURL"] as? String ?? ""
        guard let u = URL(string: s), u.scheme == "https" else { return nil }
        return u
    }

    /// Chat exports and bug reports go here, on this Mac only.
    static var reportsDir: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("swper/reports")
    }
    static func safeName(_ s: String) -> String {
        let n = String(s.unicodeScalars.filter { CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_.")).contains($0) })
        return n.isEmpty || n.hasPrefix(".") ? "swper-chat.md" : String(n.prefix(80))
    }

    func showWindow() {

        let config = WKWebViewConfiguration()
        config.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "swper")
        web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = self
        web.uiDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        if ProcessInfo.processInfo.environment["SWPER_DEBUG"] != nil, #available(macOS 13.3, *) { web.isInspectable = true }

        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 760),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                          backing: .buffered, defer: false)
        window.title = "swper"
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 640, height: 480)
        window.contentView = web
        window.center()
        window.setFrameAutosaveName("SwperMain")
        window.makeKeyAndOrderFront(nil)

        let devWeb = ProcessInfo.processInfo.environment["SWPER_WEB"].map { URL(fileURLWithPath: $0).standardizedFileURL }
        let webDir = devWeb ?? Bundle.main.resourceURL!.appendingPathComponent("web")
        web.loadFileURL(webDir.appendingPathComponent("index.html"), allowingReadAccessTo: webDir)
        if let dir = devWeb {
            // Live editing: the page reloads itself when a file in the web folder changes.
            window.title = "swper (dev: \(dir.deletingLastPathComponent().lastPathComponent))"
            setDevBusy(false)
            webWatcher = WebWatcher(dir: dir) { [weak self] cssOnly, names in
                guard let self = self else { return }
                if cssOnly && !self.pageBusy {
                    NSLog("swper dev: \(names.joined(separator: ", ")) changed, swapping styles")
                    self.web.evaluateJavaScript("document.querySelectorAll('link[rel=stylesheet]').forEach(l => { l.href = l.href.split('?')[0] + '?' + Date.now(); })")
                } else if self.pageBusy {
                    // swper is mid-reply or on an overnight job, and that work lives in the page:
                    // reloading now would end it, and a bad style change could hide the page it's
                    // working in. Apply either when the page says it's idle.
                    let first = self.reloadPending.isEmpty
                    self.reloadPending.formUnion(names)
                    if first { NSLog("swper dev: \(names.joined(separator: ", ")) changed, reloading when swper is idle") }
                    let list = self.reloadPending.sorted().joined(separator: ", ")
                    self.web.evaluateJavaScript("window.swperReloadPending && window.swperReloadPending(\(String(reflecting: list)))")
                } else {
                    NSLog("swper dev: \(names.joined(separator: ", ")) changed, reloading")
                    self.devReload()
                }
            }
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ note: Notification) {
        if let f = AppDelegate.devBusyFile { try? FileManager.default.removeItem(at: f) }
        server.stop(); starting?.stop()
        updater.install(relaunch: false)   // a verified update waiting: install it on the way out, like Claude
    }

    /// Answer to "Check for Updates…" from the menu.
    func updateAlert(_ st: [String: Any]) {
        let a = NSAlert()
        let msg = st["message"] as? String ?? ""
        switch st["state"] as? String ?? "" {
        case "ready":
            a.messageText = "swper \(st["version"] ?? "") is ready"
            a.informativeText = (st["notes"] as? String).map { $0.isEmpty ? "" : $0 + "\n\n" } ?? ""
            a.informativeText += "Relaunch now to update. It also installs the next time you quit."
            a.addButton(withTitle: "Relaunch to Update"); a.addButton(withTitle: "Later")
            if a.runModal() == .alertFirstButtonReturn { relaunchToUpdate() }
            return
        case "checking", "downloading": a.messageText = "swper is getting an update"; a.informativeText = "It will offer to relaunch when it's ready."
        case "current": a.messageText = "You're up to date"; a.informativeText = msg
        case "off": a.messageText = "swper can't update itself here"; a.informativeText = msg
        default: a.messageText = "Couldn't check for updates"; a.informativeText = msg.isEmpty ? "Try again later." : msg
        }
        a.runModal()
    }

    func relaunchToUpdate() {
        if updater.install(relaunch: true) { NSApp.terminate(nil) }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }

    // Open external links in the user's browser, never inside the app.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        if let url = action.request.url, url.scheme == "http" || url.scheme == "https", action.navigationType == .linkActivated {
            NSWorkspace.shared.open(url); decisionHandler(.cancel); return
        }
        decisionHandler(url_isLocal(action.request.url) ? .allow : .cancel)
    }
    private func url_isLocal(_ u: URL?) -> Bool { u?.isFileURL ?? false || u?.scheme == "about" }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
        let a = NSAlert(); a.messageText = message; a.addButton(withTitle: "OK"); a.addButton(withTitle: "Cancel")
        completionHandler(a.runModal() == .alertFirstButtonReturn)
    }

    func userContentController(_ ucc: WKUserContentController, didReceive message: WKScriptMessage, replyHandler: @escaping (Any?, String?) -> Void) {
        guard let body = message.body as? [String: Any], let op = body["op"] as? String else { replyHandler(nil, "bad message"); return }
        let a = body["args"] as? [String: Any] ?? [:]
        let reply: (Result<Any, Error>) -> Void = { r in
            DispatchQueue.main.async {
                switch r {
                case .success(let v): replyHandler(v, nil)
                case .failure(let e): replyHandler(nil, e.localizedDescription)
                }
            }
        }
        switch op {
        case "status":
            reply(.success(installer.snapshot()))
        case "devBusy":
            if webWatcher != nil { setDevBusy(a["busy"] as? Bool ?? false) }
            reply(.success(true))
        case "restartModel":
            DispatchQueue.global(qos: .userInitiated).async {
                do { try self.server.restart(); reply(.success(true)) } catch { reply(.failure(error)) }
            }
        case "config":
            reply(.success(configDict()))
        case "switchModel":
            DispatchQueue.global(qos: .userInitiated).async {
                do { reply(.success(try self.switchToFull())) } catch { reply(.failure(error)) }
            }
        case "foundFile":
            personal.foundFile(a["path"] as? String ?? "", action: a["action"] as? String ?? "") { reply($0) }
        case "calendar":
            personal.calendar(from: a["from"] as? String ?? "", to: a["to"] as? String ?? "", query: a["query"] as? String ?? "") { reply($0) }
        case "pickFolder":
            let panel = NSOpenPanel()
            panel.canChooseDirectories = true; panel.canChooseFiles = false; panel.prompt = "Open Project"
            panel.message = "Choose a project folder. swper can read and change files only inside it."
            panel.beginSheetModal(for: window) { resp in
                guard resp == .OK, let url = panel.url else { reply(.success(NSNull())); return }
                self.tools.root = url.standardizedFileURL.resolvingSymlinksInPath()
                UserDefaults.standard.set(self.tools.root!.path, forKey: "SwperLastProject")
                AppDelegate.rememberProject(self.tools.root!.path)
                reply(.success(["path": self.tools.root!.path, "name": url.lastPathComponent]))
            }
        case "reopenFolder":
            // After a crash or restart, or opening a past chat: reopen a folder, but only one the person
            // picked themselves with Open project folder (the page can't name any other folder).
            let want = a["path"] as? String ?? ""
            var isDir: ObjCBool = false
            let known = (UserDefaults.standard.stringArray(forKey: "SwperProjects") ?? []) + [UserDefaults.standard.string(forKey: "SwperLastProject") ?? ""]
            guard !want.isEmpty, known.contains(want),
                  FileManager.default.fileExists(atPath: want, isDirectory: &isDir), isDir.boolValue else { reply(.success(NSNull())); return }
            tools.root = URL(fileURLWithPath: want).standardizedFileURL.resolvingSymlinksInPath()
            UserDefaults.standard.set(tools.root!.path, forKey: "SwperLastProject")
            reply(.success(["path": tools.root!.path, "name": tools.root!.lastPathComponent]))
        // ---- The chat on screen, saved after every step so a crash or kill doesn't lose it ----
        // Only the current chat is kept: New chat replaces it, and it never leaves this Mac.
        case "saveChat":
            do {
                try FileManager.default.createDirectory(at: AppDelegate.chatFile.deletingLastPathComponent(), withIntermediateDirectories: true)
                let data = a["data"] as? String ?? ""
                try data.write(to: AppDelegate.chatFile, atomically: true, encoding: .utf8)
                try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: AppDelegate.chatFile.path)
                // Chat history: a chat with at least one exchange is also kept under its id, with a
                // small summary file (title, time, project) so the list loads without reading whole chats.
                if let id = AppDelegate.chatId(a["id"]), let meta = a["meta"] as? String {
                    let dir = AppDelegate.historyDir
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                    for (name, text) in [(id + ".json", data), (id + ".meta.json", meta)] {
                        let f = dir.appendingPathComponent(name)
                        try text.write(to: f, atomically: true, encoding: .utf8)
                        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: f.path)
                    }
                }
                reply(.success(true))
            } catch { reply(.failure(error)) }
        case "saveTranscript":
            // One Markdown file per chat, rewritten after each reply. Readable only by this user.
            let id = (a["id"] as? String ?? "").filter { $0.isLetter || $0.isNumber || $0 == "-" }
            guard !id.isEmpty else { reply(.failure(ToolError("no chat id"))); return }
            do {
                let dir = AppDelegate.chatFile.deletingLastPathComponent().appendingPathComponent("transcripts", isDirectory: true)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                let file = dir.appendingPathComponent(id + ".md")
                try (a["content"] as? String ?? "").write(to: file, atomically: true, encoding: .utf8)
                try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
                reply(.success(file.path))
            } catch { reply(.failure(error)) }
        case "listChats":
            let dir = AppDelegate.historyDir
            let names = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
            var list: [[String: Any]] = []
            for n in names where n.hasSuffix(".meta.json") {
                guard let d = FileManager.default.contents(atPath: dir.appendingPathComponent(n).path),
                      let m = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { continue }
                list.append(m)
            }
            list.sort { ($0["savedAt"] as? String ?? "") > ($1["savedAt"] as? String ?? "") }
            reply(.success(Array(list.prefix(300))))
        case "openChat":
            guard let id = AppDelegate.chatId(a["id"]) else { reply(.success(NSNull())); return }
            reply(.success((try? String(contentsOf: AppDelegate.historyDir.appendingPathComponent(id + ".json"), encoding: .utf8)) ?? NSNull()))
        case "deleteChat":
            // Removes a chat for good: its history files and its transcript.
            guard let id = AppDelegate.chatId(a["id"]) else { reply(.failure(ToolError("no chat id"))); return }
            let base = AppDelegate.chatFile.deletingLastPathComponent()
            for f in [AppDelegate.historyDir.appendingPathComponent(id + ".json"), AppDelegate.historyDir.appendingPathComponent(id + ".meta.json"),
                      base.appendingPathComponent("transcripts/" + id + ".md")] { try? FileManager.default.removeItem(at: f) }
            reply(.success(true))
        case "loadChat":
            reply(.success((try? String(contentsOf: AppDelegate.chatFile, encoding: .utf8)) ?? NSNull()))
        case "jobStart":
            if job != nil { reply(.failure(ToolError("An overnight job is already running."))); return }
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    let j = try OvernightJob(repo: self.tools)
                    DispatchQueue.main.async { self.job = j }
                    UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
                    reply(.success(["id": j.id, "branch": j.branch, "files": j.topFiles, "onBattery": OvernightJob.onBattery,
                                    "uncommitted": j.uncommittedInProject] as [String: Any]))
                } catch { reply(.failure(error)) }
            }
        case "jobFinish":
            guard let j = job else { reply(.failure(ToolError("No overnight job is running."))); return }
            DispatchQueue.global(qos: .userInitiated).async {
                let r = j.finish(task: a["task"] as? String ?? "", report: a["report"] as? String ?? "")
                let n = UNMutableNotificationContent()
                n.title = "swper finished the overnight job"; n.body = "Your morning report is ready."
                UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: j.id, content: n, trigger: nil))
                DispatchQueue.main.async { NSApp.requestUserAttention(.informationalRequest) }
                reply(.success(r))
            }
        case "jobDiff":
            guard let j = job else { reply(.failure(ToolError("No overnight job."))); return }
            DispatchQueue.global().async { reply(.success(j.diff())) }
        case "jobClose":
            guard let j = job else { reply(.success(true)); return }
            let keep = a["keep"] as? Bool ?? true
            DispatchQueue.global().async { j.close(keep: keep); DispatchQueue.main.async { self.job = nil }; reply(.success(["branch": j.branch, "kept": keep] as [String: Any])) }
        case "closeFolder":
            tools.root = nil; UserDefaults.standard.removeObject(forKey: "SwperLastProject"); reply(.success(true))
        // ---- Connections (Gmail is the only one that goes online; see Gmail) ----
        case "updateStatus":
            reply(.success(updater.snapshot()))
        case "checkForUpdates":
            updater.check(userInitiated: false); reply(.success(true))
        case "relaunchToUpdate":
            reply(.success(true)); DispatchQueue.main.async { self.relaunchToUpdate() }
        case "copyText":
            NSPasteboard.general.clearContents(); NSPasteboard.general.setString(a["text"] as? String ?? "", forType: .string); reply(.success(true))
        case "connections":
            reply(.success(["gmail": personal.gmail.status()]))
        case "connectGmail":
            DispatchQueue.global(qos: .userInitiated).async {
                do { let st = try self.personal.gmail.connect(); DispatchQueue.main.async { NSApp.activate(ignoringOtherApps: true) }; reply(.success(st)) }
                catch { reply(.failure(error)) }
            }
        case "cancelConnect":
            personal.gmail.cancelConnect(); reply(.success(true))
        case "disconnectGmail":
            DispatchQueue.global(qos: .userInitiated).async { reply(.success(self.personal.gmail.disconnect())) }
        // ---- Exporting a chat and reporting a problem ----
        case "exportChat":
            // The person picks where it goes; nothing is sent anywhere.
            let panel = NSSavePanel()
            panel.nameFieldStringValue = AppDelegate.safeName(a["name"] as? String ?? "")
            panel.allowedContentTypes = [UTType(filenameExtension: "md") ?? .plainText]
            panel.beginSheetModal(for: window) { resp in
                guard resp == .OK, let url = panel.url else { reply(.success(NSNull())); return }
                do { try (a["content"] as? String ?? "").write(to: url, atomically: true, encoding: .utf8); reply(.success(url.path)) }
                catch { reply(.failure(error)) }
            }
        case "saveReport":
            // Saves the chat next to other reports and shows it in Finder, ready to drag into the issue.
            DispatchQueue.global().async {
                do {
                    let dir = AppDelegate.reportsDir
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    let url = dir.appendingPathComponent(AppDelegate.safeName(a["name"] as? String ?? ""))
                    try (a["content"] as? String ?? "").write(to: url, atomically: true, encoding: .utf8)
                    DispatchQueue.main.async { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                    reply(.success(url.path))
                } catch { reply(.failure(error)) }
            }
        case "openIssue":
            // Opens a new issue in the browser with the title and short text filled in. The chat
            // itself is never put in the address: the person attaches the saved file themselves.
            guard let base = AppDelegate.issuesURL, var u = URLComponents(url: base, resolvingAgainstBaseURL: false) else {
                reply(.failure(ToolError("This copy of swper doesn't know where to file reports. Set SWPER_ISSUES_URL when building it."))); return
            }
            u.queryItems = (u.queryItems ?? []) + [.init(name: "title", value: String((a["title"] as? String ?? "").prefix(200))),
                                                   .init(name: "body", value: String((a["body"] as? String ?? "").prefix(6000)))]
            guard let url = u.url else { reply(.failure(ToolError("Couldn't make the report link."))); return }
            NSWorkspace.shared.open(url); reply(.success(true))
        case "pickDocument":
            let panel = NSOpenPanel()
            panel.canChooseFiles = true; panel.canChooseDirectories = false; panel.prompt = "Attach"
            panel.beginSheetModal(for: window) { resp in
                guard resp == .OK, let url = panel.url else { reply(.success(NSNull())); return }
                DispatchQueue.global().async {
                    do { reply(.success(["name": url.lastPathComponent, "text": try Tools.documentText(url)])) }
                    catch { reply(.failure(error)) }
                }
            }
        default:
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    var t = self.tools
                    if a["job"] as? Bool == true {
                        guard let j = self.job else { throw ToolError("No overnight job is running.") }
                        t = j.tools
                    }
                    switch op {
                    case "list": reply(.success(try t.list(a["path"] as? String, depth: a["depth"] as? Int ?? 2)))
                    case "read": reply(.success(try t.read(a["path"] as? String ?? "")))
                    case "write": reply(.success(try t.write(a["path"] as? String ?? "", a["content"] as? String ?? "")))
                    case "search": reply(.success(try t.search(a["pattern"] as? String ?? "", a["path"] as? String,
                                                               glob: a["glob"] as? String ?? "", ignoreCase: a["ignoreCase"] as? Bool ?? false)))
                    case "find": reply(.success(try t.find(a["pattern"] as? String ?? "", a["path"] as? String)))
                    case "git": reply(.success(try t.gitTool(a["command"] as? String ?? "", (a["args"] as? [Any] ?? []).map { "\($0)" })))
                    case "projectInfo": reply(.success(try t.projectInfo()))
                    case "run": reply(.success(try t.run(a["command"] as? String ?? "", timeout: a["timeout"] as? Double ?? 120)))
                    // The person's own files and mail: read-only, see PersonalData.
                    case "findMyFiles": reply(.success(try self.personal.findFiles(a["query"] as? String ?? "", type: a["type"] as? String ?? "", limit: a["limit"] as? Int ?? 15)))
                    case "readFoundFile": reply(.success(try self.personal.readFound(a["path"] as? String ?? "")))
                    case "searchMail": reply(.success(try self.personal.searchMail(a["query"] as? String ?? "", limit: a["limit"] as? Int ?? 15, days: a["days"] as? Int ?? 0)))
                    case "readMail": reply(.success(try self.personal.readMail("\(a["id"] ?? "")")))
                    default: reply(.failure(ToolError("unknown op \(op)")))
                    }
                } catch { reply(.failure(error)) }
            }
        }
    }

    func buildMenu() {
        let main = NSMenu()
        let appItem = NSMenuItem(); main.addItem(appItem)
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "About swper", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        let check = NSMenuItem(title: "Check for Updates…", action: #selector(menuCheckUpdates), keyEquivalent: ""); check.target = self
        appMenu.addItem(check)
        let autoItem = NSMenuItem(title: "Update Automatically", action: #selector(menuToggleAutoUpdate(_:)), keyEquivalent: ""); autoItem.target = self
        autoItem.state = UserDefaults.standard.object(forKey: "SwperAutoUpdate") as? Bool ?? true ? .on : .off
        appMenu.addItem(autoItem)
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide swper", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "Quit swper", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        let editItem = NSMenuItem(); main.addItem(editItem)
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = edit
        let chatItem = NSMenuItem(); main.addItem(chatItem)
        let chat = NSMenu(title: "Chat")
        for (title, key, sel) in [("New Chat", "n", #selector(menuNewChat)), ("Export Chat…", "E", #selector(menuExport)),
                                  ("Copy Chat ID", "I", #selector(menuCopyID)), ("Connections…", "", #selector(menuConnections))] {
            let it = NSMenuItem(title: title, action: sel, keyEquivalent: key); it.target = self; chat.addItem(it)
        }
        chatItem.submenu = chat
        let winItem = NSMenuItem(); main.addItem(winItem)
        let win = NSMenu(title: "Window")
        win.addItem(withTitle: "Minimize", action: #selector(NSWindow.miniaturize(_:)), keyEquivalent: "m")
        win.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        winItem.submenu = win
        let helpItem = NSMenuItem(); main.addItem(helpItem)
        let help = NSMenu(title: "Help")
        let report = NSMenuItem(title: "Report a Problem…", action: #selector(menuReport), keyEquivalent: ""); report.target = self
        help.addItem(report)
        helpItem.submenu = help
        NSApp.helpMenu = help
        NSApp.mainMenu = main
    }

    // Menu items hand off to the page, which has the chat.
    func page(_ what: String) { web.evaluateJavaScript("window.swperMenu && window.swperMenu('\(what)')") }
    @objc func menuNewChat() { page("new") }
    @objc func menuCheckUpdates() { updater.check(userInitiated: true) }
    @objc func menuToggleAutoUpdate(_ item: NSMenuItem) {
        updater.automatic.toggle(); item.state = updater.automatic ? .on : .off
        web.evaluateJavaScript("window.swperUpdate && window.swperUpdate(\((try? JSONSerialization.data(withJSONObject: updater.snapshot())).map { String(decoding: $0, as: UTF8.self) } ?? "{}"))")
    }
    @objc func menuExport() { page("export") }
    @objc func menuCopyID() { page("copyId") }
    @objc func menuReport() { page("report") }
    @objc func menuConnections() { page("connections") }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
