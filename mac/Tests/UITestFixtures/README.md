# UI test fixtures

`empty/` and `seeded/` are copied to a temporary folder by `PlannerExplorerUITests` before each test, which then
creates `.git` and renames every `dot-*` file or folder to `.*` (Xcode doesn't reliably copy dot files into a
test bundle). `mock-ai.json` is the scripted AI (`PLANNER_EXPLORER_AI_MOCK`).

`sample.png`, `sample.pdf`, `sample.zip`, `sample.md` and `sample.html` are picked by the editor strip's attach buttons in UI tests
(`PLANNER_EXPLORER_UITEST_PICK` stands in for the file picker). Tests that need another AI script write their own.
