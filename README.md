# neewer-light

Desktop control for a NEEWER-GL1C light over Bluetooth LE (Linux).

    ./neewer.py          # open the app
    ./neewer.py --test   # check the command encoding

Needs `uv` (it installs `bleak` on first run) and BlueZ.
Close the Neewer phone app first: the light accepts one connection at a time.

To save a preset, type a name and press "Save as preset" under colour or white.
Presets are stored in `~/.config/neewer-light/presets.json`.

Command format follows [NeewerLite](https://github.com/keefo/NeewerLite).
