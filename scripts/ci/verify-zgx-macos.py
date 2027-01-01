"""Run only on a new GitHub-hosted Mac. Never open Finder on a developer machine."""
import base64
import os
import plistlib
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[2]
profile = Path.home() / "Library/Application Support/Zeron Jcode"
if (sys.platform != "darwin" or os.getenv("RUNNER_ENVIRONMENT") != "github-hosted"
        or os.getenv("GITHUB_ACTIONS") != "true" or profile.exists()
        or any((folder / name).exists()
               for folder in [Path("/Applications"), Path.home() / "Applications"]
               for name in ["Jcode.app", "Zeron.app", "Zeron Jcode.app"])):
    sys.exit("Requires a fresh hosted Mac without existing desktop clients or profiles")


def finder(script, *args):
    return subprocess.run(["/usr/bin/osascript", "-e", script, *args],
                          timeout=12, capture_output=True).returncode == 0


try:
    can_control = finder('tell application "Finder" to count windows')
except subprocess.TimeoutExpired:
    can_control = False
if can_control:
    subprocess.run([
        "justrust", "test", "--local=Verify Finder selection on a clean Mac",
        "--locked", "--rerun", "--bin", "astra", "--", "--exact",
        "workspace::tests::native_transcript_links_open_session_text_and_png_without_local_fallback",
    ], cwd=root / "apps/zgx", check=True, timeout=300, env={**os.environ, "ASTRA_CI_FINDER": "1"})
    print("Finder selected the file from the local transcript link.", flush=True)
else:
    print("::warning::Finder automation unavailable. Only Launch Services will be checked.", flush=True)

out = Path(os.environ["RUNNER_TEMP"]) / "zeron-bundle"
subprocess.run([root / "scripts/package-zgx-macos.sh"], check=True,
               env={**os.environ, "ASTRA_OUT": str(out)})
app, = out.glob("build.*/Zeron Jcode.app")
with (app / "Contents/Info.plist").open("rb") as source:
    plist = plistlib.load(source)
if (plist.get("SUFeedURL") != "https://github.com/xenking/zeron/releases/latest/download/appcast.xml"
        or plist.get("SURequireSignedFeed") is not True
        or plist.get("SUVerifyUpdateBeforeExtraction") is not True
        or plist.get("SUAllowsAutomaticUpdates") is not False
        or len(base64.b64decode(plist.get("SUPublicEDKey", ""), validate=True)) != 32):
    sys.exit("Invalid desktop update configuration")
framework = app / "Contents/Frameworks/Sparkle.framework"
subprocess.run(["codesign", "--verify", "--strict", "--deep", framework], check=True)
if can_control:
    if not finder('on run argv\nset targetApp to POSIX file (item 1 of argv) as alias\n'
                  'tell application "Finder" to open targetApp\nend run', app):
        sys.exit("Finder could not open the signed bundle")
else:
    subprocess.run(["/usr/bin/open", "-n", app], timeout=12, check=True)

# Use public window metadata only. Do not capture screenshots or enumerate user files.
subprocess.run(["/usr/bin/swift", "-", app, profile], check=True, timeout=120, input=r"""
import AppKit
let expected = URL(fileURLWithPath: CommandLine.arguments[1]).resolvingSymlinksInPath()
let profile = CommandLine.arguments[2] + "/script-state"
for _ in 0..<80 {
    if let client = NSRunningApplication.runningApplications(
        withBundleIdentifier: "io.github.xenking.zeron-jcode"
    ).first(where: { $0.bundleURL?.resolvingSymlinksInPath().path == expected.path }),
    let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String:Any]],
    windows.contains(where: { $0["kCGWindowOwnerPID"] as? Int32 == client.processIdentifier &&
                             $0["kCGWindowLayer"] as? Int == 0 }),
    FileManager.default.fileExists(atPath: profile) {
        Thread.sleep(forTimeInterval: 3)
        guard !client.isTerminated else { break }
        print("Native window and separate profile verified without an installed Jcode Desktop.")
        client.terminate()
        exit(0)
    }
    Thread.sleep(forTimeInterval: 0.25)
}
fatalError("No live window for the packaged client")
""", text=True)
