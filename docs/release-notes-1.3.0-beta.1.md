# Atelier 1.3.0 beta 1

This preview adds an on-page document editor and spreadsheet-style tables.

## Write and lay out a PDF

- **File → New PDF** opens a blank page ready for typing. Text reflows through columns and onto new pages as you write.
- Change paper size, orientation, margins, columns, typography, and baseline spacing in the docked **Layout** panel.
- Insert paragraphs, headings, images, tables, and charts. Move or resize blocks on the page and snap their widths to layout guides.
- Save the editable project in the PDF and use **Edit Document** to resume after reopening it. The editor applies to Atelier layout projects. Reflow safeguards protect externally edited page contents and annotated pages.

## Edit tables on the page

- Click a cell to edit it. Use **Tab**, **Enter**, or the arrow keys to move, and drag or use **Shift** to select ranges.
- Copy and paste spreadsheet ranges. Tables can grow to fit a paste. Formulas support arithmetic, cell references, and `SUM`. The PDF displays results, and the project keeps formulas editable.
- Drag row and column handles to reorder them and use **+** bubbles to insert at a boundary. Merge or split cells from the table menu. Undo and redo track table changes, including cell edits and pastes.
- Copies preserve formulas as written. Covered cells in a merge copy as empty fields.

## Viewing, annotations, and redaction

- Toolbar controls wrap in narrow windows. Rectangle, ellipse, and text box annotations have move and resize handles.
- Pending redactions stay with their tabs and require confirmation before discard. Search for text across pages or start a redaction from the selection or image context menu. The image menu can also copy an image or save it as PNG.

This build is for the Preview update channel. The macOS package is ad-hoc signed, and the Windows executables are unsigned.

This preview also includes the [1.2.3 beta 3 changes](https://github.com/pfinnpyro/atelier/releases/tag/v1.2.3-beta.3), including Word-to-PDF conversion through LibreOffice, PDF comparison, navigation and page organizer tools, scan cleanup, and the Atelier .NET bindings.
