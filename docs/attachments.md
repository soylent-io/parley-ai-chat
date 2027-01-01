# Attachments

Attach images, PDFs and text files to a message. They are sent before its text; a message can also have only attachments.

| How | |
|---|---|
| **+** | Opens the system's file dialog; several files can be chosen |
| Drag and drop | Drop files anywhere on the window while a chat is shown |
| **Add context** | Resources of MCP servers: see [mcp.md](mcp.md#resources) |
| Paste | Cmd-V or Ctrl-V in the message field attaches copied files or a copied image, for example a screenshot; copied text is inserted as usual |

Each attachment appears above the message field with its size. **×** removes it. Attachments you have not sent stay with their chat until Parley quits.

## What can be attached

| | Recognized by | Limit |
|---|---|---|
| Images | Contents: PNG, JPEG, GIF, WebP | 30 MB and 40 megapixels |
| PDFs | Contents | 32 MB |
| Text files | Name (`.md`, `.rs`, `.csv`, …) or contents (UTF-8, or UTF-16 with a byte order mark) | 1 MB |

A message can have at most 20 attachments with 30 MB together. That is counted after images were made smaller.

- **Large images:** images over 2048 pixels on the long side or 5 MB are made smaller when you attach them. Only the smaller image is stored and sent.
- **GIFs:** only the first picture is kept, as a PNG.
- **Photos** are turned upright when they are made smaller.

## Which models accept them

Text files work with every model. For images and PDFs it depends on the provider:

| Provider | Images | PDFs |
|---|---|---|
| Google Gemini | Gemini models | Gemini models |
| OpenRouter | Models that list image input | Models that list file input |
| Groq | Vision models Parley knows | No |
| Ollama | Models with vision | No |
| Custom | Sent; the server decides | No |

If the model does not accept a new attachment, nothing is sent. The message above the field names the files; remove them or use another model. If the model does not accept an attachment of an *earlier* message, for example because you chose another one, it gets a note instead of the file, and Parley says so above the message field.

## In the chat

Images appear as small pictures; click one to see it larger, and click again or press Esc to close it. Other files appear with their name and size; text files open the same way.

## Storage

Attached files are copied into Parley's data folder, so the originals can be moved or deleted; see [data.md](data.md). The same contents are stored once.

## Limits on Linux

- **Wayland:** files cannot be dropped on the window; use **+** or paste. Dropping works on X11 and XWayland.
- **Wayland:** pasting files and images needs a compositor with the data-control protocol (KDE Plasma, Sway and others). Without it only text can be pasted.
- **+** needs an XDG desktop portal with a file chooser, which the common desktops install.
