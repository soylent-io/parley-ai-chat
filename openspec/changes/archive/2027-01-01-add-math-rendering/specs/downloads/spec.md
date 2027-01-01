# Spec Delta

## MODIFIED Requirements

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
