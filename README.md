# neewer-light

Desktop control for a NEEWER-GL1C light over Bluetooth LE (Linux).

## Install (Arch, CachyOS)

    makepkg -sif         # build and install; run again to update
    sudo pacman -R neewer-light   # uninstall

Then open **Neewer Light** from the application menu, or run `neewer-light`.

## Run from source

Needs Rust (`rustup` or `rust`) and the `dbus` headers.

    cargo run --release
    cargo test          # self-check

Close the Neewer phone app first: the light accepts one connection at a time.

Pick a colour on the wheel (click, drag or arrow keys), or use the White or Effects tab.

To save a preset, type a name and press "Save as preset" on any tab.
Presets are stored in `~/.config/neewer-light/presets.json`.

Command format follows [NeewerLite](https://github.com/keefo/NeewerLite).
