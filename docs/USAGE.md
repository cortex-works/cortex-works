# Usage Guide & Workflow

This guide covers the best practices for using the `cortex-works` minimal stack in an AI-powered IDE.

## Core Concepts

### 1. Progressive Disclosure
Don't read the whole codebase at once. Use a three-level approach:
- **L1 (Discover):** `workspace_topology` to see roots and manifests.
- **L2 (Map):** `map_overview` with `target_dirs` to see symbol trees for specific projects.
- **L3 (Slice):** `deep_slice` or `read_source` to get actual code bodies for the task.

### 2. Prefixed Paths
In multi-root workspaces, use the `[FolderName]/path/to/file` convention. This ensures the correct file is targeted across different git repositories or project folders.

---

## Recommended AI Agent Workflow

A "perfect" engineering session follows this loop:

1.  **Orientation:**
    - Call `cortex_code_explorer(action=workspace_topology)` to understand the environment.
    - Call `cortex_code_explorer(action=map_overview, target_dirs=["[RootA]", "[RootB]"])` to locate relevant symbols.

2.  **Analysis:**
    - Call `cortex_symbol_analyzer(action=read_source, symbol="MyStruct")` to understand implementation.
    - Call `cortex_symbol_analyzer(action=find_usages, symbol="MyStruct")` to check the blast radius before changing it.

3.  **Safety:**
    - Call `cortex_chronos(action=save_checkpoint, tag="pre-refactor")`.

4.  **Execution:**
    - Use `cortex_act_edit_ast` for code changes.
    - Use `cortex_fs_manage` for file moves or new files.

5.  **Verification:**
    - Call `cortex_act_shell_exec(run_diagnostics=true)` to check for compiler errors.
    - Call `cortex_chronos(action=compare_checkpoint, tag_a="pre-refactor", tag_b="__live__")` to review AST diffs.

---

## Example Scenarios

### Scenario: Implementing a feature across two crates
If you need to update a trait in `crate-a` and implement it in `crate-b`:

```json
// Find the trait definition
{
  "name": "cortex_code_explorer",
  "arguments": {
    "action": "map_overview",
    "target_dirs": ["[crate-a]"],
    "search_filter": "trait"
  }
}

// Slice the implementation in crate-b
{
  "name": "cortex_code_explorer",
  "arguments": {
    "action": "deep_slice",
    "target": "[crate-b]/src/impl.rs",
    "query": "impl MyTrait"
  }
}
```

### Scenario: Refactoring a shared data structure
When renaming a field in a shared JSON config:

```json
// Save state
{
  "name": "cortex_chronos",
  "arguments": {
    "action": "save_checkpoint",
    "path": "[config-root]/config.json",
    "symbol_name": "root",
    "tag": "before-json-fix"
  }
}

// Edit structurally
{
  "name": "cortex_act_edit_data_graph",
  "arguments": {
    "file_path": "[config-root]/config.json",
    "edits": [{ "action": "set", "key": "v2_enabled", "value": true }]
  }
}
```

### Scenario: Exact Text Search vs Semantic Search
- Use **`cortex_search_exact`** when you know the string: `TODO(hero)`, `Deprecated`, or a specific error message.
- Use **`cortex_semantic_code_search`** when you have a concept: "How do we handle database migrations?" or "Where is the authentication middleware?"
