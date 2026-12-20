import csv
import io
import os
import re
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

INPUT_BYTES = 200000
OUTPUT_BYTES = 20000000
ROWS = 20000
COLUMNS = 200
SHEETS = 20
BLOCKS = 5000
CONVERT_SECONDS = 60
RTL = re.compile("[֐-ࣿיִ-﷿ﹰ-﻿]")
LATIN = re.compile("[A-Za-z]")
NUMBER = re.compile(r"^-?(0|[1-9][0-9]{0,14})(\.[0-9]+)?$")
NOD_PART = re.compile(r"^(\[Content_Types\]\.xml|_rels/\.rels|docProps/app\.xml|xl/(workbook|styles)\.xml|xl/_rels/workbook\.xml\.rels|xl/worksheets/sheet[0-9]+\.xml)$")
NOD_MARK = b"<Application>Nod</Application>"
INLINE = re.compile(r"(\*\*[^*]+\*\*|\*[^*\s][^*]*\*|\[[^\]]+\]\([^)\s]+\))")
LINK = re.compile(r"^\[([^\]]+)\]\(([^)\s]+)\)$")
NAMESPACES = (
    "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" "
    "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\""
)
HEAD = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n"
FONT = "<w:rFonts w:ascii=\"Noto Sans\" w:hAnsi=\"Noto Sans\" w:cs=\"Noto Sans\"/>"


def fail(message, code=3):
    sys.stderr.write(message + "\n")
    sys.exit(code)


def is_rtl(text):
    for character in text:
        if RTL.match(character):
            return True
        if LATIN.match(character):
            return False
    return False


def clean(text):
    return "".join(c for c in text if c in "\t\n" or ord(c) >= 32 and not 127 <= ord(c) < 160)


def run_xml(text, bold=False, italic=False, rtl=False, size=None, link=None):
    properties = FONT
    if bold:
        properties += "<w:b/><w:bCs/>"
    if italic:
        properties += "<w:i/><w:iCs/>"
    if link:
        properties += "<w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/>"
    if size:
        properties += "<w:sz w:val=\"%d\"/><w:szCs w:val=\"%d\"/>" % (size, size)
    if rtl:
        properties += "<w:rtl/>"
    run = "<w:r><w:rPr>%s</w:rPr><w:t xml:space=\"preserve\">%s</w:t></w:r>" % (properties, escape(text))
    if link is not None:
        return "<w:hyperlink r:id=\"%s\">%s</w:hyperlink>" % (link, run)
    return run


class Document:
    def __init__(self):
        self.body = []
        self.links = []
        self.paragraphs = 0
        self.tables = 0
        self.headings = 0

    def link_id(self, target):
        if not re.match(r"^https?://", target):
            return None
        self.links.append(target)
        return "rId%d" % (len(self.links) + 10)

    def runs(self, text, rtl, bold=False, size=None):
        parts = []
        for piece in INLINE.split(text):
            if not piece:
                continue
            link = LINK.match(piece)
            if link:
                identifier = self.link_id(link.group(2))
                if identifier:
                    parts.append(run_xml(link.group(1), bold, False, rtl, size, identifier))
                else:
                    parts.append(run_xml(piece, bold, False, rtl, size))
            elif piece.startswith("**") and piece.endswith("**") and len(piece) > 4:
                parts.append(run_xml(piece[2:-2], True, False, rtl, size))
            elif piece.startswith("*") and piece.endswith("*") and len(piece) > 2:
                parts.append(run_xml(piece[1:-1], bold, True, rtl, size))
            else:
                parts.append(run_xml(piece, bold, False, rtl, size))
        return "".join(parts)

    def paragraph(self, text, style=None, indent=0, hanging=0, bold=False, size=None, force_rtl=None):
        rtl = is_rtl(text) if force_rtl is None else force_rtl
        properties = ""
        if style:
            properties += "<w:pStyle w:val=\"%s\"/>" % style
        if rtl:
            properties += "<w:bidi/>"
        if indent:
            properties += "<w:ind w:%s=\"%d\" w:hanging=\"%d\"/>" % ("right" if rtl else "left", indent, hanging)
        if rtl:
            properties += "<w:jc w:val=\"left\"/>"
        return "<w:p><w:pPr>%s</w:pPr>%s</w:p>" % (properties, self.runs(text, rtl, bold, size))

    def table(self, rows):
        width = max(len(row) for row in rows)
        rtl = is_rtl(" ".join(" ".join(row) for row in rows))
        grid = "".join("<w:gridCol w:w=\"%d\"/>" % (9000 // width) for _ in range(width))
        out = [
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/>%s<w:tblLook w:val=\"04A0\"/></w:tblPr><w:tblGrid>%s</w:tblGrid>"
            % ("<w:bidiVisual/>" if rtl else "", grid)
        ]
        for index, row in enumerate(rows):
            cells = row + [""] * (width - len(row))
            out.append("<w:tr>")
            if index == 0:
                out[-1] += "<w:trPr><w:tblHeader/></w:trPr>"
            for cell in cells:
                shade = "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"E7E6E6\"/>" if index == 0 else ""
                out.append(
                    "<w:tc><w:tcPr>%s</w:tcPr>%s</w:tc>"
                    % (shade, self.paragraph(cell, bold=index == 0, force_rtl=rtl))
                )
            out.append("</w:tr>")
        out.append("</w:tbl>")
        self.body.append("".join(out))
        self.body.append("<w:p/>")
        self.tables += 1

    def build(self, markdown):
        lines = markdown.replace("\r\n", "\n").replace("\r", "\n").split("\n")
        paragraph = []
        table = []

        def flush():
            if paragraph:
                self.body.append(self.paragraph(" ".join(paragraph)))
                self.paragraphs += 1
                paragraph.clear()

        def flush_table():
            if table:
                rows = [row for row in table if not all(re.match(r"^:?-{2,}:?$", cell) for cell in row)]
                if rows:
                    self.table(rows)
                table.clear()

        for line in lines:
            if len(self.body) > BLOCKS:
                fail("The document has more than %d blocks. Split it into smaller files." % BLOCKS)
            stripped = line.strip()
            if stripped.startswith("|") and stripped.count("|") >= 2:
                flush()
                inner = stripped.strip("|")
                table.append([cell.strip() for cell in inner.split("|")])
                continue
            flush_table()
            heading = re.match(r"^(#{1,6})\s+(.*)$", stripped)
            bullet = re.match(r"^[-*+]\s+(.*)$", stripped)
            number = re.match(r"^(\d+)[.)]\s+(.*)$", stripped)
            if not stripped:
                flush()
            elif heading:
                flush()
                self.body.append(self.paragraph(heading.group(2), "Heading%d" % len(heading.group(1))))
                self.headings += 1
            elif bullet:
                flush()
                item = "• " + bullet.group(1)
                depth = (len(line) - len(line.lstrip())) // 2
                self.body.append(self.paragraph(item, indent=360 + depth * 360, hanging=240))
                self.paragraphs += 1
            elif number:
                flush()
                item = number.group(1) + ". " + number.group(2)
                self.body.append(self.paragraph(item, indent=480, hanging=360))
                self.paragraphs += 1
            else:
                paragraph.append(stripped)
        flush()
        flush_table()

    def parts(self):
        rels = "".join(
            "<Relationship Id=\"rId%d\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"%s\" TargetMode=\"External\"/>"
            % (index + 11, escape(target, {"\"": "&quot;"}))
            for index, target in enumerate(self.links)
        )
        styles = [
            "<w:docDefaults><w:rPrDefault><w:rPr>%s<w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>"
            % FONT,
            "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>",
            "<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>",
            "<w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:tblPr><w:tblBorders>"
            + "".join("<w:%s w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"808080\"/>" % side for side in ("top", "left", "bottom", "right", "insideH", "insideV"))
            + "</w:tblBorders></w:tblPr></w:style>",
        ]
        for level, size in enumerate((40, 32, 28, 26, 24, 22), 1):
            styles.append(
                "<w:style w:type=\"paragraph\" w:styleId=\"Heading%d\"><w:name w:val=\"heading %d\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/><w:outlineLvl w:val=\"%d\"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val=\"%d\"/><w:szCs w:val=\"%d\"/></w:rPr></w:style>"
                % (level, level, level - 1, size, size)
            )
        document = "<w:document %s><w:body>%s<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>" % (
            NAMESPACES,
            "".join(self.body),
        )
        return {
            "[Content_Types].xml": HEAD
            + "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>",
            "_rels/.rels": HEAD
            + "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>",
            "word/document.xml": HEAD + document,
            "word/styles.xml": HEAD + "<w:styles %s>%s</w:styles>" % (NAMESPACES, "".join(styles)),
            "word/_rels/document.xml.rels": HEAD
            + "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>%s</Relationships>"
            % rels,
        }


def zipped(parts):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, content in parts.items():
            archive.writestr(name, content.encode("utf-8"))
    return buffer.getvalue()


def make_docx(text):
    document = Document()
    document.build(text)
    if not document.body:
        fail("The document has no text.")
    summary = "%d headings, %d paragraphs and list items, %d tables" % (
        document.headings,
        document.paragraphs,
        document.tables,
    )
    return zipped(document.parts()), summary, text


def column_name(index):
    name = ""
    index += 1
    while index:
        index, remainder = divmod(index - 1, 26)
        name = chr(65 + remainder) + name
    return name


def split_sheets(text):
    sheets = []
    current = None
    for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        marker = re.match(r"^#{1,2}\s*sheet\s*:\s*(.+?)\s*$", line, re.IGNORECASE)
        if marker:
            current = [marker.group(1), []]
            sheets.append(current)
        elif current is None:
            current = ["Sheet1", [line]]
            sheets.append(current)
        else:
            current[1].append(line)
    named = []
    for name, lines in sheets:
        body = "\n".join(lines).strip("\n")
        if not body.strip():
            continue
        title = re.sub(r"[\[\]:*?/\\]", " ", name).strip()[:31] or "Sheet%d" % (len(named) + 1)
        while any(title.lower() == other[0].lower() for other in named):
            title = (title[:28] + "_%d" % (len(named) + 1))[:31]
        named.append((title, body))
    return named


def sheet_xml(rows):
    widths = []
    rtl_cells = 0
    text_cells = 0
    out = []
    for number, row in enumerate(rows, 1):
        cells = []
        for column, value in enumerate(row):
            value = clean(value)
            if column >= len(widths):
                widths.append(8)
            widths[column] = min(60, max(widths[column], len(value) + 2))
            if not value:
                continue
            reference = "%s%d" % (column_name(column), number)
            style = " s=\"1\"" if number == 1 else ""
            if NUMBER.match(value.strip()):
                cells.append("<c r=\"%s\"%s><v>%s</v></c>" % (reference, style, value.strip()))
            elif value.startswith("=") and len(value) > 1:
                cells.append("<c r=\"%s\"%s><f>%s</f></c>" % (reference, style, escape(value[1:])))
            else:
                text_cells += 1
                if is_rtl(value):
                    rtl_cells += 1
                cells.append(
                    "<c r=\"%s\"%s t=\"inlineStr\"><is><t xml:space=\"preserve\">%s</t></is></c>"
                    % (reference, style, escape(value))
                )
        out.append("<row r=\"%d\">%s</row>" % (number, "".join(cells)))
    columns = "".join(
        "<col min=\"%d\" max=\"%d\" width=\"%d\" customWidth=\"1\"/>" % (index + 1, index + 1, width)
        for index, width in enumerate(widths)
    )
    right_to_left = " rightToLeft=\"1\"" if text_cells and rtl_cells * 2 > text_cells else ""
    return (
        HEAD
        + "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"%s><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><cols>%s</cols><sheetData>%s</sheetData></worksheet>"
        % (right_to_left, columns, "".join(out))
    )


def make_xlsx(text):
    sheets = split_sheets(text)
    if not sheets:
        fail("The spreadsheet has no rows.")
    if len(sheets) > SHEETS:
        fail("The spreadsheet has %d sheets; the most is %d." % (len(sheets), SHEETS))
    parts = {}
    names = []
    total = 0
    counts = []
    for index, (title, body) in enumerate(sheets, 1):
        sample = body[:2000]
        try:
            dialect = csv.Sniffer().sniff(sample, delimiters=",;\t") if sample.count("\n") else csv.excel
        except csv.Error:
            dialect = csv.excel
        rows = [row for row in csv.reader(io.StringIO(body), dialect)]
        if len(rows) > ROWS:
            fail("Sheet %s has %d rows; the most is %d." % (title, len(rows), ROWS))
        if any(len(row) > COLUMNS for row in rows):
            fail("Sheet %s has more than %d columns." % (title, COLUMNS))
        total += len(rows)
        counts.append("%s %d rows" % (title, len(rows)))
        names.append(title)
        parts["xl/worksheets/sheet%d.xml" % index] = sheet_xml(rows)
    workbook = "".join(
        "<sheet name=\"%s\" sheetId=\"%d\" r:id=\"rId%d\"/>" % (escape(name, {"\"": "&quot;"}), index, index)
        for index, name in enumerate(names, 1)
    )
    count = len(names)
    parts["[Content_Types].xml"] = (
        HEAD
        + "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"
        + "".join(
            "<Override PartName=\"/xl/worksheets/sheet%d.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>" % index
            for index in range(1, count + 1)
        )
        + "</Types>"
    )
    parts["_rels/.rels"] = (
        HEAD
        + "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>"
    )
    parts["docProps/app.xml"] = (
        HEAD
        + "<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Nod</Application></Properties>"
    )
    parts["xl/workbook.xml"] = (
        HEAD
        + "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>%s</sheets></workbook>"
        % workbook
    )
    parts["xl/_rels/workbook.xml.rels"] = (
        HEAD
        + "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
        + "".join(
            "<Relationship Id=\"rId%d\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet%d.xml\"/>" % (index, index)
            for index in range(1, count + 1)
        )
        + "<Relationship Id=\"rId%d\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>" % (count + 1)
    )
    parts["xl/styles.xml"] = (
        HEAD
        + "<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Noto Sans\"/></font><font><b/><sz val=\"11\"/><name val=\"Noto Sans\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs></styleSheet>"
    )
    return zipped(parts), "%d rows in %d sheets (%s)" % (total, count, ", ".join(counts)), text


def refuse_to_lose(path):
    if os.path.islink(path) or not os.path.isfile(path):
        return
    shown = os.path.basename(path)
    with open(path, "rb") as handle:
        head = handle.read(512)
    try:
        archive = zipfile.ZipFile(path)
    except (zipfile.BadZipFile, OSError):
        if b"\0" in head:
            fail("%s already exists and is not a workbook Nod can read, so it was not replaced. Write the new workbook under another name." % shown)
        return
    with archive:
        names = archive.namelist()
        outside = [name for name in names if not NOD_PART.match(name)]
        if outside or "docProps/app.xml" not in names or NOD_MARK not in archive.read("docProps/app.xml"):
            what = ("it holds %s" % ", ".join(outside[:3])) if outside else "it was not made by Nod"
            fail("%s already exists and %s, so writing it again would lose its formulas, formatting or other content. Write the new workbook under another name; the original stays as it is." % (shown, what))
        for name in names:
            if name.startswith("xl/worksheets/"):
                info = archive.getinfo(name)
                if info.file_size > OUTPUT_BYTES or re.search(rb"<t[^>]*>[^<]*[\n\t]", archive.read(name)):
                    fail("%s already exists and a cell in it holds a line break or tab, which the text form cannot carry, so it was not replaced. Write the new workbook under another name." % shown)


def pdf_pages(data):
    return len(re.findall(rb"/Type\s*/Page[^s]", data))


def has_rtl_font():
    try:
        listed = subprocess.run(["fc-list", ":lang=ar"], capture_output=True, timeout=10).stdout
    except (OSError, subprocess.TimeoutExpired):
        return False
    return bool(listed.strip())


def make_pdf(text):
    if RTL.search(text) and not has_rtl_font():
        fail(
            "This private computer has no Arabic or Hebrew font, so a PDF of this text would show empty boxes. Make the .docx now, which opens in Word with its own fonts, and do not try other ways.",
            4,
        )
    data, summary, _ = make_docx(text)
    with tempfile.TemporaryDirectory() as folder:
        source = os.path.join(folder, "document.docx")
        with open(source, "wb") as handle:
            handle.write(data)
        profile = "-env:UserInstallation=file://" + os.path.join(folder, "profile")
        try:
            done = subprocess.run(
                ["soffice", profile, "--headless", "--norestore", "--convert-to", "pdf", "--outdir", folder, source],
                capture_output=True,
                timeout=CONVERT_SECONDS,
                cwd=folder,
            )
        except subprocess.TimeoutExpired:
            fail("The PDF conversion took longer than %d seconds. Make the document shorter or make a .docx." % CONVERT_SECONDS, 5)
        except OSError as error:
            fail("The PDF converter could not start (%s)." % error.strerror, 5)
        result = os.path.join(folder, "document.pdf")
        if done.returncode != 0 or not os.path.exists(result):
            detail = (done.stderr or done.stdout or b"").decode("utf-8", "replace").strip()[-300:]
            fail("The PDF conversion failed (exit %s): %s" % (done.returncode, detail or "no output"), 5)
        with open(result, "rb") as handle:
            pdf = handle.read()
    return pdf, "%d pages" % pdf_pages(pdf), text


def main():
    if len(sys.argv) not in (4, 5):
        fail("Usage: kind output summary existing.")
    path, output, info = sys.argv[1:4]
    extension = path.rsplit(".", 1)[-1].lower() if "." in path else ""
    maker = {"docx": make_docx, "xlsx": make_xlsx, "pdf": make_pdf}.get(extension)
    if maker is None:
        fail("Only .docx, .pdf and .xlsx files are made from text.")
    if extension == "xlsx" and len(sys.argv) == 5:
        refuse_to_lose(sys.argv[4])
    raw = sys.stdin.buffer.read(INPUT_BYTES + 1)
    if len(raw) > INPUT_BYTES:
        fail("The text is longer than %d bytes. Split it into smaller files." % INPUT_BYTES)
    try:
        text = clean(raw.decode("utf-8"))
    except UnicodeDecodeError:
        fail("The text is not valid UTF-8.")
    if not text.strip():
        fail("The text is empty.")
    data, summary, _ = maker(text)
    if len(data) > OUTPUT_BYTES:
        fail("The finished file would be larger than %d bytes." % OUTPUT_BYTES)
    with open(output, "wb") as handle:
        handle.write(data)
    with open(info, "w", encoding="utf-8") as handle:
        handle.write("Made a %s file: %s, %d bytes.\n" % (extension, summary, len(data)))


main()
