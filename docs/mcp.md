# MCP servers

[MCP](https://modelcontextprotocol.io) servers give models tools, for example to read files or to use a service. They can also have resources to add to a message, and prompts. Add them in Settings → MCP servers. How calls and approvals work in a chat: [tools.md](tools.md).

## Add a server

**Add a server…** asks for:

| | |
|---|---|
| Name | Shown on the cards, and the first part of the names the model sees: tool `search` of "GitHub" is `github__search` |
| Local command | The command line, as in a terminal: `npx -y @modelcontextprotocol/server-filesystem ~/Documents`. No shell runs it, so `$HOME`, pipes and `&&` do not work; `~/` does |
| Folder | Where the command runs; your home folder if empty |
| Environment variables | Those marked **Secret** are kept in the OS keychain. Names with KEY, TOKEN, SECRET, PASSWORD or AUTH are marked by themselves |
| HTTP | The URL of a server that speaks Streamable HTTP. The values of all headers are kept in the keychain. Without headers, you can [sign in](#sign-in) in the browser |
| Client ID, Client secret, Scopes | Only for a [sign-in](#sign-in), and only if the server needs them |
| Start | On first use, or when Parley starts |
| Time limit of a call | 120 s by default; a call that reports progress may take longer, up to 30 minutes |
| Enabled in chats | Chats can say otherwise in their Tools panel |
| Use of your models, input | See [Requests of servers](#requests-of-servers) |

**Test connection** starts the server, lists its tools and stops it again if it did not run.

Not supported: servers that only speak the older HTTP+SSE transport.

## Import

**Import…** reads the `mcpServers` JSON of Claude Desktop and other apps, pasted or from a file. Choose which of the servers to add. Nothing runs by importing.

Claude Desktop's file is `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS and `%APPDATA%\Claude\claude_desktop_config.json` on Windows.

## Before a command runs

A local server is a program that runs with your rights: it can read and change your files. Parley shows its full command line, folder and variables (without the values of secrets) before it runs for the first time, and again after the command, the folder, the names of variables or the value of `PATH` changed. **Cancel** leaves it stopped.

"Always allow" for a tool also ends when one of these, or the URL or the names of headers, change.

## Sign-in

A remote server that wants a sign-in shows **Sign-in required**. **Sign in** opens your browser; after you approve, Parley comes back to the front and connects. If no browser opens, copy the address that is shown. Parley waits 5 minutes.

The tokens are kept in the OS keychain, belong to the server's URL and client ID, and are renewed without asking. Changing one of these, removing the server or **Sign out** deletes them, and asks the service to revoke them if it can. "Always allow" stays when you sign in or out.

If a sign-in is needed while a tool is called, its card says so: **Sign in** runs the call afterwards, **Skip** tells the model that it did not run. The same happens when the server wants more rights (scopes) than you gave. For resources and prompts, a message sends you to Settings.

Servers with headers, such as an API key, have no sign-in.

**Client ID.** Parley registers itself with most services. If it says that a service "does not support automatic registration", create an OAuth app there (type: native or desktop, redirect address `http://127.0.0.1/callback`) and enter its client ID, and its secret if it has one. Parley uses another port each time, so the service has to accept any port of `127.0.0.1`.

**Scopes.** Separated by spaces. If empty, Parley asks for those the server names.

| Problem | What to do |
|---|---|
| "Sign-in required" again after some days | The service ended the sign-in; sign in again |
| The browser says that the redirect address is wrong | The client ID's app does not allow `http://127.0.0.1` with any port |
| The browser cannot reach `127.0.0.1` | It has to run on the same computer as Parley |
| Every call fails with "Failed to parse server response" | The sign-in may have ended without the service saying so clearly: **Sign out**, then **Sign in** |
| The sign-in to a server on this computer fails behind a proxy | Add `localhost,127.0.0.1` to `NO_PROXY` |
| A company's server with a public name and a private address | Parley refuses sign-in services at private addresses, unless the server's own URL has one |

## Tools

**Tools** below a server lists what it offers:

- The checkbox offers the tool to models, in all chats that do not say otherwise.
- **Always allow** runs it without asking. **Allow all** does so for all tools the server has now; new ones ask.
- "Says it only reads" and "says it may delete or overwrite" come from the server. Parley does not check them.

In a chat, **Tools** in the chat's menu opens a panel to turn servers and tools on and off for this chat. A change applies from the model's next step. More than 64 tools make requests large, and many models choose worse among them.

## Resources

**Add context** below the message field lists the resources of the servers this chat uses. Choose a server (one that is stopped is started, after the question above if its command is new), then a resource:

- It is read at once and appears above the message field like an [attachment](attachments.md), with its server and URI. The same limits apply, and a text can have at most 1 MB. Click a text or an image to see what will be sent.
- It is a snapshot: later changes on the server do not reach the chat. Attach it again to get them.
- **Templates** are resources with blanks in their URI. Fill them in; some servers suggest values. Those of a query, such as `{?page}`, can stay empty.

Of long lists Parley reads the first 10 pages.

Results of tools can also have resources or links to them. They are on the tool's card: **Attach** adds one to your next message, **Open** shows it. Only `http` and `https` addresses open in the browser.

## Prompts

Type `/` in an empty message field to choose a prompt of the servers this chat uses. More letters narrow the list, the arrow keys and Enter choose, Esc closes it and keeps the text. Prompts of a stopped server are listed once you start it there.

A prompt may ask for values first. Then Parley shows what the server wrote; nothing is sent yet:

- **Insert** puts a single message into the message field, where you can change it.
- **Insert messages** adds a whole conversation to the chat. The model answers if the last message is yours.

Read it before you insert it: the text comes from the server and counts as your own words. A prompt can have at most 100 messages and 250 KB of text.

## Starting, stopping and failures

- Servers keep running when the window is closed and end when Parley quits.
- The list of tools is remembered, so a server starts only when one of its tools is called. If the list is not known yet, the first message waits for it.
- A server that ends by itself is started again after 1, 2, 4, 8 and 16 seconds, then it is **Failed**. **Restart** tries again.
- A call that was running when the server ended, or that took too long, fails; the model is told that the tool may have run.
- Results are cut off after 100 KB of text. Images up to 5 MB, at most 5 per result, are kept; other files are left out.

## Requests of servers

While it works, a server can ask for something. The request is shown on the card of the running call, otherwise (also for a resource or a prompt) in **Server requests** over the window, always with the server's name. Nothing is sent or opened before you agree. **Stop** ends the requests of a reply.

A server can ask at most 30 times per minute. If the window is closed, the request waits until you open it; on macOS the Dock icon bounces.

### The reply of a model (sampling)

The card shows all that the server wants to send, and you can edit it: the system prompt, the messages, the provider and model, and the tokens the reply may have. You pay for the reply like for your own.

- **Approve once** asks the model. You then see the reply, can edit it, and **Send** or **Discard** it.
- **Always allow for this server** does so from now on without showing you the request or the reply.
- **Deny** tells the server that you refused.

The card of the call shows what was used: `Sampling · model · 1.2k in · 300 out`.

Parley proposes the model set for the server, else the first one the server names that your providers have, else that of the chat (of the open one if no call of a chat made the server ask), else your default one. With "Always allow", the models that the server names do not count.

In the server's settings:

| | |
|---|---|
| Use of your models by the server (sampling) | Ask each time, always allow, or off |
| Model for these requests | **Automatic** as above, or a fixed one |
| Max tokens of a reply | 4096 by default. A server cannot get more |
| May ask you for input | Forms and web pages |

Also with "Always allow", a server gets at most 10 replies per minute and 5 per call. It gets no tools and nothing of your chat.

### Forms

Fill in the form and press **Accept**. **Decline** and **Cancel** (or Esc) send nothing of it. Never enter passwords, API keys or payment details: servers must not ask for them in a form, and Parley warns about fields that look like it.

Parley shows forms with texts, numbers, checkboxes and lists. It declines others and says so.

### Web pages

For a sign-in or a payment a server can ask you to open a web page. Parley shows the whole address and does not contact it before you press **Open in browser**. Check the host in large letters. Parley warns if the connection is not encrypted and if the name has letters of other alphabets, which can imitate another name. If Parley asks **Finished in the browser?**, press **Continue** once you are done there.

## Log

**Log** shows the last 200 lines the server wrote to its error output. They are also in Parley's log file, each cut off after 500 characters. Values of secret variables and headers are replaced by `***`, but anything else the server writes is there as it is.

## "Command not found"

Apps started from the Dock or a desktop menu do not get the `PATH` of your terminal. On macOS and Linux Parley asks your login shell for it once per run, and if that takes more than 3 seconds uses `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin` and `~/.cargo/bin` besides the system's. The error names the folders that were searched. If yours is missing, for example with `nvm` or `mise`, use the full path of the command or set `PATH` for the server (not as a secret), which is searched first, and restart Parley after changing your shell's configuration.

On Windows the `PATH` of your account is used; `npx` finds `npx.cmd`. A `\` in a command line is a plain character there.
