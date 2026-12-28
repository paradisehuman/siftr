# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow"]
# ///
"""Renders demo.gif by running the real binary and drawing what it prints.

    cargo build --release && uv run docs/demo/record.py

Only the typing is staged. Every line of output comes from siftr, searching this
repository, at the moment the script runs.
"""

import re
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
SCENES = [
    r"siftr 'fn \w+_rules'",
    r"siftr -t rust -C1 'impl Drop'",
    r"siftr -S -w -c glob src",
    r"siftr -N -o 'Token::\w+' src/glob.rs | sort -u",
]
COLUMNS, ROWS = 84, 20
SIZE, PAD = 20, 18
BACKGROUND, TEXT, PROMPT = "#1a1b26", "#c0caf5", "#7aa2f7"
STYLES = {"0": (TEXT, False), "35": ("#bb9af7", False), "32": ("#9ece6a", False), "1;31": ("#ff7a93", True)}

FONTS = [
    ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", SIZE, index=index) for index in (0, 1)
]
CELL = round(FONTS[0].getlength("M"))
LINE = round(SIZE * 1.4)


def spans(line):
    """Splits a line of ANSI output into (text, colour, bold)."""
    color, bold = TEXT, False
    for i, part in enumerate(re.split(r"\x1b\[([\d;]*)m", line)):
        if i % 2:
            color, bold = STYLES[part]
        elif part:
            yield part, color, bold


def draw(lines, cursor):
    image = Image.new("RGB", (COLUMNS * CELL + 2 * PAD, ROWS * LINE + 2 * PAD), BACKGROUND)
    canvas = ImageDraw.Draw(image)
    lines = lines[-ROWS:]
    for row, line in enumerate(lines):
        column = 0
        for text, color, bold in line:
            text = text[: COLUMNS - column]
            position = (PAD + column * CELL, PAD + row * LINE)
            canvas.text(position, text, font=FONTS[bold], fill=color)
            column += len(text)
        if cursor and row == len(lines) - 1:
            x, y = PAD + column * CELL, PAD + row * LINE
            canvas.rectangle((x, y, x + CELL, y + LINE - 5), fill=TEXT)
    return image


def main():
    frames, durations = [], []

    def show(lines, milliseconds, cursor=True):
        frames.append(draw(lines, cursor))
        durations.append(milliseconds)

    screen = []
    for command in SCENES:
        for end in range(0, len(command) + 1, 2):
            show(screen + [[("$ ", PROMPT, True), (command[:end], TEXT, False)]], 60)
        screen.append([("$ ", PROMPT, True), (command, TEXT, False)])
        show(screen, 350)
        # What siftr would do by itself if it were writing to a terminal.
        flags = "" if "|" in command else " --color=always --heading"
        output = subprocess.run(
            command.replace("siftr", str(ROOT / "target/release/siftr") + flags, 1),
            shell=True, cwd=ROOT, check=True, capture_output=True, text=True,
            stdin=subprocess.DEVNULL,
        ).stdout
        screen += [list(spans(line)) for line in output.splitlines()] + [[]]
        show(screen + [[("$ ", PROMPT, True)]], 2600)

    # One palette for every frame, so that colours do not flicker.
    palette = frames[-1].quantize(colors=32)
    frames = [frame.quantize(palette=palette, dither=Image.Dither.NONE) for frame in frames]
    target = Path(__file__).with_name("demo.gif")
    frames[0].save(
        target, save_all=True, append_images=frames[1:], duration=durations, loop=0, optimize=True
    )
    print(f"{target}: {len(frames)} frames, {target.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
