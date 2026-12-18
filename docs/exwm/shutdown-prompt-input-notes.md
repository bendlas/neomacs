# Shutdown prompts under EXWM: keyboard input after EXWM focuses the root window

**Status:** fixed.  Regression coverage:
`exwm_shutdown_prompt_accepts_answer_while_client_has_focus` in
`crates/neomacs-gui-tests/tests/exwm_support.rs` (probe:
`crates/neomacs-gui-tests/fixtures/exwm/exwm-shutdown-prompt-probe.el`).

## Symptom

After answering EXWM's shutdown prompt (`[EXWM] N X window(s) will be
destroyed.  Kill terminal`), the shutdown got stuck: Neomacs took no more
key presses, while an X client (xterm) still received keys, so the only way
out was to kill the X session from a client (`killall xinit`).

## Reproduction

Start Neomacs under EXWM with a managed xterm, press `s-r` / `C-x C-c`
(`save-buffers-kill-terminal`), answer EXWM's prompt with `yes`, and watch:

* EXWM's `exwm--confirm-kill-emacs` returns, then
  `save-buffers-kill-emacs` asks a second `yes-or-no-p` — "Active processes
  exist; kill them and exit anyway?" — because the xterm process is still
  running with `query-on-exit-flag`.
* With the X input focus at the root window, the prompt opens in the
  minibuffer, but typed keys never reach it.  `yes` + Return do nothing and
  the process stays alive.  On GNU Emacs 31.1 (same probe, same keys) the
  answer reaches the prompt and Emacs exits.

## Root cause

`exwm-input--exit` (run by `exwm-wm-mode -1` inside EXWM's kill advice) calls
`SetInputFocus(root, revert-to PointerRoot)` so that input keeps working
without a window manager.  With the focus on the root window the X server
delivers KeyPress to the window under the pointer without sending any
FocusIn to it.

GNU Emacs takes every KeyPress the server delivered to one of its windows
(`xterm.c`: `any = x_any_window_to_frame (dpyinfo, event->xany.window)`), so
the prompt is answerable.

winit's X11 backend only routes key events while an XInput2 FocusIn has set
its `active_window` (`event_processor.rs` `xinput_key_input`: `let window =
match self.active_window { Some(window) => window, None => return }`).  After
the FocusOut caused by EXWM's `SetInputFocus(root)`, nothing ever sets
`active_window` again, and every KeyPress the server sends to our window is
dropped.  The prompt can therefore never be answered.

## Fix

`crates/neomacs-display-runtime/src/render_thread/x11_pointer_root_focus.rs`
mirrors the server's pointer-follows-focus rule for Neomacs' X11 windows
while `GetInputFocus` reports the root window, `PointerRoot`, or `None`:

* `WindowEvent::Focused(false)`: query the server's focus and the window
  under the pointer (`QueryPointer`); when the focus follows the pointer and
  the pointer is over this window, `XSetInputFocus` the window (like GNU's
  `x_focus_frame`, `RevertToParent`) — winit then receives an XInput2 FocusIn
  and keyboard routing is live again.
* `WindowEvent::PointerEntered`: under pointer-follows focus, take the focus
  for the entered window if it is not focused.
* `WindowEvent::PointerLeft`: when the policy took the focus for this window,
  return the focus to the root window (`SetInputFocus(root, PointerRoot)`),
  so other clients receive keys by pointer position again, as under GNU.
* `WindowEvent::Destroyed`: forget any held focus.

A focus handed to a specific window (a window manager, another client)
leaves the mode alone.  The policy (`PointerRootPolicy`) is a pure state
machine with unit tests; the X11 connection for the queries is private and
selects no events, so it does not disturb winit's or EXWM's masks.

GNU-compatible outcome: with the pointer over the Emacs frame, keys reach
the prompt after EXWM exits; with the pointer over a client window (raised
above the frame), the keyboard goes to that client.
