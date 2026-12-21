#!/usr/bin/env -S uv run --python-preference only-system --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["bleak"]
# ///
"""Control a NEEWER-GL1C light over Bluetooth LE."""
import asyncio
import colorsys
import json
import math
import os
import subprocess
import sys
import tempfile
import threading
import tkinter as tk
from tkinter import ttk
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


def wheel_pick(dx, dy, radius):
    """Point relative to the wheel centre -> (hue, saturation)."""
    hue = round(math.degrees(math.atan2(-dy, dx))) % 360
    return hue, min(100, round(math.hypot(dx, dy) / radius * 100))


def wheel_point(hue, sat, radius):
    angle = math.radians(hue)
    return math.cos(angle) * radius * sat / 100, -math.sin(angle) * radius * sat / 100


def to_hex(hue, sat):
    return "#%02x%02x%02x" % tuple(round(c * 255) for c in colorsys.hsv_to_rgb(hue / 360, sat / 100, 1))


BG, CARD, TEXT, MUTED, ACCENT = "#16171b", "#22242a", "#eceef2", "#9a9faa", "#5b8cff"
FONT = ("Noto Sans", 10)


def apply_theme(root):
    root.configure(bg=BG)
    style = ttk.Style(root)
    style.theme_use("clam")
    style.configure(".", background=BG, foreground=TEXT, font=FONT, borderwidth=0, focuscolor=ACCENT,
                    bordercolor=CARD, lightcolor=CARD, darkcolor=CARD, troughcolor=BG)
    style.configure("Card.TFrame", background=CARD)
    style.configure("Card.TLabel", background=CARD)
    style.configure("Muted.TLabel", foreground=MUTED)
    style.configure("Title.TLabel", font=("Noto Sans", 15, "bold"))
    style.configure("TButton", background="#30333b", padding=(14, 7))
    style.map("TButton", background=[("active", "#3d414b")])
    style.configure("Accent.TButton", background=ACCENT, foreground="#0b1020")
    style.map("Accent.TButton", background=[("active", "#7aa2ff")])
    style.configure("TNotebook", tabmargins=0)
    style.configure("TNotebook.Tab", background=BG, foreground=MUTED, padding=(22, 8))
    style.map("TNotebook.Tab", background=[("selected", CARD)], foreground=[("selected", TEXT)],
              lightcolor=[("selected", CARD)], padding=[("selected", (22, 8))])
    style.configure("Horizontal.TScale", background=ACCENT, troughcolor=BG, lightcolor=ACCENT, darkcolor=ACCENT, bordercolor=BG, gripcount=0)
    style.map("Horizontal.TScale", background=[("active", "#7aa2ff")])
    style.configure("TEntry", fieldbackground=BG, insertcolor=TEXT, padding=6)


class ColourWheel(tk.Canvas):
    """Angle is hue, distance from the centre is saturation. Click, drag or use the arrow keys."""

    def __init__(self, parent, size, on_change):
        super().__init__(parent, width=size, height=size, bg=CARD, highlightthickness=2,
                         highlightbackground=CARD, highlightcolor=ACCENT, takefocus=True, cursor="crosshair")
        self.radius, self.centre = size // 2 - 10, size // 2
        self.on_change = on_change
        self.image = tk.PhotoImage(width=size, height=size)
        rows = []
        for y in range(size):
            row = []
            for x in range(size):
                dx, dy = x - self.centre, y - self.centre
                inside = math.hypot(dx, dy) <= self.radius
                row.append(to_hex(*wheel_pick(dx, dy, self.radius)) if inside else CARD)
            rows.append("{%s}" % " ".join(row))
        self.image.put(" ".join(rows))
        self.create_image(2, 2, image=self.image, anchor="nw")
        self.marker = self.create_oval(0, 0, 0, 0, outline="white", width=3)
        self.set(0, 100)
        self.bind("<Button-1>", self._pointer)
        self.bind("<B1-Motion>", self._pointer)
        for key, dh, ds in (("Left", 5, 0), ("Right", -5, 0), ("Up", 0, 5), ("Down", 0, -5)):
            self.bind(f"<{key}>", lambda _, dh=dh, ds=ds: self._pick((self.hue + dh) % 360, max(0, min(100, self.sat + ds))))

    def set(self, hue, sat):
        self.hue, self.sat = hue, sat
        dx, dy = wheel_point(hue, sat, self.radius)
        x, y, r = self.centre + 2 + dx, self.centre + 2 + dy, 9
        self.coords(self.marker, x - r, y - r, x + r, y + r)
        self.itemconfigure(self.marker, fill=to_hex(hue, sat))

    def _pick(self, hue, sat):
        self.set(hue, sat)
        self.on_change()

    def _pointer(self, event):
        self.focus_set()
        self._pick(*wheel_pick(event.x - self.centre - 2, event.y - self.centre - 2, self.radius))


def slider(parent, title, low, high, start, show, on_change):
    """Labelled slider. Returns its IntVar; show() formats the value."""
    value, text = tk.IntVar(value=start), tk.StringVar()
    value.trace_add("write", lambda *_: text.set(show(value.get())))
    value.set(start)
    head = ttk.Frame(parent, style="Card.TFrame")
    head.pack(fill="x", pady=(10, 2))
    ttk.Label(head, text=title, style="Card.TLabel").pack(side="left")
    ttk.Label(head, textvariable=text, style="Card.TLabel").pack(side="right")

    def moved(raw):
        value.set(round(float(raw)))
        on_change()

    def jump(event):  # click anywhere on the track to go there
        event.widget.focus_set()
        moved(low + (high - low) * max(0, min(1, event.x / event.widget.winfo_width())))
        return "break"

    scale = ttk.Scale(parent, from_=low, to=high, value=start, command=moved, takefocus=True)
    scale.pack(fill="x")
    scale.bind("<Button-1>", jump)
    scale.bind("<B1-Motion>", jump)
    value.trace_add("write", lambda *_: scale.configure(value=value.get()))
    return value


def main():
    root = tk.Tk(className="neewer-light")
    root.title("Neewer GL1C")
    apply_theme(root)
    size = round(260 * max(1, root.winfo_fpixels("1i") / 96))  # keep the wheel usable on HiDPI
    latest = ["Starting..."]
    status = tk.StringVar(value=latest[0])
    link = Link(lambda text: latest.__setitem__(0, text))

    def poll():  # Tk must only be touched from its own thread
        status.set(latest[0])
        root.after(100, poll)

    header = ttk.Frame(root, padding=(16, 14, 16, 10))
    header.grid(row=0, column=0, columnspan=2, sticky="ew")
    ttk.Label(header, text="Neewer GL1C", style="Title.TLabel").pack(side="left")
    ttk.Button(header, text="Off", command=lambda: link.send("power", power(False))).pack(side="right")
    ttk.Button(header, text="On", style="Accent.TButton", command=lambda: link.send("power", power(True))).pack(side="right", padx=8)

    tabs = ttk.Notebook(root)
    tabs.grid(row=1, column=0, padx=(16, 8), sticky="nsew")
    colour_tab = ttk.Frame(tabs, style="Card.TFrame", padding=16)
    white_tab = ttk.Frame(tabs, style="Card.TFrame", padding=16)
    tabs.add(colour_tab, text="Colour")
    tabs.add(white_tab, text="White")
    percent = "{}%".format

    def send_colour():
        link.send("colour", color(wheel.hue, wheel.sat, colour_bri.get()))

    def send_white():
        link.send("white", white(white_bri.get(), temperature.get() * 100))

    wheel = ColourWheel(colour_tab, size, send_colour)
    wheel.pack()
    colour_bri = slider(colour_tab, "Brightness", 0, 100, 30, percent, send_colour)
    white_bri = slider(white_tab, "Brightness", 0, 100, 30, percent, send_white)
    temperature = slider(white_tab, "Temperature", 29, 70, 56, lambda v: f"{v * 100} K", send_white)

    for tab, apply, kind in ((colour_tab, send_colour, "colour"), (white_tab, send_white, "white")):
        row = ttk.Frame(tab, style="Card.TFrame")
        row.pack(side="bottom", fill="x", pady=(16, 0))
        ttk.Button(row, text=f"Use {kind}", style="Accent.TButton", command=apply).pack(side="left")
        ttk.Button(row, text="Save as preset", command=lambda kind=kind: save(kind)).pack(side="right")

    def current(kind):
        if kind == "colour":
            return [wheel.hue, wheel.sat, colour_bri.get()]
        return [white_bri.get(), temperature.get() * 100]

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
        store({**presets, label: [kind, current(kind)]})

    def selected():
        picked = listbox.curselection()
        return listbox.get(picked[0]) if picked else None

    def use(_=None):
        if not (label := selected()):
            return
        kind, values = presets[label]
        if kind == "colour":
            wheel.set(values[0], values[1])
            colour_bri.set(values[2])
            tabs.select(colour_tab)
            send_colour()
        else:
            white_bri.set(values[0])
            temperature.set(values[1] // 100)
            tabs.select(white_tab)
            send_white()

    def delete():
        if label := selected():
            store({k: v for k, v in presets.items() if k != label})

    saved = ttk.Frame(root, padding=(8, 0, 16, 0))
    saved.grid(row=1, column=1, sticky="nsew")
    ttk.Label(saved, text="Presets", style="Title.TLabel").pack(anchor="w")
    ttk.Label(saved, text="Name (an existing one is replaced)", style="Muted.TLabel").pack(anchor="w", pady=(8, 4))
    name = ttk.Entry(saved, font=FONT)
    name.pack(fill="x")
    listbox = tk.Listbox(saved, exportselection=False, bg=CARD, fg=TEXT, selectbackground=ACCENT, font=FONT,
                         selectforeground="#0b1020", borderwidth=8, relief="flat", activestyle="none",
                         highlightthickness=1, highlightbackground=CARD, highlightcolor=ACCENT)
    listbox.pack(fill="both", expand=True, pady=8)
    listbox.insert("end", *sorted(presets))
    listbox.bind("<Double-Button-1>", use)
    listbox.bind("<Return>", use)
    listbox.bind("<<ListboxSelect>>", lambda _: selected() and (name.delete(0, "end"), name.insert(0, selected())))
    ttk.Button(saved, text="Apply", command=use).pack(side="left")
    ttk.Button(saved, text="Delete", command=delete).pack(side="right")
    if broken:
        latest[0] = broken

    ttk.Label(root, textvariable=status, style="Muted.TLabel", padding=(16, 10), wraplength=size * 2).grid(
        row=2, column=0, columnspan=2, sticky="w")
    root.resizable(False, False)
    poll()
    root.protocol("WM_DELETE_WINDOW", lambda: (link.close(), root.destroy()))
    root.mainloop()


def test():
    assert power(True).hex() == "78810101fb"
    assert power(False).hex() == "78810102fc"
    assert color(0, 100, 30).hex() == "7886040000641e84"
    assert color(360, 100, 30)[3:5] == bytes([0x68, 0x01])
    assert white(30, 5600)[:-1].hex() == "7887051e38320000"
    assert wheel_pick(100, 0, 100) == (0, 100)
    assert wheel_pick(0, -50, 100) == (90, 50)
    assert wheel_pick(0, 500, 100) == (270, 100)  # dragging outside the wheel
    assert wheel_pick(*wheel_point(210, 80, 120), 120) == (210, 80)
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
