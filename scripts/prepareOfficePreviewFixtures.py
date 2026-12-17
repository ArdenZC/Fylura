"""Generate local-only preview samples with python-docx, python-pptx and openpyxl."""
from pathlib import Path
from docx import Document
from docx.shared import Inches
from pptx import Presentation
from openpyxl import Workbook
from openpyxl.drawing.image import Image

root = Path(__file__).resolve().parents[1]
out = root / "src-tauri" / ".tmp-tests" / "office-profile"
out.mkdir(parents=True, exist_ok=True)
pictures = [str(root / "build" / filename) for filename in ("icon.png", "icon-dark.png")]
for mode in ("ordinary", "illustrated"):
    doc, slides, book = Document(), Presentation(), Workbook()
    for n in range(1, 4):
        title = f"FyluraSample report {n}"
        if n > 1:
            doc.add_page_break()
        doc.add_heading(title, 1)
        doc.add_paragraph("Review of monthly revenue, expenses and cash position.")
        slide = slides.slides.add_slide(slides.slide_layouts[5])
        slide.shapes.title.text = title
        sheet = book.active if n == 1 else book.create_sheet()
        sheet.title = f"Month {n}"
        sheet.append([title, "Expenses", "Net"])
        for row in range(2, 82):
            sheet.append([row * 97, row * 11, f"=A{row}-B{row}"])
        if mode == "illustrated" and n <= len(pictures):
            picture = pictures[n - 1]
            doc.add_picture(picture, width=Inches(2))
            slide.shapes.add_picture(picture, Inches(1), Inches(2), width=Inches(3))
            sheet.add_image(Image(picture), "E4")
    for document, ext in ((doc, "docx"), (slides, "pptx"), (book, "xlsx")):
        target = out / f"{mode}.{ext}"
        document.save(target)
        print(target.name, target.stat().st_size)
