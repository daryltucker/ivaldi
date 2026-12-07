# Smart Surgery (Heuristic-Aided Editing)

Ivaldi MCP includes "Smart Surgery" heuristics that bridge the gap between human/agent communicative intent and literal file modifications. These features prevent common "Agent Errors" like data duplication and structural breakage.

## 1. Anchor Overlap Trimming

### The Problem
Agents often include "anchor lines" (surrounding context) in their surgical edits to show they understand the file state. A literal string replacer would double-write these anchors if they were identical to the existing lines outside the replacement range.

### The Solution
When a replacement string is provided, Ivaldi automatically checks the first and last lines of the replacement against the lines immediately preceding and following the target range.

- **Leading Anchor**: If `replacement[0]` matches `line[start-1]`, it is discarded.
- **Trailing Anchor**: If `replacement[last]` matches `line[end+1]`, it is discarded.

**Advisory**: Triggered as `anchor_trimming_leading` or `anchor_trimming_trailing`.

## 2. Indentation Healing (The Bandage)

### The Problem
When editing indented files (YAML, Python, Nested JSON), Agents often provide "naked" snippets (starting at Column 0). Writing these literally breaks the file's structural integrity.

### The Solution (The Bandage)
Ivaldi detects the "Base Whitespace" of the target site. If a replacement is small (**< 100 lines**) and "naked" (all lines start at column 0), Ivaldi prepends the inherited whitespace to every line in the replacement.

#### Rationale for the 100-Line Limit
- **Safety Window**: 100 lines represents a typical "Surgical" block. Auto-indenting a 1,000-line function carry high risk if the Agent's original intent was structural.
- **Agent Responsibility**: Large-scale refactors are "Architectural" work. We assume the Agent is providing a structured payload and we preserve their intended layout literally.
- **Fail-Safe**: If an Agent makes a mistake at 100 lines, it is trivial to fix. At 10,000 lines, auto-correcting could obfuscate the root cause of a structural mismatch.

**Advisory**: Logged as `indentation_healing` at **Info** level.

## 2.1 Indentation Mismatch (a refusal)

### The Problem
Agents sometimes provide replacements that are already indented, but to a different depth than the target site. Re-indenting them would be a guess, and writing them as sent would break the file.

### The Solution
When a replacement starts with whitespace that differs from the target site's indentation, the edit is refused (`invalid_arg`) and nothing is written. The message gives both counts and the two ways to succeed: send the replacement at indent 0 (Ivaldi shifts it), or at exactly the target's indent.

**Error**: `Indentation mismatch: replacement has N spaces, target has M spaces.`

## 3. Advisory Philosophy: Transparent Instrumentation
Ivaldi's advisories are not intended as "opinions" or "coaching" from the tool to the Agent. Instead, they serve as **Transparent Instrumentation**.

By disclosing exactly when and why a heuristic was triggered, we provide the Agent with the "Truth of State." This allows the Agent to:
1.  Verify that the tool's "Safe Surgery" aligned with their intent.
2.  Adjust their future editing patterns if they prefer literal, un-bandaged modifications.
3.  Operate with full visibility into the "Third Channel" of tool activity.

Performance and scale have been verified against **10MB+ files** and deep nesting.

## 4. Anchor verbatim rule (no Smart Surgery)
`anchor` replacements bypass indentation-healing/anchor-trimming: exact text in, exact bytes out (uniqueness is the safety property). An anchor is an exact substring match, whitespace included — a single-line anchor may be part of a line. Misses return ±5 context lines, and say so when only leading whitespace differs (`whitespace_only`).

## 5. `query` edits: the element's bytes, symmetric read/write

A `query` resolves to the element's exact byte span (vecq source info), not its lines. Consequences:

- **No indentation healing, no anchor trimming** on `query` edits. The agent writes the element exactly as `read_file --query` returned it: a nested method's first line carries no indent (the span starts after it); the rest carries the file's indent. Sections 1–2 above apply to `grep`/`from_line` edits only.
- **Newline adoption**: the replacement takes the file's line-ending style, and one trailing newline is dropped — an element's span never includes its own line ending (its trailing trivia does).
- **Separator trimming** (`separator_trimming`, Info): a `,` or `;` that the file already has right after the element is the element's trivia, not its text. A replacement that ends with the same separator would duplicate it; the copy is dropped and reported.
- **Delete** (empty replacement): the element goes with the leading trivia it owns (blank lines, the doc comment that describes it) and its trailing trivia through the end of its line, so nothing is orphaned. Trivia lines that are pure punctuation (a JSON root bracket) are structure and stay. A file never starts with a blank line afterwards.
- **No line fallback**: an element vecq returns without a span is refused (`missing_span`) with the ±5-line context window. That is a parser contract violation, not an addressing error.
