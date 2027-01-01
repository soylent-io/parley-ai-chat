# Chatting

Choose a chat in the sidebar or press **+ New chat**, type at the bottom and press Enter. The provider and the model are below the text, the parameters in the **⋮** menu at the top right, see [models.md](models.md). If a chat's provider was removed, the default one answers and stays with the chat.

| In the message field | |
|---|---|
| Send | Enter or **↑** |
| New line | Shift-Enter |
| Attach files | **+**, drop or paste them (see [attachments.md](attachments.md)) |
| Stop the reply | Esc or **□**, which replaces **↑** |

The first message names the chat, unless you renamed it. Text and attachments you have not sent stay with their chat until Parley quits.

## Replies

- **Streaming:** replies continue when you open another chat, open Settings or close the window. One reply at a time per chat.
- **Stop:** keeps the text received so far. The model sees it as part of the conversation.
- **Quitting** during a reply also keeps its text and marks it as stopped. After a crash up to 3 seconds of it may be missing.
- **Retry:** a failed reply shows what went wrong and the provider's own message. Retry replaces the last reply, if it failed, with a new one.
- **Thinking:** some models send their reasoning. Click "Thinking…" or "Thought" above the answer to read it.
- **Tokens:** the line below a reply shows the model and the tokens it reported, for example "llama3.2 · 1.2k in · 340 out".

## Formulas

LaTeX in replies is shown as math.

| In the reply | Shown as |
|---|---|
| `$$\frac{a}{b}$$` or `\[\frac{a}{b}\]` | a typeset formula of its own |
| `$x^2 \le \alpha$` or `\(x^2 \le \alpha\)` | text in italics: *x² ≤ α* |
| `$\begin{pmatrix} a \end{pmatrix}$` | its source, as text cannot show it |
| "It costs $5 and $10", "Joe's ($$)", `` `$HOME` `` | as it is: prices and code are not math |

- A formula in a heading, a table or bold text is always shown as text.
- While a formula is being written, its source is shown. A source with a **!** is that of a formula Parley cannot typeset; keep the mouse on the **!** to see why. Macros (`\newcommand`) are not supported.
- A wide formula scrolls sideways.
- **Copy LaTeX** beside a formula copies its source; the button shows while the mouse is over the formula. Selected formulas are copied as their source with the delimiters, also those that cannot be typeset.
- Formulas in your own messages and in the model's thoughts are shown as typed.

## Edit and regenerate

The buttons of a message show while the mouse is over it, those of the last reply always. Keep the mouse on one to see its name.

- **Edit** (the pencil) below your message opens it for changes. Enter or **Save & send** sends it again, Shift-Enter starts a new line, Esc or **Cancel** leaves everything as it was. Attachments can be removed, not added.
- Sending deletes all messages after the edited one and asks first if there is more than its reply. The message keeps its place, and the chat its name.
- **Regenerate** (the round arrows) below the last reply replaces it with a new one, using the chat's current provider and model.
- A chat is one line of messages: there are no branches, and deleted messages and earlier replies cannot be brought back.
- Neither is offered while a reply streams. A change you have not sent stays with its chat until Parley quits.

## Copy, links and scrolling

- **Select** text with the mouse, also across messages, and copy it with Cmd-C or Ctrl-C. A double click selects a word, a triple click a line, Shift-click extends the selection. Drag past the top or bottom of the messages to scroll while selecting.
- **Copy** below a message copies its text; for replies that is the Markdown source. **Copy** on a code block copies only the code. To save it as a file, see [downloads.md](downloads.md).
- Links open in the browser or mail app. Only `http`, `https` and `mailto` links do.
- The view follows a reply while you are at the end. Scroll up to read earlier text; **Jump to latest** or scrolling back to the end follows it again.

## Not shown

Images in replies are not loaded; their description is shown. Raw HTML and code blocks that are indented instead of fenced may be missing or look wrong. Copy always has the full text.
