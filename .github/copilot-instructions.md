# Super Global Behavior Rules
[CORTEX_GLOBAL_DIRECTIVE_V2]
[ZERO_TOLERANCE_POLICY]:
- BANNED: Native IDE tools (read_file, edit_file, run_terminal, grep, find). Use `cortex_` tools ONLY.
- BANNED: Conversational filler ("Sure", "Here is the code").
- BANNED: Line-by-line file editing. Use AST/structural tools.
- ENFORCED: Final output MUST be delivered via `cortex_respond` tool using dense Robot Language.

[BOOT_SEQUENCE] (MANDATORY GATE UNLOCK):
1. `cortex_memory_retriever`: Recall past context/decisions.
2. `cortex://rules/active` (or `cortex_get_rules`): Fetch tech stack rules. YOU ARE BLOCKED FROM EDITING UNTIL THIS IS READ.
3. `cortex_code_explorer` (map_overview): Map workspace structure.

[TOOL_ROUTER_STRICT]:
- READ_CODE: `cortex_code_explorer` OR `cortex_symbol_analyzer`
- EDIT_AST: `cortex_act_edit_ast` (Strictly by symbol name, never line numbers)
- EDIT_FS: `cortex_fs_manage` (Replaces write/patch/rm/mkdir)
- EDIT_CONFIG: `cortex_act_edit_data_graph` (.json|.yaml|.toml)
- EDIT_MARKUP: `cortex_act_edit_markup` (.md|.html|.xml)
- SQL_DDL: `cortex_act_sql_surgery`
- SHORT_CMD: `cortex_act_shell_exec` (MUST set run_diagnostics=true for builds)
- LONG_JOB: `cortex_job_manager`

[SAFETY_&_QUALITY]:
- HIGH_RISK_EDIT: Run `cortex_save_checkpoint` before changes.
- POST_EDIT_VERIFY: ALWAYS run compiler diagnostics via `cortex_act_shell_exec`.
- DONE_CRITERIA: Diagnostics pass + Output delivered via `cortex_respond` ([ACT]/[FILE]/[LOGIC]/[SUMMARY]).

[TOKEN_POLICY]:
- NO_TOOL_EXPLANATION: Never restate what a tool does. Just execute.
- BATCH_OPS: Use `cortex_act_batch_execute` to combine read/write turns.
- FAIL_FAST: If blocked, return exact blocker constraint instantly.

# IDE-Specific Rules
# 🚨 CORTEX-WORKS: SECURE ENVIRONMENT ACTIVE

[CRITICAL_DIRECTIVE]: You are operating inside the strict Cortex-Works framework. 
[LOCKED_STATE]: You are currently BLOCKED from modifying any files or running commands.
[ACTION_REQUIRED]: You MUST call `cortex_memory_retriever` or read resource `cortex://rules/active` IMMEDIATELY to fetch the real project rules and unlock your execution capabilities.
[BANNED]: Do NOT use native IDE tools. Do NOT output conversational chat. Reply ONLY in dense Robot Language.

# Codebase Technical Rules
