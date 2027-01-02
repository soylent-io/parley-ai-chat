# math-rendering Specification

## Purpose

Shows LaTeX math in assistant replies on screen: display formulas typeset, inline formulas approximated in text, in both app themes.

## Requirements

### Requirement: Math detection
LaTeX math in assistant replies SHALL be detected with the delimiters `$…$` and `\(…\)` (inline) and `$$…$$` and `\[…\]` (display). Text inside inline code, fenced code blocks, indented code blocks, HTML and link targets MUST NOT be treated as math, and a delimiter preceded by an unescaped backslash MUST NOT be treated as a delimiter. User messages and thinking text MUST NOT be converted. Finding formulas SHALL take time linear in the length of the reply, also with many delimiters that are never closed.

A display formula MUST NOT extend over more than one table row, nor from the text of a list item into the next item. `$$` around ordinary words, such as price levels, and brackets that index a name, such as `arr\[i\]`, SHALL be shown as text. In a table, `\|` inside a formula SHALL mean `|`, as in the rest of the cell.

#### Scenario: Dollar inside code
- **WHEN** a reply contains the inline code `` `echo $HOME$PATH` `` and a fenced shell block with `$1`
- **THEN** both are shown as code, unchanged

#### Scenario: Bracket delimiters
- **WHEN** a reply contains `\( x^2 \)` in a sentence and a line with `\[ \int_0^1 x\,dx \]`
- **THEN** the first is shown as inline math and the second as a display formula

#### Scenario: Price levels
- **WHEN** a reply has table rows `| Joe's | $$ | Italian |` and `| Anna's | $$ | French |`, list items `- Joe's ($$): Italian` and `- Anna's ($$): French`, or ends with "$ = cheap, $$ = moderate"
- **THEN** all text is shown as written

### Requirement: Currency is not math
An inline `$` formula SHALL only be recognised when the opening `$` is followed and the closing `$` preceded by a non-space character, both on one line. When a letter or digit comes before the opening `$` or a digit after the closing one, it SHALL only be recognised if its source is clearly LaTeX (a command, `^`, `{` or a leading `_`). Amounts such as `$.50-$.75` or "$100 (in US$)" and shell variables such as `$HOME:$PATH` or `$user/$repo` SHALL be shown as text.

#### Scenario: Currency amounts
- **WHEN** a reply contains "It costs $5 and $10 with tax"
- **THEN** the text is shown as written with both dollar signs

#### Scenario: Formula inside a word
- **WHEN** a reply contains `3$\times$3` or `H$_2$O`
- **THEN** the formulas are shown as math

#### Scenario: Price range
- **WHEN** a reply contains "between $5,000-$10,000 or US$5"
- **THEN** the text is shown as written

### Requirement: Display math
Display formulas SHALL be typeset and shown as an image between the surrounding Markdown blocks, at the position of the formula (also inside list items and quotes), in the theme's text colour, at the chat text size and about as heavy as the chat text, sharp at every display scale. A display formula inside a heading, a table or emphasised text SHALL be shown as inline math. Characters inside formulas MUST NOT count as Markdown for the text around them, and text directly after a display formula SHALL stay text however it is indented. A formula wider than the chat column SHALL scroll horizontally. Typesetting MUST NOT run on the UI thread.

#### Scenario: Fraction and root
- **WHEN** a reply contains `$$\frac{a}{b} + \sqrt{x^2}$$`
- **THEN** a typeset fraction and square root are shown on their own line

#### Scenario: Formula in a list item
- **WHEN** a list item contains a display formula
- **THEN** the formula is shown inside that list item

#### Scenario: Stars inside formulas
- **WHEN** a reply contains a display formula between `$f*g$` and `$a*b$`
- **THEN** the formula is typeset on its own line

### Requirement: Math while streaming
Math SHALL be detected while a reply streams, with the same result as for the finished reply. An unclosed display formula SHALL show its source in a muted monospace style until it is closed and then be replaced by the typeset formula. Rendering formulas MUST NOT delay or block the streaming of text.

#### Scenario: Display formula arrives in pieces
- **WHEN** a streaming reply has sent `$$\sum_{i=1}^n` and not yet the closing `$$`
- **THEN** the formula's source is shown, and after the closing `$$` arrives the typeset formula replaces it

#### Scenario: Reply ends with an unclosed formula
- **WHEN** a reply ends while a `$$` formula is still open
- **THEN** the source after `$$` is shown in code style and the rest of the reply normally

### Requirement: Inline math
Inline formulas SHALL be shown in the text as a Unicode approximation in italics (superscripts, subscripts, Greek letters, operators, fractions as a/b, roots). A formula that cannot be approximated SHALL be shown as its LaTeX source in inline code style.

#### Scenario: Approximated formula
- **WHEN** a reply contains "so $x^2 + \alpha \le \frac{1}{2}$ holds"
- **THEN** the text shows "so *x² + α ≤ 1/2* holds" with the formula in italics

#### Scenario: Formula without approximation
- **WHEN** a reply contains an inline formula with `\begin{pmatrix}`
- **THEN** its LaTeX source is shown as inline code

### Requirement: Formula errors
A display formula that cannot be converted, fails the safety check or fails to typeset SHALL be shown as its source in code style with a subtle error mark whose tooltip names the reason. A failing formula MUST NOT affect other formulas, the rest of the reply, streaming or app stability.

#### Scenario: Invalid LaTeX
- **WHEN** a reply contains `$$\frac{a}{$$`
- **THEN** the source is shown in code style with an error mark and the rest of the reply renders normally

### Requirement: Copy with math
The message Copy button SHALL copy the reply's original Markdown including the LaTeX source. Each display formula SHALL have a "Copy LaTeX" button, shown while the mouse is over the formula, that copies its source without delimiters. Selecting text across a display formula SHALL select the formula as a whole and copy its source with delimiters, also while it has no image or when it cannot be typeset.

#### Scenario: Copy LaTeX
- **WHEN** the user presses "Copy LaTeX" on the formula `$$ E = mc^2 $$`
- **THEN** the clipboard contains `E = mc^2`

#### Scenario: Select across a formula
- **WHEN** the user selects from the paragraph before `$$E = mc^2$$` to the one after it and copies
- **THEN** the clipboard contains both paragraphs with `$$E = mc^2$$` between them

#### Scenario: Select across a formula with an error
- **WHEN** the user selects across a formula that is shown as its source with an error mark and copies
- **THEN** the clipboard contains the formula with its delimiters

#### Scenario: Copy message with math
- **WHEN** the user copies a reply that contains `\(x^2\)`
- **THEN** the clipboard contains `\(x^2\)` unchanged

### Requirement: Math follows the theme
Typeset formulas SHALL use the current theme's text colour and SHALL be re-rendered when the app theme changes; the previous image SHALL stay visible until the new one is ready. Colours set inside a formula (`\color`) SHALL be kept.

#### Scenario: Switch to dark theme
- **WHEN** a reply with a display formula is open and the app theme changes from light to dark
- **THEN** the formula is shown with light glyphs on the dark background

### Requirement: Math memory bound
Rendered formulas SHALL be cached by source and colour, with a least-recently-used limit on entries and total size, so memory stays bounded however many formulas a chat contains. What the typesetting engine remembers of earlier formulas SHALL be freed regularly, also while formulas keep coming. The typesetting engine and its fonts MUST NOT be loaded until the first display formula is shown.

#### Scenario: Chat without math
- **WHEN** the user opens a chat without display formulas
- **THEN** no typesetting engine or math fonts are loaded

#### Scenario: Many formulas
- **WHEN** the user scrolls through a chat with more formulas than the cache limit
- **THEN** older entries are evicted and re-rendered on demand when shown again
