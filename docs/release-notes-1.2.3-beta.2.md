# Atelier 1.2.3 beta 2

This preview adds Word to PDF conversion and includes the Secure Redaction
fixes from [1.2.3 beta 1](release-notes-1.2.3-beta.1.md).

- Word and other text documents (`.docx`, `.doc`, `.docm`, `.dotx`, `.dotm`,
  `.dot`, `.rtf`, `.odt`) convert to PDF through LibreOffice, which must be
  installed separately. Each conversion uses a private profile with macros
  disabled.
- Convert from **File > Convert Word to PDF**, with `atelier convert` on the
  command line, or from the Explorer right-click menu when that installer
  task is selected. On Windows 11 the menu items are under *Show more options*.
- Existing PDFs are not replaced unless you ask, and a conversion that hangs
  is stopped after five minutes.
