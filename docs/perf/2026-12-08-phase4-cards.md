# Approval cards per journey (W16)

The `ui` emulator run at 5b4044a: the approval and install cards each test of
`ui/integration_test/app_test.dart` showed and answered, counted by `scripts/emulator-selftest.sh` from the
test's `CARD shown <kind>` and `CARD answered <kind>` lines (W16, data for the Phase 10 approval-fatigue review).
It counts the cards the journey answered: a card is logged when the test finds it (`cardWith`, `waitArmed`,
or one showing in `answerWithoutCard`) and when the test answers it (`answerCard`, `allowOnce`, `cardAnswered`,
including an answer from the notification shade). Cards a journey checks for and never answers count as shown only.
The kind is the tool that asked (approval cards) or `extension` / `skill` (install cards).

| Test | Shown | Answered | Answered by kind |
|---|---:|---:|---|
| `set_key_boots` | 0 | 0 |  |
| `approval_inline_allow_once` | 1 | 1 | `write` 1 |
| `render_ui_inline_and_pin` | 0 | 0 |  |
| `home_action_starts_turn` | 0 | 0 |  |
| `new_conversation_isolated` | 0 | 0 |  |
| `instructions_saved_and_reach_model` | 0 | 0 |  |
| `approval_always_and_revoke` | 2 | 2 | `write` 2 |
| `skill_invoke_from_composer` | 0 | 0 |  |
| `skill_import_review` | 0 | 0 |  |
| `skill_propose_add` | 1 | 1 | `skill` 1 |
| `extension_skill_install` | 1 | 1 | `extension` 1 |
| `web_fetch_html` | 3 | 3 | `web_fetch` 2, `request_grant` 1 |
| `codemode_card_in_chat` | 1 | 1 | `write` 1 |
| `extension_fetch_card` | 2 | 2 | `extension` 1, `fetch_page` 1 |
| `surface_updates_in_place` | 0 | 0 |  |
| `model_picker_reaches_model` | 0 | 0 |  |
| `settings_default_model` | 0 | 0 |  |
| `failed_run_retry` | 0 | 0 |  |
| `conversations_manage` | 0 | 0 |  |
| `approval_from_notification` | 2 | 2 | `write` 2 |
| `notify_opens_conversation` | 0 | 0 |  |
| `share_text` | 1 | 1 | `share` 1 |
| `surface_link` | 1 | 1 | `openUrl` 1 |
| `shared_folder` | 2 | 2 | `write` 1, `ls` 1 |
| `attachments_pick_and_send` | 0 | 0 |  |
| `mcp_server_add_and_call` | 1 | 1 | `mcp__mocktest__add_note` 1 |
| `prompt_template_use` | 1 | 1 | `write` 1 |
| `conversation_save_markdown` | 0 | 0 |  |
| `pi_package_import` | 0 | 0 |  |
| `provider_second_builtin` | 0 | 0 |  |
| `provider_custom_keyless` | 0 | 0 |  |
| `provider_shared_origin` | 0 | 0 |  |
| `anytype_fake` | 0 | 0 |  |
| `sign_in_openrouter` | 0 | 0 |  |
| `sign_in_chatgpt` | 0 | 0 |  |
| `sign_out_both` | 0 | 0 |  |
| `budget_limit_and_count` | 0 | 0 |  |
| `export_restore` | 0 | 0 |  |
| **Total** (38 tests) | 19 | 19 | |
