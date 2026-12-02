---
id: FEAT-trusty-robin-K62K
type: feature
title: Change auto models
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-28
attachments: []
---

# Change auto models

## Summary

* Change default auto to sonnet or equivalent from Open AI

### Today

Auto (spec §6.3, `core/src/ai/models.rs`) chooses between two candidates and uses the cheaper one by blended price; on a tie it uses Claude:

- the newest `anthropic/claude-opus-<version>`;
- the newest `openai/gpt-<version>-astra`.

Both are flagship models, so Auto is expensive for everyday planning work.

### Change

Auto chooses between Sonnet-level models instead:

- **Claude:** the newest `anthropic/claude-sonnet-<version>`.
- **OpenAI:** the newest `openai/gpt-<version>-sol` (the GPT Sol line, decided on 2026-11-28).

The rest of the rule stays the same:

- blended price (3 × prompt + 1 × completion) / 4, with the weights from `config.toml`;
- on a tie, Claude;
- if only one candidate exists, that one;
- ids with `:` suffixes or ending in `-preview` are ignored;
- the 24-hour cache;
- the failure handling.

Opus and Astra stay available by picking them in Settings.

## Requirements

### Core (`core/src/ai/models.rs`, `core/src/ai/mod.rs`)

- [x] `claude_re()` matches `^anthropic/claude-sonnet-[0-9.\-]+$` instead of `claude-opus`.
- [x] `openai_re()` matches `^openai/gpt-[0-9.\-]+-sol$` instead of `-astra`.
  - It does not match `openai/gpt-6.1-solar`, `openai/gpt-6.1-sol-mini` or `openai/gpt-6.1-sol:online`.
- [x] Rename the comments and the module doc so they say Sonnet and GPT Sol.
- [x] Add a rule version so old caches are thrown away:
  - add `pub const AUTO_RULE: u32 = 2;` to `models.rs`;
  - add `#[serde(default)] pub rule: u32` to `PriceCache`, so old files read as `0`;
  - write `rule: AUTO_RULE` whenever the cache is saved (`mod.rs`, the `write_cache` call near line 436);
  - when reading `prices.json`, treat a cache with `rule != AUTO_RULE` as stale. The model list is then fetched again on the next conversation, even if the cache is less than 24 hours old, so users who already have an Opus or Astra choice cached move to the new pair at once.
- [x] If that refetch fails and the only cache is an old-rule cache, do **not** use its choice for Auto. Show the error with Retry, as when there is no cache. The old choice is an Opus or Astra model, which is not what Auto now means.
  - The stale-but-same-rule fallback ("Using cached model choice from <date>") is unchanged.
- [x] `auto_explanation()` reads:

  > "Auto picks between the newest Claude Sonnet model and the newest OpenAI GPT Sol model on OpenRouter. It uses the one with the lower blended price per token, ({wi} × prompt price + {wo} × completion price) / {wi+wo}, and Claude when they cost the same. The choice is checked when a conversation starts, at most once every 24 hours. Pick a model in Settings › AI to use a larger one, such as Claude Opus."

- [x] The error in `mod.rs` (near line 455) reads: "OpenRouter lists no Claude Sonnet or GPT Sol model, so Auto can't pick one. Choose a model in Settings."
- [x] A user who picked a model explicitly (`model = "<id>"` in `config.toml`) is not affected, including users who picked an Opus or Astra id.

### User-facing text

- [x] Mac: every Settings › AI label or help text that mentions "Claude Opus" or "GPT Astra" for Auto now says "Claude Sonnet" and "GPT Sol". Search `mac/Sources` for `Opus` and `Astra`.
- [ ] Windows `windows/src/settings.rs:175`: the radio label becomes "Auto (recommended): the cheaper of the newest Claude Sonnet and GPT Sol".
- [ ] Windows `windows/src/assistant.rs:473`: the tooltip becomes "…the cheaper of the newest Claude Sonnet and GPT Sol models." Update the module doc comment at line 4 (`claude-opus-…` → `claude-sonnet-…`).
- [x] TUI `tui/src/app.rs:247`: the label becomes "Auto: the cheaper of the newest Claude Sonnet and GPT Sol". `tui/src/cli.rs:166`: the example id becomes `anthropic/claude-sonnet-5.5`.
- [x] `README.md:105`: the "Auto model" paragraph names Claude Sonnet and GPT Sol, and says larger models can be picked in Settings.

### Test fixtures and expectations

Each fixture gets Sonnet and Sol entries with prices chosen so the expected winner is clear. The Opus and Astra entries stay in the fixtures to prove they are ignored.

- [x] `core/src/ai/models.rs` tests:
  - `picks_newest_candidates_and_cheaper_blend` uses `anthropic/claude-sonnet-*` and `openai/gpt-*-sol` ids.
    - Keep the `:beta`, `-preview` and `:online` cases.
    - Add `anthropic/claude-opus-5.5` and `openai/gpt-6.1-astra` as distractors that must not be picked.
    - Add `openai/gpt-6.1-sol-mini` and `openai/gpt-6.1-solar` as distractors that must not match.
  - `tie_goes_to_claude_and_single_candidate_wins` uses Sonnet and Sol ids.
  - The JSON parsing test may keep any id.
- [x] New unit test: a `PriceCache` JSON without a `rule` field reads as `rule == 0` and counts as stale. A cache with `rule == AUTO_RULE` and an age under 24 hours is fresh.
- [x] New integration test in `core/tests/assistant.rs` (mock provider, injected clock): a fresh `prices.json` from the old rule (an Opus choice, no `rule` field) leads to one model-list fetch and an Auto pick of the Sonnet/Sol winner.
- [x] `core/src/selftest.rs` lines 273–276 and 343–345: the fixture gets Sonnet 5.5 at $3/$15 per M and GPT 6.1 Sol at $2/$12 per M.
  - Expected blends: Sonnet (3×3 + 15)/4 = $6.00, Sol (3×2 + 12)/4 = $4.50, so Sol wins.
  - Expected header: `Auto · openai/gpt-6.1-sol · $4.50 / M tokens`.
  - Keep an Opus and an Astra entry as distractors.
- [x] `core/tests/assistant.rs:13` and `:77`: the fixture model becomes `anthropic/claude-sonnet-5.5` at $3/$15, and the header expectation becomes `Auto · anthropic/claude-sonnet-5.5 · $6.00`.
- [x] `tui/tests/ui.rs:70-71`: the same Sonnet/Sol fixture as the self-test. Regenerate the snapshots `ui__ai_applied`, `ui__web_off_after_chat` and `ui__ai_question` (`cargo insta review`), and check that only the model id and price changed.
- [x] `tui/tests/cli.rs:84-86`: may keep `openai/gpt-6.1-astra`, because it tests an explicit pick, not Auto.
- [x] `mac/Tests/UITestFixtures/mock-ai.json`: add the Sonnet and Sol entries. `PlannerExplorerUITests.swift:201` then expects the prefix `Auto · openai/gpt-6.1-sol`.
- [ ] `windows/tests/ui.rs:75`: the fixture gets the same Sonnet/Sol entries, and any header assertion is updated the same way.

## Acceptance criteria

- [ ] `./build.sh test` passes on macOS, and the Windows UI Automation tests pass.
- [x] With the fixture list (Sonnet 5.5, GPT 6.1 Sol, Opus 5.5, GPT 6.1 Astra), Auto picks `openai/gpt-6.1-sol`. With Sol removed, it picks `anthropic/claude-sonnet-5.5`. With neither present, it shows the "no Claude Sonnet or GPT Sol model" error.
- [x] An existing `prices.json` written by the old rule, less than 24 hours old, is replaced on the next conversation start. Exactly one model-list fetch is made, and the new file contains `"rule": 2`.
- [x] A user with `model = "anthropic/claude-opus-5.5"` in `config.toml` still gets Opus, and no fetch is forced by the rule change beyond the usual `models.json` rules.
- [ ] Settings on Mac and Windows, the TUI model list, the header tooltip and `README.md` all describe Auto as Claude Sonnet vs GPT Sol. A search of `mac/`, `windows/src/`, `tui/src/`, `core/src/` and `README.md` for "Opus" or "Astra" finds them only in test distractors, comments about explicit picks, or examples of models you can pick in Settings.
- [ ] Manual check with a real key: start a conversation on Auto. The header shows a `claude-sonnet-*` or `gpt-*-sol` id with a blended price, and the tooltip text matches the new explanation.

## Design notes

- **Spec change.** This changes spec §6.3:
  - the Candidates bullets (`claude-opus` → `claude-sonnet`, `gpt-…-astra` → `gpt-…-sol`, "the GPT Astra line" → "the GPT Sol line");
  - the header example (`Auto · anthropic/claude-opus-5.5` → `Auto · anthropic/claude-sonnet-5.5`).

  §15 test 9 and the §16 checklist stay valid as written. Update `spec.md` when this is implemented; I haven't edited it, because that wasn't asked for.
- **Why GPT Sol.** You chose the Sol line on 2026-11-28 as the OpenAI counterpart to Sonnet.
- **Why the rule version.** Without it, anyone whose `prices.json` was written in the last 24 hours would keep getting Opus or Astra from Auto until the cache expired. The new `rule` field invalidates those caches once, at no extra cost after that.
- **Not configurable.** The candidate patterns stay hard-coded, as before. Making the families configurable in `config.toml` would be a separate item if needed.
- **Related.** BUG-kind-narwhal-3X5U (model loading and switching) touches the same `select_model` code in `core/src/ai/mod.rs`. Whichever is implemented second should rebase on the other. Its "Switching to `auto`" behaviour applies unchanged to the new pair.

## Implementation log

### 2026-11-28
- Implemented: Sonnet / GPT Sol candidate regexes, `AUTO_RULE = 2` with `PriceCache.rule` (old-rule caches are stale and never used as a fallback), new explanation and error text, Mac/TUI/README text, every core, self-test, TUI and Mac fixture and test. Mac XCUITest header check passes with `Auto · openai/gpt-6.1-sol`.
- Not done: the Windows label, tooltip and UI test fixture are changed and type-check but haven't run on Windows. Not yet run: `./build.sh test` on Windows, the cross-app wording check (needs the Windows pass) and the manual check with a real key. Windows code is written and type-checks for x86_64-pc-windows-msvc (app, unit tests, UI tests, release build), but it has not been built or run on Windows, so no Windows-only box is checked.
- Files: core/src/ai/models.rs, core/src/ai/mod.rs, core/src/selftest.rs, core/tests/assistant.rs, tui/src/app.rs, tui/src/cli.rs, tui/tests/*, mac/Tests/UITestFixtures/mock-ai.json, mac/Tests/PlannerExplorerUITests/PlannerExplorerUITests.swift, windows/src/settings.rs, windows/src/assistant.rs, windows/tests/ui.rs, README.md, spec.md §6.3
- Commit/PR: not committed yet
