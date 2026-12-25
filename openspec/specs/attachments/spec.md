# attachments Specification

## Purpose

Lets the user attach images, PDFs and text files to a message, sends them in the form each protocol expects, and shows them in the history.

## Requirements

### Requirement: Add attachments
The user SHALL be able to add attachments to the composer with a + button (native multi-select picker), by dropping files onto the window, and by pasting an image or copied files. Each pending attachment SHALL appear as a chip with name, size and a remove button.

#### Scenario: Pick files
- **WHEN** the user presses + and selects two files
- **THEN** two chips appear in the composer

#### Scenario: Drop a file
- **WHEN** the user drags a PNG over the window
- **THEN** a "Drop files to attach" overlay appears, and dropping adds a chip

#### Scenario: Paste a screenshot
- **WHEN** the clipboard holds an image and the user presses Cmd-V (Ctrl-V) in the composer
- **THEN** a chip named `pasted-image-<date-time>.png` appears

#### Scenario: Paste text
- **WHEN** the clipboard holds only text and the user pastes in the composer
- **THEN** the text is inserted and no chip is added

#### Scenario: Remove a chip
- **WHEN** the user presses remove on a chip
- **THEN** the attachment is not sent with the message

### Requirement: Classification and limits
Files SHALL be classified as image (PNG, JPEG, GIF, WebP by content), PDF (by content) or text (known extension or valid UTF-8 without NUL bytes). Other files MUST be rejected with a message. Limits: image ≤ 30 MB and ≤ 40 megapixels, text ≤ 1 MB, PDF ≤ 32 MB, at most 20 attachments and 30 MB total per message.

#### Scenario: Unsupported file
- **WHEN** the user drops a `.zip` file
- **THEN** no chip is added and the message says Parley can attach images, PDFs and text files

#### Scenario: Text file without known extension
- **WHEN** the user attaches a UTF-8 file named `Makefile`
- **THEN** it is attached as text

#### Scenario: Too large
- **WHEN** the user attaches a 50 MB PDF
- **THEN** it is rejected with the limit named

### Requirement: Image downscaling
Images larger than 2048 px on the long edge or 5 MB SHALL be downscaled once when attached to 2048 px on the long edge. The downscaled image SHALL be what is stored, shown and sent.

#### Scenario: Large photo
- **WHEN** the user attaches a 4032×3024 JPEG
- **THEN** the stored attachment is 2048×1536

### Requirement: Content-addressed storage
Attached files SHALL be stored once per content in the attachment directory, named by their SHA-256. Attaching identical content twice MUST NOT store a second copy.

#### Scenario: Same file twice
- **WHEN** the same file is attached in two sessions
- **THEN** one file exists on disk and both messages reference it

### Requirement: Protocol mapping
Attachments SHALL be sent before the message text. Gemini: images and PDFs as `inline_data` parts. OpenAI-compatible: images as `image_url` data URLs and PDFs as `file` parts. Ollama: images in the message's `images` field. Text files SHALL be sent as text wrapped in `<file name="…">` for every preset. OpenAI-compatible messages without image or file parts SHALL be sent as a plain string.

#### Scenario: PDF to Gemini
- **WHEN** a message with a PDF is sent to a Gemini endpoint
- **THEN** the request contains an `inline_data` part with `mime_type` `application/pdf` followed by the text

#### Scenario: Text file to Groq
- **WHEN** a message with a `.rs` file is sent to a Groq endpoint
- **THEN** the message content is one string containing the wrapped file and the text

### Requirement: Capability check
Before sending, the app SHALL check the model's capabilities. If the new message has an image or PDF the model does not accept, sending MUST be blocked with a message naming the files and the reason. Unsupported attachments in earlier messages SHALL be replaced by a text note in the request, and the user SHALL be told.

#### Scenario: Image to a text-only model
- **WHEN** the user sends an image to the Groq model `llama-3.3-70b-versatile`
- **THEN** nothing is sent and the composer says the model does not accept images

#### Scenario: PDF to Ollama
- **WHEN** the user sends a PDF to an Ollama endpoint
- **THEN** nothing is sent and the message suggests an endpoint that supports PDFs

#### Scenario: Earlier image after model change
- **WHEN** the history has an image and the current model is text-only
- **THEN** the request carries a note that the image was omitted and a notice is shown

### Requirement: Attachments in history
Sent messages SHALL show image attachments as thumbnails and other attachments as chips with name and size. Clicking a thumbnail SHALL show a larger preview.

#### Scenario: Reopen session with an image
- **WHEN** the user opens a session where an image was sent
- **THEN** the user message shows the image thumbnail
