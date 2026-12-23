# Local package: build and install with `makepkg -sif` from this folder.
pkgname=neewer-light
pkgver=2.5.0.1
pkgrel=3
pkgdesc="Control Neewer lights over Bluetooth LE"
arch=('x86_64')
license=('GPL-3.0-or-later')
url="https://server.thelordm.com/marcus/neewer-light"
depends=('dbus' 'bluez' 'gtk3' 'webkit2gtk-4.1')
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
    install -Dm644 "$startdir"/web/fonts/LICENSE-*.txt -t "$pkgdir/usr/share/licenses/$pkgname"
    install -Dm644 "$startdir/neewer-light.svg" -t "$pkgdir/usr/share/icons/hicolor/scalable/apps"
}
