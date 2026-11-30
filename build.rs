fn main() {
    // Link against the system libgphoto2 (Homebrew on macOS, distro package on
    // Linux, MSYS2 on Windows) via pkg-config.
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
