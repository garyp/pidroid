# Extension-declared secrets Implementation Plan (pid-ntoq)

**Goal:** an extension declares its secrets and where each may be sent; the GitHub token is one such declaration.
**Spec:** `docs/superpowers/specs/2026-12-27-pidroid-v2-extension-secrets-design.md`.

Each task is test first: write the test, see it fail, implement, see it pass, commit.

## Global constraints

- No stored format changes. The token 2.3.0 saved keeps working.
- A declaration never changes a saved value's binding; only a user's save writes one.
- Rust writes every destination line. Labels and hints are the extension's text and are shown as such.

## Task 1: parse `pidroid.secrets`

- Create `core/pidroid-core/src/ext/secrets.rs`: `ExtSecretDecl { name, label, hint: Option<String>, origins,
  auth: Vec<AuthSlot> }`, `parse_secrets(&Value) -> Result<Vec<ExtSecretDecl>, String>` (errors start
  `pidroid.secrets…`), `binding(&self) -> SecretBinding`, `same_destination(&self, &Self) -> bool`.
- Modify `ext/manifest.rs`: `Manifest.secrets`, `"secrets"` in `PIDROID_KEYS`.
- Tests: the GitHub declaration's `binding()` equals the 2.3.0 binding literally; each refusal of the spec.

## Task 2: built-ins' declarations and the clash rule

- `core/bundle/src/derive.rs`, `jsbuild/derived.rs`: `secrets` by built-in name, as `providers`; two built-ins with
  one name and different destinations are refused.
- `ext/secrets.rs`: `secret_clash(derived, versions, name, decls)` and `check_secret_clash(store, name, decls)`,
  called wherever `check_provider_clash` is (`proposal.rs`, `store.rs` twice, `agent.rs`).
- `builtins/git/package.json`, `builtins/github/package.json`: declare `github-token`.

## Task 3: the app API

- `ui/app.rs`, `ui/api`: `declared_secrets() -> Vec<UiDeclaredSecret { name, label, hint, origins, hosts, used_by,
  saved, stale }>` from built-ins and installed extensions that are on; `set_declared_secret(name, value, origins)`
  refuses a name nothing declares and origins that differ from the declaration's. Remove `set_github_token`,
  `has_github_token`, the GitHub constants in `secrets/presets.rs`; rename `GITHUB_BASIC_USER` to `BASIC_USER`.
- Tests in `tests/app.rs`: with and without an agent; a saved 2.3.0 token shows saved; a changed declaration shows
  `stale` and leaves the binding; a turned-off extension's value stays listed by `secrets()`.

## Task 4: the install card

- `ext/proposal.rs`: card entries per declared secret, added, kept or removed.
- `ui/app.rs` (proposal view): when the name is already saved, "Uses your saved secret: <label>. It is sent only
  to <hosts>."; else "Asks you for a secret: <label>" and "It is sent only to <hosts>."
- Flutter `trusted/extension_card.dart`, `trusted/source_card.dart`.

## Task 5: Settings

- `ui/lib/settings/secrets_page.dart`: one card per declared secret; the label and hint are framed as the
  extension's text. Widget tests in `ui/test/settings/secrets_page_test.dart`.

## Task 6: docs

- `runtime-js/agent-docs/docs/extensions.md`, architecture spec §7.3, comments that name `presets.rs`.
