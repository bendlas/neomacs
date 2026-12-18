# Shutdown prompts after a frame switch: the active minibuffer must follow the selected frame

**Status:** fixed.  Regression coverage:
`exwm_shutdown_prompts_accept_answers_with_second_frame` in
`crates/neomacs-gui-tests/tests/exwm_support.rs` (probe:
`crates/neomacs-gui-tests/fixtures/exwm/exwm-shutdown-prompt-probe.el`,
`EXWM_SHUTDOWN_PROMPT_UNSAVED` / `EXWM_SHUTDOWN_PROMPT_SECOND_FRAME`).

## Symptom

After answering EXWM's shutdown prompt (`[EXWM] N X window(s) will be
destroyed.  Kill terminal`) the next shutdown prompt ("Save file ...?" /
"Active processes exist; kill them and exit anyway?") opened in the
minibuffer but stayed unusable: keystrokes landed in a regular buffer
(`*scratch*`) and any new minibuffer command failed with "Command attempted to
use minibuffer while in minibuffer".  On a multi-monitor setup the prompt
could end up displayed on a frame that was no longer the selected one.

## Root cause

This is the `minibuffer-follows-selected-frame` (default t) behaviour that GNU
Emacs implements in `do_switch_frame` (`src/frame.c:2026`):

* `move_minibuffers_onto_frame (sf, frame, for_deletion)` (`src/minibuf.c:195`)
  moves the active minibuffer stack onto the newly selected frame's minibuffer
  window (`zip_minibuffer_stacks`, `src/minibuf.c:146`) — the new frame's
  minibuffer window shows `*Minibuf-N*`, with the source window's start and
  point, and the old frame's window returns to ` *Minibuf-0*`.
* `sf->select_mini_window_flag = MINI_WINDOW_P (XWINDOW (sf->selected_window))`
  (`src/frame.c:2024`): when the old frame had its minibuffer window selected
  (the active prompt is selected), the new frame's minibuffer window becomes
  its selected window (`src/frame.c:2047-2050`).

Neomacs never implemented the move.  The active minibuffer window stayed
pinned to the old frame while the selected frame (and thus the selected
window) changed, so the prompt window was no longer selected, keys went to
the selected window of the new frame, and a new minibuffer command hit the
`minibuffers().depth() != 0` check ("Command attempted to use minibuffer
while in minibuffer").

The reproduction: with a second frame (`make-frame`, a second monitor) plus
an unsaved buffer, answering EXWM's prompt makes X focus bounce: the
`switch-frame` (focus-in) for the other frame switches the selected frame
while the "Save file ...?" prompt is active.  Without the move the prompt is
left behind on the old frame's minibuffer window.

## GNU Emacs reference

* `src/frame.c:2024-2052` — `do_switch_frame`: `select_mini_window_flag`,
  `move_minibuffers_onto_frame (sf, frame, for_deletion)`, then
  `fset_selected_window (f, f->minibuffer_window)` when the new window holds a
  live minibuffer.
* `src/minibuf.c:130-230` — `minibuffer_ent_greater`, `zip_minibuffer_stacks`,
  `move_minibuffers_onto_frame`, `minibuf_follows_frame` (the *default*
  toplevel value of `minibuffer-follows-selected-frame`).
* `src/window.c:532-567` — `select_window` switches frames through
  `Fselect_frame` and returns early.

## Fix

* `crates/neovm-eval/src/emacs_core/runtime/eval/minibuffer_window.rs`:
  new `Context::move_minibuffers_onto_frame(from_frame, to_frame, for_deletion)`
  — for an active minibuffer (`minibuffers().depth() > 0`) and when
  `minibuffer-follows-selected-frame`'s default toplevel value is t (or the
  frame is being deleted), swaps the buffers of the two frames' minibuffer
  windows (`*Minibuf-N*` / ` *Minibuf-0*`), copies the source window's start
  and the active minibuffer's point to the destination window, repoints
  `active_minibuffer_window`, and updates the active session's
  `MinibufferSessionUnwind` state so teardown restores the frame that now
  owns the window.
* `crates/neovm-display/src/emacs_core/display/window_cmds/mod.rs`:
  `select_window` (the `Fselect_window`/`Fselect_frame`/`handle-switch-frame`
  path) calls the move when the requested window is on another frame than the
  selected one, and mirrors `select_mini_window_flag`: if the old frame's
  selected window was its minibuffer window, the new frame's minibuffer
  window is selected instead of the requested window.

The point copy matters: without it the moved prompt's buffer point stayed at
the prompt start (inside the read-only prompt text), so self-insert commands
did not insert and the prompt read an empty answer.
