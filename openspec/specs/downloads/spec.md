# downloads Specification

## Purpose

Lets the user save attachments, code blocks and messages as files, export whole sessions as Markdown, JSON or PDF, and export a single reply as PDF.

## Requirements

### Requirement: Downloads setting
Settings SHALL offer two save modes: "Ask where to save" (default) and "Always save to folder" with a chosen folder. The folder SHALL default to the OS Downloads folder. In ask mode, the save dialog SHALL open in the last folder used, else the chosen folder.

#### Scenario: Ask mode remembers folder
- **WHEN** the user saves a file into `~/Projects` and later saves another file
- **THEN** the save dialog opens in `~/Projects`

#### Scenario: Folder mode name clash
- **WHEN** "Always save to folder" is set and `main.rs` already exists there
- **THEN** the file is saved as `main (1).rs` without a dialog

### Requirement: Save attachment
Each attachment in the history SHALL have a Save action that writes the stored file under its original name.

#### Scenario: Save an image attachment
- **WHEN** the user saves `diagram.png` from a message
- **THEN** a file `diagram.png` with the stored content is written to the chosen place

### Requirement: Save code block
Each code block SHALL have a Save action that writes the code without fences. The file extension SHALL come from the fence language, `txt` when the language is missing or unknown.

#### Scenario: Python block
- **WHEN** the user saves a code block fenced as `python` in session "Parser ideas"
- **THEN** the suggested file name is `Parser ideas.py`

#### Scenario: No language
- **WHEN** the code block has no language
- **THEN** the suggested extension is `txt`

### Requirement: Save message
Each message SHALL have a "Save as Markdown" action writing its text to a `.md` file. Finished assistant replies SHALL offer it in a reply menu together with Export PDF, next to the Copy button.

#### Scenario: Save a reply
- **WHEN** the user saves an assistant message
- **THEN** a `.md` file with the message's markdown text is written

### Requirement: Export session
The user SHALL be able to export a session as Markdown, JSON or PDF from the chat menu above the messages and the sidebar context menu. Attachments SHALL be written to a `<title>_files` folder next to the export and referenced by relative path. The JSON export SHALL carry a format name and version and MUST NOT contain API keys or endpoint URLs.

#### Scenario: Markdown export with images
- **WHEN** the user exports a session with two images as Markdown
- **THEN** `<title>.md` and `<title>_files/` with both images are written, and the Markdown shows the images by relative path

#### Scenario: JSON export
- **WHEN** the user exports a session as JSON
- **THEN** the file has `"format": "parley-session"`, `"version": 1`, the session metadata and every message with role, time, status, text and attachments

#### Scenario: Session without attachments
- **WHEN** a session without attachments is exported
- **THEN** no `_files` folder is created

### Requirement: Session PDF export
A session PDF SHALL contain the session title, the export date, each message with its role label, and the model and time of each assistant reply. Thinking text MUST NOT be included. Text MUST be real, searchable text.

#### Scenario: Export session as PDF
- **WHEN** the user chooses Export → PDF for a session
- **THEN** a PDF with the title, export date, role labels and per-reply model is saved

#### Scenario: Thinking omitted
- **WHEN** a reply has thinking text
- **THEN** the PDF shows the answer without the thinking text

### Requirement: Single reply PDF export
Each assistant reply's menu SHALL offer Export PDF, producing a PDF with the session title, model, date, the prompt the reply answers, and the reply.

#### Scenario: Export one reply
- **WHEN** the user chooses Export PDF in an assistant reply's menu
- **THEN** a PDF with the session title, model, date, the prompt and that reply only is saved

### Requirement: PDF rendering
PDFs SHALL render headings, inline styles, lists, quotes, tables, links and syntax-highlighted code blocks, show image attachments as thumbnails and other attachments by name and size, and number pages as "n / N". They SHALL use a light look regardless of the app theme.

#### Scenario: Rich reply
- **WHEN** a reply with a code block, a table and an attached image is exported
- **THEN** the PDF shows highlighted code, the table, the thumbnail and page numbers

#### Scenario: Dark app theme
- **WHEN** the app uses the dark theme and the user exports a PDF
- **THEN** the PDF has dark text on a white page

### Requirement: PDF math
LaTeX math in replies SHALL be typeset as math in the PDF. Math SHALL be detected with the same rules as on screen (math-rendering capability): `$…$` and `\(…\)` inline, `$$…$$` and `\[…\]` display, nothing inside code, and currency such as "$5 and $10" kept as text. A formula that cannot be converted, fails checks or is wider than its line or table cell after wrapping SHALL be shown as code-styled LaTeX source, and the export MUST still succeed.

#### Scenario: Formula
- **WHEN** a reply contains `$$\frac{a}{b} + \sqrt{x^2}$$`
- **THEN** the PDF shows a typeset fraction and square root

#### Scenario: Unsupported formula
- **WHEN** a reply contains a formula the converter cannot handle
- **THEN** the PDF shows that formula's source in code style and the rest of the reply normally

#### Scenario: Bracket delimiters in PDF
- **WHEN** a reply contains `\[ E = mc^2 \]`
- **THEN** the PDF shows a typeset display formula, as the chat view does

#### Scenario: Currency in PDF
- **WHEN** a reply contains "It costs $5 and $10 with tax"
- **THEN** the PDF shows the text with both dollar signs and no math

### Requirement: PDF content cannot inject code
Text from messages, titles, file names and model output MUST be rendered literally in the PDF and MUST NOT be interpreted as Typst code or markup. PDF rendering MUST NOT read any file other than the bundled template and the attachments of the exported messages, and MUST NOT access the network.

#### Scenario: Typst syntax in a message
- **WHEN** a message contains `#read("/etc/passwd")`, `#import "@preview/x:1.0.0"`, `$`, `]` and `<label>`
- **THEN** the PDF shows that text literally and no file or network access happens

#### Scenario: Code in a formula
- **WHEN** a reply's formula converts to Typst code that calls a function outside the allowed math set
- **THEN** the formula is shown as source and the call is not executed

### Requirement: PDF fonts
PDFs SHALL use installed system fonts with per-character fallback, so CJK text and emoji render when a font for them is installed. When characters have no font, the PDF SHALL still be saved and the confirmation SHALL warn about it.

#### Scenario: CJK and emoji
- **WHEN** a reply contains Chinese text and emoji and matching system fonts are installed
- **THEN** the PDF shows them and the text can be searched

#### Scenario: Missing font
- **WHEN** a character has no installed font
- **THEN** the PDF is still saved and the confirmation warns that some characters could not be shown

### Requirement: PDF export progress
PDF rendering SHALL run off the UI thread. When it takes longer than 300 ms, the app SHALL show progress and a Cancel action; Cancel MUST leave no file behind. The result SHALL be saved through the same save flow and confirmation as other saves.

#### Scenario: Long chat
- **WHEN** the user exports a session with 200 messages as PDF
- **THEN** the UI stays responsive and shows "Exporting PDF…" with progress until the saved confirmation appears

#### Scenario: Cancel export
- **WHEN** the user presses Cancel during a PDF export
- **THEN** rendering stops and no file is written

### Requirement: Safe file names
Suggested file names SHALL be valid on macOS, Windows and Linux: forbidden characters replaced, Windows reserved names avoided, at most 100 characters, "Untitled" when nothing remains.

#### Scenario: Title with slash and colon
- **WHEN** a session titled "Fix a/b: tests" is exported
- **THEN** the suggested name is `Fix a-b- tests.md`

### Requirement: Reveal after save
After a successful save, the app SHALL show a confirmation with an action that shows the file in the system file manager ("Reveal in Finder", "Show in Explorer", "Show in folder"). A failed save SHALL show the error.

#### Scenario: Reveal saved file
- **WHEN** the user presses the reveal action after saving
- **THEN** the file manager opens with the file selected (Linux without a supporting file manager: its folder opens)

#### Scenario: No permission
- **WHEN** the target folder is not writable
- **THEN** the app shows the OS error and nothing is reported as saved
