"""Build gallery previews with the IronCalc Python binding and Iron Canvas."""

import re
from base64 import b64encode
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


def wordle_frames(paths):
    for index, path in enumerate(paths):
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
        yield frame


def animate(frames, canvas, title, duration, output):
    # Show one complete frame at a time. Hold the last frame before the loop.
    animation = ET.Element(canvas.tag, canvas.attrib)
    animation.set("overflow", "hidden")
    ET.SubElement(animation, "title").text = title
    strip = ET.SubElement(animation, "g")
    width = int(canvas.attrib["width"])
    positions = []
    for index, frame in enumerate(frames):
        frame.set("x", str(index * width))
        strip.append(frame)
        positions.append(f"{-index * width} 0")
    ET.SubElement(strip, "animateTransform", {
        "attributeName": "transform", "type": "translate", "calcMode": "discrete",
        "values": ";".join([*positions, positions[-1]]),
        "dur": duration, "repeatCount": "indefinite",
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

    animate(wordle_frames(frames), ET.parse(frames[0]).getroot(), "Wordle sample guesses",
            "6s", directory / "wordle-animated.svg")
    copyfile(frames[-1], PREVIEWS / "wordle.svg")
    copyfile(directory / "wordle-animated.svg", PREVIEWS / "wordle-animated.svg")


def export_doom(directory):
    model = ironcalc.load_from_xlsx(str(EXAMPLES / "doom-web/assets/Doom.xlsx"))
    sheet = [item["name"] for item in model.get_worksheets_properties()].index("Displacements")
    names = {
        item["name"]: item["formula"]
        for item in model.get_defined_name_list() if item["scope"] is None
    }

    def cells(name):
        match = re.fullmatch(r"Displacements!\$([A-Z]+)\$(\d+):\$\1\$(\d+)", names[name])
        if not match:
            raise ValueError(f"{name} needs a single column on Displacements.")
        letters, start, end = match.groups()
        column = ironcalc.column_number_from_name(letters)
        return [(sheet, row, column) for row in range(int(start), int(end) + 1)]

    target = cells("NewPosition")
    moves = ("Forward", "Forward","Forward", "Forward", "TRight", "TRight", "TLeft", "TLeft", "Forward", "Forward")
    images = []
    model.evaluate()
    for index, action in enumerate((None, *moves)):
        if action:
            # The action formulas read NewPosition. Copy every result before
            # writing the position, then calculate the next game state once.
            values = [model.get_cell_value(*cell) for cell in cells(action)]
            for cell, value in zip(target, values, strict=True):
                if isinstance(value, str):
                    model.update_cell_with_text(*cell, value)
                else:
                    model.update_cell_with_number(*cell, value)
            model.evaluate()

        snapshot = directory / f"doom-{index}.xlsx"
        model.save_to_xlsx(str(snapshot))
        screen = snapshot.with_suffix(".svg")
        export(snapshot, "Screen", "A1:CW62", screen)
        # Draw each frame at native size so scaled cell edges stay together.
        image = snapshot.with_suffix(".png")
        run(["rsvg-convert", screen, "--output", image], check=True)
        images.append(image)

    first_screen = images[0].with_suffix(".svg")
    canvas = ET.parse(first_screen).getroot()
    frames = []
    for image in images:
        frames.append(ET.Element("image", {
            "width": canvas.attrib["width"], "height": canvas.attrib["height"],
            "href": "data:image/png;base64," + b64encode(image.read_bytes()).decode("ascii"),
        }))
    animated = directory / "doom-animated.svg"
    animate(frames, canvas, "Doom maze movement", "4s", animated)
    copyfile(first_screen, PREVIEWS / "doom.svg")
    copyfile(images[0], PREVIEWS / "doom-thumbnail.png")
    copyfile(animated, PREVIEWS / animated.name)


if __name__ == "__main__":
    PREVIEWS.mkdir(exist_ok=True)
    with TemporaryDirectory() as temporary:
        directory = Path(temporary)
        export_wordle(directory)
        export_doom(directory)
