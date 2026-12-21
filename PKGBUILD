# Local package: build and install with `makepkg -sif` from this folder.
pkgname=neewer-light
pkgver=1.1.0
pkgrel=1
pkgdesc="Control a NEEWER-GL1C light over Bluetooth LE"
arch=('any')
url="https://server.thelordm.com/marcus/neewer-light"
depends=('python' 'python-bleak' 'tk' 'bluez' 'bluez-utils' 'noto-fonts')
options=('!debug')

package() {
    install -Dm755 "$startdir/neewer.py" "$pkgdir/usr/bin/neewer-light"
    # the installed copy uses system packages, not uv
    sed -i '1s|.*|#!/usr/bin/python|' "$pkgdir/usr/bin/neewer-light"
    install -Dm644 "$startdir/neewer-light.desktop" -t "$pkgdir/usr/share/applications"
}
