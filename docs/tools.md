# Tools

Models can call tools, for example to read a file or to search. Parley shows each call and asks before it runs.

Tools come from the MCP servers you add: see [mcp.md](mcp.md). **Tools** in the chat's menu chooses which of them this chat uses.

## Calls

Each call has a card below the text of the reply, with the name of the server and the tool, and its state. Click the card to see the arguments and the result; **Copy** beside them copies them. Long ones are cut off: **Show all** shows the rest.

| State | |
|---|---|
| Preparing | The model still writes the arguments |
| Waiting | For the calls before it: they run one after the other |
| Waiting for approval | See below |
| Running | With the time it has taken; the server may have to start first |
| Done, Error | The model got the result or the error and goes on |
| Denied, Stopped | By you; it did not run or was cancelled |
| Not run | The arguments were not valid, the tool does not exist, or the limit was reached |
| Outcome unknown | Parley ended before the result was stored: the tool may have run |

Arguments and results go to the model's provider, like your messages. Images in results are shown on the card, and sent to models that accept images.

## Approval

A tool runs only if you allow it:

- **Allow once** runs this call. The next one asks again.
- **Always allow for this tool** runs it, and from then on all calls of this tool, in every chat, without asking. It can be taken back in Settings → MCP servers → Tools, and ends if the server's command or URL changes.
- **Deny** tells the model that you denied the call. It goes on without the result.

Read the arguments first: the model chose them, perhaps because of something it read. Characters that hide or reorder text are shown as codes, such as `\u{202e}`. The buttons do nothing in the first half second after the card appears, is uncovered or moves because of a click, so a double click cannot allow a call.

## Stop, limit and Continue

- **Stop** ends the whole reply: it cancels the running call, and the ones that wait do not run. A cancelled call may already have changed something; the model is told so.
- One message leads to at most 25 calls. Change this in Settings → Tools, from 1 to 200; it applies from the next message.
- At the limit the reply ends. **Continue** below it lets the model go on, with the full limit again. It is also offered if Parley ended after a call and before the model went on.
- **Retry** after a failure repeats only the last request. **Regenerate** replaces the whole reply with its calls; new calls ask again.

## Models without tools

The model list marks those that can use tools with "Tools". If a chat has tools and its model cannot use them, "No tools" shows below the message field and a line above it says so. The chat works as usual, and the model gets earlier calls and results as text.

If you change the model while a reply runs, all its steps still use the old one.

## Exports

Markdown and PDF name the tools a reply called. JSON also has the arguments and results.
