# Local package: build and install with `makepkg -sif` from this folder.
pkgname=neewer-light
pkgver=2.5.1
pkgrel=1
pkgdesc="Control Neewer lights over Bluetooth LE"
arch=('x86_64')
license=('GPL-3.0-or-later')
url="https://server.thelordm.com/marcus/neewer-light"
# the libraries after bluez are loaded at run time by the window toolkit
depends=('dbus' 'bluez' 'libglvnd' 'libxkbcommon' 'wayland' 'libx11' 'libxcursor' 'libxi' 'libxkbcommon-x11')
optdepends=('vulkan-icd-loader: draw with Vulkan')
makedepends=('cargo')
options=('!debug' '!lto')

build() {
    cd "$startdir"
    cargo build --release --locked
}

check() {
    cd "$startdir"
    cargo test --release --locked
}

package() {
    install -Dm755 "$startdir/target/release/neewer-light" -t "$pkgdir/usr/bin"
    install -Dm644 "$startdir/neewer-light.desktop" -t "$pkgdir/usr/share/applications"
    install -Dm644 "$startdir/neewer-light-watch.service" -t "$pkgdir/usr/lib/systemd/user"
    install -Dm644 "$startdir/neewer-light.svg" -t "$pkgdir/usr/share/icons/hicolor/scalable/apps"
    install -Dm644 "$startdir/LICENSE.NeewerLite" -t "$pkgdir/usr/share/licenses/$pkgname"
}
