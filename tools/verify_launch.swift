// Launch Services smoke test of the actual release bundle. No desktop inspection,
// input synthesis or automation permissions. Only use the in-tree synthetic package.
import AppKit
import Foundation
import Darwin

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let app = root.appendingPathComponent("dist/ProUse.app")
let bundleID = "local.prouse.app"
let fm = FileManager.default
let privateHome = fm.temporaryDirectory.appendingPathComponent("reader-ls-\(UUID().uuidString)", isDirectory: true)
let scopeFixture = CommandLine.arguments.contains("--scope")
let bundled = CommandLine.arguments.contains("--bundled")
let desktop = CommandLine.arguments.contains("--desktop")
let workspace = CommandLine.arguments.contains("--workspace")
let cli = CommandLine.arguments.contains("--cli")
let example = app.appendingPathComponent("Contents/Resources/Example", isDirectory: true)
let project = bundled ? example : privateHome.appendingPathComponent("Offline project", isDirectory: true)
guard (!workspace || (!bundled && !desktop)) && (!cli || workspace) else { exit(2) }
guard !bundled || (!desktop && !scopeFixture) else {
    print("Choose the bundled demo or the external fixture, not both.")
    exit(2)
}
// Verify the v2 demo both in-place and through the CLI from a copied project.
let pathDraft = bundled || cli
let fixture = pathDraft ? example.appendingPathComponent(".prouse/search") : root.appendingPathComponent(scopeFixture ? ".build/packages/scope" : "examples/packages/demo")
let fixtureInput=fixture.appendingPathComponent("manifest.json")
let input = (desktop || bundled) ? fixtureInput : privateHome.appendingPathComponent(workspace ? "Offline project/.prouse/search/manifest.json" : "offline example/manifest.json")
let config = NSWorkspace.OpenConfiguration()
config.activates = false
config.hides = true
config.createsNewApplicationInstance = true
config.addsToRecentItems = false
config.environment = ["HOME":privateHome.path]
let source = try JSONSerialization.jsonObject(with: Data(contentsOf:fixture.appendingPathComponent("manifest.json"))) as! [String:Any]
let id = source["snapshotId"] as! String
if pathDraft {
    guard source["schemaVersion"] as? Int == 2,
          !fm.fileExists(atPath:fixture.appendingPathComponent("blobs").path),
          fm.fileExists(atPath:fixture.appendingPathComponent("basis.bin").path) else { exit(2) }
}
let legacy = CommandLine.arguments.contains("--legacy")
let library = privateHome.appendingPathComponent("Library/Application Support")
let store = library.appendingPathComponent("ProUse")
let previous = library.appendingPathComponent("Review Reader")
let folder = store.appendingPathComponent("Snapshots/\(id)")
let session = folder.appendingPathComponent("session.json")
let ws = NSWorkspace.shared
func spin(_ duration:Double, _ test:()->Bool) -> Bool {
    let end=Date().addingTimeInterval(duration)
    repeat {
        if test() { return true }
        _ = RunLoop.current.run(mode:.default,before: Date().addingTimeInterval(0.07))
    } while Date() < end
    return test()
}
let oldSession = previous.appendingPathComponent("Snapshots/\(id)/session.json")
let readID = (source["files"] as! [[String:Any]])[0]["id"] as? String ?? ""
guard !legacy || !readID.isEmpty else { exit(2) }

func test(prepareLegacy: Bool = false) throws -> Int32 {
    guard NSRunningApplication.runningApplications(withBundleIdentifier:bundleID).isEmpty else {
        print("An existing release window is in use. No action taken.")
        return 2
    }
    let upgrading = legacy && !prepareLegacy
    if !upgrading {
        try fm.createDirectory(at:privateHome,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
        if input.path.hasPrefix(privateHome.path+"/") {
            if cli {
                try fm.copyItem(at:example, to:project)
                try fm.createDirectory(at:project.appendingPathComponent("src/nested"), withIntermediateDirectories:true)
            } else {
                if workspace {
                    try fm.createDirectory(at:project.appendingPathComponent(".prouse"),withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
                }
                try fm.copyItem(at:fixture,to:input.deletingLastPathComponent())
            }
        }
    }
    let prior = upgrading ? try Data(contentsOf: oldSession) : nil
    var keepHome = false
    var launched:NSRunningApplication?
    var error:Error?
    ws.openApplication(at:app,configuration:config) { instance,err in
        launched=instance
        error=err
    }
    guard spin(18, { launched != nil || error != nil }), let own=launched, own.bundleIdentifier==bundleID,
          own.bundleURL?.standardizedFileURL.path==app.standardizedFileURL.path else {
        print("Launch failed",String(describing:error))
        return 1
    }
    defer {
        if !own.isTerminated { _ = own.terminate() }
        if spin(8, {own.isTerminated}) {
            if !keepHome {
                try? fm.removeItem(at:privateHome)
                print("Dedicated test instance terminated. Temporary home removed.")
            }
        } else { print("Test instance did not finish; retained its temporary home.") }
    }
    guard spin(20, {own.isFinishedLaunching && !own.isTerminated}) else {
        print("No successful launch notification.")
        return 1
    }
    print("Standalone launch OK, bundle",bundleID,"active",own.isActive,"hidden",own.isHidden)
    guard !fm.fileExists(atPath:session.path) else { return 1 }
    let send=NSWorkspace.OpenConfiguration()
    send.activates=false
    send.hides=true
    send.addsToRecentItems=false
    var document:NSRunningApplication?
    let selected = (workspace || bundled) ? project : (CommandLine.arguments.contains("--directory") ? input.deletingLastPathComponent() : input)
    if cli {
        let p = Process()
        let fromSource = root.appendingPathComponent("tools/prouse")
        let installed = fm.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin/prouse")
        let useInstalled = installed.resolvingSymlinksInPath().path == fromSource.resolvingSymlinksInPath().path
        p.executableURL = useInstalled ? installed : fromSource
        print("CLI source",useInstalled ? "installed symlink" : "checkout")
        p.currentDirectoryURL = project.appendingPathComponent("src/nested")
        try p.run()
        guard spin(12, { !p.isRunning }) else {
            p.terminate()
            print("The standalone CLI did not finish.")
            return 1
        }
        guard p.terminationStatus == 0 else { return 1 }
        document = own
    } else {
        ws.open([selected],withApplicationAt:app,configuration:send) { instance,err in
            document=instance
            error=err
        }
    }
    guard spin(12, {fm.fileExists(atPath:session.path) && document != nil}),
          document?.processIdentifier == own.processIdentifier else {
        print("Did not receive matching document event in private home.",String(describing:error),"same pid",document?.processIdentifier==own.processIdentifier,"copy",fm.fileExists(atPath:session.path),"started import",fm.fileExists(atPath:folder.deletingLastPathComponent().path))
        return 1
    }
    if workspace || bundled {
        guard spin(12, {
            guard let bytes = try? Data(contentsOf: session),
                  let saved = try? JSONSerialization.jsonObject(with: bytes) as? [String:Any],
                  let actual = saved["workspace"] as? String else { return false }
            return URL(fileURLWithPath:actual).resolvingSymlinksInPath().path == project.resolvingSymlinksInPath().path
        }) else {
            print("Missing or incorrect worktree after opening project directory.")
            return 1
        }
        print("Workspace draft discovered, project binding verified, CLI", cli)
    }
    let s=try JSONSerialization.jsonObject(with:Data(contentsOf:session)) as! [String:Any]
    let draft=s["draft"] as? [String:Any]
    let modules=draft?["modules"] as? [[String:Any]]
    let local=try JSONSerialization.jsonObject(with:Data(contentsOf:folder.appendingPathComponent("manifest.json"))) as! [String:Any]
    let files=local["files"] as? [[String:Any]]
    let mode=(s["mode"] as? String)?.lowercased()
    guard s["snapshotId"] as? String == id,
          local["schemaVersion"] as? Int == 1, local["snapshotId"] as? String == id,
          modules?.count == (pathDraft ? 4 : scopeFixture ? 3 : 2), files?.count == (pathDraft ? 11 : scopeFixture ? 7 : 3), mode=="draft",
          (s["confirmed"] == nil || s["confirmed"] is NSNull), s["readFileIds"] as? [String] == (upgrading ? [readID] : []) else {
        print("Unexpected state after import",String(describing:mode))
        return 1
    }
    if pathDraft {
        print("Workspace v2 restored as the same v1 snapshot.")
        guard s["featuresOnly"] as? Bool == true,
              (modules?.first?["feature"] as? [String:Any])?["title"] as? String == "搜索与结果浏览",
              fm.fileExists(atPath: project.appendingPathComponent("src/shared/format.ts").path) else {
            print("Missing grouped feature or unchanged source in example.")
            return 1
        }
    }
    if scopeFixture {
        guard s["featuresOnly"] as? Bool == true,
              modules?.first?["id"] as? String == "m-checks",
              s["selected"] as? String == "m-input" else {
            print("The test-only module was not skipped or the original plan was changed.")
            return 1
        }
        print("Functional scope on. Initial module skipped. Full copy retained 7 files and 3 draft modules.")
    }
    if prepareLegacy {
        // Simulate the older schema from a real imported fixture, including one manual read.
        guard own.terminate(), spin(8, { own.isTerminated }) else { return 1 }
        var old = try JSONSerialization.jsonObject(with: Data(contentsOf: session)) as! [String:Any]
        old["readFileIds"] = [readID]
        old.removeValue(forKey:"featuresOnly")
        try JSONSerialization.data(withJSONObject: old).write(to: session, options: .atomic)
        try fm.moveItem(at:store, to:previous)
        keepHome = true
        print("Prepared a separate synthetic legacy library.")
    } else if upgrading {
        guard own.terminate(), spin(8, { own.isTerminated }),
              try Data(contentsOf:oldSession) == prior else {
            print("Legacy progress changed or the upgraded app did not exit normally.")
            return 1
        }
        let saved = try JSONSerialization.jsonObject(with: Data(contentsOf: session)) as! [String:Any]
        guard saved["readFileIds"] as? [String] == [readID], saved["featuresOnly"] as? Bool == true else {
            print("New progress incorrect after quit.")
            return 1
        }
        print("ProUse imported one manual read. Legacy session unchanged after quit.")
    } else {
        print("Same-process file-open event OK. No confirmation, 0 reads.")
    }
    return 0
}
if legacy {
    let prepared = try test(prepareLegacy: true)
    guard prepared == 0 else { exit(prepared) }
}
exit(try test())
