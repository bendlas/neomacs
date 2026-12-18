use super::*;

const ROOT: u32 = 0x42;
/// The Emacs frame window the tests focus.
const FRAME: u32 = 0x200004;
/// A second Neomacs window (another frame).
const FRAME2: u32 = 0x200044;
/// A client window (xterm).
const CLIENT: u32 = 0x60000c;

fn target(value: u32) -> X11FocusTarget {
    X11FocusTarget::from_focus_value(value)
}

#[test]
fn focus_values_decode_pointer_root_none_and_windows() {
    assert_eq!(target(0), X11FocusTarget::None);
    assert_eq!(target(1), X11FocusTarget::PointerRoot);
    assert_eq!(target(ROOT), X11FocusTarget::Window(ROOT));
    assert_eq!(target(FRAME), X11FocusTarget::Window(FRAME));
}

#[test]
fn pointer_follows_focus_targets() {
    // The root window, PointerRoot and None all deliver keys by pointer.
    assert!(target(ROOT).follows_pointer(ROOT));
    assert!(target(1).follows_pointer(ROOT));
    assert!(target(0).follows_pointer(ROOT));
    // A focused client window (xterm, an EXWM container, ...) or a
    // Neomacs window does not.
    assert!(!target(CLIENT).follows_pointer(ROOT));
    assert!(!target(FRAME).follows_pointer(ROOT));
}

#[test]
fn focus_lost_to_root_window_refocuses_window_under_pointer() {
    // EXWM's exit: SetInputFocus(root) with the pointer over the Emacs frame.
    let mut policy = PointerRootPolicy::default();
    assert_eq!(
        policy.focus_lost(FRAME, target(ROOT), ROOT, true),
        PointerRootAction::FocusWindow
    );
    assert!(policy.holds_focus(FRAME));
}

#[test]
fn focus_lost_to_pointer_root_or_none_refocuses_window_under_pointer() {
    for focus in [1, 0] {
        let mut policy = PointerRootPolicy::default();
        assert_eq!(
            policy.focus_lost(FRAME, target(focus), ROOT, true),
            PointerRootAction::FocusWindow
        );
        assert!(policy.holds_focus(FRAME));
    }
}

#[test]
fn focus_lost_to_root_window_leaves_window_alone_when_pointer_elsewhere() {
    // Pointer over a client: the keys belong to that client, like GNU.
    let mut policy = PointerRootPolicy::default();
    assert_eq!(
        policy.focus_lost(FRAME, target(ROOT), ROOT, false),
        PointerRootAction::None
    );
    assert!(!policy.holds_focus(FRAME));
}

#[test]
fn focus_lost_to_a_window_leaves_focus_management_to_the_window_manager() {
    // A window manager focused another window.
    let mut policy = PointerRootPolicy::default();
    assert_eq!(
        policy.focus_lost(FRAME, target(CLIENT), ROOT, true),
        PointerRootAction::None
    );
    assert!(!policy.holds_focus(FRAME));
}

#[test]
fn late_focus_out_after_our_focus_took_effect_keeps_holding() {
    // EXWM's teardown calls SetInputFocus twice; the second FocusOut can
    // be handled after the policy's own SetInputFocus already made the
    // frame the focus again.  That must not forget the focus we hold.
    let mut policy = PointerRootPolicy::default();
    assert_eq!(
        policy.focus_lost(FRAME, target(ROOT), ROOT, true),
        PointerRootAction::FocusWindow
    );
    assert_eq!(
        policy.focus_lost(FRAME, target(FRAME), ROOT, true),
        PointerRootAction::None
    );
    assert!(policy.holds_focus(FRAME));
    // The pointer can still leave and hand the keyboard back.
    assert_eq!(
        policy.pointer_left(FRAME, true),
        PointerRootAction::ReleaseToRoot
    );
}

#[test]
fn pointer_left_releases_only_a_focus_the_policy_took() {
    let mut policy = PointerRootPolicy::default();
    // Policy does not hold the focus: leaving is not our business.
    assert_eq!(policy.pointer_left(FRAME, true), PointerRootAction::None);

    policy.focus_lost(FRAME, target(ROOT), ROOT, true);
    assert!(policy.holds_focus(FRAME));
    // Pointer moves to a client window: hand the keyboard back to the
    // pointer (root window focus).
    assert_eq!(
        policy.pointer_left(FRAME, true),
        PointerRootAction::ReleaseToRoot
    );
    assert!(!policy.holds_focus(FRAME));
}

#[test]
fn pointer_left_while_window_is_not_focused_does_not_release() {
    let mut policy = PointerRootPolicy::default();
    policy.focus_lost(FRAME, target(ROOT), ROOT, true);
    // The focus event has not been processed yet (or the window lost
    // winit's focus): never set focus back to root for a window that does
    // not hold it.
    assert_eq!(policy.pointer_left(FRAME, false), PointerRootAction::None);
    // The policy still owns the focus it handed out.
    assert!(policy.holds_focus(FRAME));
}

#[test]
fn pointer_enter_in_pointer_root_mode_takes_focus() {
    let mut policy = PointerRootPolicy::default();
    // After EXWM exited, the pointer enters the Emacs frame again.
    assert_eq!(
        policy.pointer_entered(FRAME, target(ROOT), ROOT, false),
        PointerRootAction::FocusWindow
    );
    assert!(policy.holds_focus(FRAME));
    // Already focused: nothing to do.
    assert_eq!(
        policy.pointer_entered(FRAME, target(ROOT), ROOT, true),
        PointerRootAction::None
    );
}

#[test]
fn pointer_enter_under_a_focused_window_does_nothing() {
    let mut policy = PointerRootPolicy::default();
    // Another window holds the X focus (normal window manager state).
    assert_eq!(
        policy.pointer_entered(FRAME, target(CLIENT), ROOT, false),
        PointerRootAction::None
    );
    assert!(!policy.holds_focus(FRAME));
}

#[test]
fn pointer_enter_while_focused_keeps_normal_focus() {
    let mut policy = PointerRootPolicy::default();
    // The window already has focus; a pointer enter is not a focus request
    // and must not turn on pointer-root ownership.
    assert_eq!(
        policy.pointer_entered(FRAME, target(FRAME), ROOT, true),
        PointerRootAction::None
    );
    assert!(!policy.holds_focus(FRAME));
}

#[test]
fn window_gone_forgets_held_focus() {
    let mut policy = PointerRootPolicy::default();
    policy.focus_lost(FRAME, target(ROOT), ROOT, true);
    assert!(policy.holds_focus(FRAME));
    policy.window_gone();
    assert!(!policy.holds_focus(FRAME));
    assert_eq!(policy.pointer_left(FRAME, true), PointerRootAction::None);
}

#[test]
fn pointer_left_of_another_window_does_not_release_held_focus() {
    let mut policy = PointerRootPolicy::default();
    policy.focus_lost(FRAME, target(ROOT), ROOT, true);
    // FRAME holds the focus; FRAME2 leaving is not a reason to release.
    assert_eq!(policy.pointer_left(FRAME2, true), PointerRootAction::None);
    assert!(policy.holds_focus(FRAME));
}

#[test]
fn full_exwm_exit_sequence() {
    // After answering EXWM's "[EXWM] N X window(s) will be destroyed"
    // prompt, EXWM sets focus to the root window; save-buffers-kill-emacs
    // then shows the "Active processes exist" prompt.  Typing must reach
    // that prompt: the window under the pointer takes focus back.
    let mut policy = PointerRootPolicy::default();
    assert_eq!(
        policy.focus_lost(FRAME, target(ROOT), ROOT, true),
        PointerRootAction::FocusWindow
    );
    // A second FocusOut from the same teardown sees the focus back on the
    // frame.
    assert_eq!(
        policy.focus_lost(FRAME, target(FRAME), ROOT, true),
        PointerRootAction::None
    );
    assert!(policy.holds_focus(FRAME));
    // Typing happens in the focused window.  Later the pointer moves to a
    // client: hand the keyboard back to the pointer.
    assert_eq!(
        policy.pointer_left(FRAME, true),
        PointerRootAction::ReleaseToRoot
    );
    assert!(!policy.holds_focus(FRAME));
    // Focus is at the root window again; the prompt is still waiting.
    assert_eq!(
        policy.focus_lost(FRAME, target(ROOT), ROOT, false),
        PointerRootAction::None
    );
    // Pointer comes back to the prompt: it takes focus again.
    assert_eq!(
        policy.pointer_entered(FRAME, target(ROOT), ROOT, false),
        PointerRootAction::FocusWindow
    );
    // The pointer crosses onto another Neomacs frame: leave releases, enter
    // takes.
    assert_eq!(
        policy.pointer_left(FRAME, true),
        PointerRootAction::ReleaseToRoot
    );
    assert_eq!(
        policy.pointer_entered(FRAME2, target(ROOT), ROOT, false),
        PointerRootAction::FocusWindow
    );
    assert!(policy.holds_focus(FRAME2));
    assert!(!policy.holds_focus(FRAME));
}
