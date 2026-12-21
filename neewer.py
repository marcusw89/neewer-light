#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["bleak"]
# ///
"""Control a NEEWER-GL1C light over Bluetooth LE."""
import asyncio
import json
import os
import subprocess
import sys
import tempfile
import threading
import tkinter as tk
from pathlib import Path

from bleak import BleakClient, BleakScanner

NAME = "NEEWER-GL1C"
WRITE_UUID = "69400002-b5a3-f393-e0a9-e50e24dcca99"
PRESETS = Path.home() / ".config/neewer-light/presets.json"
SLIDER_COUNT = {"colour": 3, "white": 2}


def packet(tag, *data):
    body = [0x78, tag, len(data), *data]
    return bytes([*body, sum(body) & 0xFF])


def power(on):
    return packet(0x81, 1 if on else 2)


def color(hue, sat, bri):
    return packet(0x86, hue & 0xFF, hue >> 8, sat, bri)


def white(bri, kelvin):
    # 50 = no green/magenta tint
    return packet(0x87, bri, kelvin // 100, 50, 0, 0)


def load_presets(path=PRESETS):
    """Return {name: [mode, slider values]}. A damaged file raises, so it is never saved over."""
    try:
        presets = json.loads(path.read_text())
    except FileNotFoundError:
        return {}
    for mode, values in presets.values():
        if len(values) != SLIDER_COUNT[mode] or not all(type(v) is int for v in values):
            raise ValueError(f"bad preset values: {values}")
    return presets


def save_presets(presets, path=PRESETS):
    path.parent.mkdir(parents=True, exist_ok=True)
    handle, temp = tempfile.mkstemp(dir=path.parent)
    with os.fdopen(handle, "w") as file:
        json.dump(presets, file, indent=2)
    os.replace(temp, path)  # never leaves a half-written file


async def find_light():
    light = await BleakScanner.find_device_by_name(NAME, timeout=10)
    if light:
        return light
    # A light already connected to this PC does not advertise, so drop that link and rescan.
    listed = subprocess.run(["bluetoothctl", "devices", "Connected"], capture_output=True, text=True).stdout
    for line in listed.splitlines():
        if line.endswith(NAME):
            subprocess.run(["bluetoothctl", "disconnect", line.split()[1]], capture_output=True)
            return await BleakScanner.find_device_by_name(NAME, timeout=10)
    return None


class Link:
    """Bluetooth on a background thread. Only the newest command of each kind is sent."""

    def __init__(self, on_status):
        self.on_status = on_status
        self.client = None
        self.pending = {}
        self.loop = asyncio.new_event_loop()
        self.wake = asyncio.Event()
        threading.Thread(target=self.loop.run_forever, daemon=True).start()
        asyncio.run_coroutine_threadsafe(self._run(), self.loop)

    def send(self, kind, data):
        self.loop.call_soon_threadsafe(self._queue, kind, data)

    def _queue(self, kind, data):
        self.pending.pop(kind, None)  # re-insert so the latest action is sent last
        self.pending[kind] = data
        self.wake.set()

    async def _connect(self):
        if self.client and self.client.is_connected:
            return
        self.on_status("Searching for light...")
        light = await find_light()
        if not light:
            raise RuntimeError("Light not found. Is it on, with its phone app closed?")
        self.client = BleakClient(light)
        await self.client.connect()
        self.on_status("Connected")

    async def _run(self):
        while True:
            try:
                await self._connect()
                while self.pending:
                    data = self.pending.pop(next(iter(self.pending)))
                    await self.client.write_gatt_char(WRITE_UUID, data, response=False)
                    await asyncio.sleep(0.05)  # the light drops commands sent faster than this
            except Exception as error:
                self.pending.clear()
                self.on_status(f"{error} (move a control to retry)")
            await self.wake.wait()
            self.wake.clear()

    def close(self):
        if self.client:
            try:
                asyncio.run_coroutine_threadsafe(self.client.disconnect(), self.loop).result(5)
            except Exception:
                pass  # closing anyway


def main():
    root = tk.Tk()
    root.title("Neewer GL1C")
    status = tk.StringVar(value="Starting...")
    latest = [status.get()]
    link = Link(lambda text: latest.__setitem__(0, text))

    def poll():  # Tk must only be touched from its own thread
        status.set(latest[0])
        root.after(100, poll)

    buttons = tk.Frame(root)
    buttons.pack(pady=8)
    for label, on in (("On", True), ("Off", False)):
        tk.Button(buttons, text=label, width=8, command=lambda on=on: link.send("power", power(on))).pack(side="left", padx=4)

    ready = False
    modes = {}  # mode -> (scales, apply)

    def group(title, sliders, kind, build):
        frame = tk.LabelFrame(root, text=title, padx=8, pady=4)
        frame.pack(fill="x", padx=8, pady=4)
        scales = []

        def apply(_=None):
            if ready:
                link.send(kind, build(*(s.get() for s in scales)))

        for label, low, high, start, step in sliders:
            scale = tk.Scale(frame, label=label, from_=low, to=high, resolution=step, orient="horizontal", length=320, command=apply)
            scale.set(start)
            scale.pack()
            scales.append(scale)
        modes[kind] = (scales, apply)
        row = tk.Frame(frame)
        row.pack(pady=4)
        tk.Button(row, text=f"Use {title.lower()}", command=apply).pack(side="left", padx=4)
        tk.Button(row, text="Save as preset", command=lambda: save(kind)).pack(side="left", padx=4)

    try:
        presets, broken = load_presets(), None
    except Exception as error:
        presets, broken = {}, f"Presets are off, could not read {PRESETS}: {error}"

    def store(changed):
        if broken:
            latest[0] = broken
            return
        try:
            save_presets(changed)
        except OSError as error:
            latest[0] = f"Could not save presets: {error}"
            return
        presets.clear()
        presets.update(changed)
        listbox.delete(0, "end")
        listbox.insert("end", *sorted(presets))

    def save(kind):
        label = name.get().strip()
        if not label:
            latest[0] = "Type a preset name first"
            name.focus_set()
            return
        store({**presets, label: [kind, [s.get() for s in modes[kind][0]]]})

    def selected():
        picked = listbox.curselection()
        return listbox.get(picked[0]) if picked else None

    def use(_=None):
        if label := selected():
            kind, values = presets[label]
            scales, apply = modes[kind]
            for scale, value in zip(scales, values):
                scale.set(value)
            apply()

    def delete():
        if label := selected():
            store({k: v for k, v in presets.items() if k != label})

    saved = tk.LabelFrame(root, text="Presets (saving an existing name replaces it)", padx=8, pady=4)
    saved.pack(side="right", fill="y", padx=8, pady=4)
    tk.Label(saved, text="Name").pack(anchor="w")
    name = tk.Entry(saved)
    name.pack(fill="x")
    listbox = tk.Listbox(saved, exportselection=False)
    listbox.pack(fill="both", expand=True, pady=4)
    listbox.insert("end", *sorted(presets))
    listbox.bind("<Double-Button-1>", use)
    listbox.bind("<Return>", use)
    listbox.bind("<<ListboxSelect>>", lambda _: selected() and (name.delete(0, "end"), name.insert(0, selected())))
    tk.Button(saved, text="Apply", command=use).pack(side="left", padx=4)
    tk.Button(saved, text="Delete", command=delete).pack(side="right", padx=4)
    if broken:
        latest[0] = broken

    group("Colour", [("Hue", 0, 360, 0, 1), ("Saturation", 0, 100, 100, 1), ("Brightness", 0, 100, 30, 1)], "colour", color)
    group("White", [("Brightness", 0, 100, 30, 1), ("Temperature (K)", 2900, 7000, 5600, 100)], "white", white)
    tk.Label(root, textvariable=status, wraplength=340).pack(pady=6)

    def enable():  # ignore the callbacks Tk fires while first drawing the sliders
        nonlocal ready
        ready = True

    root.after(500, enable)
    poll()
    root.protocol("WM_DELETE_WINDOW", lambda: (link.close(), root.destroy()))
    root.mainloop()


def test():
    assert power(True).hex() == "78810101fb"
    assert power(False).hex() == "78810102fc"
    assert color(0, 100, 30).hex() == "7886040000641e84"
    assert color(360, 100, 30)[3:5] == bytes([0x68, 0x01])
    assert white(30, 5600)[:-1].hex() == "7887051e38320000"
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "sub/presets.json"
        assert load_presets(path) == {}
        save_presets({"desk": ["white", [30, 5600]]}, path)
        assert load_presets(path) == {"desk": ["white", [30, 5600]]}
        path.write_text('{"x": ["white", [1]]}')
        try:
            load_presets(path)
            raise AssertionError("damaged file accepted")
        except ValueError:
            pass
    print("ok")


if __name__ == "__main__":
    test() if "--test" in sys.argv else main()
