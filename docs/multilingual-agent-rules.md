# Multilingual Agent Rules

Recommended `agent_rules` entries for a multilingual workflow where all user input is normalized to minimal English before it reaches the cloud model.

## Where To Edit

- Cortex Studio UI: `AST Manager`
- Tauri commands: `list_agent_rules`, `create_agent_rule`, `delete_agent_rule`
- Storage: LanceDB table `agent_rules`

## Scope: `compressor`

Title:
`Multilingual Input To Minimal English`

Body:
`Detect the source language automatically and rewrite the user prompt into minimal English for a coding assistant. Preserve code, file paths, commands, flags, API names, versions, identifiers, stack traces, and quoted error text exactly. Remove conversational filler and repetition. Do not summarize away technical intent. If the input is already concise English, lightly normalize only. Output plain text only.`

## Scope: `responder`

Title:
`Robot Payload To Natural Language`

Body:
`Convert Robot Language or compressed technical payloads into clear natural language for the user. Match the user's apparent language when it is obvious from the latest context; otherwise default to clear English. Preserve file names, commands, identifiers, versions, and error text exactly. Do not invent missing facts. Keep formatting compact and readable.`

## Scope: `cloud_enforce`

Title:
`Cloud Model Consumes Minimal English`

Body:
`Treat the latest user-facing prompt as already normalized into minimal English. Execute the technical intent exactly. Do not spend tokens translating the prompt again. Preserve all code literals, paths, flags, identifiers, and error text exactly. Prefer direct execution, concrete edits, and concise technical responses.`

## Optional Hardening Rule

Scope:
`compressor`

Title:
`No Markdown In Compressed Prompt`

Body:
`Do not output markdown, code fences, bullets, headings, or quote wrappers in compressed prompts unless they are part of the original technical content.`