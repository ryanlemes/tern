"""Assemble a local app bundle from a completed Cargo release build."""
import json
import os
import plistlib
import shutil
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parent.parent
metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=root,
        text=True,
    )
)
package = next(p for p in metadata["packages"] if p["name"] == "tern")
target = Path(metadata["target_directory"])
release = target / "release"
binary = release / "tern"
if not binary.is_file():
    raise SystemExit("Missing release binary. Run scripts/build-app.sh first.")

contents = root / "dist" / "Tern.app" / "Contents"
(contents / "MacOS").mkdir(parents=True, exist_ok=True)
(contents / "Resources").mkdir(exist_ok=True)

shutil.copy2(binary, contents / "MacOS" / "tern")
shutil.copy2(root / "packaging" / "Tern.icns", contents / "Resources")
shutil.copy2(root / "config.example.toml", contents / "Resources")
shutil.copy2(root / "LICENSE", contents / "Resources")
with (root / "packaging" / "Info.plist").open("rb") as source:
    info = plistlib.load(source)
version = package["version"].split("+", 1)[0].split("-", 1)[0]
info["CFBundleShortVersionString"] = version
info["CFBundleVersion"] = version
info["LSMinimumSystemVersion"] = os.environ.get("MACOSX_DEPLOYMENT_TARGET", "13.0")
with (contents / "Info.plist").open("wb") as destination:
    plistlib.dump(info, destination)
# GPUI embeds the shaders. Clean up the duplicate left by older builds.
(contents / "Resources" / "shaders.metallib").unlink(missing_ok=True)
(contents / "PkgInfo").write_bytes(b"APPL????")

