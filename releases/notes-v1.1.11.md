## Webshop v1.1.11

- Improve WordPress migration-all reporting and dependency diagnostics.
- Preserve idempotent source-to-target mappings across confirmed module runs.
- Allow duplicate contact emails while enforcing unique usernames.
- Correct product category/tag resolution through `term_taxonomy` mappings.
- Improve product fallback validation and migration reporting.
- Include migration schema and release tooling updates.

Migration notes:

- Run `webshop migrate` before importing data when the target database is new.
- Run `webshop migrate all --confirm` only after the prerequisite preflight passes.
- Existing source mappings are reconciled by fingerprint; conflicting identities remain blocked.
