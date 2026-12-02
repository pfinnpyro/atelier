# Atelier 1.3.0 beta 2

This preview converts Word files to PDF with Atelier's own code. It includes
everything in [1.3.0 beta 1](release-notes-1.3.0-beta.1.md).

- **Word to PDF** reads `.docx`, `.docm`, `.dotx`, `.dotm`, `.doc`, `.dot`,
  `.rtf` and `.odt`, from **File > Convert Word to PDF**, `atelier convert`, or
  the optional Explorer menu. LibreOffice is no longer needed, and macros and
  outside links are never run or opened.
- The converter is new. Line and page breaks can differ from Word's, and
  charts, SmartArt, shapes, EMF, WMF and TIFF pictures are not drawn. Text is
  not wrapped around floating objects and right-to-left scripts are not shaped.
  Binary `.doc` has had the least testing. Compare important PDFs with the
  original; notes after converting name most differences.
- Opening a file while Atelier is running no longer fails if the connection
  between the two closes early.

This build is for the Preview update channel. The macOS package is ad-hoc
signed, and the Windows executables are unsigned.
