fn main() {
    // Prefer the patched libgphoto2 from scripts/build-libgphoto2.sh (it exposes data
    // the stock library throws away, e.g. the Canon EOS electronic level). Otherwise
    // link against the system libgphoto2 (Homebrew on macOS, distro package on Linux,
    // MSYS2 on Windows) via pkg-config.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let patched = std::path::Path::new(&manifest).join("target/libgphoto2/lib/pkgconfig");
    println!("cargo:rerun-if-changed={}", patched.display());
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    if patched.is_dir() {
        let path = match std::env::var("PKG_CONFIG_PATH") {
            Ok(p) if !p.is_empty() => format!("{}:{p}", patched.display()),
            _ => patched.display().to_string(),
        };
        // SAFETY: build scripts are single-threaded.
        unsafe { std::env::set_var("PKG_CONFIG_PATH", path) };
        println!("cargo:rustc-cfg=patched_gphoto");
        println!("cargo:warning=Using patched libgphoto2 from target/libgphoto2");
    }
    println!("cargo:rustc-check-cfg=cfg(patched_gphoto)");
    if let Err(e) = pkg_config::Config::new().atleast_version("2.5.10").probe("libgphoto2") {
        panic!(
            "\n\nlibgphoto2 (>= 2.5.10) was not found via pkg-config: {e}\n\
             Install it first:\n  macOS:   brew install libgphoto2 pkg-config\n  \
             Debian/Ubuntu: sudo apt install libgphoto2-dev pkg-config\n  \
             Fedora:  sudo dnf install libgphoto2-devel\n  \
             Arch:    sudo pacman -S libgphoto2\n  \
             Windows (MSYS2 UCRT64): pacman -S mingw-w64-ucrt-x86_64-libgphoto2 mingw-w64-ucrt-x86_64-pkgconf\n\n"
        );
    }
}
