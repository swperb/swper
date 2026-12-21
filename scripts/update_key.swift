// swper's update key: makes the key pair and signs release feeds.
//   swift scripts/update_key.swift keygen                 makes ~/.swper/update-signing-key (once) and app/update-key.pub
//   swift scripts/update_key.swift feed VERSION ZIP URL [NOTES] [MIN_MACOS]   prints update.json for a release
//   swift scripts/update_key.swift add update.json PLATFORM VERSION FILE URL [MIN_OS]
//        adds the desktop (Tauri) app for one system, e.g. desktop-macos-aarch64, desktop-linux-x86_64,
//        desktop-windows-x86_64; FILE is the .zip of swper.app, the AppImage or the setup .exe
//   swift scripts/update_key.swift verify update.json [ZIP]                    checks every entry against app/update-key.pub
// The private key never goes into this repository. Back it up (a password manager is fine):
// without it, copies of swper already out there can't be updated, only reinstalled.
// The signed bytes must match Updater.signedMessage in app/main.swift.
import CryptoKit
import Foundation

let args = CommandLine.arguments.dropFirst().map { $0 }
let home = FileManager.default.homeDirectoryForCurrentUser
let keyFile = URL(fileURLWithPath: ProcessInfo.processInfo.environment["SWPER_UPDATE_KEY"] ?? home.appendingPathComponent(".swper/update-signing-key").path)
let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let pubFile = repo.appendingPathComponent("app/update-key.pub")

func fail(_ m: String) -> Never { FileHandle.standardError.write(Data((m + "\n").utf8)); exit(1) }
func message(_ version: String, _ platform: String, _ sha: String, _ size: Int64) -> Data {
    Data("swper-update-v1\n\(platform)\n\(version)\n\(sha.lowercased())\n\(size)".utf8)
}
func sha256(_ url: URL) -> (String, Int64) {
    guard let h = try? FileHandle(forReadingFrom: url) else { fail("can't read \(url.path)") }
    var d = SHA256(), n: Int64 = 0
    while let c = try? h.read(upToCount: 8 << 20), !c.isEmpty { d.update(data: c); n += Int64(c.count) }
    return (d.finalize().map { String(format: "%02x", $0) }.joined(), n)
}
func privateKey() -> Curve25519.Signing.PrivateKey {
    guard let s = try? String(contentsOf: keyFile, encoding: .utf8), let d = Data(base64Encoded: s.trimmingCharacters(in: .whitespacesAndNewlines)),
          let k = try? Curve25519.Signing.PrivateKey(rawRepresentation: d) else { fail("no signing key at \(keyFile.path) (run keygen)") }
    return k
}

switch args.first {
case "keygen":
    if FileManager.default.fileExists(atPath: keyFile.path) {
        let pub = privateKey().publicKey.rawRepresentation.base64EncodedString()
        try! (pub + "\n").write(to: pubFile, atomically: true, encoding: .utf8)
        print("A key already exists at \(keyFile.path); kept it.\npublic key: \(pub)")
        exit(0)
    }
    let k = Curve25519.Signing.PrivateKey()
    try! FileManager.default.createDirectory(at: keyFile.deletingLastPathComponent(), withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    FileManager.default.createFile(atPath: keyFile.path, contents: Data(k.rawRepresentation.base64EncodedString().utf8), attributes: [.posixPermissions: 0o600])
    let pub = k.publicKey.rawRepresentation.base64EncodedString()
    try! (pub + "\n").write(to: pubFile, atomically: true, encoding: .utf8)
    print("private key: \(keyFile.path)  (back it up; never commit it)\npublic key:  \(pub)  (written to app/update-key.pub)")
case "feed":
    guard args.count >= 4 else { fail("usage: feed VERSION ZIP URL [NOTES] [MIN_MACOS]") }
    let (version, zip, url) = (args[1], URL(fileURLWithPath: args[2]), args[3])
    let (sha, size) = sha256(zip)
    let sig = try! privateKey().signature(for: message(version, "macos", sha, size)).base64EncodedString()
    let feed: [String: Any] = [
        "schema": 1, "version": version, "notes": args.count > 4 ? args[4] : "",
        "published": ISO8601DateFormatter().string(from: Date()),
        "platforms": ["macos": ["url": url, "sha256": sha, "size": size, "signature": sig,
                                "minimumSystemVersion": args.count > 5 ? args[5] : "13.3"]],
    ]
    let out = try! JSONSerialization.data(withJSONObject: feed, options: [.prettyPrinted, .sortedKeys])
    print(String(decoding: out, as: UTF8.self))
case "add":
    guard args.count >= 6 else { fail("usage: add update.json PLATFORM VERSION FILE URL [MIN_OS]") }
    let feedFile = URL(fileURLWithPath: args[1])
    var f = ((try? Data(contentsOf: feedFile)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? ["schema": 1]
    let (platform, version, file, url) = (args[2], args[3], URL(fileURLWithPath: args[4]), args[5])
    guard platform.hasPrefix("desktop-") else { fail("the Mac app's own entry comes from `feed`") }
    let (sha, size) = sha256(file)
    let sig = try! privateKey().signature(for: message(version, platform, sha, size)).base64EncodedString()
    var entry: [String: Any] = ["version": version, "url": url, "sha256": sha, "size": size, "signature": sig]
    if args.count > 6 { entry["minimumSystemVersion"] = args[6] }
    var platforms = f["platforms"] as? [String: Any] ?? [:]
    platforms[platform] = entry; f["platforms"] = platforms
    if f["version"] == nil { f["version"] = version }
    try! JSONSerialization.data(withJSONObject: f, options: [.prettyPrinted, .sortedKeys]).write(to: feedFile)
    print("added \(platform) \(version) to \(feedFile.path)")
case "verify":
    guard args.count >= 2 else { fail("usage: verify update.json [ZIP]") }
    guard let pubS = try? String(contentsOf: pubFile, encoding: .utf8), let pd = Data(base64Encoded: pubS.trimmingCharacters(in: .whitespacesAndNewlines)),
          let pub = try? Curve25519.Signing.PublicKey(rawRepresentation: pd) else { fail("no public key in app/update-key.pub") }
    guard let d = try? Data(contentsOf: URL(fileURLWithPath: args[1])), let f = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
          let fv = f["version"] as? String, let platforms = f["platforms"] as? [String: Any], !platforms.isEmpty else { fail("feed isn't in the expected form") }
    for (platform, any) in platforms.sorted(by: { $0.key < $1.key }) {
        // Desktop entries carry their own version; the Mac app's entry uses the feed's.
        guard let m = any as? [String: Any], let sha = m["sha256"] as? String, let size = (m["size"] as? NSNumber)?.int64Value,
              let sig = (m["signature"] as? String).flatMap({ Data(base64Encoded: $0) }) else { fail("\(platform): not in the expected form") }
        let v = platform == "macos" ? fv : (m["version"] as? String ?? fv)
        guard pub.isValidSignature(sig, for: message(v, platform, sha, size)) else { fail("BAD signature: \(platform)") }
        if args.count > 2 && platform == "macos" { let (s2, n2) = sha256(URL(fileURLWithPath: args[2])); guard s2 == sha && n2 == size else { fail("BAD: zip doesn't match the feed") } }
        print("ok: \(platform) swper \(v), signature valid\(args.count > 2 && platform == "macos" ? ", zip matches" : "")")
    }
default:
    fail("usage: update_key.swift keygen | feed VERSION ZIP URL [NOTES] [MIN_MACOS] | add update.json PLATFORM VERSION FILE URL [MIN_OS] | verify update.json [ZIP]")
}
