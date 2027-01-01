# Saving and exporting

| What | Where | File |
|---|---|---|
| Code block | **Save** above the code | `<chat>.<ext>` after its language, `.txt` if it has none |
| Attachment | **Save** next to a file, or below an opened image | its name; images as stored (see [attachments.md](attachments.md)) |
| Your message | **Save as Markdown** (the arrow) below it | `<chat> - message <date time>.md` |
| Reply | **⋯** below it: Save as Markdown, Export PDF | `<chat> - reply <date time>.md` or `.pdf` |
| Chat | **⋮** at the top right of the chat, or the chat's menu in the sidebar | `<chat>.md`, `.json` or `.pdf` |

A reply can be saved when it is finished. Characters that a file name cannot have on macOS, Windows or Linux become `-`.

After saving, Parley shows the file's name for 6 seconds, with a button that shows it in the file manager. If saving fails, the reason stays until you close it.

## Where files go

Settings → Downloads:

- **Ask where to save** (default): the dialog opens in the folder used last, at first in the chosen one.
- **Always save to folder**: saves there without asking. Existing files are kept: the new one becomes `name (1)`, `name (2)`, …

The folder is your Downloads folder until you choose another.

## Markdown and JSON

Attachments go into the folder `<chat>_files` next to the file, which links to them. Move both together.

- **Markdown** has each message with its time, and for replies the model. Thinking is folded (`<details>`). Stopped and failed replies say so.
- **JSON** is for scripts:

```json
{
  "format": "parley-session",
  "version": 1,
  "exported_at": "2026-12-01T10:05:00Z",
  "session": {
    "title": "…", "created_at": "…", "updated_at": "…",
    "endpoint_name": "…", "model": "…", "system_prompt": null
  },
  "messages": [{
    "role": "assistant", "created_at": "…", "status": "complete", "error": null,
    "model": "…", "text": "…", "thinking": null,
    "usage": {"input_tokens": 12, "output_tokens": 34},
    "attachments": [{"name": "…", "media_type": "…", "size": 1, "sha256": "…", "path": "…"}],
    "tool_calls": [{"id": "…", "name": "…", "arguments": {}, "invalid_arguments": null}],
    "tool_results": [{"call_id": "…", "outcome": "ok", "is_error": false, "content": [{"type": "text", "text": "…"}]}]
  }]
}
```

No export has keys or provider addresses.

## PDF

A light document with page numbers, whatever the app's theme: headings, lists, tables, highlighted code, links, images and formulas. Text can be searched. Other attachments are named with their size. Thinking and token counts are left out. The PDF of a reply also has the message it answers. Paper is US Letter in the United States, Canada, Mexico and the Philippines, A4 elsewhere.

- **Formulas** between `$…$` and `$$…$$` are typeset. One with anything Parley cannot typeset is shown as its LaTeX source: for example definitions (`\newcommand`), chemistry (`\ce`), `multline`, horizontal rules in an `array`, or text below an arrow (`\xrightarrow[…]`). So is one that is too wide for its line or table cell. Formulas between `\(…\)` and `\[…\]` are shown as text.
- **Fonts:** characters that Parley's own fonts lack, such as Chinese or emoji, come from the fonts installed on the computer. If none has a character, the PDF is saved anyway and Parley says so; install a font such as Noto Sans CJK or Noto Color Emoji and export again.
- **Images on the web** are not loaded: their description and address are shown.
- **Long chats** take a few seconds. Parley shows the progress and a **Cancel** button, which leaves no file.
