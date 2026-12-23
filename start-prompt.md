# Kickoff Instructions — WinShell (`v0.1.0`)

You are the implementation executor for **WinShell**, a native GPU-accelerated Windows desktop shell written in Rust on top of standalone `gpui 0.3.0` and `windows 0.101.0`.

## Before Writing Any Code
1. Read `.agents/handoff/schema.md` completely. It is the single source of truth for crate names, pinned dependency versions, file paths, data schemas, JSON contracts, error codes, and security constraints.
2. Read `.agents/handoff/plan.md` completely. Follow the numbered steps in dependency order.

## Execution Workflow
1. Start with **Step 1** (workspace scaffold, toolchain pin, root configs), then proceed to **Step 2** (`shell-state`).
2. Independent steps may be executed by parallel workers (strictly disjoint files):
   - After **Step 2** completes: run **Step 3** (`shell-theme` compiler/IR + `themes/default.ron`) and **Step 4** (`shell-win32` OS detection/window filter/hooks/focus) in parallel.
   - After **Steps 3 and 4** complete: run **Step 5** (`shell-win32` audio/power/network/clock/explorer/commands) and **Step 6** (`shell-theme` debounced watcher) in parallel.
   - Then run **Step 7**, **Step 8**, **Step 9**, and **Step 10** sequentially.
3. After completing each step:
   - Run the exact **verification command** specified for that step in `.agents/handoff/plan.md`.
   - Confirm the output matches the expected output (exit code `0`, tests passing, no warnings under `-D warnings`).
   - Update that step's status in `.agents/handoff/plan.md` from `status: todo` to `status: done`.

## Guardrails (Non-Negotiable)
- **Do not alter `.agents/handoff/schema.md`** without my explicit confirmation. This includes crate boundaries, dependency versions, `windows` features, `ThemeSource`/`CompiledTheme`/`ShellSnapshot` fields, JSON schemas, CLI flags, and `E_*` error codes.
- Never introduce `chrono` (`RUSTSEC-2026-0543`), any WebView/browser runtime, any listening network port, or any interpreted scripting language.
- Keep `unsafe` strictly inside `shell-win32` and `shell-ui/{dwm_backdrop,appbar}.rs` under `#![deny(unsafe_op_in_unsafe_fn)]`, with zero `.unwrap()`/`.expect()` on runtime OS/IO paths.
- If you encounter a contradiction, missing detail, or an upstream API mismatch (for example, a changed method signature in `gpui 0.3.0`, `windows 0.101.0`, or `notify 9.0.1`), **stop immediately** before improvising a workaround, leave the repository in the last passing state, and list your exact findings, assumptions, and questions for me.

## Reporting Format (End of Each Stage)
End each stage with a brief report containing:
1. **Modified / created files** (exact paths).
2. **Verification output** (exact command run, exit code, and concise summary of stdout/test counts).
3. **Next step(s)** to execute (or blockers/questions requiring confirmation).