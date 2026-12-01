# Spec Delta

## Purpose

Lets the user save attachments, code blocks and messages as files and export whole sessions as Markdown or JSON.

## ADDED Requirements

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
Each message SHALL have a "Save as Markdown" action writing its text to a `.md` file.

#### Scenario: Save a reply
- **WHEN** the user saves an assistant message
- **THEN** a `.md` file with the message's markdown text is written

### Requirement: Export session
The user SHALL be able to export a session as Markdown or JSON from the chat header and the sidebar context menu. Attachments SHALL be written to a `<title>_files` folder next to the export and referenced by relative path. The JSON export SHALL carry a format name and version and MUST NOT contain API keys or endpoint URLs.

#### Scenario: Markdown export with images
- **WHEN** the user exports a session with two images as Markdown
- **THEN** `<title>.md` and `<title>_files/` with both images are written, and the Markdown shows the images by relative path

#### Scenario: JSON export
- **WHEN** the user exports a session as JSON
- **THEN** the file has `"format": "parley-session"`, `"version": 1`, the session metadata and every message with role, time, status, text and attachments

#### Scenario: Session without attachments
- **WHEN** a session without attachments is exported
- **THEN** no `_files` folder is created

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
