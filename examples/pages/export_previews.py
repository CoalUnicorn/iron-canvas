"""Build the gallery images with the Iron Canvas SVG exporter."""

from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
from xml.dom import minidom
from zipfile import ZipFile


PAGES = Path(__file__).resolve().parent
EXAMPLES = PAGES.parent
ROOT = EXAMPLES.parent


def sample_wordle(destination):
    # Keep the live puzzle and its source workbook independent of the preview.
    source = EXAMPLES / "wordle-web/assets/wordle.xlsx"
    with ZipFile(source) as workbook, ZipFile(destination, "w") as sample:
        for entry in workbook.infolist():
            data = workbook.read(entry)
            if entry.filename == "xl/worksheets/sheet1.xml":
                sheet = minidom.parseString(data)
                cells = {c.getAttribute("r"): c for c in sheet.getElementsByTagName("c")}
                formula = cells["N2"].getElementsByTagName("f")[0].firstChild
                if "TODAY()" not in formula.data:
                    raise ValueError("The daily answer formula has changed.")
                formula.data = formula.data.replace("TODAY()", "DATE(2024,1,24)")
                for row, guess in enumerate(("SLATE", "CRANE", "PLANE"), start=4):
                    for column, letter in zip("DEFGH", guess):
                        cell = cells[f"{column}{row}"]
                        while cell.firstChild:
                            cell.removeChild(cell.firstChild)
                        cell.setAttribute("t", "inlineStr")
                        value = cell.appendChild(sheet.createElement("is"))
                        value.appendChild(sheet.createElement("t")).appendChild(
                            sheet.createTextNode(letter)
                        )
                data = sheet.toxml(encoding="UTF-8")
            sample.writestr(entry, data)


def export(workbook, sheet, cells, filename):
    run(
        ["cargo", "run", "--locked", "-p", "iron-canvas", "--example",
         "export_workbook", "--", workbook, "--sheet", sheet, "--range", cells,
         "--output", PAGES / "previews" / filename],
        cwd=ROOT,
        check=True,
    )


if __name__ == "__main__":
    (PAGES / "previews").mkdir(exist_ok=True)
    with TemporaryDirectory() as directory:
        sample = Path(directory) / "wordle.xlsx"
        sample_wordle(sample)
        export(sample, "Wordle", "D4:H7", "wordle.svg")
    export(EXAMPLES / "doom-web/assets/Doom.xlsx", "Screen", "A1:CW62", "doom.svg")
