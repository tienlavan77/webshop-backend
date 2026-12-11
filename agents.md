# ForgeRust Agent Instructions

## Code Search and Code Read Policy (Mandatory)

1. **Use `mcp__forgerust__code_search` as the primary navigation tool throughout the entire task**, not only once at the beginning. Call it again whenever locating a new symbol/file, tracing a new caller/callee, switching module boundaries, checking tests, or verifying the impact of a change.
2. **Use `include_related: true`** (with `relation` when relevant) whenever tracing callers, callees, imports, dependencies, or tests instead of manually grepping across directories.
3. **After each relevant search result, use `code_read` to read the actual source excerpt** by passing `path`, `symbol` (symbol `name`, or full `symbol_key` if `ambiguous_symbol` is returned), and `expected_sha256` (`sha256` from `code_search`). Do **not** pass `start_line` or `end_line` — ForgeRust resolves symbol line ranges internally. Treat search output as a location/evidence hint, not as source content.
4. **After editing, search again and read again** with `code_search` + `code_read` to verify the changed symbol, callers/tests, and checksum (if `stale_index` is returned, wait for the worker/index refresh before retrying). Do not rely on a stale search result.
5. **Use the workflow repeatedly:**
   ```text
   code_search -> code_read(path, symbol, expected_sha256) -> understand/change -> code_search -> code_read -> validate
   ```
6. **Never pass `project_id`** in `code_search` or `code_read` arguments — project scope is bound server-side by the MCP session, and caller project overrides are rejected.
7. **Keep queries bounded:** default `limit` is 10 (max 50; use 3–5 when `include_related: true`, `related_limit <= 10`). `code_search` applies relative score cutoff and a per-file cap (max 3 per file); `path` accepts a relative file path or directory prefix (no leading `/` or `..`).
8. **Fallback rule:** Only use `grep` / `rg` / `find` / direct `Read` when:
   - `mcp__forgerust__code_search` or `code_read` is unavailable (MCP disconnected), or
   - searching non-indexed files (e.g., `.md` docs, SQL migrations, config files, exact string literals not indexed as symbols), or
   - reading exact lines of a file already located and checksum-verified by `code_search`/`code_read`.
   Record the fallback and limitation in the work report.
9. **Skills workflow:** Before coding, reviewing, or refactoring, also call `mcp__forgerust__skills_discover_and_load` (or `skills_discover` + `skills_load`) to check applicable project/global skills.
