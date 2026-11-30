# Atelier 1.2.3 beta 3

This preview adds the editing tools missing from the unpublished beta 2 build,
along with Word to PDF conversion and the Secure Redaction fixes from
[1.2.3 beta 1](release-notes-1.2.3-beta.1.md).

- **Compare with PDF** shows two documents with linked navigation, a visual
  overlay, text-based page matching, and word differences.
- **Page Labels and Bookmarks** applies labels to page ranges and adds or
  renames bookmarks, which follow pages when reordered or exported.
- **Scan cleanup** previews deskew, edge trimming, crop margins, and streak
  covering, and saves a cleaned copy. Cropping and covering do not remove the
  underlying content; use Secure Redaction for that.
- **Find blank pages** previews removals and highlights copier streaks and
  exposed scan edges. Page removal can be undone before saving.
- The markup menu adds rectangles, ellipses, arrows, and text boxes, with
  moving and resizing of marks made in the current session.
- **Reopen the previous workspace on startup** restores windows, tabs, pages,
  and zoom.
- Word and other text documents convert to PDF through a separately installed
  LibreOffice: **File > Convert Word to PDF**, `atelier convert`, or the
  optional Explorer menu. See the [beta 2 notes](release-notes-1.2.3-beta.2.md).
- For developers, `Atelier.Net` calls the engine from .NET. It is built in CI
  and is not part of the downloads below. It does not take passwords.
