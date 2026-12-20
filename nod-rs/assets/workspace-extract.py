import io
import os
import posixpath
import re
import subprocess
import sys
import tempfile
import threading
import zipfile
import xml.etree.ElementTree as ET

OUTPUT_CHARS = 3000000
FILE_BYTES = 50000000
PART_BYTES = 30000000
TOTAL_BYTES = 80000000
MEMBERS = 5000
SHEETS = 100
SHEET_ROWS = 100000
SHEET_COLUMNS = 500
SLIDES = 500
PDF_SECONDS = 25
PDF_BYTES = 12000000
MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
WORD = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
DRAWING = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
SHEET = "{" + MAIN + "}"
RELATION = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"


def fail(message):
    sys.stderr.write(message + "\n")
    sys.exit(3)


class Full(Exception):
    pass


class Lines:
    def __init__(self):
        self.items = []
        self.size = 0

    def add(self, line):
        line = line.replace("\r", " ").replace("\n", " ").replace("\x0b", " ")
        self.size += len(line) + 1
        if self.size > OUTPUT_CHARS:
            raise Full()
        self.items.append(line)

    def has_text(self):
        return any(item.strip() and not item.startswith("[") for item in self.items)


class Bundle:
    def __init__(self, path, kind):
        try:
            self.archive = zipfile.ZipFile(path)
            infos = self.archive.infolist()
        except (zipfile.BadZipFile, OSError, NotImplementedError):
            fail("This is not a valid %s file, or it is damaged or protected with a password." % kind)
        if len(infos) > MEMBERS:
            fail("This %s file holds %d parts, more than the %d that are read." % (kind, len(infos), MEMBERS))
        self.names = {info.filename: info for info in infos}
        self.used = 0
        self.kind = kind

    def read(self, name):
        info = self.names.get(name)
        if info is None:
            return None
        if info.file_size > PART_BYTES:
            fail("A part of this %s file is larger than %d bytes once unpacked, so it is not read." % (self.kind, PART_BYTES))
        try:
            with self.archive.open(info) as handle:
                data = handle.read(PART_BYTES + 1)
        except (zipfile.BadZipFile, RuntimeError, NotImplementedError, OSError, EOFError):
            fail("This %s file is damaged or protected with a password." % self.kind)
        if len(data) > PART_BYTES:
            fail("A part of this %s file is larger than %d bytes once unpacked, so it is not read." % (self.kind, PART_BYTES))
        self.used += len(data)
        if self.used > TOTAL_BYTES:
            fail("This %s file is larger than %d bytes once unpacked, so it is not read." % (self.kind, TOTAL_BYTES))
        return data


def events(data, kinds=("start", "end")):
    upper = data.upper()
    if b"<!DOCTYPE" in upper or b"<!ENTITY" in upper:
        fail("This file declares XML entities, which are refused.")
    if b"\x00" in data[:64]:
        fail("This file uses an XML encoding that is not read.")
    try:
        for event in ET.iterparse(io.BytesIO(data), events=kinds):
            yield event
    except ET.ParseError as error:
        fail("A part of this file is not valid XML: %s" % error)


def text_of(data, ns, out):
    rows = []
    cells = []
    para = []
    for event, element in events(data):
        tag = element.tag
        if event == "start":
            if tag == ns + "tr":
                rows.append([])
            elif tag == ns + "tc":
                cells.append([])
            continue
        if tag == ns + "t":
            para.append(element.text or "")
        elif tag == ns + "tab":
            para.append("\t")
        elif tag in (ns + "br", ns + "cr"):
            para.append(" ")
        elif tag == ns + "p":
            line = "".join(para)
            para = []
            if cells:
                cells[-1].append(line)
            else:
                out.add(line)
        elif tag == ns + "tc":
            cell = " ".join(part for part in cells.pop() if part)
            if rows:
                rows[-1].append(cell)
        elif tag == ns + "tr":
            line = "\t".join(rows.pop())
            if cells:
                cells[-1].append(line)
            else:
                out.add(line)
        element.clear()


def docx(path, out):
    bundle = Bundle(path, "Word")
    data = bundle.read("word/document.xml")
    if data is None:
        fail("This is not a Word document: word/document.xml is missing.")
    text_of(data, WORD, out)


def column(reference):
    number = 0
    for character in reference:
        if "A" <= character <= "Z":
            number = number * 26 + ord(character) - 64
        else:
            break
    return number - 1


def shared_strings(bundle):
    data = bundle.read("xl/sharedStrings.xml")
    found = []
    if data is None:
        return found
    parts = []
    phonetic = 0
    for event, element in events(data):
        tag = element.tag
        if event == "start":
            if tag == SHEET + "si":
                parts = []
            elif tag == SHEET + "rPh":
                phonetic += 1
            continue
        if tag == SHEET + "t" and not phonetic:
            parts.append(element.text or "")
        elif tag == SHEET + "rPh":
            phonetic -= 1
        elif tag == SHEET + "si":
            found.append("".join(parts))
        element.clear()
    return found


def sheet_files(bundle):
    data = bundle.read("xl/workbook.xml")
    if data is None:
        fail("This is not an Excel workbook: xl/workbook.xml is missing.")
    sheets = []
    for event, element in events(data, ("end",)):
        if element.tag == SHEET + "sheet":
            sheets.append((element.get("name") or "Sheet", element.get(RELATION), element.get("state")))
    targets = {}
    rels = bundle.read("xl/_rels/workbook.xml.rels")
    if rels is not None:
        for event, element in events(rels, ("end",)):
            if element.tag.endswith("Relationship"):
                targets[element.get("Id")] = element.get("Target") or ""
    found = []
    for name, identifier, state in sheets[:SHEETS]:
        target = targets.get(identifier, "")
        if not target:
            continue
        path = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join("xl", target))
        found.append((name, path, state))
    return found


def xlsx(path, out):
    bundle = Bundle(path, "Excel")
    strings = shared_strings(bundle)
    for name, part, state in sheet_files(bundle):
        out.add("[Sheet: %s%s]" % (name, " (hidden)" if state in ("hidden", "veryHidden") else ""))
        data = bundle.read(part)
        if data is None:
            continue
        rows = 0
        row = {}
        kind = ""
        reference = ""
        value = None
        formula = ""
        inline = []
        in_cell = False
        for event, element in events(data):
            tag = element.tag
            if event == "start":
                if tag == SHEET + "row":
                    row = {}
                elif tag == SHEET + "c":
                    in_cell = True
                    kind = element.get("t") or ""
                    reference = element.get("r") or ""
                    value = None
                    formula = ""
                    inline = []
                continue
            if tag == SHEET + "v" and in_cell:
                value = element.text or ""
            elif tag == SHEET + "t" and in_cell:
                inline.append(element.text or "")
            elif tag == SHEET + "f" and in_cell:
                formula = element.text or ""
            elif tag == SHEET + "c":
                in_cell = False
                if kind == "s":
                    try:
                        shown = strings[int(value)]
                    except (TypeError, ValueError, IndexError):
                        shown = ""
                elif kind == "inlineStr":
                    shown = "".join(inline)
                elif kind == "b":
                    shown = "TRUE" if value == "1" else "FALSE"
                elif formula and not value:
                    shown = "=" + formula
                else:
                    shown = value or ""
                index = column(reference) if reference else len(row)
                if shown != "" and 0 <= index < SHEET_COLUMNS:
                    row[index] = shown
            elif tag == SHEET + "row":
                width = max(row) + 1 if row else 0
                out.add("\t".join(row.get(index, "") for index in range(width)))
                rows += 1
                if rows >= SHEET_ROWS:
                    out.add("[The sheet continues after row %d and was cut.]" % rows)
                    break
            element.clear()


def number_of(name):
    return int(re.search(r"(\d+)\.xml$", name).group(1))


def pptx(path, out):
    bundle = Bundle(path, "PowerPoint")
    slides = sorted((name for name in bundle.names if re.fullmatch(r"ppt/slides/slide\d+\.xml", name)), key=number_of)
    if not slides:
        fail("This is not a PowerPoint file: it has no slides.")
    for index, name in enumerate(slides[:SLIDES], 1):
        out.add("[Slide %d]" % index)
        text_of(bundle.read(name), DRAWING, out)
        notes = bundle.read("ppt/notesSlides/notesSlide%d.xml" % number_of(name))
        if notes is not None:
            out.add("[Notes]")
            text_of(notes, DRAWING, out)
    if len(slides) > SLIDES:
        out.add("[The file has %d slides; the first %d are shown.]" % (len(slides), SLIDES))


def pdf(path, out):
    with tempfile.TemporaryFile() as errors:
        process = subprocess.Popen(
            ["pdftotext", "-layout", "-enc", "UTF-8", path, "-"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=errors,
        )
        stopped = []

        def stop():
            stopped.append(True)
            process.kill()

        timer = threading.Timer(PDF_SECONDS, stop)
        timer.start()
        data = process.stdout.read(PDF_BYTES + 1)
        cut = len(data) > PDF_BYTES
        if cut:
            process.kill()
        process.wait()
        timer.cancel()
        errors.seek(0)
        complaint = errors.read(600).decode("utf-8", "replace").strip()
    if stopped:
        fail("Reading this PDF took longer than %d seconds." % PDF_SECONDS)
    if process.returncode not in (0, -9) or (process.returncode == -9 and not cut):
        fail("This PDF could not be read%s" % (": " + complaint if complaint else "."))
    pages = data[:PDF_BYTES].decode("utf-8", "replace").split("\f")
    if pages and not pages[-1].strip():
        pages.pop()
    if not any(page.strip() for page in pages):
        fail("This PDF has no text layer. Its %d page(s) look scanned, so they are pictures and there is no text to read. A command can run OCR on them (tesseract is installed), or ask the owner for a text version." % len(pages))
    for number, page in enumerate(pages, 1):
        out.add("[Page %d]" % number)
        for line in page.splitlines():
            out.add(line.rstrip())
    if cut:
        out.add("[The PDF holds more text than is read here and was cut.]")


def main():
    kind = sys.argv[1]
    path = sys.argv[2]
    if os.path.getsize(path) > FILE_BYTES:
        fail("This file is larger than %d bytes, so it is not read." % FILE_BYTES)
    out = Lines()
    readers = {"pdf": pdf, "docx": docx, "xlsx": xlsx, "pptx": pptx}
    try:
        readers[kind](path, out)
    except Full:
        out.items.append("[The text continues beyond %d characters and was cut.]" % OUTPUT_CHARS)
    if kind != "pdf" and not out.has_text():
        fail("This %s file has no text to read." % kind)
    sys.stdout.write("\n".join(out.items) + "\n")


main()
