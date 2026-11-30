#!/usr/bin/env python3
"""Make a PortalFrame.app self-contained: copy every non-system dylib the app and
libgphoto2's camera/port drivers need into Contents/Frameworks, and rewrite all
references so nothing points at Homebrew any more.

Usage: macos_bundle_libs.py <App.app> <libgphoto2 prefix>
"""
import os
import shutil
import subprocess
import sys

app = os.path.abspath(sys.argv[1])
gp_prefix = sys.argv[2]
contents = os.path.join(app, "Contents")
frameworks = os.path.join(contents, "Frameworks")
resources = os.path.join(contents, "Resources")
exe = os.path.join(contents, "MacOS", "PortalFrame")


def run(*args):
    r = subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if r.returncode != 0:
        raise SystemExit(f"{' '.join(args)}\n{r.stderr.strip()}")


def deps(path):
    """Non-system libraries `path` links to (as written in the Mach-O)."""
    out = subprocess.run(["otool", "-L", path], check=True, capture_output=True, text=True).stdout
    names = [l.strip().split(" (")[0] for l in out.splitlines()[1:]]
    return [n for n in names if not n.startswith(("/usr/lib/", "/System/"))]


def rpaths(path):
    out = subprocess.run(["otool", "-l", path], check=True, capture_output=True, text=True).stdout.splitlines()
    res = []
    for i, l in enumerate(out):
        if "cmd LC_RPATH" in l:
            res.append(out[i + 2].strip().split("path ", 1)[1].split(" (offset")[0])
    return res


def resolve(ref, origin):
    """Turn a dependency reference into a real file path."""
    origin_dir = os.path.dirname(os.path.realpath(origin))
    if ref.startswith("@loader_path/") or ref.startswith("@executable_path/"):
        return os.path.realpath(os.path.join(origin_dir, ref.split("/", 1)[1]))
    if ref.startswith("@rpath/"):
        for rp in rpaths(origin):
            base = rp.replace("@loader_path", origin_dir).replace("@executable_path", origin_dir)
            cand = os.path.join(base, ref[len("@rpath/"):])
            if os.path.exists(cand):
                return os.path.realpath(cand)
        # Homebrew keeps sibling libraries next to each other
        cand = os.path.join(origin_dir, ref[len("@rpath/"):])
        if os.path.exists(cand):
            return os.path.realpath(cand)
        raise SystemExit(f"cannot resolve {ref} from {origin}")
    return os.path.realpath(ref)


# 1. Drivers: libgphoto2 loads these at runtime (PortalFrame points it here at startup)
version = os.listdir(os.path.join(gp_prefix, "lib", "libgphoto2"))
version = [v for v in version if os.path.isdir(os.path.join(gp_prefix, "lib", "libgphoto2", v))][0]
plugins = []
for src_dir, dst_name in [
    (os.path.join(gp_prefix, "lib", "libgphoto2", version), "libgphoto2"),
    (os.path.join(gp_prefix, "lib", "libgphoto2_port", os.listdir(os.path.join(gp_prefix, "lib", "libgphoto2_port"))[0]), "libgphoto2_port"),
]:
    dst = os.path.join(resources, dst_name)
    os.makedirs(dst, exist_ok=True)
    for f in sorted(os.listdir(src_dir)):
        if f.endswith(".so"):
            shutil.copy2(os.path.join(src_dir, f), os.path.join(dst, f))
            os.chmod(os.path.join(dst, f), 0o755)  # Homebrew installs them read-only
            plugins.append(os.path.join(dst, f))

# 2. Transitive closure of non-system dylibs, copied into Frameworks
os.makedirs(frameworks, exist_ok=True)
bundled = {}  # real source path -> bundled file name
queue = [(exe, r) for r in deps(exe)] + [(p, r) for p in plugins for r in deps(p)]
originals = {exe: exe, **{p: p for p in plugins}}  # where to resolve @rpath for each file
while queue:
    origin, ref = queue.pop()
    real = resolve(ref, originals.get(origin, origin))
    if real in bundled:
        continue
    name = os.path.basename(real)
    bundled[real] = name
    dst = os.path.join(frameworks, name)
    shutil.copy2(real, dst)
    os.chmod(dst, 0o755)
    originals[dst] = real
    queue.extend((dst, r) for r in deps(real))

# 3. Rewrite every reference to @rpath/<name> and give each file the right rpath
by_ref_name = {os.path.basename(k): v for k, v in bundled.items()}


def relink(path, rpath):
    for ref in deps(path):
        target = os.path.basename(resolve(ref, originals.get(path, path)))
        if target in by_ref_name:
            run("install_name_tool", "-change", ref, f"@rpath/{target}", path)
    for rp in rpaths(path):
        if not rp.startswith("@"):
            run("install_name_tool", "-delete_rpath", rp, path)
    if rpath not in rpaths(path):
        run("install_name_tool", "-add_rpath", rpath, path)


for name in bundled.values():
    f = os.path.join(frameworks, name)
    run("install_name_tool", "-id", f"@rpath/{name}", f)
    relink(f, "@loader_path")
relink(exe, "@executable_path/../Frameworks")
for p in plugins:
    relink(p, "@loader_path/../../Frameworks")

# 4. Nothing may point outside the bundle any more
leaks = []
for f in [exe] + plugins + [os.path.join(frameworks, n) for n in bundled.values()]:
    leaks += [f"{os.path.relpath(f, app)} -> {r}" for r in deps(f) if not r.startswith("@rpath/")]
if leaks:
    raise SystemExit("still linked outside the bundle:\n  " + "\n  ".join(leaks))
print(f"Bundled {len(bundled)} libraries and {len(plugins)} drivers")
