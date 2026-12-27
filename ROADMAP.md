# Local Writer — status and queue

Independent fork of wordcraft (ArtCraft), rebranded for the Local suite. Versions and release notes:
`cargo xtask version`, tags and GitHub Releases. Where everything lives: `AGENTS.md`.

## What is done

- A working document end to end: writing, formatting, styles, lists, tables, references, review and
  mail merge; open and save `.docx`; `.odt`, `.rtf`, `.html`, `.md`, `.tex` and `.txt`; open
  97-2003 `.doc`; export PDF with selectable text, links and bookmarks.
- The suite's shell: top bar with theme and Settings, command palette, Auto/Light/Dark theme,
  `craft-icons` icons, the `craft-update` update card.
- Agent-native: every action is a command with an id (`localwriter-cli`, control channel and MCP —
  `docs/mcp.md`, `docs/control-protocol.md`).
- AI assistant (BYOK, `craft-ai-ui`): the chat reads the document as Markdown and, when asked to change
  the document, rewrites it in place with real formatting (Heading 1/2, bold, italic, lists, tables) as
  one undo step (`crates/ui-egui/src/ai_edit.rs`); a document with images, drawings or equations, or too
  long to send whole, is not rewritten by the chat. With text selected, the request carries the selected
  passage and the chat replaces only that passage (one undo step, the rest untouched); nothing is
  replaced if the selection or the document changed while the answer was coming, and a column block or
  pieces selected apart are not rewritten. Whether the document changed is said by the app under each
  answer ("The document was not changed." and why, when the answer carried no edit), never taken from
  the model's words; that line is the panel's note, never sent back to the model nor inserted. A replaced passage keeps the font, size and color most
  of the selected text shows, with the formatting its Markdown carries (bold, italic, lists) on
  top; an empty passage in the answer ("delete this") deletes the selection, one undo step too. The
  selected passage counts in the request's budget with the turns and the document; a question too long
  to send with it is refused with a message, never sent cut. "Write with AI" creates a new document or rewrites a
  copy next to the original.
- Direct printing on the desktop (`craft-print`) and signed updates (`craft-update`).
- Recovery of unsaved work (`docs/recovery.md`), Zotero (`docs/zotero.md`).
- Spelling with the Portuguese and Spanish dictionaries that come with the app and any Hunspell one
  installed; the proofing language of the selection, the document or new documents, kept in `.docx`
  and `.odt` (`docs/spelling-dictionaries.md`).
- Windows: Explorer's **New › Local Writer Document** (desktop and any folder) creates an empty `.docx`
  from `packaging/windows/new-document.docx`. Explorer only offers the New entry of an extension's own
  class, so **installing Local Writer makes it the owner of `.docx`** (also over Word); uninstalling gives
  `.docx` back to the class it had before. The entry's name is English only (the MSI is English).

## What is missing

In the order it hurts in daily use (surveyed in 2026-10, and fixed piece by piece since):

1. **Real-world `.docx`**: a corpus of files from Word, Google Docs, LibreOffice and Pages opened,
   rendered and compared page by page with Word.
2. **Pagination that differs from Word**: no metric substitute for Aptos; legacy compatibility options
   only in part; no page-by-page comparison harness yet.
3. **Charts, SmartArt and OLE objects**: partly preserved; full editing and rendering are missing;
   Word's native ink only shows through its fallback image.
4. **Dialog depth**: the app covers the dialogs the ribbon reaches; Word has more.
5. **Spell checking**: English, Polish, Portuguese, Italian, Croatian, Turkish, Russian, Czech,
   Indonesian and Spanish; other languages go unmarked.
6. **Mirrored interface (RTL)** and the translations each catalog still lacks.
7. **New document from the file manager on Linux**: the packages install the `.desktop` file and the
   MIME types, but a "New document" template lives in each user's `~/Templates` (XDG), which a system
   package does not write; not done.

Release, CI and local gate items: `AGENTS.md` (§ Regras, § Build) and dev-notes' `docs/git-protocol.md`.
Upstream sync decisions: `docs/UPSTREAM-SYNC.md`.
