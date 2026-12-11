"""Build gallery previews with the IronCalc Python binding and Iron Canvas."""

from pathlib import Path
from shutil import copyfile
from subprocess import run
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET

import ironcalc


PAGES = Path(__file__).resolve().parent
EXAMPLES = PAGES.parent
PREVIEWS = PAGES / "previews"
SVG = "http://www.w3.org/2000/svg"
ET.register_namespace("", SVG)


def export(workbook, sheet, cells, output):
    run(
        ["cargo", "run", "--locked", "-p", "iron-canvas", "--example",
         "export_workbook", "--", workbook, "--sheet", sheet, "--range", cells,
         "--output", output],
        cwd=EXAMPLES.parent,
        check=True,
    )


def animate(frames, output):
    # Place whole exported boards side by side. Move one board into view
    # at a time. Hold the solved board for two intervals before the loop.
    first = ET.parse(frames[0]).getroot()
    animation = ET.Element(first.tag, first.attrib)
    animation.set("overflow", "hidden")
    ET.SubElement(animation, "title").text = "Wordle sample guesses"
    strip = ET.SubElement(animation, "g")
    width = int(first.attrib["width"])
    positions = []
    for index, path in enumerate(frames):
        # Clip and gradient IDs start at zero in each export. Give each
        # frame its own IDs before the frames share one SVG document.
        prefix = f"frame{index}-"
        svg = path.read_text().replace(' id="', f' id="{prefix}')
        svg = svg.replace("url(#", f"url(#{prefix}")
        frame = ET.fromstring(svg)
        if index:
            # All frames use the same font. Embed it once.
            defs = frame.find(f"{{{SVG}}}defs")
            defs.remove(defs.find(f"{{{SVG}}}style"))
        frame.set("x", str(index * width))
        strip.append(frame)
        positions.append(f"{-index * width} 0")
    ET.SubElement(strip, "animateTransform", {
        "attributeName": "transform", "type": "translate", "calcMode": "discrete",
        "values": ";".join([*positions, positions[-1]]),
        "dur": "6s", "repeatCount": "indefinite",
    })
    ET.ElementTree(animation).write(output, encoding="utf-8")


def export_wordle(directory):
    model = ironcalc.load_from_xlsx(str(EXAMPLES / "wordle-web/assets/wordle.xlsx"))
    sheet = [item["name"] for item in model.get_worksheets_properties()].index("Wordle")

    # Fix the date in memory so each build uses the same daily puzzle.
    formula = model.get_cell_formula(sheet, 2, 14)
    if not formula or "TODAY()" not in formula:
        raise ValueError("The daily answer formula in Wordle!N2 has changed.")
    fixed_date = formula.replace("TODAY()", "DATE(2024,1,24)")
    model.set_user_array_formula(sheet, 2, 14, 1, 1, fixed_date)

    # Start with an empty board even if the source contains sample guesses.
    for row in range(4, 10):
        for column in range(4, 9):
            model.set_user_input(sheet, row, column, "")
    frames = []
    for turn, guess in enumerate(("", "WORLD", "SLATE", "CRANE", "PLANE")):
        for column, letter in enumerate(guess, start=4):
            model.set_user_input(sheet, 3 + turn, column, letter)
        model.evaluate()
        snapshot = directory / f"guess-{turn}.xlsx"
        model.save_to_xlsx(str(snapshot))
        frame = snapshot.with_suffix(".svg")
        export(snapshot, "Wordle", "B4:K15", frame)
        frames.append(frame)

    animate(frames, directory / "wordle-animated.svg")
    copyfile(frames[-1], PREVIEWS / "wordle.svg")
    copyfile(directory / "wordle-animated.svg", PREVIEWS / "wordle-animated.svg")


if __name__ == "__main__":
    PREVIEWS.mkdir(exist_ok=True)
    with TemporaryDirectory() as temporary:
        directory = Path(temporary)
        export_wordle(directory)
        doom = ironcalc.load_from_xlsx(str(EXAMPLES / "doom-web/assets/Doom.xlsx"))
        doom.evaluate()
        snapshot = directory / "Doom.xlsx"
        doom.save_to_xlsx(str(snapshot))
        export(snapshot, "Screen", "A1:CW62", PREVIEWS / "doom.svg")
