# neewer-light

Desktop control for Neewer lights over Bluetooth LE (Linux).

![The Neewer Light window: colour wheel, brightness and presets](screenshot.png)

## Install (Arch, CachyOS)

Download the package from the latest release and install it:

    sudo pacman -U neewer-light-*-x86_64.pkg.tar.zst

Or build it from this folder:

    makepkg -sif         # build and install; run again to update
    sudo pacman -R neewer-light   # uninstall

Then open **Neewer Light** from the application menu, or run `neewer-light`.

## Run from source

Needs Rust (`rustup` or `rust`) and the `dbus` headers.

    cargo run --release
    cargo test          # self-check

Close the Neewer phone app first: a light accepts one connection at a time.

## Lights

**Only the GL1C has been tried on real hardware.** Other models are handled from
[NeewerLite](https://github.com/keefo/NeewerLite)'s model list and command formats,
so treat them as untested, and please report what does or does not work.

- The window lists every light it has found. Commands, from the window or the command
  line, go to all the ticked ones. Press "Find lights" after switching another on.
- The controls shown are what the ticked lights can do between them. A light that
  cannot do something (colour on a white-only light, say) is left as it is.
- Older lights with nine fixed scenes show those instead of the effects. If ticked
  together with a light that has effects, they ignore the effects.
- A model the app does not recognise gets power, brightness and temperature.
- Neewer Home lights (names starting `NH-`) use another protocol and are not supported.

Pick a colour on the wheel (click, drag or arrow keys), or use the White or Effects tab.

To save a preset, type a name and press "Save as preset" on any tab.
Presets are stored in `~/.config/neewer-light/presets.json`.
The window opens on the settings you last used.

## Command line

    neewer-light on
    neewer-light off
    neewer-light toggle     # goes by what this PC last did, not the light's own button
    neewer-light brighter   # 10 points, also: dimmer
    neewer-light preset NAME   # quote a name that has spaces

Bind these to keyboard shortcuts to control the light without the window.
An open window follows along.

## Light on with the webcam

    systemctl --user enable --now neewer-light-watch     # stop: disable --now

The light comes on a few seconds after a camera opens and goes off after it closes.
A light you had already switched on stays on.
If the light cannot be reached, it is tried again while the camera stays open.

Command format follows [NeewerLite](https://github.com/keefo/NeewerLite).

## License

Copyright (C) 2026 Marcus Walton

This program is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. It comes with no warranty. See [LICENSE](LICENSE).
